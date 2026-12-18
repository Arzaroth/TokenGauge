# DEC-20261218-840e9e Costs are read from transcripts, ccusage is the cross-check

**Kind** Rule

**Status** active

**Who** The maintainer, in #19.

**When** 2026-08-24

**What** TokenGauge reads token usage from the CLIs' own transcripts and rates it against LiteLLM's price table, cached beside the snapshot, with a slice vendored in `prices.json` for a cold or offline machine. ccusage remains a fallback and the cross-check: token counts must equal ccusage's on the same files, and `--doctor` fails past 1% token drift. Money and days are not compared.

**Why** Shelling out to ccusage four times per refresh made Node or Bun a dependency of a figure computable from files already on disk. Token counts come from the files, so two readings must agree exactly; money depends on each side's price table and days on the reader's timezone, so neither is compared. The drift check catches a transcript format change instead of letting a figure quietly stop growing.

**Where** `crates/tokengauge-core/src/cost/mod.rs#fetch_native` `crates/tokengauge-core/src/cost/mod.rs#UsageEvent` `crates/tokengauge-core/src/cost/mod.rs#dedup_key` `crates/tokengauge-core/src/ccusage.rs#fetch_ccusage_costs` `crates/tokengauge-core/src/fetch.rs#diagnose_costs` `crates/tokengauge-core/src/fetch.rs#worst_token_drift` `crates/tokengauge-core/src/cost/pricing.rs#PriceTable.vendored` `crates/tokengauge-core/src/cost/prices.json` `scripts/make-cost-fixture.py`

**Tests** `crates/tokengauge-core/tests/cost_fixture.rs` compares the readers with `crates/tokengauge-core/tests/fixtures/cost-golden.json`, ccusage's verdict on `crates/tokengauge-core/tests/fixtures/cost-home/**`, a fake home of real transcripts reduced to billed fields. `crates/tokengauge-core/src/cost/pricing.rs#a_corrupt_cache_falls_back_to_the_vendored_table` proves the offline fallback.

**Evidence** Bullet under "Cost and history" in the retired register. Native reading arrived in 262d007, whose message gives the reasons and an eight-month comparison with identical token counts, and the ccusage fixture in 6663be9 (#19, 2026-08-24). See [cost](../architecture/cost.md).

**Revisit** When a supported CLI stops writing transcripts, or ccusage stops being maintained.
