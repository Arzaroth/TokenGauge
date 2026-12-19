# DEC-20261219-d05054 Keep scanner output separate from workflow commands

**Kind** Rule

**Status** active

**Who** The maintainer requested the shared template update. Codex selected the implementation and defaults.

**When** 2026-12-19

**What** Quote untrusted findings on one line, escape legacy runner commands and suppress raw tool diagnostics. Match workflow jobs by name across header comments.

**Why** A filename can contain a newline or a runner command. A comment on a job header can shift diagnostics without changing the job or its steps.

**Where** `.repo/security.py#quoted` `.repo/security.py#workflow_lines`

**Tests** `.repo/scan` compares findings for the branch. `.github/workflows/baseline.yml` runs the security checks in CI.

**Evidence** The [shared regression tests](https://github.com/Arzaroth/skills/blob/74120ae1d21a2dcd44ec2901bd9bf750cecfaa80/skills/new-repo/scripts/test_integrity.py) cover the cases behind this rule.

**Revisit** Recheck escaping and job matching when the runner command format or scanner locations change.
