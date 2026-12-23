# DEC-20261223-10750a The bar falls back to the third window, then an extra one

**Kind** Rule

**Status** active

**Who** Agent default, found while testing Mistral with the maintainer's free account.

**When** 2026-12-23

**What** The bar shows the configured window, then the other of session and weekly, then the third window, then the fullest extra window. Each is used only when everything before it is absent.

**Why** A free Mistral plan has a monthly allowance and nothing shorter, so its bar was blank while its panel showed a gauge. A plan with only the API allowance has just an extra window. Preferring the fullest window instead would change what the bar means for every plan that has a session or a week.

**Where** `crates/tokengauge-core/src/panel.rs#bar_percent`

**Tests** `crates/tokengauge-core/src/panel.rs#the_bar_shows_a_later_window_only_when_no_earlier_one_is_there` `crates/tokengauge-core/src/panel.rs#highest_usage_compares_the_configured_window_and_preserves_a_real_zero`

**Evidence** A live answer on 2026-12-23 whose only Vibe window was `month`: the row's `bar.percent` was null, and 0 with the fallback.

**Revisit** If the bar gains a setting for the monthly window.
