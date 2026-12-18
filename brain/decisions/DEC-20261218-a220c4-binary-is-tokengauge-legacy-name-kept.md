# DEC-20261218-a220c4 The binary is tokengauge, the legacy name is kept

**Kind** Rule

**Status** active

**Who** The maintainer, in #20.

**When** 2026-08-24

**What** The main binary is `tokengauge`, built from the `tokengauge-waybar` crate. Installs keep a `tokengauge-waybar` link, the release archive carries the old name, and the updater declares it as an alias.

**Why** 0.22.x updaters only know the old name, and the updater performing an upgrade is the old binary.

**Where** `crates/tokengauge-waybar/Cargo.toml` `crates/tokengauge-core/src/project.rs#TOKENGAUGE` `scripts/install.sh` `scripts/update.sh`

**Tests** `crates/tokengauge-core/src/project.rs#the_legacy_binary_name_is_still_carried` proves the alias. `scripts/check-package.sh` checks the old name on an installed package.

**Evidence** Bullet under "Distribution" in the retired register. The rename landed in 07aa578 (#20, 2026-08-24). See [distribution](../architecture/distribution.md).

**Revisit** When no supported install can still run a 0.22.x updater.
