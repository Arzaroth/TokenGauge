import argparse
import collections
import json
import subprocess
import tempfile
from pathlib import Path


def git(*args):
    return subprocess.check_output(["git", *args], text=True).strip()


def findings(root):
    workflows = root / ".github/workflows"
    if workflows.exists():
        output = subprocess.check_output([
            "zizmor", "--offline", "--min-severity", "high", "--format", "json",
            "--no-exit-codes", ".github/workflows",
        ], cwd=root)
        for finding in json.loads(output):
            for loc in finding["locations"]:
                sym = loc["symbolic"]
                if sym["kind"] == "Primary":
                    path = sym["key"]["Local"]["verbatim_path"]
                    yield (path, finding["ident"], loc["concrete"]["feature"])
    output = subprocess.check_output([
        "trivy", "fs", "--scanners", "vuln", "--severity", "HIGH,CRITICAL",
        "--ignore-unfixed", "--format", "json", "--no-progress", ".",
    ], cwd=root)
    for result in json.loads(output).get("Results", []):
        for vuln in result.get("Vulnerabilities", []):
            yield (result["Target"], vuln["VulnerabilityID"], vuln["PkgName"])


def snapshot(ref, root):
    paths = git("ls-tree", "-r", "--name-only", "-z", ref).split("\0")
    for path in paths:
        if path.startswith(".github/workflows/") or Path(path).name in {
            "Cargo.lock", "pnpm-lock.yaml", "package-lock.json", "yarn.lock",
            "go.mod", "go.sum", "uv.lock", "poetry.lock", "requirements.txt", "Gemfile.lock",
        }:
            dest = root / path
            dest.parent.mkdir(parents=True, exist_ok=True)
            dest.write_bytes(subprocess.check_output(["git", "show", f"{ref}:{path}"]))


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--base")
    args = parser.parse_args()
    base = git("merge-base", args.base, "HEAD") if args.base else None
    if base and git("status", "--porcelain"):
        raise SystemExit("Commit changes before scanning the branch. Use mise run check while editing.")
    leaks = ["betterleaks", "git", "--redact", "--no-banner", "--report-path", "-",
             "--report-format", "json"]
    semgrep = ["semgrep", "scan", "--config", ".repo/semgrep.yml", "--metrics=off",
               "--disable-version-check", "--error", "--strict"]
    if base:
        leaks.append(f"--log-opts={base}..HEAD")
        semgrep.extend(["--baseline-commit", base])
    report = subprocess.run(leaks, capture_output=True)
    if report.returncode and not report.stdout.strip():
        raise SystemExit("Betterleaks failed without a report")
    for item in json.loads(report.stdout or b"[]") or []:
        print(f"{item['File']}:{item['StartLine']} {item['RuleID']} in {item['Commit'][:10]}")
    failed = report.returncode != 0
    for command in (["actionlint", "-shellcheck="], semgrep):
        failed |= subprocess.run(command).returncode != 0
    with tempfile.TemporaryDirectory() as tmp:
        before = collections.Counter()
        if base:
            snapshot(base, Path(tmp))
            before.update(findings(Path(tmp)))
        current = collections.Counter(findings(Path.cwd()))
        for path, issue, detail in (current - before).elements():
            package = f" ({detail})" if issue.startswith(("CVE-", "GHSA-")) else ""
            print(f"{path}: {issue}{package}")
            failed = True
        print(f"{sum((current & before).values())} existing workflow or dependency findings")
    raise SystemExit(int(failed))


if __name__ == "__main__":
    main()
