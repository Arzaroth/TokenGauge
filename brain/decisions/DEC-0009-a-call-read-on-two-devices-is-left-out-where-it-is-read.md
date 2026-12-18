# DEC-0009 A call read on two devices is left out where it is read

**Kind** ADR

**Status** active

**Who** The maintainer adopted it in #98. The commit is co-authored by Claude.

**When** 2026-11-10

**What** Each contribution carries a print per provider, hour and session: the call count and an XOR of the calls' dedup keys folded to 32 bits. A device whose read holds a session-hour a peer publishes the same print for leaves it out of its buckets and of what it rates, unless it published that print first, in which case the smaller id keeps it. The device remembers what it left out and for whom, and a peer that leaves the store hands those calls back through a fresh backfill.

**Why** t3cc's `send` moves a Claude Code session between machines with every call's dedup key intact, and `--copy` leaves both machines holding it. The whole-day fold (hazard 1) only catches two devices whose days are identical, and the source keeps buckets for days its read no longer covers. Only the device reading the transcript knows each call's tokens, so a rule applied by every reader ("smallest id keeps") cannot subtract a call from a source that no longer has the file; leaving it out where it is read makes every device's buckets disjoint, and the report, the split, both exports and the day rows then agree with no rule of their own.

**Where** `crates/tokengauge-core/src/sync/contribution.rs#session_prints` `crates/tokengauge-core/src/sync/contribution.rs#print_key` `crates/tokengauge-core/src/sync/contribution.rs#PrintSet` `crates/tokengauge-core/src/sync/fleet.rs#LeftOut` `crates/tokengauge-core/src/sync/fleet.rs#FleetStore.left_out` `crates/tokengauge-core/src/sync/fleet.rs#FleetStore.release_left_out`

**Tests** `crates/tokengauge-core/tests/fleet_sync.rs#a_session_moved_from_a_peer_counts_once_on_the_first_refresh` proves a moved session counts once.

**Evidence** Entry 0009 of the retired register, added in 37a0755 (#98, 2026-11-10). See [the fleet store](../architecture/sync.md#the-fleet-store-is-the-durable-record).

**Revisit** When a tool other than t3cc copies sessions between machines, or a 32-bit collision is observed in practice.

**Alternatives** Publishing the counted keys is exact per call, but 110,851 keys on a heavy month are about 450 KB gzipped per publish against 15 KB of buckets, keys do not compress, and a 32-bit match across two devices' hours drops a real call about once a year per pair. A provenance marker written by t3cc publishes nothing, but covers only t3cc's moves, and t3cc would have to know the source's device id. A whole-session digest is smaller still, but a `--copy` both sides carry on in changes it on both, and the whole copied history would count twice. Deciding before the pull would make the target hold out a session the source had just dropped for one cycle, counted nowhere.

**Consequences** Additive and optional, no schema bump: an older peer reads the object and ignores the prints, and with it the fleet behaves as before. Prints are kept locally as long as the buckets, not dropped with the hourly ones, so a deep read past the wire still finds them (about 200 KB a year per heavy device, more as base64). Not caught: the hour of a `--copy` both sides carry on in, and hours whose print never reached this store.
