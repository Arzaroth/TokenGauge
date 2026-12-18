# DEC-20261218-4837e3 The device id is derived from the machine id, not the machine id

**Kind** Rule

**Status** active

**Who** The maintainer, with the fleet sync feature.

**When** 2026-08-25

**What** A device's fleet id is derived from the system machine id rather than being it. A machine with no stable id, mostly a container, gets a generated id kept in the state directory.

**Why** Other software uses the raw machine id as a secret, and a fleet object named with it would leak that to whoever holds the storage.

**Where** `crates/tokengauge-core/src/device.rs#device_identity` `crates/tokengauge-core/src/device.rs#DeviceIdentity`

**Tests** `crates/tokengauge-core/src/device.rs#device_id_is_derived_not_the_system_one` proves it.

**Evidence** The module documentation states the reason. The code moved into `device.rs` in 65dcd77 (2026-08-26) from the fleet sync feature of f2c66d7 (2026-08-25).

**Revisit** If a platform offers a per-application machine id.
