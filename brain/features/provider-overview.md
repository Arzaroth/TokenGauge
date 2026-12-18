# Provider overview

With two or more providers, Overview shows each active login's limits, reset
times and [pace](pace.md). A balance or status fills in for missing limits.
Hover reveals exact percentages and the star. Critical usage stays visible.
Only pinning changes the bar preference. With no pin or a disabled favorite,
the bar follows the highest usage for the configured window. If no rows
remain, Plasma clears the disabled provider's icon and title. Waybar opens
the enabled favorite's dashboard or session even before its first reading,
and Omarchy's bar shortcuts open its dashboard and status pages from the
provider catalog. Disabling a provider in the tray drops its reading at once,
and a cache read from before the save cannot bring it back.

In desktop Details and History, previous and next arrows wrap between
rows. A single row needs no arrows. The tray paints the new provider in the
frame its arrow is clicked.

Open Details for [other accounts](several-plans.md),
costs and tokens. A single provider always opens in Details.

New configs set `[panel] overview = true`. An absent key keeps Details.
The desktop panels switch from the current snapshot while the preference
saves. The TUI uses `o` to toggle and Enter to open the selected provider.
The CLI accepts `--set-panel overview=true` or `overview=false`.

Details groups the last seven days and the current month's models and
devices into tabs. The selected ID stays in the frontend. A provider with
one breakdown displays it directly. Waybar shows all available breakdowns
together in Details. See the [panel spec](../architecture/panel-spec.md)
and [session launch](session-launch.md).

## Sources

- [`crates/tokengauge-core/src/panel.rs`](../../crates/tokengauge-core/src/panel.rs), [`crates/tokengauge-core/src/config.rs`](../../crates/tokengauge-core/src/config.rs)
- [`crates/tokengauge-waybar/src/render.rs`](../../crates/tokengauge-waybar/src/render.rs), [`crates/tokengauge-tui/src/app.rs`](../../crates/tokengauge-tui/src/app.rs)
- [`tests/gnome/extension.test.mjs`](../../tests/gnome/extension.test.mjs), [`tests/qml/omarchy.qml`](../../tests/qml/omarchy.qml), [`tests/qml/plasma.qml`](../../tests/qml/plasma.qml)
- [Waybar actions](../../crates/tokengauge-waybar/tests/e2e.rs), [Plasma panel](../../plasma/org.tokengauge.plasmoid/contents/ui/main.qml) and [panel tests](../../tests/qml/views/plasma.qml)
