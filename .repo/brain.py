import argparse
import fnmatch
import json
import posixpath
import re
import string
import subprocess
from pathlib import Path
from urllib.parse import unquote, urlsplit


def git(*args):
    return subprocess.check_output(["git", *args], text=True, errors="surrogateescape")


LINK_END = re.compile(r"""(?:\s+(?:"[^"]*"|'[^']*'|\([^()]*\)))?\s*\)""")


def unescape(text):
    return re.sub(r"\\([" + re.escape(string.punctuation) + r" ])", r"\1", text)


def destinations(line):
    cursor = 0
    labels = 0
    for match in re.finditer(r"\\.|\[|\](?:\(\s*)?", line):
        if match.start() < cursor:
            continue
        if match[0] == "[":
            labels += 1
            continue
        if not match[0].startswith("]") or not labels:
            continue
        labels -= 1
        if match[0] == "]":
            continue
        start = match.end()
        if line[start:start + 1] == "<":
            end = line.find(">", start)
            if end != -1 and "\n" not in line[start:end] and (tail := LINK_END.match(line, end + 1)):
                cursor = tail.end()
                yield match.start(), cursor, unescape(line[start+1:end])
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
                if not depth and (tail := LINK_END.match(line, index)):
                    cursor = tail.end()
                    yield match.start(), cursor, unescape(line[start:index])
                break


CODE_SPAN = re.compile(r"(?<![\\`])(?:\\\\)*(`+)(?!`).*?(?<!`)\1(?!`)", re.S)


def protect_comment_examples(text):
    if "<!--" not in text:
        return text
    parts = re.split(r"(^[ \t]*\n|^ {0,3}(?:`{3,}|~{3,}|#{1,6}\s|[-*+]\s).*$)", text, flags=re.M)
    return "".join(CODE_SPAN.sub(lambda m: m[0].replace("<!--", "&lt;!--"), part) for part in parts)


def prose(text):
    fence = None
    comment = False
    list_indent = 0
    paragraph = False
    for number, line in enumerate(protect_comment_examples(text).splitlines(), 1):
        indent = len(line[:len(line) - len(line.lstrip())].expandtabs(4))
        if fence and (not line.strip() or indent >= list_indent):
            if re.fullmatch(r" {0,3}" + fence + fence[0] + r"*\s*", line.expandtabs(4)[list_indent:]):
                fence = None
            continue
        fence = None
        if not comment and line.strip() and indent < list_indent:
            list_indent = 0
        if not comment and not paragraph and line.strip() and indent >= list_indent + 4:
            continue
        if not comment and (item := re.match(r" {0,3}(?:[-+*]|[0-9]+[.)])[ \t]+", line)):
            list_indent = len(item[0].expandtabs(4))
        content = line.expandtabs(4)[list_indent:]
        if not comment and (match := re.match(r" {0,3}(`{3,}|~{3,})", content)):
            if match[1][0] != "`" or "`" not in content[match.end():]:
                fence = match[1]
                paragraph = False
                continue
        visible = []
        cursor = 0
        while cursor < len(line):
            if comment:
                end = line.find("-->", cursor)
                if end < 0:
                    break
                comment = False
                cursor = end + 3
            else:
                start = line.find("<!--", cursor)
                if start < 0:
                    visible.append(line[cursor:])
                    break
                prefix = line[cursor:start]
                escaped = (len(prefix) - len(prefix.rstrip("\\"))) % 2
                visible.append(prefix + ("<!--" if escaped else " "))
                comment = not escaped
                cursor = start + 4
        line = "".join(visible)
        paragraph = bool(line.strip()) and not re.match(r" {0,3}#{1,6}(?:\s|$)", line)
        yield number, line


def blocks(text):
    block = []
    start = 0
    quote_depth = 0
    for number, line in prose(text):
        depth = 0
        while quote := re.match(r" {0,3}>[ \t]?", line):
            line = line[quote.end():]
            depth += 1
        new_quote = depth != quote_depth
        quote_depth = depth
        item = re.match(r"^ {0,3}(?:[-+*]|[0-9]+[.)])(?:[ \t]+|$)", line)
        if item:
            line = line[item.end():]
        if re.fullmatch(r" {0,3}(?:=+|-+|(?:-[ \t]*){3,}|(?:\*[ \t]*){3,}|(?:_[ \t]*){3,})\s*", line):
            continue
        heading = re.match(r"^ {0,3}#{1,6}(?:\s|$)", line)
        if not line.strip() or number != start + len(block) or new_quote or item or heading:
            if block:
                yield start, "\n".join(block)
                block = []
        if heading:
            yield number, line
        elif line.strip():
            if not block:
                start = number
            block.append(line)
    if block:
        yield start, "\n".join(block)


