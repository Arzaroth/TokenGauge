# DEC-20261218-12f121 --json asks the daemon

**Kind** Rule

**Status** active

**Who** The maintainer.

**When** 2026-07-15

**What** A frontend that runs `tokengauge --json` gets the daemon's answer over its socket rather than fetching in its own subprocess.

**Why** The compositor's environment lacks `environment.d`, and a frontend's fetch wrote its missing-credential error into the shared snapshot.

**Where** `crates/tokengauge-waybar/src/snapshot.rs#emit_json` `crates/tokengauge-waybar/src/daemon.rs#try_get_json` `crates/tokengauge-waybar/src/daemon.rs#socket_path`

**Tests** `crates/tokengauge-waybar/tests/e2e.rs#opening_a_panel_over_a_young_snapshot_asks_nobody` `crates/tokengauge-waybar/tests/e2e.rs#opening_a_panel_over_a_stale_snapshot_leaves_the_fetch_to_the_read` prove what a frontend read fetches.

**Evidence** Bullet under "Snapshot and fetching" in the retired register. The phrase first appears in d8c12f8 (2026-07-15) "apply toggles immediately across all frontends".

**Revisit** If frontends gain the daemon's environment, or the daemon stops being the only fetcher.
