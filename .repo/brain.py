import argparse
import fnmatch
import json
import posixpath
import re
import subprocess
from pathlib import Path
from urllib.parse import unquote, urlsplit


def git(*args):
    return subprocess.check_output(["git", *args], text=True)


def links(path, text):
    fence = None
    for number, line in enumerate(text.splitlines(), 1):
        if fence:
            if re.fullmatch(r" {0,3}" + fence + fence[0] + r"*\s*", line):
                fence = None
            continue
        if match := re.match(r" {0,3}(`{3,}|~{3,})", line):
            fence = match[1]
            continue
        line = re.sub(r"`+[^`]*`+", "", line)
        for target in re.findall(r"\]\(([^\s)]+)", line):
            url = urlsplit(target)
            if not url.scheme and not url.netloc and url.path:
                yield number, posixpath.normpath(posixpath.join(posixpath.dirname(path), unquote(url.path)))


def validate(files, mapping):
    errors = []
    if not isinstance(mapping, dict) or not mapping:
        return ["brain/impact.json needs a contract map"]
    docs = {p for p in files if p.startswith("brain/") and p.endswith(".md")}
    dirs = {str(d) for f in files for d in Path(f).parents}
    graph = {}
    specs = {p for p in files if p.startswith("openspec/specs/") and p.endswith("/spec.md")}
    for path in sorted(docs | specs | {"AGENTS.md", "brain/BRAIN.md"}):
        if path not in files:
            errors.append(f"Missing {path}")
            continue
        text = Path(path).read_text()
        graph[path] = set()
        for number, target in links(path, text):
            if target not in files and target not in dirs:
                errors.append(f"{path}:{number} missing {target}")
            graph[path].add(target)
        if path.startswith(("brain/architecture/", "brain/features/")) and not path.endswith("/index.md"):
            sources = text.partition("\n## Sources\n")[2]
            if not sources.strip() or "\n## " in sources:
                errors.append(f"{path} must end with Sources")
            elif "(Planned)" not in text.splitlines()[0] and not any(
                target in files and not target.startswith("brain/") for _, target in links(path, sources)
            ):
                errors.append(f"{path} needs a source link")
    pending, seen = ["brain/BRAIN.md"], set()
    while pending:
        path = pending.pop()
        seen.add(path)
        pending.extend((graph.get(path, set()) & docs) - seen)
    errors.extend(f"Unreachable from brain/BRAIN.md: {doc}" for doc in sorted(docs - seen))
    for doc, patterns in mapping.items():
        if doc not in files or not doc.endswith(".md") or not isinstance(patterns, list) or not patterns:
            errors.append(f"Invalid impact entry: {doc}")
            continue
        for pattern in patterns:
            if not fnmatch.filter(files, pattern):
                errors.append(f"{doc}: no files match {pattern}")
    return errors


def impacted(mapping, changed, messages):
    for doc, patterns in mapping.items():
        hits = sorted(p for p in changed if any(fnmatch.fnmatchcase(p, pat) for pat in patterns))
        if not hits or doc in changed:
            continue
        if re.search(r"^Brain-unchanged: " + re.escape(doc) + r" \| [^\s].*$", messages, re.M):
            continue
        yield f"{hits[0]} affects {doc}. Update it or explain in a commit: Brain-unchanged: {doc} | reason"


def audit(mapping, files):
    for doc, patterns in mapping.items():
        commit = git("log", "-1", "--format=%H", "--", doc).strip()
        if not commit:
            continue
        paths = sorted({f for pat in patterns for f in fnmatch.filter(files, pat)})
        changes = git("log", "-5", "--format=%h", f"{commit}..HEAD", "--", *paths).split()
        if changes:
            print(f"Review {doc} against changes since {commit[:8]}: {', '.join(changes)}")


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--base")
    parser.add_argument("--audit", action="store_true")
    args = parser.parse_args()
    files = {f for f in git("ls-files", "-z", "--cached", "--others", "--exclude-standard").split("\0")
             if f and Path(f).is_file()}
    mapping = json.loads(Path("brain/impact.json").read_text())
    errors = validate(files, mapping)
    if args.base:
        base = git("merge-base", args.base, "HEAD").strip()
        changed = set(git("diff", "--no-renames", "--name-only", "-z", base).split("\0"))
        changed.update(git("ls-files", "-z", "--others", "--exclude-standard").split("\0"))
        messages = git("log", "--format=%B", f"{base}..HEAD")
        changed.discard("")
        previous = {}
        if git("ls-tree", "--name-only", base, "--", "brain/impact.json"):
            previous = json.loads(git("show", f"{base}:brain/impact.json"))
        for doc, paths in previous.items():
            mapping[doc] = sorted(set(mapping.get(doc, [])) | set(paths))
        errors.extend(impacted(mapping, changed, messages))
    if errors:
        raise SystemExit("\n".join(errors))
    if args.audit:
        audit(mapping, files)


if __name__ == "__main__":
    main()
