# DEC-20261229-208197 Anchor the macOS panel to its status button

**Kind** ADR

**Status** active

**Supersedes** DEC-20261218-353115

**Who** The maintainer asked for a Mac interface that opens under its menu-bar item. Codex chose NSPopover, SwiftUI, the private callback and a 356-point width.

**When** 2026-12-29

**What** Keep the tray in one Rust binary. Windows uses egui and tray-icon, macOS uses AppKit and SwiftUI, and Linux builds a stub. Open a transient popover relative to the live status button on click, direct launch and Show TokenGauge. Wait for a nonempty status window on launch. Keep hidden login silent. Let AppKit place the popover as its height changes. Keep selection, credentials, the shared panel specification, cache, launch and save actions in Rust. Swift receives display data and sends named actions on the main thread.

**Why** The old flyout converted the icon's global position using the flyout's scale and clamped it to a monitor at the origin. Launch and Show lacked a click rectangle. A hand-painted window also missed the system appearance and standard controls.

**Where** `crates/tokengauge-tray/src/main.rs#fetch_loop` `crates/tokengauge-tray/src/gui/mac.rs#dispatch` `crates/tokengauge-tray/mac/Tray.swift#show` `crates/tokengauge-tray/mac/Panel.swift#Panel` `crates/tokengauge-tray/build.rs` `crates/tokengauge-tray/Cargo.toml` `Cargo.lock` `brain/impact.json`

**Tests** `tests/macos/TrayCheck.swift#TrayCheck` `crates/tokengauge-tray/src/gui/mac.rs#swift_decodes_the_tray_model` `crates/tokengauge-tray/src/gui/mac.rs#native_actions_use_the_existing_save_queue` `crates/tokengauge-tray/src/main.rs#provider_arrows_wrap_in_both_directions`

**Evidence** On a logged-in Mac the status window initially measured zero points high. The [AppKit check](../../tests/macos/TrayCheck.swift) then measured one anchor through three panel heights and reopening. The [bundle](../../packaging/macos/Info.plist) targets macOS 11.

**Alternatives** Correcting global coordinates in egui would still require tracking display changes and implementing native controls separately. A second process would add a public protocol and another login item.

**Consequences** The Mac build needs Apple's Swift compiler and SDK. The static library follows Cargo's target architecture. The private display model and Swift decoder must change together. Native controls follow the system appearance and the platform handles outside clicks.

**Revisit** If the deployment target changes or either renderer stops covering the shared panel.
