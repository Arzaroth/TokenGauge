import argparse
import collections
import json
import os
import re
import subprocess
import tempfile
from pathlib import Path


def git(*args):
    return subprocess.check_output(["git", *args], text=True, errors="surrogateescape").strip()


def step_key(lines, index, indent, omit_id):
    first = lines[index].lstrip()[2:].lstrip()
    fields = [first] if first and not first.startswith(b"#") else []
    field_indent = indent + 2 if fields else None
    for n in range(index + 1, len(lines)):
        field = lines[n]
        if not field.strip() or field.lstrip().startswith(b"#"):
            continue
        if len(field) - len(field.lstrip()) <= indent:
            break
        if field_indent is None:
            field_indent = len(field) - len(field.lstrip())
        fields.append(field[field_indent:])
    fields = [re.sub(rb"""^(['"]?)(id|name|uses|timeout-minutes)\1[ \t]*:""", rb"\2:", field) for field in fields]
    if omit_id:
        return tuple(field for field in fields if not field.startswith(b"id:"))
    return next((field for field in fields if field.startswith(b"id:")), tuple(fields))


def workflow_lines(path, omit_id=False):
    lines = path.read_bytes().splitlines()
    parents = []
    for index, line in enumerate(lines):
        content = line.lstrip()
        if content and not content.startswith(b"#"):
            indent = len(line) - len(content)
            if re.fullmatch(rb"""(?:steps|"steps"|'steps'):(?:[ \t]+(?:#.*)?)?""", content):
                content = b"steps:"
            if re.fullmatch(rb"-(?:[ \t]+(?:#.*)?)?", content):
                content = b"- "
                line = line[:indent] + content
            sequence = content.startswith(b"- ")
            while parents and parents[-1][0] >= indent:
                if sequence and parents[-1] == (indent, b"steps:"):
                    break
                parents.pop()
            if not parents or (len(parents) == 1 and parents[0][1] == b"jobs:"):
                header = re.fullmatch(rb"""(['"]?)([A-Za-z_][A-Za-z0-9_-]*)\1[ \t]*:(?:[ \t]+(?:#.*)?)?""", content)
                if header and (parents or header[2] == b"jobs"):
                    content = header[2] + b":"
                    line = line[:indent] + content
            if sequence:
                content = step_key(lines, index, indent, omit_id)
            parents.append((indent, content))
            if sequence and line[indent + 2:].strip():
                first = line[indent + 2:].lstrip()
                yield tuple(parents), line
                if not first.startswith(b"#"):
                    parents.append((len(line) - len(first), first))
                continue
        yield tuple(parents), line


def step_fields(lines, prefix):
    counts = collections.Counter()
    for parents, line in lines:
        if parents and line.lstrip().startswith(b"- ") and isinstance(parents[-1][1], tuple):
            for field in parents[-1][1]:
                if field.startswith(prefix):
                    counts[parents[:-1], field] += 1
    return counts


def unordered_fields(fields):
    groups = []
    for field in fields:
        if field.startswith((b" ", b"\t")) and groups:
            groups[-1].append(field)
        else:
            groups.append([field])
    return tuple(sorted(tuple(group) for group in groups))


def rename_candidates(lines, other, matched, mode):
    names_here = step_fields(lines, b"name:")
    names_there = step_fields(other, b"name:")
    actions_here = step_fields(lines, b"uses:")
    actions_there = step_fields(other, b"uses:")
    candidates = collections.defaultdict(list)
    for i, (parents, line) in enumerate(lines, 1):
        if i in matched:
            continue
        for index, (indent, step) in enumerate(parents):
            if not isinstance(step, tuple):
                continue
            names = [field for field in step if field.startswith(b"name:")]
            if len(names) > 1:
                break
            name = (parents[:index], names[0]) if names else None
            if name and names_here[name] == names_there[name] == 1:
                fields = (names[0],)
            else:
                fields = tuple(field for field in step if field not in names)
                if mode == "timeout":
                    fields = tuple(field for field in fields if not field.startswith(b"timeout-minutes:"))
                actions = [field for field in fields if field.startswith(b"uses:")]
                if mode == "action" and not names and len(actions) == 1 and index and parents[index - 1][1] == b"steps:":
                    key = (parents[:index], actions[0])
                    if actions_here[key] == actions_there[key] == 1:
                        fields = tuple(actions)
                fields = unordered_fields(fields)
            nested = parents[index + 1:]
            if not nested and line[indent:].startswith(b"- "):
                line = b" " * (indent + 2) + line[indent + 2:]
                nested = ((indent + 2, line.lstrip()),)
            candidates[parents[:index], indent, fields, nested, line].append(i)
            break
    return candidates


