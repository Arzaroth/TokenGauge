# DEC-20261219-c3d0de Check decision coverage against Git paths

**Kind** Rule

**Status** active

**Who** The maintainer requested the shared template update. Codex selected the implementation and defaults.

**When** 2026-12-19

**What** Use case-sensitive Git paths for impact maps and decision references. Check both ends of a rename. Count a retired path covered by an active record, including its previous references when edited. Ignore excluded records, reject reserved fields and require a content change for an edited record to explain a change.

**Why** A removed file can no longer be linked from the current tree. A mode change alone explains nothing. Windows checkout conversions must preserve the executable modes and bytes that Git records.

**Where** `.repo/decisions.py#check_range` `.repo/brain.py#validate` `.repo/stack.py#matches` `.repo/baseline.json`

**Tests** `mise-tasks/gate` checks the committed range. `mise-tasks/check` verifies the manifest, register and impact map in the checkout.

**Evidence** The [shared regression tests](https://github.com/Arzaroth/skills/blob/74120ae1d21a2dcd44ec2901bd9bf750cecfaa80/skills/new-repo/scripts/test_integrity.py) cover the cases behind this rule.

**Revisit** Recheck mode and line-ending handling when changing checkout settings or adding a platform.
