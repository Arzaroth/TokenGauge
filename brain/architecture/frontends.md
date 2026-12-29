# Frontends

The six surfaces that draw the gauge, and what each is built with. Everything a
user reads comes from [panel-spec.md](panel-spec.md); a frontend owns only
chrome. The hard rule is in `GUIDE.md` ("Frontend parity"): a user-facing
feature lands on all six or it is not done.

| Surface | Where | Toolkit | Gets its data |
| --- | --- | --- | --- |
| Waybar | `crates/tokengauge-waybar` (bar + tooltip) | pango markup | in-process `panel_spec`; the tooltip *is* the panel |
| Plasma | `plasma/org.tokengauge.plasmoid` | QML (Plasma 6) | `tokengauge --json` |
| GNOME | `gnome/tokengauge@arzaroth.github.io` | TypeScript, compiled to GJS (GNOME 45+) | `tokengauge --json` |
| Quickshell | `omarchy/arzaroth.tokengauge` | QML (omarchy-shell plugin) | `tokengauge --json` |
| Tray | `crates/tokengauge-tray` | egui + tray-icon (Windows), AppKit + SwiftUI (macOS) | in-process |
| TUI | `crates/tokengauge-tui` | ratatui | in-process; exempt from layout parity only |

A frontend never reads a credential, a cache file or a provider endpoint;
`--json` is the single snapshot the non-Rust frontends render. The desktop
frontends install separately from the binary (`--install-frontend`, the
`scripts/install-*.sh`), so a gap there is invisible from the crate that grew a
feature.

## Views and session launch

The desktop panels use provider names to open Details, a view switch to
return to Overview and a terminal button to start the provider's CLI. Secondary
header actions appear to the left of the persistent buttons on hover. Hover
a meter for its pace tooltip. Critical percentages stay visible. The panels
switch between cached views immediately while the preference saves in the
background. Rapid switches keep the latest selection on screen. In the TUI,
Enter opens Details from Overview, `o` toggles the view, and `x` starts a
session for the selected provider. Waybar renders
Overview in its tooltip and can bind a click to `tokengauge --launch`. Both
text surfaces always show the numbers.

Core's `launch::LaunchConfig` resolves the provider ID to an executable and
arguments, applies the optional working directory and selects a terminal.
The JSON frontends receive only `can_launch` and pass the provider ID to
`--launch`. With no ID, the binary uses the favorite or highest usage.
Launching leaves credential selection to the CLI. In an Omarchy environment,
the default `[launch]` setting `window = "agent"` uses `omarchy-launch-tui`
with `--app-id=org.omarchy.agent`. The provider command and arguments still
come from TokenGauge. Setting `window = "terminal"` or missing the helper
keeps the standard terminal launch path.

## Per-surface notes

- **Terminal.** Plain `tokengauge` prints a table (`table.rs`): a line per
  window, one per stored login where a provider has several, with a bar, the
  percent and a two-unit reset, marked when its figures are kept from before a
  failed fetch; then the window that runs out soonest, else one already
  spent, else the one projecting furthest past where it stands; then the
  month's cost, counted once per provider, across the machines fleet sync
  reports, shown even when no window is. Coloured through `term::Ink` on a terminal unless
  `NO_COLOR` is set. Its rows come the way the bar's do (the cache while
  another process refreshes, else `maybe_refresh`).
- **Waybar.** Runs `tokengauge --waybar`, or the bare `tokengauge-waybar`
  name configs from before 0.23 use (`Args::waybar_alias`); `--doctor` flags
  a module whose `exec` is still plain `tokengauge`. Bar text per provider with brand icons and CSS tier classes
  (`tokengauge-warn`, `-crit`, `-error`, `-stale`). Scroll browses Details without moving the bar,
  left-click runs `--click` (the TUI in a terminal, resolved by
  `launch::tui_command`: `[waybar] tui_command`, `omarchy-launch-or-focus-tui`,
  `$TERMINAL`, then a list of terminals). No history screen and no remuda button,
  by design.
- **TUI.** Draws `tokens_by_day` as a bar chart and keeps its sidebar, gauges and
  keybindings, but every string is the spec's. Carries the sync setup screen
  (`S`, `sync_view.rs`) and history (`H`, `history_view.rs`). On Windows it also
  carries the updater. Narrow device rows put values and coverage below
  the bar. The [renderer and its regression test](../../crates/tokengauge-tui/src/ui.rs)
  use the same paragraph for sizing and drawing.
- **Plasma.** `Service.qml` owns the subprocess and imports no plasmoid module, so
  the test harness can instantiate it; `main.qml` (a `PlasmoidItem`) re-exposes
  it. Keep data work on `Service.qml`'s side. Watches the revision through
  `--wait-change`.