def id_candidates(path, omit_timeout=False):
    candidates = collections.defaultdict(list)
    for i, (parents, line) in enumerate(workflow_lines(path, omit_id=True), 1):
        if omit_timeout:
            parents = tuple(
                (depth, tuple(f for f in key if not f.startswith(b"timeout-minutes:")))
                if isinstance(key, tuple) and k and parents[k - 1][1] == b"steps:" else (depth, key)
                for k, (depth, key) in enumerate(parents)
            )
        if line.lstrip().startswith(b"- "):
            indent = parents[-1][0] + 2
            line = b" " * indent + line[indent:]
            parents += ((indent, line.lstrip()),)
        candidates[parents, line].append(i)
    return candidates


def step_id(parents):
    for (_, parent), (_, field) in zip(parents, parents[1:]):
        if parent == b"steps:" and isinstance(field, bytes) and field.startswith(b"id:"):
            return field
    return None


def reindented_steps(lines):
    candidates = collections.defaultdict(list)
    for number, (parents, line) in enumerate(lines, 1):
        for index, (_, key) in enumerate(parents[:-1]):
            if key != b"steps:":
                continue
            indent = parents[index + 1][0]
            nested = tuple((depth - indent, field) for depth, field in parents[index + 1:])
            if line.strip() and line.startswith(b" " * indent):
                relative = line[indent:]
                if len(nested) == 1 and step_id(parents) and relative.startswith(b"- "):
                    relative = b"  " + relative[2:]
                    nested += ((2, relative.lstrip()),)
                ancestors = tuple(field for _, field in parents[:index + 1])
                candidates[ancestors, nested, relative].append(number)
            break
    return candidates


def anonymous_scripts(lines):
    scripts = collections.defaultdict(list)
    for i, (parents, line) in enumerate(lines):
        if len(parents) < 2 or parents[-2][1] != b"steps:" or not line.lstrip().startswith(b"- "):
            continue
        indent, step = parents[-1]
        if not isinstance(step, tuple) or any(field.startswith(b"name:") for field in step):
            continue
        groups = unordered_fields(step)
        runs = [group for group in groups if re.fullmatch(rb"run:\s*[|>][+-]?\s*", group[0])]
        if len(runs) != 1:
            continue
        fields = tuple(group[:1] if group == runs[0] else group for group in groups)
        body = collections.defaultdict(list)
        scripts[parents[:-1], indent, fields].append(body)
        in_run = step[0] == runs[0][0]
        for j in range(i + 1, len(lines)):
            text = lines[j][1]
            if not text.strip() or text.lstrip().startswith(b"#"):
                continue
            depth = len(text) - len(text.lstrip())
            if depth <= indent:
                break
            if depth == indent + 2:
                in_run = text.lstrip() == runs[0][0]
            elif in_run:
                body[text].append(j + 1)
    return {key: items[0] for key, items in scripts.items() if len(items) == 1}


def shared_commands(script, other):
    positions = [(i, line) for line, indexes in script.items() if line in other for i in indexes]
    return [line for _, line in sorted(positions)]


def matching_lines(before, after):
    if not after.is_file():
        return {}
    previous = list(workflow_lines(before))
    current = list(workflow_lines(after))
    positions = collections.defaultdict(collections.deque)
    for number, key in enumerate(current, 1):
        positions[key].append(number)
    matches = {i: positions[key].popleft() for i, key in enumerate(previous, 1) if positions[key]}
    for mode in ("rename", "timeout", "action"):
        if len(matches) == min(len(previous), len(current)):
            break
        removed = rename_candidates(previous, current, matches, mode)
        added = rename_candidates(current, previous, set(matches.values()), mode)
        for key in removed.keys() & added.keys():
            if len(removed[key]) == len(added[key]) == 1:
                matches[removed[key][0]] = added[key][0]
    for omit_timeout in (False, True):
        if len(matches) == min(len(previous), len(current)):
            break
        left, right = id_candidates(before, omit_timeout), id_candidates(after, omit_timeout)
        used = set(matches.values())
        for key in left.keys() & right.keys():
            if len(left[key]) == len(right[key]) == 1:
                i, j = left[key][0], right[key][0]
                old, new = step_id(previous[i-1][0]), step_id(current[j-1][0])
                if i not in matches and j not in used and (old or new) and (not old or not new or old == new):
                    matches[i] = j
    if len(matches) < min(len(previous), len(current)):
        left, right = reindented_steps(previous), reindented_steps(current)
        used = set(matches.values())
        for key in left.keys() & right.keys():
            if len(left[key]) == len(right[key]) == 1:
                i, j = left[key][0], right[key][0]
                if i not in matches and j not in used:
                    matches[i] = j
    if len(matches) < min(len(previous), len(current)):
        left, right = anonymous_scripts(previous), anonymous_scripts(current)
        used = set(matches.values())
        for key in left.keys() & right.keys():
            old, new = left[key], right[key]
            if shared_commands(old, new) != shared_commands(new, old):
                continue
            for line in old.keys() & new.keys():
                if len(old[line]) == len(new[line]) == 1:
                    i, j = old[line][0], new[line][0]
                    if i not in matches and j not in used:
                        matches[i] = j
    return matches


