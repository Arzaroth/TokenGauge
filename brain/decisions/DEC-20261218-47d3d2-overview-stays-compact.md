# DEC-20261218-47d3d2 Overview stays compact on every surface

**Kind** Rule

**Status** active

**Who** The maintainer, in #113.

**When** 2026-12-14

**What** Overview shows each active login's limits, reset times and pace on every surface. Breakdowns stay in Details. Waybar has no clickable tabs, so its Details tooltip stacks all breakdowns.

**Why** Waybar users can inspect every breakdown without changing the purpose of Overview.

**Where** `crates/tokengauge-core/src/panel.rs#overview` `crates/tokengauge-core/src/panel.rs#bar_tooltip` `crates/tokengauge-waybar/src/render.rs#render_output`

**Tests** `crates/tokengauge-core/src/panel.rs#overview_keeps_the_active_limits_and_stale_state_without_spend` `crates/tokengauge-waybar/tests/e2e.rs#waybar_overview_keeps_the_pin_and_compares_both_providers` prove the compact view and the Waybar pin.

**Evidence** Bullet under "Panel and frontends" in the retired register, added in 8f84a66 on the provider overview branch (#113, 2026-12-14). See [provider overview](../features/provider-overview.md).

**Revisit** If Waybar gains clickable tooltip content.
