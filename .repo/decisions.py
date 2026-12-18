import argparse
import datetime
import os
import re
import subprocess
from pathlib import Path

ROOT = Path("brain/decisions")
INDEX = ROOT / "INDEX.md"
LEGACY = Path("brain/decisions.md")
ID = r"DEC-[0-9]{4,}"
FIELDS = ("Kind", "Status", "Who", "When", "What", "Why", "Where", "Tests", "Evidence", "Revisit")


def git(*args):
    return os.fsdecode(subprocess.check_output(["git", *args]))


def paths(*args):
    return set(filter(None, git(*args).split("\0")))


def require(ok, message):
    if not ok:
        raise ValueError(message)


def references(value):
    return set(re.findall(r"`([^`]+)`", value))


def parse(path):
    text = path.read_text(encoding="utf-8")
    title = re.fullmatch(rf"# ({ID}) (\S.*)", text.split("\n", 1)[0])
    require(
        title and re.fullmatch(title[1] + r"-[a-z0-9][a-z0-9-]*\.md", path.name),
        f"{path}: expected # DEC-NNNN Title matching filename",
    )
    fields = {}
    for key, value in re.findall(r"^\*\*([A-Za-z]+)\*\*[ \t]+(.+)$", text, re.MULTILINE):
        require(key not in fields, f"{path}: duplicate {key}")
        fields[key] = value.strip()
    required = list(FIELDS)
    if fields.get("Kind") == "ADR":
        required += ["Alternatives", "Consequences"]
    for field in required:
        require(
            fields.get(field, "").lower() not in ("", "todo", "tbd", "?", "-"),
            f"{path}: missing {field}",
        )
    require(fields["Kind"] in {"ADR", "Rule"}, f"{path}: expected ADR or Rule")
    require(fields["Status"] in {"active", "superseded"}, f"{path}: invalid status")
    if fields["When"] != "unknown":
        datetime.date.fromisoformat(fields["When"])
    else:
        require(fields["Evidence"].lower() != "unknown", f"{path}: cite historical evidence")
    return title[1], {"title": title[2], "path": path, "text": text, **fields}


def registry():
    files = paths("ls-files", "-z", "--cached", "--others", "--exclude-standard")
    records = {}
    require(ROOT.resolve() == Path.cwd() / ROOT, f"Unsafe {ROOT}")
    for path in sorted(ROOT.rglob("*.md")):
        require(path.parent == ROOT, f"Keep decision files directly in {ROOT}")
        require(not path.is_symlink() and path.is_file(), f"Unsafe {path}")
        if path == INDEX:
            continue
        key, row = parse(path)
        require(key not in records, f"Duplicate decision {key}")
        records[key] = row
    require(records, f"Add a decision to {ROOT}")
    replaced = {}
    for key, row in records.items():
        for other in row.get("Supersedes", "").split():
            require(
                other in records and other != key and other not in replaced,
                f"{key}: invalid predecessor {other}",
            )
            replaced[other] = key
        for field in ("Where", "Tests"):
            refs = references(row[field])
            require(refs, f"{key}: {field} needs a repository path in backticks")
            if row["Status"] == "active":
                for name in sorted(refs):
                    p = Path(name)
                    require(
                        name in files and p.is_file() and p.resolve() == Path.cwd() / p,
                        f"{key}: missing or unsafe {field} file {name}",
                    )
    for key, row in records.items():
        require(
            (row["Status"] == "superseded") == (key in replaced),
            f"{key}: inconsistent supersession",
        )
        visited = set()
        while key in replaced:
            require(key not in visited, f"{key}: circular supersession")
            visited.add(key)
            key = replaced[key]
    return records


def render(records):
    lines = [
        "# Decisions",
        "",
        "Use `mise run why -- <path-or-term>` to find the reason for a rule.",
        "",
    ]
    if LEGACY.is_file():
        lines.extend(["[Earlier decisions and original identifiers](../decisions.md)", ""])
    for key, row in records.items():
        lines.append(
            f"- [{key} {row['title']}]({row['path'].name}) ({row['Kind']}, {row['Status']})"
        )
    return "\n".join(lines) + "\n"