def git_renames(base, head, *paths):
    changes = subprocess.check_output([
        "git", "diff", "--find-renames", "--diff-filter=R", "--name-status", "-z",
        base, head, "--", *paths,
    ]).split(b"\0")
    for old, new in zip(changes[1::3], changes[2::3]):
        yield os.fsdecode(old), os.fsdecode(new)


def lint_findings(root, diagnostics, current=None, renames=None):
    locations = {}
    for item in diagnostics:
        path, line = item["filepath"], item["line"]
        destination = (renames or {}).get(path, path)
        column = item["column"]
        if current is not None:
            if path not in locations:
                before, after = root / path, current / destination
                matched = matching_lines(before, after)
                locations[path] = {}
                if matched:
                    old = [line for _, line in workflow_lines(before)]
                    new = [line for _, line in workflow_lines(after)]
                    for i, j in matched.items():
                        shift = len(new[j - 1]) - len(old[i - 1])
                        locations[path][i] = j, shift
            if line not in locations[path]:
                continue
            line, shift = locations[path][line]
            if column:
                column += shift
        location = f"{destination}:{line}:{column}"
        yield (location, "actionlint/" + item["kind"], item["message"])


def zizmor_key(root, path, loc, current=None, destination=None):
    route = loc["symbolic"]["route"]["route"]
    concrete = loc["concrete"]
    for index, field in enumerate(route[:-1]):
        if field == {"Key": "steps"} and "Index" in route[index + 1]:
            row = concrete["location"]["start_point"]["row"]
            if current is not None:
                mapped = matching_lines(root / path, current / (destination or path)).get(row + 1)
                if mapped is not None:
                    root, path, row = current, destination or path, mapped - 1
            context, _ = list(workflow_lines(root / path))[row]
            return context, concrete["feature"]
    return json.dumps(route, sort_keys=True), concrete["feature"]


def findings(root, current=None, renames=None, locations=None):
    workflows = root / ".github/workflows"
    files = sorted(
        str(f.relative_to(root)) for f in workflows.glob("*.y*ml")
        if f.suffix in {".yml", ".yaml"} and f.is_file() and not f.is_symlink()
    )
    if files:
        with tempfile.TemporaryDirectory() as tmp:
            inputs = Path(tmp).resolve()
            (inputs / ".git").mkdir()
            (inputs / ".github/workflows").mkdir(parents=True)
            metadata = [
                p.relative_to(root) for p in root.rglob("action.y*ml")
                if p.name in ("action.yml", "action.yaml") and p.is_file() and not p.is_symlink()
            ]
            for path in [*files, *metadata]:
                (inputs / path).parent.mkdir(parents=True, exist_ok=True)
                (inputs / path).write_bytes((root / path).read_bytes())
            lint = subprocess.run([
                "actionlint", "-shellcheck=", "-format", "{{json .}}", *files,
            ], cwd=inputs, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL)
        if lint.returncode not in (0, 1):
            raise SystemExit(f"actionlint failed (exit {lint.returncode})")
        diagnostics = json.loads(lint.stdout)
        if lint.returncode and not diagnostics:
            raise SystemExit("actionlint failed without diagnostics")
        for item in diagnostics:
            item["message"] = item["message"].replace(str(inputs) + os.sep, "")
        yield from lint_findings(root, diagnostics, current, renames)

        output = subprocess.check_output([
            "zizmor", "--no-config", "--offline", "--min-severity", "high", "--format", "json",
            "--no-exit-codes", ".github/workflows",
        ], cwd=root, stderr=subprocess.DEVNULL)
        for finding in json.loads(output):
            for loc in finding["locations"]:
                sym = loc["symbolic"]
                if sym["kind"] == "Primary":
                    path = sym["key"]["Local"]["verbatim_path"]
                    if path not in files:
                        raise SystemExit("Unexpected zizmor workflow path")
                    destination = (renames or {}).get(path, path)
                    key = (destination, finding["ident"], zizmor_key(root, path, loc, current, destination))
                    if locations is not None:
                        point = loc["concrete"]["location"]["start_point"]
                        locations[key].append(f"{destination}:{point['row'] + 1}:{point['column'] + 1}")
                    yield key
    output = subprocess.check_output([
        "trivy", "fs", "--config", "", "--ignorefile", "",
        "--scanners", "vuln", "--severity", "HIGH,CRITICAL",
        "--ignore-unfixed", "--include-dev-deps", "--format", "json", "--no-progress", ".",
    ], cwd=root, stderr=subprocess.DEVNULL)
    for result in json.loads(output).get("Results", []):
        for vuln in result.get("Vulnerabilities", []):
            target = (renames or {}).get(result["Target"], result["Target"])
            yield (target, vuln["VulnerabilityID"], f"{vuln['PkgName']}@{vuln['InstalledVersion']}")


