# DEC-20261218-fbee46 A past month is rated at its own prices

**Kind** Rule

**Status** active

**Who** The maintainer, on the usage history branch.

**When** 2026-09-01

**What** History rates each month at the prices in effect then. The archive carries only prices a vendor moved, merged field by field over the current table; a field the archive fills in keeps today's value.

**Why** Rating a year against today's table restates a past month every time LiteLLM moves a number (`xai/grok-4` lost 6x of its output cost and `xai/grok-code-fast-1` gained 5x). Most of what moves is a missing field being filled in rather than a vendor changing anything (`claude-sonnet-4-5` carried no 1h cache-write price for its first year), and there today's entry is the better answer for a past month too.

**Where** `crates/tokengauge-core/src/cost/price-archive.json` `crates/tokengauge-core/src/cost/pricing.rs#PriceArchive` `crates/tokengauge-core/src/cost/pricing.rs#PriceOverride` `scripts/make-prices.py`

**Tests** `crates/tokengauge-core/src/cost/pricing.rs#the_vendored_archive_never_restates_a_current_price` proves the archive holds only moved prices.

**Evidence** Bullet under "Cost and history" in the retired register. Introduced in 6ffbc89 (2026-09-01) "rate a past month at the prices that were in effect", whose message records the measurements. `scripts/make-prices.py` builds the archive from LiteLLM's git history. See [spend history](../features/spend-history.md).

**Revisit** If a vendor publishes dated price history that can replace the archive.
