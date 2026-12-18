# DEC-20261218-242de5 Tokens, never dollars, cross machines

**Kind** Rule

**Status** active

**Who** The maintainer, with the fleet sync feature. The commit is co-authored by Claude.

**When** 2026-08-25

**What** Only token counts cross machines. Each reader rates fleet usage with its own price table, and a fleet history is rated with this machine's price archive.

**Why** Money is tokens times the reader's price table. A peer's stale price table would otherwise poison the fleet total, and one day would cost two amounts on two machines. The cost fixture follows the same rule: compare token counts, never days or money.

**Where** `crates/tokengauge-core/src/sync/contribution.rs#Bucket` `crates/tokengauge-core/src/sync/fleet.rs#FleetStore.device_totals` `crates/tokengauge-core/src/history.rs#history_panel`

**Tests** `crates/tokengauge-core/src/sync/fleet.rs#an_unpriced_model_exports_no_money_rather_than_none_spent` proves money is derived at the reader. `crates/tokengauge-core/tests/fleet_sync.rs#a_provider_this_build_cannot_rate_is_reported_not_swallowed` proves an unrated peer provider is reported.

**Evidence** Bullet under "Other sync decisions" in the retired register. The fleet sync commit f2c66d7 (2026-08-25) states that tokens rather than dollars cross so a stale price table on one machine cannot skew the fleet total. See [spend history](../features/spend-history.md).

**Revisit** If vendors start billing in a form that token counts and a price table cannot reproduce.
