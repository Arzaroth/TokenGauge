# DEC-0001 Fleet sync shape

**Kind** ADR

**Status** active

**Who** The maintainer adopted it as ADR 0001 with the fleet sync feature. Whether the maintainer or an assisting agent first proposed each rejected option is not recorded.

**When** 2026-08-25

**What** Each device publishes one object that only it ever writes, into storage the user already has (a synced folder or an S3-compatible bucket), carrying token counts bucketed by UTC hour, provider and model. No service.

**Why** The machines are rarely awake at the same time, so sync must be store-and-forward. Single-writer objects remove conflict resolution entirely, and every hard part of a sync service (hosting, auth, multi-tenancy, uptime) disappears with the service.

**Where** `crates/tokengauge-core/src/sync/mod.rs` `crates/tokengauge-core/src/sync/contribution.rs#BucketKey` `crates/tokengauge-core/src/sync/contribution.rs#Contribution` `crates/tokengauge-core/src/sync/hour.rs#Hour` `crates/tokengauge-core/src/sync/fleet.rs#FleetStore.absorb` `crates/tokengauge-core/src/sync/fleet.rs#FleetStore.synthetic_events` `crates/tokengauge-core/src/sync/store.rs` `crates/tokengauge-core/src/sync/transport.rs#DirTransport` `crates/tokengauge-core/src/sync/config.rs#SyncTransportKind` `crates/tokengauge-core/src/sync/run.rs#refresh`

**Tests** `crates/tokengauge-core/tests/fleet_sync.rs` proves two devices meet through a folder, that absorbing one contribution twice does not double it, and that a peer's buckets reach the panel rows. `crates/tokengauge-core/src/sync/fleet.rs#events_inside_one_hour_fold_into_one_bucket` proves the hourly bucket.

**Evidence** Original ADR `docs/adr/0001-fleet-sync-shape.md`, added in f2c66d7 (2026-08-25) and moved into the retired register as entry 0001 by #67 (86e7a44). DEC-0102 restated this entry during register adoption on 2026-12-18; this record supersedes it with the same rule and the full reasoning. Design notes are in [the sync architecture](../architecture/sync.md).

**Revisit** When a fleet can share neither a folder nor a bucket, or when its machines are reliably online together.

**Alternatives** A hosted or self-hosted relay buys nothing a shared folder does not, and costs auth, TLS, uptime and a place to run it; it earns its place only for a fleet that can share neither a folder nor a bucket. P2P over LAN or Tailscale fails because the machines are on different networks and seldom awake together. Daily totals on the wire would use the writer's day, while UTC hours let each reader bucket into its own calendar and keep the 5h session window and burn rate computable from peer data. Dollars on the wire would let a peer's stale `prices.json` poison the total and make one day cost two amounts, because money is tokens times the reader's price table.

**Consequences** A peer bucket becomes a synthetic `UsageEvent`, so `build_report` is unchanged and the peer set is one more reader. A ccusage-sourced provider has no events and cannot sync (Kimi and Grok gained readers since; GLM still cannot). Sub-hour offsets misplace at most one hour across a day boundary.

**Supersedes** DEC-0102
