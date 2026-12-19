import hashlib
import json
import os
import subprocess
from pathlib import Path


WINDOWS = os.name == "nt"


def index_entries(root):
    entries = {}
    listing = subprocess.check_output(["git", "ls-files", "--stage", "--eol", "-z"], cwd=root)
    for entry in listing.split(b"\0"):
        if entry:
            stage, eol, name = entry.split(b"\t", 2)
            mode, _, number = stage.split()
            if number == b"0":
                entries[os.fsdecode(name)] = (mode, eol.split()[:2])
    return entries


def matches(path, entry, executable, digest):
    data = path.read_bytes()
    if WINDOWS:
        if not entry or entry[0] != (b"100755" if executable else b"100644"):
            return False
        if entry[1] == [b"i/lf", b"w/crlf"]:
            data = data.replace(b"\r\n", b"\n")
    elif bool(path.stat().st_mode & 0o111) != executable:
        return False
    return hashlib.sha256(data).hexdigest() == digest


def check(root):
    manifest = root / ".repo/baseline.json"
    if manifest.resolve() != manifest:
        raise ValueError("Unsafe baseline manifest")
    lock = json.loads(manifest.read_text())
    if lock["version"] != 2 or ".repo/stack.py" not in lock["files"]:
        raise ValueError("Refresh the baseline using new-repo")
    executables = set(lock["executable"])
    if executables - lock["files"].keys():
        raise ValueError("Unknown executable in baseline")
    entries = index_entries(root) if WINDOWS else {}
    for name, digest in lock["files"].items():
        path = root / name
        if (
            not path.is_relative_to(root)
            or path.resolve() != path
            or not path.is_file()
            or not matches(path, entries.get(name), name in executables, digest)
        ):
            raise ValueError(f"Managed file drift: {name}. Update the new-repo template and sync.")


if __name__ == "__main__":
    try:
        check(Path.cwd())
    except (KeyError, OSError, ValueError, subprocess.CalledProcessError) as error:
        raise SystemExit(str(error)) from None
