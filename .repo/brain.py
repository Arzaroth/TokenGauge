import argparse
import fnmatch
import json
import posixpath
import re
import subprocess
from pathlib import Path
from urllib.parse import unquote, urlsplit


def git(*args):
    return subprocess.check_output(["git", *args], text=True, errors="surrogateescape")


LINK_END = re.compile(r"""(?:\s+(?:"[^"]*"|'[^']*'|\([^()]*\)))?\s*\)""")


def destinations(line):
    for match in re.finditer(r"\]\(\s*", line):
        start = match.end()
        if line[start:start + 1] == "<":
            end = line.find(">", start)
            if end != -1 and LINK_END.match(line, end + 1):
                yield line[start+1:end]
            continue
        depth = 0
        escaped = False
        for index in range(start, len(line)):
            ch = line[index]
            if escaped:
                escaped = False
            elif ch == "\\":
                escaped = True
            elif ch == "(":
                depth += 1
            elif ch == ")" and depth:
                depth -= 1
            elif ch == ")" or ch.isspace():
                if not depth and LINK_END.match(line, index):
                    yield re.sub(r"\\([() ])", r"\1", line[start:index])
                break


def prose(text):
    fence = None
    for number, line in enumerate(text.splitlines(), 1):
        if fence:
            if re.fullmatch(r" {0,3}" + fence + fence[0] + r"*\s*", line):
                fence = None
            continue
        if match := re.match(r" {0,3}(`{3,}|~{3,})", line):
            fence = match[1]
            continue
        yield number, line


def links(path, text):
    lines = dict(prose(text))
    for number, line in lines.items():
        following = lines.get(number + 1, "").lstrip()
        if following.startswith((")", '"', "'", "(")):
            line += " " + following
        line = re.sub(r"`+[^`]*`+", "", line)
        for target in destinations(line):
            try:
                url = urlsplit(target)
            except ValueError:
                yield number, f"invalid URL {target}"
                continue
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
            body = "\n".join(line for _, line in prose(text))
            sources = body.partition("\n## Sources\n")[2]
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
            if not isinstance(pattern, str) or not pattern:
                errors.append(f"{doc}: invalid pattern {pattern!r}")
            elif not fnmatch.filter(files, pattern):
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


def audit(mapping):
    for doc, patterns in mapping.items():
        commit = git("log", "-1", "--format=%H", "--", doc).strip()
        if not commit:
            continue
        changes = []
        log = git("log", "--format=%x00/commit/%h", "--diff-merges=combined", "--no-renames", "--name-only", "-z", f"{commit}..HEAD")
        for entry in log.split("\0/commit/")[1:]:
            sha, _, paths = entry.partition("\0")
            if any(fnmatch.fnmatchcase(p, pat) for p in paths.lstrip("\n").split("\0") for pat in patterns):
                changes.append(sha)
                if len(changes) == 5:
                    break
        if changes:
            print(f"Review {doc} against changes since {commit[:8]}: {', '.join(changes)}")


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--base")
    parser.add_argument("--audit", action="store_true")
    args = parser.parse_args()
    files = {f for f in git("ls-files", "-z", "--cached", "--others", "--exclude-standard").split("\0")
             if f and Path(f).is_file()}
    try:
        mapping = json.loads(Path("brain/impact.json").read_text())
    except (OSError, ValueError) as error:
        raise SystemExit(f"brain/impact.json: {error}") from None
    errors = validate(files, mapping)
    if not errors and args.base:
        base = git("merge-base", args.base, "HEAD").strip()
        changed = set(git("diff", "--no-renames", "--name-only", "-z", base).split("\0"))
        changed.update(git("ls-files", "-z", "--others", "--exclude-standard").split("\0"))
        messages = git("log", "--format=%b", f"{base}..HEAD")
        changed.discard("")
        previous = {}
        if git("ls-tree", "--name-only", base, "--", "brain/impact.json"):
            previous = json.loads(git("show", f"{base}:brain/impact.json"))
        combined = dict(mapping)
        if not isinstance(previous, dict):
            raise SystemExit("Invalid base contract map")
        for doc, paths in previous.items():
            if not isinstance(paths, list) or not all(isinstance(p, str) for p in paths):
                raise SystemExit(f"Invalid base contract: {doc}")
            combined[doc] = sorted(set(mapping.get(doc, [])) | set(paths))
        errors.extend(impacted(combined, changed, messages))
    if errors:
        raise SystemExit("\n".join(errors))
    if args.audit:
        audit(mapping)


if __name__ == "__main__":
    main()
