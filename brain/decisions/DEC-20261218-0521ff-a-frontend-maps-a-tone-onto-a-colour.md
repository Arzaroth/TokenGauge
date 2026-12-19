# DEC-20261218-0521ff A frontend maps a tone, never a number, onto a colour

**Kind** Rule

**Status** active

**Who** The maintainer, on the fleet sync branch.

**When** 2026-08-26

**What** `Tone` in the panel decides which tier a value falls in, and the theme decides what a tier looks like. Frontends and the TUI colour by tone through the core palette, never by their own thresholds.

**Why** Keeping the two apart is what stopped five copies of the 50/80 boundaries from drifting.

**Where** `crates/tokengauge-core/src/theme.rs#Theme` `crates/tokengauge-core/src/theme.rs#color_for_tone` `crates/tokengauge-core/src/theme.rs#resolve` `crates/tokengauge-tui/src/theme.rs#tone_color`

**Tests** `crates/tokengauge-core/src/theme.rs#the_gauge_tiers_come_from_one_threshold_table` `crates/tokengauge-core/src/theme.rs#every_tone_maps_onto_a_distinct_colour` prove it.

**Evidence** The module documentation states the reason. 96b9ca5 (2026-08-26) "one table says where 50 and 80 fall" made the split, and 65dcd77 the same day moved the palette into `theme.rs`. `Tone` arrived with the panel spec in 6eba999 (#17, 2026-08-23).

**Revisit** If a frontend needs a colour the tone tiers cannot express.
