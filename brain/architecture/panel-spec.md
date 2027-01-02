# Panel spec

The abstraction that keeps six frontends in agreement: the whole panel is
resolved once, in `crates/tokengauge-core/src/panel.rs`, and every frontend only
draws it. The parity rule this serves is the first hard rule in `GUIDE.md`
("Frontend parity"); the per-frontend side is [frontends.md](frontends.md).

## Overview

`panel::overview` produces each row's `overview` array. Each `OverviewLine`
carries a label, value, tone, optional fill fraction and pace marker, and a
compact reset. A meter's `tooltip` includes the full reset, the tick's even
pace percentage and the projected usage or time to exhaustion when known.
The tick tracks elapsed time in the window. The active login supplies limits. A stale snapshot, unusable
login, prepaid balance or lack of limits can produce a message line. Details
keeps the full `panel` array, including other logins.

`[panel] overview` selects the compact view when at least two rows are
available. The initial config template sets it to true. A missing key means
false for compatibility. Switching views persists the choice via the same
config writer as `--set-panel overview=true` or `overview=false`.

## Bar selection

`panel::bar_percent` prefers the configured window and falls back to the
other window only when the preferred reading is absent, then to the third one
and last to the fullest extra window, so a plan with only a monthly allowance
still has a figure. Zero counts.
`highest_provider` identifies the first row with the greatest percentage.
A pin takes priority, even for Local or an enabled provider with an error.
The pin is a provider id. Each row's `provider` is its display label, which
differs for opencode (`opencode Go`), so frontends match and send `rows[].id`.
A pin saved as a label by an earlier version loads as its id.
Disabling the pinned provider restores automatic selection. Browsing rows
changes only the panel selection. Use `errors[].display` for the formatted
message and keep `message` for older clients.

## What it produces

`panel_spec(&ProviderRow, &PanelConfig)` returns an ordered `Vec<Section>`, each
carrying a `SectionKind` and rows whose display strings, fractions, tones and
tooltips are already computed. Rust frontends (waybar, TUI, tray) call it
directly; QML and JS frontends read it off the `panel` field of each row in
`tokengauge --json`.

| `SectionKind` | Shape |
| ------------- | ----- |
| `Meters` | label + value on one line, full-width bar under it, then `footnote` and the tinted `badge`. The limit gauges and the combined header. |
| `Bars` | one line per row with the share bar filling the row behind the text. Tokens by day, model, device and app. |
| `Rows` | label, value, tinted `badge`, dim `suffix`, no bar. The cost figures, the status lines. |

Canonical sections, in order (`panel::SECTION_IDS`), each dropped when it has no
data: `status`, `plans`, `limits`, `cost`, `tokens_by_day`, `tokens_by_model`,
`tokens_by_device`, `tokens_by_app`. The App tab sums each client's monthly
routes. Its row tooltip lists alias, model, tokens and available prices.
[Waybar](../../crates/tokengauge-waybar/src/render.rs) and the
[TUI](../../crates/tokengauge-tui/src/ui.rs) render bars without row tooltips.
A missing price suppresses that application's dollar total. See [application_rows and
its panel tests](../../crates/tokengauge-core/src/panel.rs).

`panel::token_tabs` derives a row's `token_tabs` from the sections present.
With at least two breakdowns, each tab carries a section ID in `value`, a
localized `label` and a `heading` naming the time range. Otherwise the list
is empty. Interactive panels remember the selected ID locally and show the
first available tab if that ID is absent. All sections stay in `panel` for
static renderers and older clients.

- A section may carry a `note`: a dim line under its title that wraps, drawn
  by every frontend (`every_panel_frontend_draws_the_section_note`). Something
  long that qualifies a whole section goes there rather than into the title,
  which stays short: today, a credential's banked resets
  ([../features/banked-resets.md](../features/banked-resets.md)).
- `plans` (the combined header) and a repeated `limits` exist only for a provider
  with several credentials; repeated sections share an id and differ in
  `Section.group`. See [../features/several-plans.md](../features/several-plans.md).
- `status` is how a stale row says why: the fetch error `apply_stale_fallback`
  drops rides on the payload as `stale_reason` and renders as a section, because
  a bare `stale` chip reads the same for a network blip and a credential expired
  for weeks.
- `tokens_by_device` appears only for a fleet-merged provider; presence is the
  indicator. When any device has cache reads, a section note labels the
  paired values (total / excluding cache reads). Missing splits use a dash.
  The tooltip gives exact counts and the bar still scales to the total.
  The suffix carries the partial warning or remote age. In narrow panes
  the TUI puts the values and suffix below the bar.
  See [../features/fleet-sync.md](../features/fleet-sync.md).
- Rows the spec drops: a window the provider does not report (`used: None`) and a
  `placeholder: true` extra window.

Adding a section is a `panel.rs`-only change. Adding a **kind** touches all six
frontends, and `panel::tests::every_panel_frontend_handles_every_section_kind`
greps each frontend's source as the backstop no compiler gives (the kind is a
Rust enum, a QML string and a TypeScript union).

## Tone

`Tone` is a semantic tier (`good` / `warn` / `critical` / `dim` / `normal`), not
a colour. Each frontend maps it onto its own palette; the Omarchy widget
collapses `good`/`warn` onto the bar foreground because omarchy themes carry
only a foreground and an urgent colour. Pace and trend tones are
`Tone::for_pace` / `Tone::for_trend`, resolved here and nowhere else.

