# DEC-20261224-22389a A model LiteLLM lacks is priced by hand

**Kind** Rule

**Status** active

**Who** Agent default, in #140. The user asked for Grok 4.7 Fast to have a cost and did not choose the method.

**When** 2026-12-24

**What** A model a CLI bills and LiteLLM does not list gets a hand-written entry in `prices.json`, under the vendor's key. Its rates must reproduce a cost the vendor itself reported. The cost a transcript records is not read.

**Why** LiteLLM has no `grok-4.7-build-fast`, so its tokens were rated at $0.00. Grok writes a cost beside each turn, but the fleet store and history keep token counts only and rate them from the table, so a cost read from the transcript would show on one machine's current figures and nowhere else. A table entry reaches all of them. A download and a cached table are both topped up from the vendored one, so an upgrade prices the model at once, offline included. `make-prices.py` keeps entries upstream lacks, so the entry holds until LiteLLM lists the name under any vendor key.

**Where** `crates/tokengauge-core/src/cost/prices.json` `crates/tokengauge-core/src/cost/pricing.rs#PriceTable.or_vendored` `crates/tokengauge-core/src/cost/pricing.rs#load_with_source` `scripts/make-prices.py`

**Tests** `crates/tokengauge-core/src/cost/pricing.rs#groks_fast_model_costs_what_grok_records` rates one recorded turn at the cost Grok gave it. `crates/tokengauge-core/src/cost/pricing.rs#a_cached_table_gains_the_prices_an_upgrade_vendors` covers a table cached before the upgrade.

**Evidence** Three requests on a paid account on 2026-12-24, one from the Grok CLI's transcript and two from its API. $4 in, $1 cached and $12 out per million tokens match the reported cost of each exactly. See [cost](../architecture/cost.md).

**Revisit** If the fleet store starts keeping recorded costs, or hand-written entries become frequent.
