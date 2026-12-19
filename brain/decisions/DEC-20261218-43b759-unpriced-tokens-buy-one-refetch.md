# DEC-20261218-43b759 Unpriced tokens buy one out-of-window price refetch

**Kind** Rule

**Status** active

**Who** The maintainer, in #32.

**When** 2026-09-01

**What** Tokens for a model the price table lacks trigger one price-table refetch outside the normal window. The set that asked is recorded, so it asks only once.

**Why** A model upstream never carries could otherwise force a download on every fetch.

**Where** `crates/tokengauge-core/src/cost/pricing.rs#refetch_for_unpriced`

**Tests** `crates/tokengauge-core/src/cost/pricing.rs#an_unpriced_set_is_only_asked_about_once` `crates/tokengauge-core/src/cost/mod.rs#an_unpriced_model_is_reported_rather_than_billed_at_zero` prove it.

**Evidence** Bullet under "Cost and history" in the retired register. Introduced in 0ed45c4 (#32, 2026-09-01).

**Revisit** If the upstream price source changes its update cadence.
