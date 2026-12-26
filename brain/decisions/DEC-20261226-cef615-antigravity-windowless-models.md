# DEC-20261226-cef615 Antigravity windowless models

**Kind** Rule

**Status** active

**Who** The user reported the repeated rows. Claude chose the two families and the highest usage as the figure.

**When** 2026-12-26

**What** An Antigravity bucket is a session or weekly window only when it says so. One that names neither goes into a row for its model family, Gemini or Claude/GPT, with no window length, or into a row named after its group when the family is unknown. Extra rows are unique by title, and the bucket closest to its cap supplies the row's figure and reset. At equal usage the later reset is kept, and any reset beats none.

**Why** A Google account without a plan gets one "All Models" group with a bucket per model and effort. Each was taken for a 5-hour session, so the panel listed 32 rows with the same title and id. Google describes these buckets as whichever cap of the model's pool is closest to being reached, so calling one a session is a guess.

**Where** `crates/tokengauge-core/src/antigravity.rs#extra_title` `crates/tokengauge-core/src/antigravity.rs#to_payload`

**Tests** `crates/tokengauge-core/src/antigravity.rs#models_listed_without_a_window_make_one_row_per_family` `crates/tokengauge-core/src/antigravity.rs#equally_spent_models_keep_the_later_reset_in_any_order` `crates/tokengauge-core/src/antigravity.rs#without_a_gemini_group_the_plan_has_no_gauges`

**Evidence** Google's answer for a real account without a plan or project on 2026-12-26: 32 buckets, each with an id, a display name and a remaining fraction, and no window or reset. See [providers](../features/providers.md).

**Revisit** If Google names the window or the pool of these buckets. Gemini Pro and Gemini Flash have separate pools, and the names do not say which one a model draws on.
