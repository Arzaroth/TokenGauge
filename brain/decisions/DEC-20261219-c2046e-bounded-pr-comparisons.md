# DEC-20261219-c2046e Bound PR measurements for the TokenGauge GNOME panel

**Kind** Rule

**Status** active

**Who** The maintainer requested the shared template update. Codex selected the implementation and defaults.

**When** 2026-12-19

**What** Compare the single merge base with the PR head. Preserve both PR commit IDs and record the measured base separately. Stop the process group after 60 seconds per sample. CI selects Node 22.23.3 from the project tool configuration.

**Why** Changes unique to the target branch can distort the comparison. The publisher needs both original IDs to identify stale artifacts. A stalled child can outlive its timer and affect later samples.

**Where** `.repo/evidence.py#measure` `.repo/evidence.py#main` `.github/workflows/evidence.yml`

**Tests** `.repo/scenario.py` defines the workload for the TokenGauge GNOME panel. `.github/workflows/evidence.yml` runs the same driver against both snapshots on relevant PRs.

**Evidence** The [shared regression tests](https://github.com/Arzaroth/skills/blob/74120ae1d21a2dcd44ec2901bd9bf750cecfaa80/skills/new-repo/scripts/test_evidence.py) cover the cases behind this rule.

**Revisit** Reassess the sample limit when a representative run approaches one minute or the runner platform changes.
