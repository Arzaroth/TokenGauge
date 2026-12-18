# DEC-20261218-caf6d9 One core library behind thin binaries

**Kind** ADR

**Status** active

**Who** The upstream project (oorestisime/TokenGauge) created the workspace with a core library, a Waybar binary and a TUI. The maintainer later moved every rule into the core and added the tray.

**When** 2026-01-17

**What** The Cargo workspace holds `tokengauge-core`, which knows providers, credentials, fetching, cost, sync, history, the panel spec, the snapshot and the doctor, and thin binaries: `tokengauge` (Waybar, CLI and daemon), `tokengauge-tui` and `tokengauge-tray`.

**Why** unknown for the original split; the upstream commit gives no reason. The maintainer's later moves (the panel spec, the doctor) each give the same one: a rule kept in one binary drifted or was missing on another platform.

**Where** `Cargo.toml` `crates/tokengauge-core/Cargo.toml` `crates/tokengauge-core/src/lib.rs` `crates/tokengauge-tui/Cargo.toml` `crates/tokengauge-tui/src/main.rs` `crates/tokengauge-tray/Cargo.toml`

**Tests** `.repo/lint` checks the whole workspace and `.repo/test` runs every crate's tests. No test checks where a rule lives.

**Evidence** Upstream commit 05c1b92 (2026-01-17) "Codex cooked, lets try CI" created `crates/tokengauge-core`, `crates/tokengauge-tui` and `crates/tokengauge-waybar`. See [the architecture overview](../architecture/overview.md).

**Revisit** If a frontend needs a separately versioned library.

**Alternatives** Logic per binary, which the panel spec and doctor records describe drifting.

**Consequences** A frontend crate holds chrome and argument handling only.