DEFINITION = re.compile(
    r"""^ {0,3}\[([^\[\]\n]+)\]:[ \t]*(?:\n[ \t]*)?(?:<([^<>\n]+)>|([^\s<>]+))"""
    r"""(?:[ \t]+(?:"[^"\n]*"|'[^'\n]*'|\([^()\n]*\)))?[ \t]*$""", re.M,
)
REFERENCE = re.compile(r"(?<!\\)\[([^\[\]\n]+)\](?:\[([^\[\]\n]*)\]|(?![(\[]))")


def label(text):
    return " ".join(text.split()).casefold()


def link_targets(text):
    definitions = {}
    sections = []
    for number, body in blocks(text):
        body = CODE_SPAN.sub(
            lambda m: "\0" + m[0].encode().hex() + "\n" * m[0].count("\n"), body,
        )
        offset = 0
        while match := DEFINITION.match(body, offset):
            definitions.setdefault(label(match[1]), unescape(match[2] or match[3]))
            offset = match.end() + 1
        sections.append((number + body.count("\n", 0, offset), body[offset:]))
    for number, body in sections:
        references = []
        cursor = 0
        for start, end, target in destinations(body):
            yield number + body.count("\n", 0, start), target
            if definitions:
                references.append(body[cursor:start + 2])
                references.append("\n" * body.count("\n", start, end))
                cursor = end
        if definitions:
            references.append(body[cursor:])
            body = "".join(references)
            for match in REFERENCE.finditer(body):
                target = definitions.get(label(match[2] or match[1]))
                if target:
                    yield number + body.count("\n", 0, match.start()), target


def links(path, text):
    for number, target in link_targets(text):
        try:
            url = urlsplit(target)
        except ValueError:
            yield number, f"invalid URL {target}"
            continue
        if not url.scheme and not url.netloc and url.path:
            raw = unquote(url.path)
            target = raw.lstrip("/") if raw.startswith("/") else posixpath.join(posixpath.dirname(path), raw)
            try:
                target = Path(target).resolve().relative_to(Path.cwd()).as_posix()
            except (ValueError, OSError, RuntimeError):
                yield number, f"invalid local target {target}"
                continue
            yield number, target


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
        targets = list(links(path, text))
        for number, target in targets:
            if target not in files and target not in dirs:
                errors.append(f"{path}:{number} missing {target}")
            graph[path].add(target)
        if path.startswith(("brain/architecture/", "brain/features/")) and not path.endswith("/index.md"):
            visible = dict(prose(text))
            body = "\n".join(visible.get(i, "") for i in range(1, len(text.splitlines()) + 1))
            section = re.search(r"^ {0,3}##[ \t]+Sources(?:[ \t]+#+)?[ \t]*$", body, re.M)
            heading = body.count("\n", 0, section.start()) + 1 if section else 0
            sources = body[section.end() + 1:] if section else ""
            next_heading = re.search(
                r"^ {0,3}(?:#{1,2}(?:[ \t]|$)|"
                r"(?!>|(?:[-+*]|[0-9]+[.)]|#{3,6})(?:[ \t]|$))\S.*\n {0,3}(?:=+|-+)[ \t]*$)",
                sources, re.M,
            )
            if not sources.strip() or next_heading:
                errors.append(f"{path} must end with Sources")
            elif "(Planned)" not in text.splitlines()[0] and not any(
                number > heading and target in files and not target.startswith("brain/")
                for number, target in targets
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
    if (args.audit or args.base) and git("rev-parse", "--is-shallow-repository").strip() == "true":
        raise SystemExit("Documentation history checks require a full checkout. Run git fetch --unshallow")
    if args.base and git("status", "--porcelain", "--untracked-files=normal"):
        raise SystemExit("Commit changes before checking branch contracts. Use mise run check while editing.")
    files = {f for f in git("ls-files", "-z", "--cached", "--others", "--exclude-standard").split("\0")
             if f and Path(f).is_file()}
    try:
        mapping = json.loads(Path("brain/impact.json").read_text())
    except (OSError, ValueError) as error:
        raise SystemExit(f"brain/impact.json: {error}") from None
    errors = validate(files, mapping)
    if not errors and args.base:
        base = git("merge-base", args.base, "HEAD").strip()
        changed = set(git("diff", "--no-renames", "--name-only", "-z", base, "HEAD").split("\0"))
        messages = git("log", "--format=%b", f"{base}..HEAD")
        changed.discard("")
        previous = {}
        if git("ls-tree", "--name-only", base, "--", "brain/impact.json"):
            source = f"{base}:brain/impact.json"
            try:
                previous = json.loads(git("show", source))
            except ValueError as error:
                raise SystemExit(f"{source}: {error}") from None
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