## Content that looks like chrome

Chrome (header, update banner, provider selector, settings pane, input hints) is
per-frontend. Three things that sit in chrome are content and resolve here:

- **Refresh hint** - `panel::refresh_hint` turns `updated_iso` into the sentence
  every refresh control says on hover, carried as `refresh_hint` per row and
  asserted by `every_frontend_says_when_it_last_refreshed`. Resolved per render,
  because the age keeps moving; the instant is the payload's, never the
  process's.
- **Bar icon hover** - `panel::bar_tooltip`: every limit window with its tier
  (active group first, then the combined figures), then today's spend. Built off
  `panel_spec`, so it can never name a window the panel does not draw. Asserted
  by `every_frontend_with_a_bar_icon_says_the_same_thing_on_hover` (Plasma, GNOME,
  Quickshell, tray; waybar's tooltip already is the panel, the TUI has no icon).
- **`[panel]` options** - `active_credential_only`, `plans_total`, `split_bars`
  are read by `panel_spec` and `bar_tooltip`, never by a frontend. Split bars ride
  on `PanelRow.segments`; pixel frontends draw `Segment.width`, waybar and the TUI
  draw cells through `panel::segment_cells`. Guarded by
  `every_panel_frontend_draws_split_bars` and
  `every_settings_pane_offers_the_panel_options`.

Rendering is not fetching: a reset countdown is measured against the clock when
the row is built, so every frontend re-renders on a short cycle independent of
`refresh_secs` (see [snapshot.md](snapshot.md)).

## Renderer checks

The [shared walkthrough](testing.md#shared-renderer-walkthrough) compares
actual views with the same recorded panel. The tray has two renderers.
Check the SwiftUI view and egui independently. In both, a `bars` row draws
the share behind a single line of text. Overview includes provider identity,
including the [TUI glyph](../../crates/tokengauge-tui/src/ui.rs).
See [DEC-20261229-2d3c44](../decisions/DEC-20261229-2d3c44-renderer-parity.md).

## The source-grepping guards

`panel::tests` reads frontend sources (the GNOME `.ts`, not build output) to
enforce what no type system can:

| Test | Enforces |
| --- | --- |
| `every_panel_frontend_handles_every_section_kind` | every kind drawn everywhere |
| `every_frontend_says_when_it_last_refreshed` | `refresh_hint` used |
| `every_frontend_with_a_bar_icon_says_the_same_thing_on_hover` | `bar_tooltip` used |
| `every_panel_frontend_draws_split_bars` | segments drawn (matches the drawing call) |
| `every_panel_frontend_draws_the_section_note` | `Section.note` drawn under the title |
| `every_settings_pane_offers_the_panel_options` | `--set-panel` options offered |
| `every_settings_pane_names_providers_as_the_core_does` | provider switches named from `provider_catalog` |
| `every_frontend_with_a_second_screen_draws_the_history_series` | history drawn (not waybar) |
| `every_frontend_with_a_header_offers_remuda_while_it_serves` | remuda button (TUI, GNOME, Plasma, Omarchy) |

The strings the spec resolves are in the user's language: see
[../features/i18n.md](../features/i18n.md). A frontend keys off a section's `id`, never
its title, which is what makes that safe.

## Planned countdowns

Each reset instant carries its window's [forecast status](../features/pace.md#planned-resets).
Overview shows planned and pending labels in both the compact countdown
and tooltip, even without a stored login. Other windows keep their
ordinary countdown. The [terminal overview](../../crates/tokengauge-tui/src/ui.rs)
reserves space for the label before sizing the bar, including at 80
columns. The panel wire shape stays the same.

## Sources

- [Antigravity panel](../../crates/tokengauge-core/src/panel.rs) keeps the `cost` section ID and uses a TOKENS heading with token totals when `CostInfo.has_unpriced` records a missing price before daily models are grouped. A known zero rate keeps the COST heading. The same choice hides dollar suffixes and preserves device freshness (`unpriced_antigravity_keeps_token_counts_without_dollars`).

- [Planned forecast and overview tests](../../crates/tokengauge-core/src/planned.rs)

- [`crates/tokengauge-core/src/panel.rs`](../../crates/tokengauge-core/src/panel.rs) (`panel_spec`, `SECTION_IDS`, `SectionKind`, `Tone`, `refresh_hint`, `bar_tooltip`, `segment_cells`, `tests`)
- [`crates/tokengauge-core/src/rows.rs`](../../crates/tokengauge-core/src/rows.rs) (`ProviderRow`), [`crates/tokengauge-core/src/fmt.rs`](../../crates/tokengauge-core/src/fmt.rs), [`crates/tokengauge-core/src/theme.rs`](../../crates/tokengauge-core/src/theme.rs)
- [`crates/tokengauge-core/src/config.rs`](../../crates/tokengauge-core/src/config.rs) (`PanelConfig`)
- [`crates/tokengauge-waybar/src/snapshot.rs`](../../crates/tokengauge-waybar/src/snapshot.rs) (`json_snapshot`), [`crates/tokengauge-waybar/src/render.rs`](../../crates/tokengauge-waybar/src/render.rs)
- [`gnome/tokengauge@arzaroth.github.io/panel.ts`](../../gnome/tokengauge@arzaroth.github.io/panel.ts) (the hand-declared `--json` contract)
