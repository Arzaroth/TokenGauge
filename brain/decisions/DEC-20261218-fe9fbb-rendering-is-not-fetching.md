# DEC-20261218-fe9fbb Rendering is not fetching

**Kind** Rule

**Status** active

**Who** The maintainer.

**When** 2026-08-27

**What** Every render recomputes time-relative text such as a reset countdown from the snapshot and the current time, instead of replaying the text built at the last fetch.

**Why** A countdown rebuilt only on refetch showed "Resets in 6m" beside a dashboard saying 3.

**Where** `crates/tokengauge-core/src/rows.rs#format_window` `crates/tokengauge-waybar/src/daemon.rs#current_snapshot`

**Tests** `crates/tokengauge-core/src/rows.rs#format_window_reset_already_passed_says_now` `crates/tokengauge-waybar/src/daemon.rs#socket_snapshot_renders_the_cache_rather_than_replaying_the_last_fetch` prove it.

**Evidence** Bullet under "Snapshot and fetching" in the retired register. Introduced in d240904 (2026-08-27) "a reset countdown counts down".

**Revisit** No planned trigger; it follows from showing time-relative text.
