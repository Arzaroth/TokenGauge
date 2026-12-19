# DEC-20261218-c42d0b The TUI draws the spec in its own layout

**Kind** Rule

**Status** active

**Who** The upstream project created the TUI. The maintainer split it into modules and made it draw the panel spec (#17).

**When** 2026-08-23

**What** The TUI is exempt from layout parity only: it keeps its sidebar, gauges, bar chart and keybindings, but every string comes from the panel spec. Fetches run on a worker thread so the screen stays responsive.

**Why** A terminal has room for a layout the desktop panels do not, but wording drifted whenever the TUI kept its own copies of tones, labels and formatters.

**Where** `crates/tokengauge-tui/src/ui.rs#draw` `crates/tokengauge-tui/src/app.rs#App` `crates/tokengauge-tui/src/refresh.rs#spawn_refresh`

**Tests** `crates/tokengauge-tui/src/ui.rs#idle_footer_and_help_fit_eighty_by_thirty` `crates/tokengauge-tui/src/ui.rs#the_footer_offers_remuda_only_while_it_serves` `crates/tokengauge-tui/src/ui.rs#overview_needs_two_providers_and_gives_way_to_detail` prove the layout and its spec-driven content.

**Evidence** Upstream commit 05c1b92 (2026-01-17) created the TUI. f3e1ef6 (2026-05-26) split it into `app.rs`, `ui.rs`, `refresh.rs` and `theme.rs`. 6eba999 (#17, 2026-08-23) made it draw the spec. See [frontends](../architecture/frontends.md).

**Revisit** If the TUI must match the desktop panels' layout.
