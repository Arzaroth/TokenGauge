import argparse
import fnmatch
import html
import json
import os
import posixpath
import re
import string
import subprocess
from pathlib import Path
from urllib.parse import unquote, urlsplit


def git(*args):
    return os.fsdecode(subprocess.check_output(["git", *args]))


LINK_TITLE = r"""(?:"(?:\\.|[^"\\])*"|'(?:\\.|[^'\\])*'|\((?:\\.|[^()\\])*\))"""
LINK_END = re.compile(r"(?:\s+" + LINK_TITLE + r")?\s*\)")


DESTINATION_ESCAPE = re.compile(
    r"\\([" + re.escape(string.punctuation) + r"])|&(?:#[0-9]{1,7}|#[xX][0-9a-fA-F]{1,6}|[A-Za-z][A-Za-z0-9]+);"
)


def unescape(text):
    def decode(match):
        if match[1]:
            return match[1]
        if match[0].startswith("&#"):
            return html.unescape(match[0])
        return html.entities.html5.get(match[0][1:], match[0])

    return DESTINATION_ESCAPE.sub(decode, text)


def image_label(text, start):
    if not start or text[start - 1] != "!":
        return False
    before = text[:start - 1]
    return (len(before) - len(before.rstrip("\\"))) % 2 == 0


HTML_TAG = re.compile(
    r"</[A-Za-z][A-Za-z0-9-]*[ \t\n]*>|"
    r"<[A-Za-z][A-Za-z0-9-]*(?:[ \t\n]+[A-Za-z_:][A-Za-z0-9_.:\-]*"
    r"""(?:[ \t\n]*=[ \t\n]*(?:'[^']*'|"[^"]*"|[^ \t\n"'=<>`]+))?)*[ \t\n]*/?>"""
)


INLINE_LITERAL = re.compile(r"<[A-Za-z][A-Za-z0-9+.\-]{1,31}:[^<>\x00-\x20]*>|" + HTML_TAG.pattern)


def destinations(line, descriptions=None, definitions=None, literals=None):
    cursor = 0
    labels = []

    last_link = -1
    for match in re.finditer(r"\\.|<|\[|\](?:\(\s*)?", line):
        if match.start() < cursor:
            continue
        if match[0] == "<":
            if literal := INLINE_LITERAL.match(line, match.start()):
                cursor = literal.end()
                if literals is not None:
                    literals.append(literal.span())
            continue
        if match[0] == "[":
            labels.append((match.start(), last_link))
            continue
        if not match[0].startswith("]") or not labels:
            continue
        opening, previous_link = labels.pop()
        image = image_label(line, opening)
        if not image and opening < last_link:
            continue
        destination = inline_destination(line, match.end()) if match[0] != "]" else None
        if destination:
            cursor, target = destination
            position = match.start()
        else:
            suffix = REFERENCE_SUFFIX.match(line, match.start() + 1)
            if definitions is None:
                if image and descriptions is not None and suffix:
                    descriptions.append((opening, suffix.end()))
                continue
            key = suffix[1] if suffix and suffix[1] else line[opening + 1:match.start()]
            target = definitions.get(label(key))
            if target is None:
                continue
            cursor = suffix.end() if suffix else match.start() + 1
            position = opening
        if image and descriptions is not None:
            descriptions.append((opening, match.start()))
        last_link = previous_link if image else opening
        yield position, cursor, target, image


ANGLE = r"<((?:\\[^\n]|[^<>\\\n])*)>"
ANGLE_DESTINATION = re.compile(ANGLE)


def inline_destination(line, start):
    if line[start:start + 1] == "<":
        angle = ANGLE_DESTINATION.match(line, start)
        if angle and (tail := LINK_END.match(line, angle.end())):
            return tail.end(), unescape(angle[1])
        return None
    depth = 0
    escaped = False
    for index in range(start, len(line)):
        ch = line[index]
        if escaped:
            escaped = False
        elif ch == "\\":
            escaped = index + 1 < len(line) and line[index + 1] in string.punctuation
        elif ch == "(":
            depth += 1
        elif ch == ")" and depth:
            depth -= 1
        elif ch == ")" or ch.isspace():
            if not depth and (tail := LINK_END.match(line, index)):
                return tail.end(), unescape(line[start:index])
            break
    return None


CODE_SPAN = re.compile(r"(?<![\\`])(?:\\\\)*(`+)(?!`).*?(?<!`)\1(?!`)", re.S)


