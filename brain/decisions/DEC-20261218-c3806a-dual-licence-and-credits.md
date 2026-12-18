# DEC-20261218-c3806a Dual-licensed MIT or WTFPL, with credit for adapted code

**Kind** Rule

**Status** active

**Who** The maintainer, in #48. The commits are co-authored by Claude.

**When** 2026-09-16

**What** TokenGauge is dual-licensed MIT OR WTFPL, at the user's choice. Code adapted from other projects keeps their notice beside it, such as the Omarchy plugin's MIT notice.

**Why** TokenGauge had no licence at all, so a user downloading a release could not tell what they were allowed to do with it. The relationships with the projects it is built on were written down only in a file meant for an agent.

**Where** `LICENSE` `LICENSE-MIT` `LICENSE-WTFPL` `Cargo.toml` `omarchy/arzaroth.tokengauge/NOTICE`

**Tests** No automated check enforces the licence. `Cargo.toml` sets the workspace license field that every crate inherits.

**Evidence** 10c9413 (#48, 2026-09-16) "A licence, and credit where it is due", which follows the licence layout of the Nostragoalus project and records in `THIRD-PARTY.md` that the forked repository states no licence, so the pre-0.5.0 history is beyond a licence chosen downstream.

**Revisit** If a dependency or adapted source requires a different licence.