def explain(records, query):
    needle = query.casefold()
    found = False
    for row in records.values():
        if needle in row["text"].casefold() or needle in row["path"].stem.casefold():
            print(row["text"].strip(), end="\n\n")
            found = True
    if LEGACY.is_file() and LEGACY.resolve() == Path.cwd() / LEGACY:
        for section in re.split(r"(?=^#{2,3} )", LEGACY.read_text(), flags=re.MULTILINE):
            if needle in section.casefold():
                print(section.strip(), end="\n\n")
                found = True
    require(found, f"No recorded decision for {query!r}. Check git history and record any gap.")


def needs_decision(path):
    return (
        not (path.endswith(".md") and not path.startswith("openspec/"))
        and path != "brain/impact.json"
    )


def check_range(records, ref):
    require(
        not git("status", "--porcelain", "--untracked-files=normal"),
        "Commit changes before checking decisions",
    )
    require(git("rev-parse", "--is-shallow-repository").strip() == "false", "Fetch full history")
    base = git("merge-base", "--", ref, "HEAD").strip()
    changed = paths("diff", "--name-only", "-z", "--no-renames", base, "HEAD")
    previous = paths("ls-tree", "-r", "--name-only", "-z", base, "--", str(ROOT))
    lost = previous - {str(row["path"]) for row in records.values()} - {str(INDEX)}
    require(not lost, f"Keep historical decisions and supersede them: {sorted(lost)}")
    if git("ls-tree", "--name-only", base, "--", str(LEGACY)).strip():
        require(LEGACY.is_file(), f"Keep historical decisions in {LEGACY}")
    pending = {name for name in changed if needs_decision(name)}
    for row in records.values():
        if row["Status"] == "active" and str(row["path"]) in changed:
            pending -= references(row["Where"]) | references(row["Tests"])
    entries = iter(git("log", "-z", "--format=%H%x00%b", f"{base}..HEAD").split("\0"))
    for commit, body in zip(entries, entries):
        if not pending or "Decision" not in body:
            continue
        covered = set()
        for line in body.splitlines():
            match = re.fullmatch(rf"Decision: ({ID})", line)
            if match:
                row = records.get(match[1])
                require(row, f"Unknown decision {match[1]}")
                if row["Status"] == "active":
                    covered |= references(row["Where"]) | references(row["Tests"])
            reason = re.fullmatch(r"Decision-unchanged: (.+?) \| (\S.*)", line)
            if reason and reason[2].strip().lower() not in {"todo", "n/a", "unknown", "-"}:
                covered.add(reason[1])
        if covered & pending:
            later = paths("diff", "--name-only", "-z", "--no-renames", commit, "HEAD")
            pending -= covered - later
    require(
        not pending,
        "Record a decision or explain the unchanged rule per path:\n" + "\n".join(sorted(pending)),
    )


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("action", choices=["index", "why", "check", "audit"])
    parser.add_argument("query", nargs="?")
    parser.add_argument("--base")
    args = parser.parse_args()
    records = registry()
    if args.action == "why":
        require(args.query and args.query.strip(), "Supply a path, symbol, ID or phrase")
        explain(records, args.query)
        return
    if args.action == "index":
        INDEX.write_text(render(records), encoding="utf-8")
        return
    require(
        INDEX.is_file() and INDEX.read_text() == render(records),
        "Run python3 .repo/decisions.py index",
    )
    if args.base:
        check_range(records, args.base)
    if args.action == "audit":
        covered = set()
        for key, row in records.items():
            if row["Status"] == "active":
                covered |= references(row["Where"]) | references(row["Tests"])
                if any("unknown" in row[field].lower() for field in ("Who", "When", "Why")):
                    print(f"{key}: historical attribution or rationale incomplete")
        gaps = sorted(p for p in paths("ls-files", "-z") - covered if needs_decision(p))
        print(f"{len(gaps)} tracked files without a direct decision reference")
        print("\n".join(gaps))


if __name__ == "__main__":
    try:
        main()
    except (OSError, ValueError, subprocess.CalledProcessError) as error:
        raise SystemExit(str(error)) from None
