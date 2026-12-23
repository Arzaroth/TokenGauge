# DEC-20261222-cea3da Share compiled dependencies across pull requests

**Kind** Rule

**Status** active

**Who** The user asked for a faster pull request pipeline with the same guarantees. Claude chose the cache design and its limits.

**When** 2026-12-22

**What** Pull request CI restores compiled third-party crates from a cache that only `master` writes. Workspace crates always compile from the checked-out source. `master` runs CI when a manifest, the lockfile, the toolchain or the workflow changes, and twice a week so GitHub's seven-day expiry never empties the cache. macOS compiles each architecture once: tests and Clippy name the arm64 target. Every job has a time limit. The release workflow does not restore these caches.

**Why** Dependencies took about 430 of 720 seconds on macOS and 335 of 535 on Windows in run 50829183226, against about 4 seconds of test execution. GitHub lets a pull request read caches from its base branch but not from another pull request, so per-PR caches started cold and filled the 10 GB quota. Writing only from `master` also keeps a pull request from changing what another one restores. More macOS jobs were rejected because runs already failed waiting 15 minutes for a macOS runner. sccache, cargo-nextest and reduced debug info were rejected because they target costs that measured close to zero here.

**Where** `.github/workflows/ci.yml`

**Tests** `.github/workflows/ci.yml`

**Evidence** Timings of the 20 successful CI runs from 2026-12-20 to 2026-12-21: median 672 seconds, p90 1026. A local four-core build took 32 seconds cold and 6 with dependencies kept.

**Revisit** If the cache restore takes longer than compiling the dependencies, or caches get evicted before their expiry.
