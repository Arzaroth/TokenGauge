# DEC-20261229-d8ee04 Keep tray usage values clear of the meter fill

**Kind** Rule

**Status** active

**Who** The maintainer asked for a cleaner interface and pointed to CodexBar. Codex chose the tray palette, spacing, toolbar and meter treatment.

**When** 2026-12-29

**What** Keep the tray actions visible in one compact toolbar. Give the provider and its limits more space. Put the Details value above a full-width track and the reset and pace below it. In Overview, reveal noncritical percentages beside the label while the reset stays at the right. Fit the window to its measured content with a 150-point minimum and the existing 600-point cap. Reposition it against the clicked icon when it resizes. Allocate Overview controls and the reset first. Let plan and window labels wrap in the space left, reserving room for the percentage even while hidden.

**Why** The former value could sit in dark text on a dark unfilled track. Fixed columns crowded long labels, and transient controls were hard to discover. With the two-provider fixture a fixed 600-point window was half empty.

**Where** `crates/tokengauge-tray/src/main.rs#TrayApp` `crates/tokengauge-tray/src/main.rs#overview_line` `crates/tokengauge-tray/src/main.rs#meter_row`

**Tests** `crates/tokengauge-tray/src/main.rs#long_overview_names_keep_the_reset_and_percentage_in_bounds` `crates/tokengauge-tray/src/main.rs#flyout_fits_short_views_and_caps_long_ones` `crates/tokengauge-tray/src/main.rs#meter_values_clear_the_track_even_at_zero` `crates/tokengauge-tray/src/main.rs#overview_reveals_usage_without_moving_the_reset`

**Evidence** A [review of PR 151](https://github.com/Arzaroth/TokenGauge/pull/151#issuecomment-8200275674) prompted an offscreen render with long labels. Before the fix a long plan pushed the launch control out of the flyout and a long window name hid the reset. The maintainer's 2026-12-29 report and [CodexBar's usage windows](https://codexbar.app/). The [panel contract](../architecture/panel-spec.md) supplies the content. [DEC-20261218-050af7](DEC-20261218-050af7-bar-selection.md) governs percentage visibility.

**Revisit** If additional toolbar actions or new quota formats need more room.
