# DEC-0002 Symmetric fleet key

**Kind** ADR

**Status** active

**Who** The maintainer adopted it as ADR 0002 with the fleet sync feature.

**When** 2026-08-25

**What** Every device shares one 32-byte symmetric key (XChaCha20-Poly1305), copied between machines the way a Syncthing device id is, instead of per-device keypairs.

**Why** A one-person fleet needs no key distribution, and every mechanism that would give real revocation costs a flow larger than the feature.

**Where** `crates/tokengauge-core/src/sync/crypto.rs#FleetKey` `crates/tokengauge-core/src/sync/crypto.rs#FleetKey.object_name` `crates/tokengauge-core/src/sync/crypto.rs#FleetKey.seal` `crates/tokengauge-core/src/sync/crypto.rs#store_key` `crates/tokengauge-core/src/sync/bundle.rs#SyncBundle` `crates/tokengauge-waybar/src/sync_cli.rs#SyncCommand`

**Tests** `crates/tokengauge-core/src/sync/crypto.rs` proves round trips, authentication failures, keyed object names and a private key file. `crates/tokengauge-core/tests/fleet_sync.rs#re_keying_leaves_the_old_fleet_behind_but_keeps_this_machine` proves that re-keying starts a new fleet.

**Evidence** Original ADR `docs/adr/0002-symmetric-fleet-key.md`, added in f2c66d7 (2026-08-25) and moved into the retired register as entry 0002 by #67. See [the sync architecture](../architecture/sync.md#envelope-and-key).

**Revisit** If TokenGauge is ever used by a team rather than one person, or if revocation becomes a requirement.

**Alternatives** Per-device keypairs give revocation, but need key distribution and a flow larger than the feature for a one-person fleet.

**Consequences** No revocation: a lost machine reads fleet usage until every remaining device is re-keyed by hand. The docs say so rather than letting "encrypted" imply "revocable". `--sync-rotate` is deliberately not built: the manual path (`--sync-init --sync-force`, `--sync-join` on each machine) is the honest shape, and re-keying starts a new fleet (hazard 5 in the architecture doc). Object names are `HMAC(sync_key, device_id)`, so the storage holder cannot link an object to a machine, though fleet size (one object per device) and write timing still leak. Possession of the key is the only authentication: right for one person's machines, wrong for a team.