def protect_comment_examples(text):
    if "<!--" not in text:
        return text
    parts = re.split(
        r"(^(?: {0,3}>(?:[ \t]|(?![ \t])))*(?:[ \t]*\n| {0,3}(?:<!--|`{3,}|~{3,}|#{1,6}(?:[ \t]|$)).*$)"
        r"|^(?= {0,3}(?:[-*+]|[0-9]+[.)])\s))",
        text, flags=re.M,
    )
    result = []
    for part in parts:
        part = CODE_SPAN.sub(lambda m: m[0].replace("<!--", "&lt;!--"), part)
        if "<!--" in part:
            literals = []
            spans = [(start, end) for start, end, _, _ in destinations(part, literals=literals)]
            spans.extend(literals)
            spans.extend(match.span() for match in DEFINITION.finditer(part))
            protected = list(part)
            for start, end in spans:
                for opener in re.finditer(r"(?<!\\)(?:\\\\)*<!--", part[start:end]):
                    protected[start + opener.end() - 4] = "\\<"
            part = "".join(protected)
        result.append(part)
    return "".join(result)


def inline_comment_closes(lines, number, cursor, depth, indent, nested, heading):
    if "-->" in lines[number - 1][cursor:]:
        return True
    if heading:
        return False
    outer = re.compile(r"(?: {0,3}>(?: |(?! ))){0," + str(depth) + "}")
    for index in range(number, len(lines)):
        line = lines[index].expandtabs(4)
        body = line[outer.match(line).end():]
        if indent and not body.startswith(" " * indent):
            if re.match(r" *(?:>|[0-9]{1,9}[.)](?:\s|$))", body):
                break
        body = body.removeprefix(" " * indent)
        prefix = re.match(r"(?: {0,3}> ?)*", body)[0]
        body = body[len(prefix):]
        if re.fullmatch(r" {0,3}(?:(?:-[ \t]*){3,}|(?:\*[ \t]*){3,}|(?:_[ \t]*){3,}|=+|-+)[ \t]*", body):
            break
        if prefix.count(">") > nested or not body.strip() or re.match(
            r" {0,3}(?:#{1,6}(?:\s|$)|`{3,}|~{3,}|<!--|(?:[-*+]|0{0,8}1[.)])\s+\S)", body
        ):
            break
        if HTML_CONTAINER.match(body) or raw_terminator(body):
            break
        if "-->" in body:
            return True
    return False


SETEXT = re.compile(r" {0,3}(?:=+|-+)[ \t]*")
THEMATIC = re.compile(r" {0,3}(?:(?:-[ \t]*){3,}|(?:\*[ \t]*){3,}|(?:_[ \t]*){3,})\s*")


RAW_BLOCKS = (
    (re.compile(r" {0,3}<(pre|script|style|textarea)(?=[ \t>]|$)", re.I),
     re.compile(r"</(?:pre|script|style|textarea)>", re.I)),
    (re.compile(r" {0,3}<\?"), re.compile(r"\?>")),
    (re.compile(r" {0,3}<![A-Z]"), re.compile(r">")),
    (re.compile(r" {0,3}<!\[CDATA\["), re.compile(r"\]\]>")),
)


def raw_terminator(line):
    return next((end for start, end in RAW_BLOCKS if start.match(line)), None)


HTML_CONTAINER = re.compile(
    r" {0,3}</?(?:address|article|aside|base|basefont|blockquote|body|caption|center|col|colgroup|dd|details|"
    r"dialog|dir|div|dl|dt|fieldset|figcaption|figure|footer|form|frame|frameset|h[1-6]|head|header|hr|html|"
    r"iframe|legend|li|link|main|menu|menuitem|nav|noframes|ol|optgroup|option|p|param|search|section|summary|"
    r"table|tbody|td|tfoot|th|thead|title|tr|track|ul)(?=[ \t]|/?>|$)", re.I,
)


