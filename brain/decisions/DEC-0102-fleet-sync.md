# DEC-0102 One writer per device

**Kind** ADR

**Status** superseded

**Who** Original decision maker unknown. Codex recorded the surviving evidence on 2026-12-18.

**When** unknown

**What** Publish UTC-hour usage buckets in a separate object for each device.

**Why** Machines are seldom online together. One writer per object avoids conflicting edits and lets readers group usage in their own time zone.

**Where** `crates/tokengauge-core/src/sync/fleet.rs` `crates/tokengauge-core/src/sync/store.rs`

**Tests** `crates/tokengauge-core/tests/fleet_sync.rs`

**Evidence** Restated [ADR 0001](DEC-0001-fleet-sync-shape.md) of the retired register, which now holds the full record and supersedes this one.

**Revisit** When devices can no longer share a directory or a bucket.

**Alternatives** A relay requires hosting and authentication. Peer-to-peer sync requires overlapping uptime.

**Consequences** Readers combine independent contributions and must tolerate stale devices.
