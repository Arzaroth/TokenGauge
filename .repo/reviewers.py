"""Check a branch against the file limits of the project's reviewers."""

import argparse
import json
import shutil
import subprocess
from pathlib import Path


CONFIG = ".repo/reviewers.json"
REVIEWERS = {"coderabbit", "ocr"}


def limits(root):
    path = root / CONFIG
    if not path.is_file():
        raise SystemExit(f'Add {CONFIG} with a file limit per reviewer, for example {{"ocr": 30}}')
    try:
        data = json.loads(path.read_text(encoding="utf-8"))
    except ValueError as error:
        raise SystemExit(f"Invalid JSON in {CONFIG}") from error
    if (
        not isinstance(data, dict)
        or not data
        or not data.keys() <= REVIEWERS
        or any(type(limit) is not int or limit < 1 for limit in data.values())
    ):
        names = ", ".join(sorted(REVIEWERS))
        raise SystemExit(f"{CONFIG} maps reviewers ({names}) to positive file limits")
    return data


def changed(root, base):
    names = subprocess.check_output(
        ["git", "diff", "--name-only", "--find-renames", "-z", base, "HEAD"], cwd=root
    )
    return names.count(b"\0")


def reviewable(root, base):
    ocr = shutil.which("ocr")
    if not ocr:
        return None
    command = [ocr, "review", "--from", base, "--to", "HEAD", "--preview", "--format", "json"]
    preview = subprocess.run(command, cwd=root, capture_output=True, check=False)
    try:
        return int(json.loads(preview.stdout)["reviewable_count"])
    except (ValueError, LookupError, TypeError) as error:
        raise SystemExit("OCR could not preview the branch. Run ocr review --preview") from error


def check(root, base):
    configured = limits(root)
    if not base:
        return
    total = changed(root, base)
    failures = []
    limit = configured.get("coderabbit")
    if limit and total > limit:
        failures.append(f"CodeRabbit reviews at most {limit} changed files. This branch has {total}.")
    limit = configured.get("ocr")
    if limit and total > limit:
        count = reviewable(root, base)
        if count is None:
            print(f"Install ocr to check its limit of {limit} files. This branch changes {total}.")
        elif count > limit:
            failures.append(f"OCR reviews at most {limit} reviewable files. This branch has {count}.")
    if failures:
        raise SystemExit("\n".join([*failures, "Split the branch along a subsystem or layer."]))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--base")
    check(Path.cwd(), parser.parse_args().base)