def prose(text, setext=None):
    fence = None
    fence_container = None
    comment = False
    block_comment = False
    indents = [0]
    quote_depth = 0
    paragraph = False
    raw_block = None
    list_paragraph = False
    lines = protect_comment_examples(text).splitlines()
    for number, line in enumerate(lines, 1):
        if fence and fence_container:
            if container := fence_container.match(line.expandtabs(4)):
                line = container[1] + line.expandtabs(4)[container.end():]
            else:
                fence = None
        prefix = re.match(r"(?: {0,3}>[ \t]?)*", line)[0]
        if raw_block:
            container, end = raw_block
            match = container.match(line.expandtabs(4))
            if match and (end or line.expandtabs(4)[match.end():].strip()):
                if end and end.search(line.expandtabs(4)[match.end():]):
                    raw_block = None
                continue
            raw_block = None
        if comment and block_comment and indents[-1] and line.strip():
            part = line[len(prefix):] if quote_depth else line
            if part.strip() and len(part.expandtabs(4)) - len(part.expandtabs(4).lstrip()) < indents[-1]:
                comment = False
        if comment and block_comment and prefix.count(">") < quote_depth:
            comment = False
        if comment:
            prefix = ""
        if fence and prefix.count(">") > quote_depth:
            padding = prefix.split(">")[quote_depth]
            if quote_depth:
                padding = padding[1:]
            if len(padding) >= indents[-1]:
                continue
        if not comment and quote_depth != prefix.count(">"):
            quote_depth = prefix.count(">")
            indents = [0]
            paragraph = False
            fence = None
        line = line[len(prefix):]
        indent = len(line[:len(line) - len(line.lstrip())].expandtabs(4))
        if fence and (not line.strip() or indent >= indents[-1]):
            if re.fullmatch(r" {0,3}" + fence + fence[0] + r"*\s*", line.expandtabs(4)[indents[-1]:]):
                fence = None
            continue
        fence = None
        outdent = indent < indents[-1]
        while not comment and line.strip() and indent < indents[-1]:
            indents.pop()
        if not comment and not paragraph and line.strip() and indent >= indents[-1] + 4:
            continue
        prior_indent = indents[-1]
        content = line.expandtabs(4)[prior_indent:]
        in_paragraph = paragraph and not outdent
        underline = in_paragraph and SETEXT.fullmatch(content)
        while not comment and not underline and not THEMATIC.fullmatch(content):
            number_pattern = r"0{0,8}1" if in_paragraph else r"[0-9]{1,9}"
            item = re.match(r" {0,3}(?:[-+*]|" + number_pattern + r"[.)])( +|$)", content)
            if not item or (in_paragraph and not content[item.end():]):
                break
            in_paragraph = False
            if not content[item.end():] or len(item[1]) > 4:
                indents.append(indents[-1] + item.start(1) + 1)
                paragraph = False
                content = None
                break
            indents.append(indents[-1] + item.end())
            content = content[item.end():]
        if content is None:
            continue
        if not comment and (quote := re.match(r"(?: {0,3}>[ \t]?)+", content)):
            content = content[quote.end():]
        else:
            quote = None
        if not comment and (match := re.match(r" {0,3}(`{3,}|~{3,})", content)):
            if match[1][0] != "`" or "`" not in content[match.end():]:
                fence_container = None
                if quote:
                    fence_container = re.compile(r"((?: {0,3}> ?){" + str(quote_depth) + "})" + " " * indents[-1])
                    quote_depth += quote[0].count(">")
                    indents = [0]
                fence = match[1]
                paragraph = False
                continue
        end = raw_terminator(content)
        standalone = not in_paragraph and HTML_TAG.fullmatch(content.strip(" \t"))
        if not comment and (end or HTML_CONTAINER.match(content) or standalone):
            if not end or not end.search(content):
                outer = r"(?: {0,3}>(?: |(?! ))){" + str(quote_depth) + "}"
                nested = r"(?: {0,3}> ?){" + str(quote[0].count(">")) + "}" if quote else r"| *$"
                raw_block = (re.compile(outer + "(?:" + " " * indents[-1] + nested + ")"), end)
            paragraph = False
            continue
        heading = re.match(r" {0,3}#{1,6}(?:\s|$)", content)
        nested_quotes = quote[0].count(">") if quote else 0
        visible = []
        cursor = 0
        while cursor < len(line):
            if comment:
                end = line.find("-->", cursor)
                if end < 0:
                    break
                comment = False
                if block_comment:
                    break
                cursor = end + 3
            else:
                start = line.find("<!--", cursor)
                if start < 0:
                    visible.append(line[cursor:])
                    break
                segment = line[cursor:start]
                escaped = (len(segment) - len(segment.rstrip("\\"))) % 2
                cursor = start + 4
                block_comment = line.find("<!--") == start and bool(re.match(r" {0,3}<!--", content))
                comment = not escaped and (
                    block_comment or inline_comment_closes(
                        lines, number, cursor + len(prefix), quote_depth, indents[-1], nested_quotes, heading
                    )
                )
                visible.append(segment + (" " if comment else "<!--"))
        line = "".join(visible)
        if setext is not None and underline and not (list_paragraph or quote_depth or indents[-1]):
            setext.add(number)
        list_paragraph = bool(indents[-1]) or (paragraph and list_paragraph)
        paragraph = bool(line.strip()) and not (
            heading or underline or THEMATIC.fullmatch(content)
        )
        item = indents[-1] > prior_indent
        if indents[-1]:
            line = line.expandtabs(4)
            line = line[indents[-1]:] if item else line.removeprefix(" " * indents[-1])
        yield number, prefix + line, bool(indents[-1]), item


