# DEC-20261218-322e53 Waybar has no history screen and no remuda button

**Kind** Rule

**Status** active

**Who** The maintainer, on the usage history branch.

**When** 2026-09-01

**What** Waybar draws no history screen and no remuda button. Its tooltip is the panel, and left-click opens the TUI.

**Why** Waybar's tooltip is a hover surface, so it cannot hold a second screen or a button.

**Where** `crates/tokengauge-waybar/src/render.rs#render_output` `crates/tokengauge-core/src/panel.rs#bar_tooltip`

**Tests** `crates/tokengauge-core/src/panel.rs#every_frontend_with_a_second_screen_draws_the_history_series` lists the frontends with a second screen and leaves Waybar out.

**Evidence** Bullet under "Panel and frontends" in the retired register, first written in 473d7f8 (2026-09-01). See [spend history](../features/spend-history.md).

**Revisit** If Waybar gains interactive popups.