def snapshot(ref, root):
    entries = subprocess.check_output(["git", "ls-tree", "-rz", ref])
    blobs = []
    for entry in entries.split(b"\0"):
        if not entry:
            continue
        metadata, name = entry.split(b"\t", 1)
        mode, _, oid = metadata.split()
        if mode not in (b"100644", b"100755"):
            continue
        dest = root / os.fsdecode(name)
        if not dest.resolve().is_relative_to(root.resolve()):
            raise SystemExit("Unexpected Git tree path")
        blobs.append((oid, dest))
    with tempfile.TemporaryFile() as batch:
        batch.writelines(oid + b"\n" for oid, _ in blobs)
        batch.seek(0)
        with subprocess.Popen(["git", "cat-file", "--batch"], stdin=batch, stdout=subprocess.PIPE) as git_blobs:
            for oid, dest in blobs:
                header = git_blobs.stdout.readline().split()
                if len(header) != 3 or header[:2] != [oid, b"blob"]:
                    raise SystemExit("Missing Git blob")
                size = int(header[2])
                data = git_blobs.stdout.read(size)
                if len(data) != size or git_blobs.stdout.read(1) != b"\n":
                    raise SystemExit("Incomplete Git blob")
                dest.parent.mkdir(parents=True, exist_ok=True)
                dest.write_bytes(data)
        if git_blobs.returncode:
            raise SystemExit("Git blob extraction failed")


def compare(base):
    with tempfile.TemporaryDirectory() as tmp:
        before = collections.Counter()
        current = Path(tmp) / "current"
        current.mkdir()
        if base:
            root = Path(tmp) / "base"
            root.mkdir()
            snapshot(base, root)
        snapshot("HEAD", current)
        if base:
            renames = dict(git_renames(base, "HEAD"))
            before.update(findings(root, current, renames))
        locations = collections.defaultdict(list)
        after = collections.Counter(findings(current, locations=locations))
    added = collections.Counter()
    for key in (after - before).elements():
        if key in locations:
            key = (locations[key].pop(), *key[1:])
        added[key] += 1
    return added, sum((after & before).values())


def introduced_by_merge(item):
    commit = item["Commit"]
    parents = git("rev-list", "--parents", "-n1", commit).split()[1:]
    start = item["StartLine"]
    end = item.get("EndLine", start)
    path = item["File"]
    def is_blob(name):
        return git("ls-tree", "--format=%(objecttype)", commit, "--", ":(literal)" + name) == "blob"

    if not is_blob(path) or any(is_blob(path[:m.start()]) for m in re.finditer("!", path) if m.start()):
        return True
    for parent in parents[1:]:
        original = next((old for old, new in git_renames(parent, commit) if new == path), None)
        revisions = (f"{parent}:{original}", f"{commit}:{path}") if original else (
            parent, commit, "--", ":(literal)" + path
        )
        patch = git("diff", "--no-ext-diff", "--no-textconv", "--no-renames", "--unified=0",
                    "--inter-hunk-context=0", *revisions)
        if not patch or re.search(r"^old mode [0-7]+\nnew mode [0-7]+\Z", patch, re.M):
            return False
        spans = re.findall(r"^@@ -[0-9,]+ \+(\d+)(?:,(\d+))? @@", patch, re.M)
        if spans and not any(int(n) <= end and int(n) + int(count or 1) > start and count != "0"
                             for n, count in spans):
            return False
    return True


