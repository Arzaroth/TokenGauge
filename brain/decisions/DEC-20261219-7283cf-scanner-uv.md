# DEC-20261219-7283cf Install uv alongside the security scanners

**Kind** Rule

**Status** active

**Who** The maintainer requested a fleet-wide fix for scanner setup. Codex selected the uv version used by the failing clean checkout.

**When** 2026-12-19

**What** Install uv 0.13.4 in the same mise request as Semgrep. Keep the scanner wrapper and CI install arguments aligned.

**Why** On an empty runner, mise can refuse to install Semgrep when the project configures uv and the selected version is missing. A warm local cache hides the failure.

**Where** `.repo/scan` `.github/workflows/baseline.yml` `.repo/baseline.json`

**Tests** `mise-tasks/gate` runs the branch scan. The shared regression test checks for an exact uv pin and matching scanner arguments.

**Evidence** [Shared installer and tests](https://github.com/Arzaroth/skills/blob/a94501ee8dde0dc08d7962e058795b8d90110cb1/skills/new-repo/scripts/test_baseline.py). An isolated mise install reproduced the missing dependency and succeeded with uv included.

**Revisit** When mise changes how it installs pipx dependencies or the shared uv version changes.
