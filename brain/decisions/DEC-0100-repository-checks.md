# DEC-0100 Keep shared repository checks aligned

**Kind** ADR

**Status** active

**Who** The maintainer requested durable decision history and drift prevention. Codex selected the register format and comparison checks.

**When** 2026-12-18

**What** Use the new-repo template for shared checks. Verify each managed file and executable bit locally. Compare the fleet with the source template and recorded tool pins.

**Why** The installed skill and its source checkout contained different validators. Local hashes alone cannot detect an outdated template or a file and manifest edited together.

**Where** `.github/workflows/evidence.yml` `.repo/evidence.py` `.repo/scenario.py` `.github/workflows/baseline.yml` `.repo/brain.py` `.repo/decisions.py` `.repo/scan` `.repo/security.py` `.repo/semgrep.yml` `.repo/stack.py` `mise-tasks/audit` `mise-tasks/check` `mise-tasks/gate` `mise-tasks/why` `.repo/baseline.json`

**Tests** `mise-tasks/check` `mise-tasks/gate` `.github/workflows/baseline.yml`

**Evidence** The [manifest](../../.repo/baseline.json) lists managed files. The [brain skill](../../.claude/skills/brain/SKILL.md) describes the evidence required for each rule.

On 2026-12-18 the maintainer requested the [shared scanner fixes](https://github.com/Arzaroth/skills/commit/1671d75). Codex limited Semgrep reports to rule IDs and positions to avoid exposing matched secrets. Zizmor reports positions separately from comparison keys. Explicit step IDs distinguish moved commands across YAML formatting changes. Only default-branch audits populate the tool cache so PRs can reuse pinned tools without writing shared entries.

On 2026-12-18 the maintainer requested automatic PR measurements and screenshots. Codex chose the [shared driver](https://github.com/Arzaroth/skills/commit/a5de86b) on disposable GitHub runners to isolate project code from credentials. A local scenario selects affected paths and fixed inputs. Timings and image differences are advisory because scheduling and rendering can vary. The private publisher checks provenance and revision identity before attaching results without a model call.

**Revisit** When a project needs a permanent exception or the managed files move into a versioned package.

**Alternatives** Maintaining scripts independently had already produced different validators. Loading the latest remote code on every run would make checks change without local review.

**Consequences** Update the source template first. Sync the reviewed version into each project. Keep stack-specific tests and release steps in the project.