def blocks(text):
    block = []
    start = 0
    quote_depth = 0
    for number, line, _, item in prose(text):
        depth = 0
        while quote := re.match(r" {0,3}>[ \t]?", line):
            line = line[quote.end():]
            depth += 1
        new_quote = depth > quote_depth
        if SETEXT.fullmatch(line) or THEMATIC.fullmatch(line):
            continue
        heading = re.match(r"^ {0,3}#{1,6}(?:\s|$)", line)
        if not line.strip() or number != start + len(block) or new_quote or item or heading:
            if block:
                yield start, "\n".join(block)
                block = []
        quote_depth = max(depth, quote_depth) if block else depth
        if heading:
            yield number, line
        elif line.strip():
            if not block:
                start = number
            block.append(line)
    if block:
        yield start, "\n".join(block)


LABEL_CHAR = r"(?:\\[^\n]|[^\\\[\]])"
DEFINITION = re.compile(
    r"^ {0,3}\[(" + LABEL_CHAR + r"""+)\]:[ \t]*(?:\n[ \t]*)?(?:""" + ANGLE + r"|([^\s<>]+))"
    r"(?:(?:[ \t]+|[ \t]*\n[ \t]*)" + LINK_TITLE + r")?[ \t]*$", re.M,
)
REFERENCE_SUFFIX = re.compile(r"\[(" + LABEL_CHAR + r"*)\]")
REFERENCE = re.compile(r"(?<!\\)\[(" + LABEL_CHAR + r"+)\](?:\[(" + LABEL_CHAR + r"*)\]|(?!\[))")


def label(text):
    return " ".join(text.split()).casefold()


def mask_code(body):
    def mask(match):
        return "\0" + label(match[0]).encode().hex() + "\n" * match[0].count("\n")

    if "`" not in body:
        return body
    cursor = 0
    parts = []
    protected = []
    links = [(start, end) for start, end, _, _ in destinations(body, literals=protected)]
    spans = iter(sorted(protected + links))
    link = next(spans, None)
    copied = 0
    while code := CODE_SPAN.search(body, cursor):
        while link and (link[0] < cursor or link[1] <= code.start()):
            link = next(spans, None)
        if link and link[0] <= code.start():
            cursor = link[1]
            continue
        parts.extend((body[copied:code.start()], mask(code)))
        copied = cursor = code.end()
    return "".join(parts) + body[copied:]


def balanced_destination(target):
    depth = 0
    for token in re.finditer(r"\\.|[()]", target):
        if token[0] == "(":
            depth += 1
        elif token[0] == ")":
            depth -= 1
            if depth < 0:
                return False
    return depth == 0


def link_targets(text, definition_lines=None):
    definitions = {}
    sections = []
    for number, body in blocks(text):
        offset = 0
        while match := DEFINITION.match(body, offset):
            if match[3] and not balanced_destination(match[3]):
                break
            definitions.setdefault(label(mask_code(match[1])), unescape(match[3] or match[2]))
            offset = match.end() + 1
        first = number + body.count("\n", 0, offset)
        if definition_lines is not None and offset:
            definition_lines.update(range(number, number + len(body[:offset].splitlines())))
        sections.append((first, mask_code(body[offset:])))
    for number, body in sections:
        descriptions = []
        targets = list(destinations(body, descriptions, definitions))
        for start, _, target, image in targets:
            hidden = image or any(left < start < right for left, right in descriptions)
            yield number + body.count("\n", 0, start), target, hidden


def unchecked_alias(target, checkout, linked_aliases=None):
    root = Path.cwd()
    current = root
    remaining = list(reversed(Path(target).parts))
    followed = 0
    while remaining:
        part = remaining.pop()
        if part == ".." and current.relative_to(root).as_posix() not in checkout:
            return current.relative_to(root).as_posix()
        current = current.parent if part == ".." else current / part
        if not current.is_relative_to(root):
            return target
        if current.is_symlink():
            alias = current.relative_to(root).as_posix()
            followed += 1
            if alias not in checkout or followed > 40:
                return alias
            link = current.readlink()
            if link.is_absolute():
                return alias
            if not remaining and linked_aliases is not None:
                linked_aliases.add(alias)
            remaining.extend(reversed(link.parts))
            current = current.parent
    return None


