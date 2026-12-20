# DEC-20261220-4e5b07 Show device totals with and without cache reads

**Kind** Rule

**Status** active

**Who** The maintainer requested a cache breakdown. Codex chose paired device values and exact counts in the tooltip.

**When** 2026-12-20

**What** Derive cache reads from the same buckets as the total. Show total and total less cache reads in Device when any device has reads. Retain the original value for legacy snapshots without a split. Keep bars, ordering, price and freshness based on the original totals. On 2026-12-20 Codex moved values below narrow terminal bars to keep the partial warning and peer age visible.

**Why** OpenBot subtracts cache reads for display. Comparing the second number avoids mistaking cached context for new tokens. A section note and row values reach frontends without hover.

**Where** `crates/tokengauge-tui/src/ui.rs#bar_rows` `crates/tokengauge-core/src/sync/fleet.rs#device_totals` `crates/tokengauge-core/src/panel.rs#device_rows` `crates/tokengauge-core/src/i18n.rs#FRENCH`

**Tests** `crates/tokengauge-tui/src/ui.rs#device_totals_keep_their_coverage_in_narrow_panes` `crates/tokengauge-core/src/panel.rs#device_cache_reads_do_not_change_totals_or_freshness` `crates/tokengauge-core/src/sync/fleet.rs#device_cache_reads_follow_the_same_filters_as_tokens` `crates/tokengauge-waybar/src/table.rs` `crates/tokengauge-waybar/tests/fixtures/snapshot.json` `tests/qml/fixtures/panel.json` `tests/gnome/extension.test.mjs`

**Evidence** [OpenBot token metric](https://github.com/openbot-hub/openbot/blob/v0.92.0/packages/contracts/src/ipc-agent-analytics.ts#L50-L52) and the maintainer's comparison.

**Revisit** If additional token categories or a separate breakdown view become necessary.
