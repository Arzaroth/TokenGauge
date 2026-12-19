import argparse
import datetime
import json
import os
import re
import secrets
import subprocess
from pathlib import Path, PurePosixPath

ROOT = Path("brain/decisions")
GUIDE = ROOT / "README.md"
RETIRED_INDEX = ROOT / "INDEX.md"
LEGACY = Path("brain/decisions.md")
MANIFEST = Path(".repo/baseline.json")
DATED_ID = r"DEC-[0-9]{8}-[0-9a-f]{6}"
ID = rf"(?:{DATED_ID}|DEC-[0-9]{{4,}})"
LEGACY_NUMBER = re.compile(r"^#{2,6}[ \t]+(?:ADR[ \t]+|DEC-)?([0-9]{4,})\b", re.MULTILINE)
SYMBOL = re.compile(r"[A-Za-z_]\w*(?:(?:::|\.)[A-Za-z_]\w*)*")
FIELDS = ("Kind", "Status", "Who", "When", "What", "Why", "Where", "Tests", "Evidence", "Revisit")


def git(*args):
    return os.fsdecode(subprocess.check_output(["git", *args]))


def paths(*args):
    return set(filter(None, git(*args).split("\0")))


def require(ok, message):
    if not ok:
        raise ValueError(message)


def workspace():
    listed = paths("ls-files", "-z", "--cached", "--others", "--exclude-standard")
    return {name for name in listed if os.path.lexists(name)}


def references(value):
    found = []
    for item in re.findall(r"`([^`]+)`", value):
        name, _, symbol = item.partition("#")
        require(not symbol or SYMBOL.fullmatch(symbol), f"Invalid symbol in `{item}`")
        found.append((name, symbol))
    return found


def wildcard(name):
    return "*" in name or "?" in name


def compile_pattern(name):
    segments = name.split("/")
    require(
        "**" not in segments[0] and re.search(r"[\w-]", segments[0]),
        f"Pattern `{name}` must start with a named file or directory",
    )
    out = ""
    for number, segment in enumerate(segments):
        last = number == len(segments) - 1
        if segment == "**":
            out += ".*" if last else "(?:[^/]+/)*"
            continue
        require("**" not in segment, f"Use ** as a whole path segment in `{name}`")
        out += "".join("[^/]*" if c == "*" else "[^/]" if c == "?" else re.escape(c) for c in segment)
        out += "" if last else "/"
    return re.compile(out)


def expand(name, files):
    if not wildcard(name):
        return {name}
    rule = compile_pattern(name)
    found = {path for path in files if rule.fullmatch(path)}
    require(found, f"Pattern `{name}` matches no tracked file")
    return found


def mentions(text, symbol):
    return all(
        re.search(rf"(?<!\w){re.escape(part)}(?!\w)", text) for part in re.split(r"::|\.", symbol)
    )


def create(slug, adr=False):
    require(slug and re.fullmatch(r"[a-z0-9]+(?:-[a-z0-9]+)*", slug), "Supply a lowercase kebab-case slug")
    require(ROOT.resolve() == Path.cwd() / ROOT, f"Unsafe {ROOT}")
    ROOT.mkdir(parents=True, exist_ok=True)
    today = datetime.datetime.now(datetime.timezone.utc).date()
    fields = dict.fromkeys(FIELDS, "TODO")
    fields.update(Kind="ADR" if adr else "Rule", Status="active", When=today.isoformat())
    if adr:
        fields.update(Alternatives="TODO", Consequences="TODO")
    body = "".join(f"\n**{name}** {value}\n" for name, value in fields.items())
    for _ in range(10):
        key = f"DEC-{today:%Y%m%d}-{secrets.token_hex(3)}"
        if any(ROOT.glob(f"{key}-*.md")):
            continue
        path = ROOT / f"{key}-{slug}.md"
        try:
            with path.open("x", encoding="utf-8") as file:
                file.write(f"# {key} {slug.replace('-', ' ').capitalize()}\n{body}")
            return path
        except FileExistsError:
            continue
    raise ValueError("Could not allocate a unique decision ID")


def read_fields(path, text):
    fields = {}
    for key, value in re.findall(r"^\*\*([A-Za-z]+)\*\*[ \t]+(.+)$", text, re.MULTILINE):
        require(key not in fields, f"{path}: duplicate {key}")
        require(key not in {"path", "text", "title", "covers"}, f"{path}: reserved field {key}")
        fields[key] = value.strip()
    return fields


