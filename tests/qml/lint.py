#!/usr/bin/env python3
"""Check frontend syntax without requiring the desktop shell imports."""

import json
from pathlib import Path
import subprocess
import sys

root = Path(__file__).resolve().parents[2]
files = sorted(path for folder in ("plasma", "omarchy") for path in (root / folder).rglob("*.qml"))
if not files:
    sys.exit("No frontend QML files found")

failed = False
for path in files:
    name = path.relative_to(root)
    print(f"Linting {name}", flush=True)
    try:
        result = subprocess.run(
            ["/usr/lib/qt6/bin/qmllint", "--json", "-", name],
            cwd=root, stdout=subprocess.PIPE, timeout=30, check=False,
        )
    except subprocess.TimeoutExpired:
        sys.exit(f"qmllint timed out after 30 seconds on {name}")
    if result.returncode not in (0, 255):
        sys.exit(f"qmllint exited with {result.returncode} on {name}")

    [report] = json.loads(result.stdout)["files"]
    for issue in report["warnings"]:
        # Qt 6.4 reports parse errors as critical without a diagnostic ID.
        if issue.get("id") == "syntax" or issue["type"] == "critical":
            print(f"{name}:{issue.get('line', 0)}:{issue.get('column', 0)}: {issue['message']}")
            failed = True

sys.exit(int(failed))
