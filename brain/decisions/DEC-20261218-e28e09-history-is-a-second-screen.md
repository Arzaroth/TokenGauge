# DEC-20261218-e28e09 History is a second screen

**Kind** Rule

**Status** active

**Who** The maintainer, on the usage history branch.

**When** 2026-09-01

**What** Spend history is drawn on its own screen, not as a panel section.

**Why** A year of bars does not belong above the limit gauges.

**Where** `crates/tokengauge-core/src/history.rs#HistoryPanel` `crates/tokengauge-core/src/history.rs#history_panel` `crates/tokengauge-tui/src/history_view.rs#HistoryView` `crates/tokengauge-waybar/src/export.rs`

**Tests** `crates/tokengauge-core/src/panel.rs#every_frontend_with_a_second_screen_draws_the_history_series` checks every frontend's source. `crates/tokengauge-core/src/history.rs` tests the series.

**Evidence** Bullet under "Cost and history" in the retired register, first written in 473d7f8 (2026-09-01). The core series arrived in 6212086 the same day. See [spend history](../features/spend-history.md).

**Revisit** If a compact history summary earns a place in the panel.
