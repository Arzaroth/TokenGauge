import hashlib
import json
from pathlib import Path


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
    for name, digest in lock["files"].items():
        path = root / name
        if (
            not path.is_relative_to(root)
            or path.resolve() != path
            or not path.is_file()
            or bool(path.stat().st_mode & 0o111) != (name in executables)
            or hashlib.sha256(path.read_bytes()).hexdigest() != digest
        ):
            raise ValueError(f"Managed file drift: {name}. Update the new-repo template and sync.")


if __name__ == "__main__":
    try:
        check(Path.cwd())
    except (KeyError, OSError, ValueError) as error:
        raise SystemExit(str(error)) from None
