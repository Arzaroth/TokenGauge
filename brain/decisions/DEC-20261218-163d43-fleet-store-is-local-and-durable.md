# DEC-20261218-163d43 The fleet store is local, durable and not gated on sync

**Kind** Rule

**Status** active

**Who** The maintainer, on the usage history branch.

**When** 2026-09-01

**What** Every machine keeps its fleet store whether or not sync is on, fills it once, and keeps it for `STORE_RETENTION_DAYS`.

**Why** A contribution cannot be rebuilt from transcripts, because reads reach back only to the month start, and a machine syncing with nobody still deserves a past.

**Where** `crates/tokengauge-core/src/sync/store.rs#save` `crates/tokengauge-core/src/sync/store.rs#store_path` `crates/tokengauge-core/src/sync/fleet.rs#STORE_RETENTION_DAYS` `crates/tokengauge-core/src/sync/fleet.rs#FleetStore.backfill_local`

**Tests** `crates/tokengauge-core/tests/fleet_sync.rs#sync_that_is_off_keeps_the_store_and_touches_no_transport` `crates/tokengauge-core/tests/fleet_sync.rs#an_unreadable_transcript_root_keeps_the_history_it_had` prove the store is kept without sync and survives a failed read.

**Evidence** Bullet under "Other sync decisions" in the retired register. Introduced in 0b5a8c5 (2026-09-01) "keep the store whether or not sync is on, and fill it once". See [the fleet store](../architecture/sync.md#the-fleet-store-is-the-durable-record).

**Revisit** If transcripts become durable enough to rebuild a year of history.