def quoted(value):
    return json.dumps(value).replace("##[", r"\u0023#[")


def leak_report(report, octopus=False):
    try:
        items = json.loads(report.stdout)
    except (ValueError, UnicodeError):
        items = None
    if not isinstance(items, list) or report.returncode not in (0, 1) or (report.returncode and not items):
        raise SystemExit(f"Betterleaks failed (exit {report.returncode}). Check scanner installation and Git history.")
    if octopus:
        items = [item for item in items if introduced_by_merge(item)]
    for item in items:
        message = f"{item['File']}:{item['StartLine']} {item['RuleID']} in {item['Commit'][:10]}"
        print("Betterleaks:", quoted(message))
    return bool(items)


def leak_history(base):
    if not base:
        return ["--diff-merges=first-parent --all"]
    revisions = f"{base}..HEAD"
    octopus = git("rev-list", "--min-parents=3", "--max-count=1", revisions)
    ranges = [f"--diff-merges=remerge {revisions}"]
    if octopus:
        ranges.append(f"--diff-merges=first-parent --min-parents=3 {revisions}")
    return ranges


def semgrep_report(report):
    try:
        data = json.loads(report.stdout)
        results = data["results"]
        errors = data.get("errors", [])
        if not isinstance(results, list) or not isinstance(errors, list):
            raise ValueError
        warnings = set()
        failed = False
        for error in errors:
            kind = error["type"]
            if isinstance(kind, list) and kind:
                kind = kind[0]
            if kind == "ParseError" and error.get("spans"):
                kind = "PartialParsing"
            code = error["code"]
            if error["level"] != "warn" or (kind, code) not in (
                ("Timeout", 2), ("PartialParsing", 3)
            ):
                print(f"Semgrep diagnostic: {quoted(kind) if isinstance(kind, str) else 'unknown'}")
                failed = True
                continue
            path = quoted(error["path"])
            rule = quoted(error.get("rule_id", "parser"))
            print(f"Semgrep warning: incomplete scan of {path} ({kind}, {rule})")
            warnings.add(code)
        for item in results:
            start = item["start"]
            path = quoted(item["path"])
            rule = quoted(item["check_id"])
            print(f"{path}:{int(start['line'])}:{int(start['col'])} {rule}")
    except (ValueError, KeyError, TypeError):
        raise SystemExit(f"Invalid Semgrep output (exit {report.returncode})") from None
    if report.returncode and report.returncode not in warnings:
        if report.returncode != 1 or not results:
            print(f"Semgrep failed (exit {report.returncode})")
        return True
    return bool(results) or failed


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--base")
    args = parser.parse_args()
    if git("status", "--porcelain", "--untracked-files=normal"):
        raise SystemExit("Commit changes before scanning the branch. Use mise run check while editing.")
    if git("rev-parse", "--is-shallow-repository") == "true":
        raise SystemExit("Fetch full history before scanning: git fetch --unshallow")
    base = git("merge-base", args.base, "HEAD") if args.base else None
    leaks = ["betterleaks", "git", "--config", ".repo/betterleaks.toml", "--redact", "--no-banner",
             "--report-path", "-", "--report-format", "json"]
    semgrep = ["semgrep", "scan", "--json", "--config", ".repo/semgrep.yml", "--metrics=off",
               "--disable-version-check", "--x-ignore-semgrepignore-files", "--error", "--strict",
               "--timeout", "10", "--timeout-threshold", "0"]
    if base:
        semgrep.extend(["--baseline-commit", base])
    failed = False
    for revisions in leak_history(base):
        report = subprocess.run([*leaks, f"--log-opts={revisions}"], capture_output=True)
        failed |= leak_report(report, octopus="--min-parents=3" in revisions)
    failed |= semgrep_report(subprocess.run(semgrep, capture_output=True))
    added, existing = compare(base)
    for path, issue, detail in added.elements():
        suffix = f" ({detail})" if isinstance(detail, str) else ""
        print("Finding:", quoted(f"{path}: {issue}{suffix}"))
        failed = True
    print(f"{existing} existing workflow or dependency findings")
    raise SystemExit(int(failed))


if __name__ == "__main__":
    main()
