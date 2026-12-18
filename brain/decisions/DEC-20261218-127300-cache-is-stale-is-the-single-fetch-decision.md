# DEC-20261218-127300 cache_is_stale is the single fetch decision

**Kind** Rule

**Status** active

**Who** The maintainer, in #18.

**When** 2026-08-24

**What** `cache_is_stale()` alone decides whether a frontend's read fetches, and age is only one of its inputs: an enabled provider the snapshot does not cover, a window that reset since the write and a changed credential store also make it stale.

**Why** Enabling a provider used to do nothing for ten minutes, because only the snapshot's age was checked.

**Where** `crates/tokengauge-core/src/snapshot.rs#cache_is_stale` `crates/tokengauge-core/src/snapshot.rs#CacheMeta` `crates/tokengauge-core/src/snapshot.rs#rolled_over` `crates/tokengauge-core/src/snapshot.rs#PANEL_OPEN_FETCH_AFTER`

**Tests** `crates/tokengauge-core/src/snapshot.rs#cache_written_before_a_provider_was_enabled_does_not_cover_it` `crates/tokengauge-core/src/snapshot.rs#a_window_that_reset_since_the_write_is_stale_however_young_the_snapshot` `crates/tokengauge-core/src/snapshot.rs#a_store_that_changed_since_the_write_makes_the_snapshot_stale` `crates/tokengauge-waybar/tests/e2e.rs#a_fresh_snapshot_is_served_without_asking_a_provider` prove each input.

**Evidence** Bullet under "Snapshot and fetching" in the retired register. `cache_is_stale` arrived in 42472f2 (#18, 2026-08-24) "show an enabled provider at once". See [the snapshot](../architecture/snapshot.md).

**Revisit** When a new input can make a snapshot wrong without changing its age.
