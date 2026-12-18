# DEC-20261218-b491a3 Installs check release checksums, and packages are signed

**Kind** Rule

**Status** active

**Who** The maintainer, in #73. The commits are co-authored by Claude.

**When** 2026-10-22

**What** Every release publishes `SHA256SUMS` over its assets. `install.sh` downloads the sums first, refuses an archive whose digest differs or a release with no sums, and runs the extracted binary before installing it. Once `packaging/tokengauge.asc` is committed, a tag without the signing key refuses to publish, and the `.rpm`s, Arch packages and `SHA256SUMS` are signed.

**Why** unknown as a stated motive: #73 names the checks but not why they were added. The evident effect is that a corrupted or substituted download is refused before it runs.

**Where** `scripts/install.sh` `packaging/tokengauge.asc` `.github/workflows/release.yml`

**Tests** `crates/tokengauge-waybar/tests/install.rs` runs the installer the way a pipe does and proves a mismatched archive or a release without sums installs nothing. `crates/tokengauge-core/src/project.rs#the_release_publishes_the_checksums_of_every_asset` checks the workflow.

**Evidence** 03f90e0 (#73, 2026-10-22) "Signed .deb, .rpm and Arch packages, and an install.sh that checks SHA256SUMS". Signing is on from 0.49.0. See [distribution](../architecture/distribution.md).

**Revisit** If releases move to a host that signs assets itself.