def parse(path):
    text = path.read_text(encoding="utf-8")
    title = re.fullmatch(rf"# ({ID}) (\S.*)", text.split("\n", 1)[0])
    require(
        title and re.fullmatch(title[1] + r"-[a-z0-9][a-z0-9-]*\.md", path.name),
        f"{path}: expected # DEC-<id> Title matching filename",
    )
    if re.fullmatch(DATED_ID, title[1]):
        stamp = title[1].split("-")[1]
        datetime.date(int(stamp[:4]), int(stamp[4:6]), int(stamp[6:]))
    fields = read_fields(path, text)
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
    return title[1], {"title": title[2], "path": path, "text": text, "covers": set(), **fields}


def registry(files=None):
    files = workspace() if files is None else files
    records = {}
    require(ROOT.resolve() == Path.cwd() / ROOT, f"Unsafe {ROOT}")
    prefix = ROOT.as_posix() + "/"
    for name in sorted(f for f in files if f.startswith(prefix) and f.endswith(".md")):
        path = Path(name)
        require(path.parent == ROOT, f"Keep decision files directly in {ROOT}")
        require(not path.is_symlink() and path.is_file(), f"Unsafe {path}")
        if path == GUIDE:
            continue
        require(path != RETIRED_INDEX, f"Move the guide in {RETIRED_INDEX} to {GUIDE}")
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
            if row["Status"] != "active":
                continue
            for name, symbol in refs:
                if wildcard(name):
                    require(not symbol, f"{key}: name a single file before #{symbol}")
                    row["covers"] |= expand(name, files)
                    continue
                p = Path(name)
                require(
                    name in files and p.is_file() and p.resolve() == Path.cwd() / p,
                    f"{key}: missing or unsafe {field} file {name}",
                )
                row["covers"].add(name)
                if symbol:
                    text = p.read_text(encoding="utf-8", errors="replace")
                    require(mentions(text, symbol), f"{key}: {name} no longer contains {symbol}")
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
    for key, row in sorted(records.items(), key=lambda item: (item[1]["When"], item[0])):
        lines.append(
            f"- {row['When']} [{key} {row['title']}]({row['path'].name}) ({row['Kind']}, {row['Status']})"
        )
    return "\n".join(lines) + "\n"


def explain(records, query):
    if query.upper() in records:
        print(records[query.upper()]["text"].strip())
        return
    needle = query.casefold()
    path = query.strip().removeprefix("./")
    found = False
    for row in records.values():
        if path in row["covers"] or needle in row["text"].casefold() or needle in row["path"].stem.casefold():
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


def uncovered(records, files):
    covered = set().union(*(row["covers"] for row in records.values()))
    return sorted(p for p in files - covered if needs_decision(p))


def link_targets(name, line):
    for target in re.findall(r"\]\(([^)\s#]+)", line):
        yield os.path.normpath(PurePosixPath(name).parent / target).replace(os.sep, "/")


def managed():
    if not MANIFEST.is_file() or MANIFEST.is_symlink():
        return set()
    return set(json.loads(MANIFEST.read_text(encoding="utf-8")).get("files", {}))


def text(path):
    if path.is_symlink() or not path.is_file() or path.stat().st_size > 2_000_000:
        return None
    data = path.read_bytes()
    if b"\0" in data[:8192]:
        return None
    return data.decode("utf-8", errors="replace")


def stale_guidance(files):
    problems = []
    skipped = managed() | {LEGACY.as_posix(), MANIFEST.as_posix()}
    for name in sorted(files - skipped):
        p = Path(name)
        if name.startswith(f"{ROOT.as_posix()}/") or p.name.upper().startswith("CHANGELOG"):
            continue
        content = text(p)
        if content is None:
            continue
        for number, line in enumerate(content.splitlines(), 1):
            targets = set(link_targets(name, line))
            if "DEC-NNNN" in line:
                problems.append(f"{name}:{number} uses a DEC-NNNN placeholder")
            if RETIRED_INDEX.as_posix() in line or RETIRED_INDEX.as_posix() in targets:
                problems.append(f"{name}:{number} cites the retired {RETIRED_INDEX}")
            if LEGACY.as_posix() in line or LEGACY.as_posix() in targets:
                if not (LEGACY.is_file() and re.search(r"(?<!\w)[0-9]{4}(?!\w)", line)):
                    problems.append(f"{name}:{number} sends readers to {LEGACY}")
    return problems


def retired_paths(fields, deleted):
    retired = set()
    for field in ("Where", "Tests"):
        for name, _ in references(fields.get(field, "")):
            if wildcard(name):
                pattern = compile_pattern(name)
                retired.update(path for path in deleted if pattern.fullmatch(path))
            elif name in deleted:
                retired.add(name)
    return retired


