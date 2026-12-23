# DEC-20261222-c95703 Usage promotions in the pace

**Kind** Rule

**Status** active

**Who** The maintainer asked for the pace to allow for the Holiday 2026 offer and for similar past events to be backfilled. Claude chose the table, the rate in force as the meaning of `perHour`, the eligibility default, the setting, and keeping past offers in the brain only.

**When** 2026-12-22

**What** Dated offers live in one table in core. The pace weighs each stretch of a window by the rate in force, for the projection, the run-out and the even rate. `burn.perHour` is percent per hour at the rate in force at the reading. The reported percent and the recorded samples are never rescaled. Every Claude plan but Free is assumed eligible, and `[panel] usage_promotions = false` turns the adjustment off. Offers that ended before window history began are documented and not coded.

**Why** The provider already counts at the offer's rate, so rescaling a figure would count it twice. Only a line drawn across an end of the offer is wrong. Keeping `perHour` at the current rate leaves its meaning unchanged for remuda. No recorded window overlaps a past offer, so coding one would change nothing.

**Where** `crates/tokengauge-core/src/promotions.rs#PROMOTIONS` `crates/tokengauge-core/src/promotions.rs#Meter` `crates/tokengauge-core/src/pace.rs#UsagePace.metered` `crates/tokengauge-core/src/window_history.rs#burn` `crates/tokengauge-core/src/config.rs#PanelConfig` `crates/tokengauge-core/src/rows.rs#window_pace` `crates/tokengauge-core/src/lib.rs` `crates/tokengauge-waybar/src/main.rs`

**Tests** `crates/tokengauge-core/src/promotions.rs#the_holiday_offer_runs_between_its_published_instants` `crates/tokengauge-core/src/pace.rs#work_left_after_an_offer_fills_the_window_at_the_full_rate` `crates/tokengauge-core/src/pace.rs#steady_work_is_on_track_across_the_end_of_an_offer` `crates/tokengauge-core/src/window_history.rs#a_burn_measured_across_the_end_of_an_offer_is_at_the_rate_in_force`

**Evidence** [Holiday 2026 usage promotion](https://support.claude.com/en/articles/19096155-holiday-2026-usage-promotion), read on 2026-12-22. Past offers and their evidence are in [usage promotions](../features/usage-promotions.md).

**Revisit** If the usage endpoint reports an offer, Anthropic ends this one early, or an offer applies to some windows only.