def links(path, text, definition_lines=None, images=None, checkout=None, linked_aliases=None, errors=None):
    if errors is None:
        errors = []
    for number, target, image in link_targets(text, definition_lines):
        try:
            url = urlsplit(target)
        except ValueError:
            errors.append(f"{path}:{number} invalid URL {target}")
            continue
        if not url.scheme and not url.netloc and url.path:
            raw = unquote(url.path)
            target = raw.lstrip("/") if raw.startswith("/") else posixpath.join(posixpath.dirname(path), raw)
            original = target
            try:
                try:
                    resolved = Path(original).resolve(strict=checkout is not None)
                except FileNotFoundError:
                    resolved = Path(original).resolve()
                    if resolved.relative_to(Path.cwd()).as_posix() in checkout:
                        raise
                target = resolved.relative_to(Path.cwd()).as_posix()
                if checkout is not None and target in checkout:
                    if alias := unchecked_alias(original, checkout, None if image else linked_aliases):
                        errors.append(f"{path}:{number} invalid local alias {alias}")
                        continue
            except (ValueError, OSError, RuntimeError):
                errors.append(f"{path}:{number} invalid local target {original}")
                continue
            if raw.endswith(("/", "/.")) and not Path(target).is_dir():
                errors.append(f"{path}:{number} not a directory {target}")
                continue
            if image and images is not None:
                images.append((number, target))
            else:
                yield number, target


def planned_title(title):
    body = mask_code(title)
    descriptions = []
    spans = list(destinations(body, descriptions))
    visible = list(body)
    for start, end in descriptions:
        visible[start:end] = [""] * (end - start)
    for start, end, _, _ in spans:
        visible[start + 1:end] = ["\x01"] * (end - start - 1)
    text = REFERENCE.sub(lambda m: "" if image_label(m.string, m.start()) else m[1], "".join(visible))
    text = HTML_TAG.sub("", text.replace("\x01", ""))
    return any(token.strip("*_") == "(Planned)" for token in text.split())


def read_document(path, checkout=None):
    try:
        resolved = Path(path).resolve(strict=True)
        if not resolved.is_relative_to(Path.cwd()):
            raise SystemExit(f"{path}: outside the checkout")
        if not resolved.is_file():
            raise SystemExit(f"{path}: expected a regular file")
        if checkout is not None:
            target = resolved.relative_to(Path.cwd()).as_posix()
            if path not in checkout or target not in checkout or unchecked_alias(path, checkout):
                raise SystemExit(f"{path}: unavailable in a clean checkout")
        return resolved.read_text()
    except (OSError, RuntimeError, UnicodeError) as error:
        raise SystemExit(f"{path}: cannot read document: {error}") from None


def parent_dirs(files):
    return {d.as_posix() for f in files for d in Path(f).parents}


