# DEC-0005 Adopting a reinstalled machine

**Kind** ADR

**Status** active

**Who** The maintainer adopted it in #72. The commits are co-authored by Claude, so who proposed each rejected option is not recorded.

**When** 2026-10-21

**What** `--sync-adopt <device>` folds the retired device's days that predate this machine's oldest bucket into this machine's slice, publishes once with the whole store, deletes the retired object, and names the retired id with the instant in an `adopted` list carried on every later contribution. Peers fold their own copy by the same rule on every cycle, unless the retired device has written since, and drop a peer whose object vanished from a target they listed it on before, unless every known peer vanished at once.

**Why** A reinstall changes the device id, and the retired entry holds history no transcript can rebuild. Two entries for one machine double-count every day whose digests differ.

**Where** `crates/tokengauge-core/src/sync/run.rs#adopt` `crates/tokengauge-core/src/sync/fleet.rs#FleetStore.adopt` `crates/tokengauge-core/src/sync/fleet.rs#FleetStore.settle_adoptions` `crates/tokengauge-core/src/sync/fleet.rs#FleetStore.drop_vanished` `crates/tokengauge-core/src/sync/contribution.rs#Adopted`

**Tests** `crates/tokengauge-core/tests/fleet_sync.rs#adopting_a_reinstalled_machine_keeps_its_history_and_leaves_the_fleet` `crates/tokengauge-core/tests/fleet_sync.rs#a_peer_folds_a_device_another_machine_adopted` `crates/tokengauge-core/tests/fleet_sync.rs#a_folder_that_lost_every_peer_at_once_drops_nobody` `crates/tokengauge-core/tests/fleet_sync.rs#an_adoption_that_cannot_publish_deletes_nothing` prove adoption, the peer fold and the vanished-peer guard.

**Evidence** Entry 0005 of the retired register, added in 2081c58 (#72, 2026-10-21) with status shipped. See [adopting a reinstalled machine](../architecture/sync.md#adopting-a-reinstalled-machine).

**Revisit** When every peer runs a build that understands `adopted`, or when device ids survive a reinstall.

**Alternatives** Pruning vanished devices alone fails because a peer that missed the wide publish (a laptop closed for a day) would drop its copy before receiving the history and keep only the wire retention. Always publishing the whole store doubles every upload to cover a one-off. Keeping the retired object lets its days keep counting beside the adopted copy wherever the digests differ. Merging inside the local window too fails because the local device read those days from its own transcripts, so a second copy can only double them. Using `covers_from` as the edge fails because it is how far a read looked, and a backfill on the reinstalled machine's first fetch sets it 400 days back, leaving nothing to move. Bare ids in `adopted` fail because an adoption that only grows cannot be undone, and a live device adopted by mistake would vanish from every peer.

**Consequences** A peer on an older build ignores `adopted` and double-counts until it updates or the retired slice ages out. A sync tool that propagates the delete before the new object can still cost a peer its copy past the wire retention.