def check_range(records, ref):
    require(
        not git("status", "--porcelain", "--untracked-files=normal"),
        "Commit changes before checking decisions",
    )
    require(git("rev-parse", "--is-shallow-repository").strip() == "false", "Fetch full history")
    base = git("merge-base", "--", ref, "HEAD").strip()
    changed = paths("diff", "--name-only", "-z", "--no-renames", base, "HEAD")
    previous = paths("ls-tree", "-r", "--name-only", "-z", base, "--", ROOT.as_posix())
    retained = {row["path"].as_posix() for row in records.values()}
    lost = previous - retained - {GUIDE.as_posix(), RETIRED_INDEX.as_posix()}
    require(not lost, f"Keep historical decisions and supersede them: {sorted(lost)}")
    legacy = ""
    if git("ls-tree", "--name-only", base, "--", LEGACY.as_posix()).strip():
        legacy = git("show", f"{base}:{LEGACY.as_posix()}")
    numbers = set(LEGACY_NUMBER.findall(legacy))
    if legacy and not LEGACY.is_file():
        missing = sorted(n for n in numbers if f"DEC-{n}" not in records)
        require(not missing, f"Migrate {LEGACY} entries before removing it: {missing}")
    target = paths("ls-tree", "-r", "--name-only", "-z", ref, "--", ROOT.as_posix())
    deleted = paths("diff", "--diff-filter=D", "--no-renames", "--name-only", "-z", base, "HEAD")
    updated = set()
    coverage = {}
    for key, row in records.items():
        name = row["path"].as_posix()
        coverage[key] = set(row["covers"])
        active = row["Status"] == "active"
        if deleted and active:
            coverage[key].update(retired_paths(row, deleted))
        if name not in changed:
            continue
        if name in previous:
            old = git("show", f"{base}:{name}")
            require(old.startswith(f"# {key} "), f"Keep the original ID of {name}")
            if not active or old == git("show", f"HEAD:{name}"):
                continue
            updated.add(key)
            if deleted:
                fields = read_fields(name, old)
                if fields.get("Status") == "active":
                    coverage[key].update(retired_paths(fields, deleted))
            continue
        if active:
            updated.add(key)
        require(
            re.fullmatch(DATED_ID, key) or key[4:] in numbers,
            f"{name}: use mise run decision new <slug>",
        )
        require(
            not any(p.startswith(f"{ROOT.as_posix()}/{key}-") and p != name for p in target),
            f"Duplicate decision {key} on target branch",
        )
    pending = {name for name in changed if needs_decision(name)}
    for key in updated:
        pending -= coverage[key]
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
                covered |= coverage[match[1]]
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
    parser.add_argument("action", choices=["new", "index", "why", "check", "audit"])
    parser.add_argument("query", nargs="?")
    parser.add_argument("--base")
    parser.add_argument("--adr", action="store_true")
    args = parser.parse_args()
    if args.action == "new":
        print(create(args.query, args.adr))
        return
    files = workspace()
    records = registry(files)
    if args.action == "why":
        require(args.query and args.query.strip(), "Supply a path, symbol, ID or phrase")
        explain(records, args.query)
        return
    if args.action == "index":
        print(render(records), end="")
        return
    require(GUIDE.is_file(), f"Missing {GUIDE}")
    gaps = uncovered(records, files)
    problems = stale_guidance(files)
    if args.action == "audit":
        for key, row in records.items():
            if row["Status"] == "active" and any(
                "unknown" in row[field].lower() for field in ("Who", "When", "Why")
            ):
                print(f"{key}: historical attribution or rationale incomplete")
        if LEGACY.is_file():
            print(f"{LEGACY}: migrate its entries into {ROOT}, keeping their numbers")
        print("\n".join(problems + [f"{len(gaps)} tracked files without a decision", *gaps]))
        require(not gaps and not problems, "Decision audit failed")
        return
    require(not problems, "Update guidance to cite decision records:\n" + "\n".join(problems))
    require(
        not gaps,
        f"{len(gaps)} tracked files are not cited by an active decision. "
        "Cite each in Where or Tests, or a pattern such as `tests/**`:\n" + "\n".join(gaps[:40]),
    )
    if args.base:
        check_range(records, args.base)


if __name__ == "__main__":
    try:
        main()
    except (OSError, ValueError, subprocess.CalledProcessError) as error:
        raise SystemExit(str(error)) from None