def validate(files, mapping, aliases=()):
    errors = []
    if not isinstance(mapping, dict) or not mapping:
        return ["brain/impact.json needs a contract map"]
    docs = {p for p in files if p.startswith("brain/") and p.endswith(".md")}
    dirs = parent_dirs(files | set(aliases))
    checkout = files | dirs | set(aliases)
    graph = {}
    specs = {p for p in files if p.startswith("openspec/specs/") and p.endswith("/spec.md")}
    for path in sorted(docs | specs | {"AGENTS.md", "brain/BRAIN.md"}):
        if path not in files:
            errors.append(f"Missing {path}")
            continue
        text = read_document(path, checkout)
        graph[path] = set()
        definition_lines = set()
        images = []
        targets = list(links(path, text, definition_lines, images, checkout, graph[path], errors))
        for number, target in targets + images:
            if target not in files and target not in dirs:
                errors.append(f"{path}:{number} missing {target}")
        graph[path].update(target for _, target in targets)
        if path == "brain/decisions/README.md" and "brain/decisions" in graph[path]:
            graph[path].update(doc for doc in docs if re.fullmatch(r"brain/decisions/DEC-[^/]+\.md", doc))
        if path.startswith(("brain/architecture/", "brain/features/")) and not path.endswith("/index.md"):
            setext = set()
            visible = {
                n: "    " + line if nested else line
                for n, line, nested, _ in prose(text, setext) if n not in definition_lines
            }
            body = "\n".join(visible.get(i, "") for i in range(1, len(text.splitlines()) + 1))
            section = re.search(r"^ {0,3}##[ \t]+Sources(?:[ \t]+#+)?[ \t]*$", body, re.M)
            heading = body.count("\n", 0, section.start()) + 1 if section else 0
            sources = body[section.end() + 1:] if section else ""
            next_heading = re.search(r"^ {0,3}#{1,2}(?:[ \t]|$)", sources, re.M) or any(
                n > heading and n - 1 in visible and n in visible for n in setext
            )
            title = re.search(r"^ {0,3}#[ \t]+(.+)$", body[:section.start()] if section else body, re.M)
            planned = title and planned_title(title[1])
            if not section or next_heading or (planned and not sources.strip()):
                errors.append(f"{path} must end with Sources")
            elif not planned and not any(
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
            elif not any(fnmatch.fnmatchcase(name, pattern) for name in files):
                errors.append(f"{doc}: no files match {pattern}")
    return errors


def current_explanations(base, mapping):
    entries = iter(git("log", "-z", "--format=%H%x00%b", f"{base}..HEAD").split("\0"))
    for commit, message in zip(entries, entries):
        if "Brain-unchanged:" not in message:
            continue
        later = git("diff", "--no-renames", "--name-only", "-z", commit, "HEAD").split("\0")
        for line in message.splitlines():
            match = re.fullmatch(r"Brain-unchanged: (.+?) \| \S.*", line)
            if match and match[1] in mapping and not any(
                fnmatch.fnmatchcase(path, pattern) for path in later if path for pattern in mapping[match[1]]
            ):
                yield line


def impacted(mapping, changed, messages, updated=None):
    if updated is None:
        updated = changed
    for doc, patterns in mapping.items():
        hits = sorted(p for p in changed if any(fnmatch.fnmatchcase(p, pat) for pat in patterns))
        if not hits or doc in updated:
            continue
        if re.search(r"^Brain-unchanged: " + re.escape(doc) + r" \| [^\s].*$", messages, re.M):
            continue
        yield f"{hits[0]} affects {doc}. Update it or explain in a commit: Brain-unchanged: {doc} | reason"


def audit(mapping):
    for doc, patterns in mapping.items():
        commit = git("log", "-1", "--format=%H", "--", doc).strip()
        if not commit:
            continue
        changed = git("diff", "--no-renames", "--name-only", "-z", commit, "HEAD").split("\0")
        relevant = {p for p in changed if p and any(fnmatch.fnmatchcase(p, pat) for pat in patterns)}
        if not relevant:
            continue
        changes = []
        log = git("log", "--format=%x00/commit/%h", "--diff-merges=separate", "--no-renames", "--name-only", "-z", f"{commit}..HEAD")
        for entry in log.split("\0/commit/")[1:]:
            sha, _, paths = entry.partition("\0")
            if sha not in changes and relevant.intersection(paths.removeprefix("\n").split("\0")):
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
    entries = set(git("ls-files", "-z", "--cached", "--others", "--exclude-standard").split("\0"))
    entries.discard("")
    files = {f for f in entries if Path(f).is_file()}
    for path in sorted(entries - files):
        if (path.startswith("brain/") and path.endswith(".md")) or (
            path.startswith("openspec/specs/") and path.endswith("/spec.md")
        ):
            raise SystemExit(f"{path}: expected a regular checkout file")
    aliases = {f for f in entries - files if Path(f).is_symlink() and Path(f).is_dir()}
    try:
        mapping = json.loads(read_document("brain/impact.json", files | aliases | parent_dirs(files | aliases)))
    except (OSError, ValueError) as error:
        raise SystemExit(f"brain/impact.json: {error}") from None
    errors = validate(files, mapping, aliases)
    if not errors and args.base:
        base = git("merge-base", args.base, "HEAD").strip()
        records = iter(git("diff", "--raw", "--no-abbrev", "--no-renames", "-z", base, "HEAD").split("\0"))
        changed = set()
        updated = set()
        for header, path in zip(records, records):
            _, _, old, new, _ = header.split()
            changed.add(path)
            if old != new:
                updated.add(path)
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
        messages = "\n".join(current_explanations(base, combined))
        errors.extend(impacted(combined, changed, messages, updated))
    if errors:
        raise SystemExit("\n".join(errors))
    if args.audit:
        audit(mapping)


if __name__ == "__main__":
    main()
