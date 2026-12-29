# DEC-20261229-2d3c44 Renderer parity

**Kind** Rule

**Status** active

**Who** The maintainer asked for shared fixtures, displayed content and action checks in CI after spotting missing provider icons in the Mac panel. Codex chose the recording, toolkit drivers and image checks.

**When** 2026-12-29

**What** Exercise each renderer against the same recorded inputs in CI. Check the content the user sees and the results of the corresponding actions. Keep toolkit-specific layout and controls. Start with the two-provider overview, show the second provider's details and return to the first while keeping the bar pinned. Use each provider's bundled mark on the graphical trays and its glyph in text frontends.

**Why** A test that searched Rust for section names passed after the Mac renderer moved to Swift. A valid model can still produce a panel with missing icons or a control that changes the wrong provider.

**Where** `crates/tokengauge-core/src/providers.rs#provider_icon_svg` `crates/tokengauge-core/src/panel.rs` `crates/tokengauge-tray/src/main.rs#raster_mark` `crates/tokengauge-tray/src/gui/mac.rs#catalog` `crates/tokengauge-tray/mac/Panel.swift` `crates/tokengauge-tray/mac/Tray.swift` `crates/tokengauge-tray/Cargo.toml` `Cargo.lock` `crates/tokengauge-tui/src/ui.rs#render_overview` `crates/tokengauge-tui/src/app.rs#handle_key` `.github/workflows/ci.yml` `brain/impact.json`

**Tests** `tests/panel_recording.rs` `crates/tokengauge-waybar/tests/e2e.rs#waybar_overview_keeps_the_pin_and_compares_both_providers` `crates/tokengauge-tui/src/app.rs#recorded_panel_follows_the_keyboard_without_moving_the_pin` `crates/tokengauge-tray/src/main.rs#recorded_panel_matches_the_native_tray` `tests/macos/TrayCheck.swift` `tests/gnome/extension.test.mjs` `tests/qml/views/run.sh` `tests/qml/views/PanelCheck.qml` `tests/qml/views/plasma.qml` `tests/qml/views/omarchy.qml`

**Evidence** Replacing both provider marks with the same fallback in a scratch build made the AppKit pixel comparison fail. The [recording](../../tests/qml/fixtures/panel.json) includes split meters, expired credentials, costs and device totals. The [test guide](../architecture/testing.md) describes the coverage and limits.

**Revisit** Extend the common recording and action checks when a new shared interaction or section appears.
