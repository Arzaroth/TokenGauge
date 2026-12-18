# DEC-0101 Enforce the project coverage floor

**Kind** Rule

**Status** active

**Who** The maintainer set the shared 98% target. The original selector of the project threshold is unknown.

**When** unknown

**What** Enforce 88% Rust line coverage on Linux. The project targets 98% line coverage.

**Why** The intermediate floor guards against regressions while the suite moves toward the target. The original calculation for this exact percentage is unknown.

**Where** `.repo/coverage`

**Tests** `.repo/test` `.github/workflows/ci.yml`

**Evidence** The [project checks](../architecture/testing.md) describe the gate. The enforcement file was last edited in 3926884 2026-12-16 at the time of this inventory.

**Revisit** After measuring a sustained improvement or changing which code the coverage tool instruments.
