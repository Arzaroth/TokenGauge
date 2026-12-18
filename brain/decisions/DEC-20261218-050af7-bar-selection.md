# DEC-20261218-050af7 Keep bar selection independent of browsing

**Kind** ADR

**Status** active

**Who** The maintainer requested a stable favorite, percentages on hover except at critical usage, previous and next arrows, and verification across all frontends. Codex chose the window fallback and tie break. On 2026-12-18 the maintainer asked for the three review follow-ups to be fixed and for opencode pinning to work in every frontend before v0.67.1. Claude chose the catalog URLs, the discarded tray pass, the row `id` and the tray's config generation.

**When** 2026-12-16

**What** The bar follows the favorite, or the highest usage when unpinned. Compare the configured window and fall back only when that reading is missing. Keep the first row on ties. A disabled favorite falls back to highest usage. Plasma clears its icon and title when no enabled rows remain. Waybar keeps an enabled favorite as the launch and dashboard target even before its first reading, and Omarchy's bar shortcuts open that favorite's dashboard and status pages from its catalog entry. Disabling a provider in the tray drops its reading immediately, and the tray drops a publication read from a config older than its latest save. Pins are provider IDs, and a pin saved as a label loads as its ID. Match them case-insensitively against a row's `id`, or resolve the display label a row carries back to its ID. An enabled favorite with an error or no quota never borrows another provider's percentage. Tray Settings hides provider failures but shows configuration read and save errors. Hover reveals a row's limits, and arrows wrap between providers in Details and History. An arrow click never paints the previous provider's heading.

**Why** Pointing at another provider to check a limit changed the number being monitored. Overview already provides direct access to every row, and a row of tabs can overflow a narrow panel. A settings toggle updates immediately, so hiding a failed save would make the change look permanent.

**Where** `crates/tokengauge-core/src/config.rs` `crates/tokengauge-core/src/statefiles.rs` `crates/tokengauge-core/src/panel.rs` `crates/tokengauge-core/src/providers.rs` `crates/tokengauge-core/src/fetch.rs` `crates/tokengauge-core/src/i18n.rs` `crates/tokengauge-tray/src/main.rs` `crates/tokengauge-tui/src/app.rs` `crates/tokengauge-tui/src/ui.rs` `crates/tokengauge-waybar/src/main.rs` `crates/tokengauge-waybar/src/render.rs` `crates/tokengauge-waybar/src/snapshot.rs` `crates/tokengauge-waybar/src/table.rs` `gnome/tokengauge@arzaroth.github.io/extension.ts` `gnome/tokengauge@arzaroth.github.io/panel.ts` `gnome/tokengauge@arzaroth.github.io/prefs.ts` `gnome/tokengauge@arzaroth.github.io/stylesheet.css` `omarchy/arzaroth.tokengauge/Panel.qml` `omarchy/arzaroth.tokengauge/Usage.qml` `plasma/org.tokengauge.plasmoid/contents/ui/FullRep.qml` `plasma/org.tokengauge.plasmoid/contents/ui/Service.qml` `plasma/org.tokengauge.plasmoid/contents/ui/main.qml`

**Tests** `crates/tokengauge-tray/src/main.rs` `crates/tokengauge-waybar/tests/e2e.rs` `tests/gnome/extension.test.mjs` `tests/qml/fixtures/panel.json` `tests/qml/omarchy.qml` `tests/qml/plasma.qml` `tests/qml/views/omarchy.qml` `tests/qml/views/plasma.qml`

**Evidence** The [Overview guide](../features/provider-overview.md) describes the interactions. The [panel contract](../architecture/panel-spec.md) defines the shared snapshot fields and the formatted error that names each provider once.

**Alternatives** Persisting the last browsed provider would override the user's explicit favorite. Independently comparing limits in each frontend could give different results for missing windows.

**Consequences** The snapshot adds `highest_provider`, `errors[].display`, `rows[].id`, and `dashboard_url` and `status_url` on each `provider_catalog` entry. Older snapshots still render. Waybar rotation changes the Details selection. Waybar and the TUI keep percentages visible in text.

**Revisit** When providers gain new quota windows or the bar supports multiple simultaneous readings.
