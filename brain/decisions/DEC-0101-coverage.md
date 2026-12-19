# DEC-0101 Enforce the project coverage floor

**Kind** Rule

**Status** active

**Who** The maintainer set the shared 98% target. The original selector of the project threshold is unknown.

**When** unknown

**What** Enforce 88% Rust line coverage on Linux. The project targets 98% line coverage.

**Why** The intermediate floor guards against regressions while the suite moves toward the target. The original calculation for this exact percentage is unknown.

**Where** `.repo/coverage` `scripts/coverage.sh`

**Tests** `.repo/test` `.github/workflows/ci.yml`

**Evidence** The [project checks](../architecture/testing.md) describe the gate. `scripts/coverage.sh` measures the same coverage locally with CI's `--all-features`, added in 3f770aa (2026-09-07). The enforcement file was last edited in 3926884 2026-12-16 at the time of this inventory.

**Revisit** After measuring a sustained improvement or changing which code the coverage tool instruments.
