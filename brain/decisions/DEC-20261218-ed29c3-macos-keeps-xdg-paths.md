# DEC-20261218-ed29c3 macOS keeps XDG paths

**Kind** Rule

**Status** active

**Who** The maintainer, in #49 and #52.

**When** 2026-09-25

**What** On macOS the config, state and binaries use the same XDG locations as on other Unix systems. The `.app` in the DMG does not self-update.

**Why** The installer, binaries and docs name one place on every Unix. Self-updating the `.app` would break its seal.

**Where** `crates/tokengauge-core/src/statefiles.rs#state_dir` `crates/tokengauge-core/src/statefiles.rs#default_config_path` `scripts/package-macos.sh` `packaging/macos/Info.plist`

**Tests** `.github/workflows/ci.yml` builds the DMG with `scripts/package-macos.sh` on macOS. No automated test checks the paths on macOS.

**Evidence** Bullet under "Distribution" in the retired register. The macOS port merged in #49 (2026-09-25), whose commits pass `XDG_CONFIG_HOME` and `XDG_STATE_HOME` to both launchd agents; the DMG followed in #52 (2026-09-29). See [distribution](../architecture/distribution.md).

**Revisit** If macOS users ask for native Library paths, or the DMG gains an update channel.