- **GNOME.** TypeScript against `@girs/gnome-shell`, the only frontend not
  installable as it sits. `scripts/build.sh` compiles it and assembles all three
  desktop payloads under `build/frontends/<payload>`, the release archive's own
  layout. `Frontend.compiled` makes `payload_in` look only under `build/`, so
  `--install-frontend gnome` from a checkout refuses rather than installing
  TypeScript. GSettings schemas stay XML (compiled on the target by selvedge's
  `install_into`). The `--json` contract is declared by hand in `panel.ts`, named
  exactly as the JSON names it.
- **Quickshell (Omarchy).** Adapted from omarchy's `omarchy.agents` plugin (MIT
  notice in `NOTICE`); watches the revision with `FileView`. Collapses
  `good`/`warn` onto the bar foreground. In Details and History the plan starts
  below the provider title and wraps across the space under the header actions
  ([decision](../decisions/DEC-20261219-5739b5-omarchy-plan-header.md)).
  Reads the shell palette as `Commons.Color`
  (`import qs.Commons as Commons`), never bare `Color`: Qt 6.12 adds a QtQuick
  `Color` type that shadows it whatever the import order, and every bare
  `Color.*` read undefined.
- **Tray.** Gated to Windows and macOS (GUI deps only there), so it does not
  type-check on Linux. Windows and macOS share a compact toolbar with visible
  Refresh, History and Settings controls. Windows adds Hide. Overview keeps reset times
  aligned while percentages appear beside their labels. Plan names wrap
  between the provider and its controls. Long usage labels wrap without
  pushing reset times or percentages beyond the flyout. Details places the
  value above a full-width meter and the reset and pace below it. A split
  meter uses the same width. The flyout fits its content between 150 and
  600 points high, then scrolls. A resize keeps the panel anchored to the tray
  icon. See [DEC-20261229-d8ee04](../decisions/DEC-20261229-d8ee04-tray-hierarchy.md).
  Both tray views use [the bundled catalog](../../crates/tokengauge-core/src/providers.rs)
  for Overview, Details, History and Settings. Rust rasterizes these SVGs
  in memory. The Mac status button uses the same provider as the tooltip,
  including an enabled favorite still waiting for its first snapshot.
  Monochrome marks take the system foreground. The first visible launch
  counts as a single open even if the worker cannot publish its cache.
  Windows paints history in egui. macOS draws the same series in SwiftUI.
  Click, Show TokenGauge and a visible launch use the same AppKit status
  button. A zero-height status window at startup defers opening until a tick
  sees a usable frame. AppKit handles placement and dismissal. The private
  callback copies display data and queues actions on the same Rust worker
  as Windows. See [DEC-20261229-208197](../decisions/DEC-20261229-208197-native-mac-popover.md).
  The tray quits when it launches an MSI update. The Mac app bundle opens
  the release page for updates.

## Sources

- [AppKit entry point](../../crates/tokengauge-tray/mac/Tray.swift), [SwiftUI controls](../../crates/tokengauge-tray/mac/Panel.swift), [Rust bridge and tests](../../crates/tokengauge-tray/src/gui/mac.rs) and [placement check](../../tests/macos/TrayCheck.swift)

- `crates/tokengauge-waybar/src/{main,render,snapshot,daemon,table}.rs`, [`crates/tokengauge-core/src/term.rs`](../../crates/tokengauge-core/src/term.rs)
- `crates/tokengauge-tui/src/{app,ui,history_view,sync_view,refresh}.rs`
- [`crates/tokengauge-tray/src/main.rs`](../../crates/tokengauge-tray/src/main.rs) (`overview_line`, `meter_row`, `meter_values_clear_the_track_even_at_zero`, `overview_reveals_usage_without_moving_the_reset`, `long_overview_names_keep_the_reset_and_percentage_in_bounds`)
- `plasma/org.tokengauge.plasmoid/contents/ui/{main,Service,FullRep,CompactRep,ConfigGeneral}.qml`
- `gnome/tokengauge@arzaroth.github.io/{extension,panel,widgets,prefs,util}.ts`
- [Omarchy panel](../../omarchy/arzaroth.tokengauge/Panel.qml), [usage](../../omarchy/arzaroth.tokengauge/Usage.qml), [manifest](../../omarchy/arzaroth.tokengauge/manifest.json) and [panel tests](../../tests/qml/views/omarchy.qml)
- [`crates/tokengauge-core/src/launch.rs`](../../crates/tokengauge-core/src/launch.rs), [`crates/tokengauge-core/src/project.rs`](../../crates/tokengauge-core/src/project.rs) (frontend declarations), [`scripts/build.sh`](../../scripts/build.sh)
