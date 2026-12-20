# DEC-20261220-7dacca Window plan history

**Kind** Rule

**Status** active

**Who** The maintainer requested plan-aware Value history. The implementing agent chose the representation and fallback rules.

**When** 2026-12-20

**What** Keep the first and last timed observations of each successive Codex or Claude plan label and weight on a window. Import dated local evidence only for matching account windows.

**Why** A quota percentage can buy a different amount after an upgrade. Current credentials cannot identify the plan in effect last week.

**Where** `crates/tokengauge-core/src/window_history.rs#record` `crates/tokengauge-core/src/window_history.rs#backfill` `crates/tokengauge-core/src/window_history.rs#add_plans`

**Tests** `crates/tokengauge-core/src/window_history.rs#plans_follow_fresh_readings_and_resets` `crates/tokengauge-core/src/window_history.rs#backfill_matches_account_and_window_once` `crates/tokengauge-core/src/sync/fleet.rs` `crates/tokengauge-core/tests/fleet_sync.rs`

**Evidence** Maintainer request on 2026-12-20 to distinguish usage before and after a Codex upgrade and backfill the observed change.

**Revisit** When more providers expose stable plan labels independent of their sign-in method.
