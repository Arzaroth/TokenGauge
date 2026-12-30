# DEC-20261218-353115 A tray for Windows and the macOS menu bar

**Kind** Rule

**Status** superseded

**Who** A contributor added the Windows tray in this repository (PR #2). The maintainer extended it to the macOS menu bar in #49.

**When** 2026-07-14

**What** `tokengauge-tray` is an egui window behind a tray icon that draws the same panel spec as every other frontend. Its GUI dependencies are gated to Windows and macOS, and on Linux the crate is a stub.

**Why** Windows has no Waybar or desktop panel for the other frontends, and macOS has no Linux bar either. Gating the GUI dependencies keeps them out of the Linux build.

**Where** `crates/tokengauge-tray/src/main.rs#TrayApp` `crates/tokengauge-tray/Cargo.toml`

**Tests** `.github/workflows/ci.yml` builds and lints the tray on Windows and macOS, the only platforms where it type-checks. It has no unit tests.

**Evidence** b6156f3 (2026-07-14) "add tokengauge-tray, a system-tray GUI" by a contributor; the macOS menu bar arrived in 1774025 on the macOS branch (#49, 2026-09-25). See [frontends](../architecture/frontends.md).

**Revisit** If Linux users ask for a tray, or egui stops supporting one of the platforms.
