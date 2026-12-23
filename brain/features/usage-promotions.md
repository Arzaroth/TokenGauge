# Usage promotions

A provider sometimes counts usage at another rate for a while. Claude's Holiday
2026 offer counts it half towards the five-hour and weekly limits, Fable
included where the plan covers it, from 2026-12-21 19:00 UTC to 2027-01-04
00:00 UTC. `PROMOTIONS` holds such offers with their instants and rate.

- **The figure is left alone.** The provider's percent already moves at the
  offer's rate, so the usage shown and the ALL PLANS total need nothing. Costs
  come from tokens and API prices, which an offer does not touch.
- **A line across one end is not straight.** The same work fills the window at
  another speed on the other side. [The pace](pace.md) weighs every stretch of
  the window by its rate (`Meter`), for the projection, the run-out and the
  even rate alike. A week at 30%, burning 0.4% an hour with 72 hours of a half
  rate offer left and 48 after it, ends near 97%, not 78%.
- **`burn.perHour` is percent per hour at the rate in force when it was read.**
  A rise recorded on the other side of an end is rescaled to it
  ([window-history.md](window-history.md)). The recorded samples stay as the
  provider reported them.
- **Eligibility is assumed for every Claude plan but Free.** Nothing read
  reports the offer. Usage-based Enterprise and accounts opened after the cutoff are left out by
  Anthropic and cannot be told apart here. `usage_promotions = false` under
  `[panel]`, or `--set-panel usage_promotions=false`, turns the adjustment off,
  also if an offer ends early. The burn follows at the next fetch.
- A unit test reads no offer from the table, or its result would change with
  the date. It passes a `Meter` of its own.

## Past offers

Kept for reading older figures. None is in the table: window history starts on
2026-11-02 ([DEC-0007](../decisions/DEC-0007-window-history-is-kept-beside-the-snapshot.md)),
its first weeks opening in late October, and every offer below had ended by then.

| Offer | When | What changed | Evidence |
| --- | --- | --- | --- |
| Claude holiday 2025 | 2025-12-25 to 12-31, hours unconfirmed | Limits doubled on Pro and Max | Press only |
| Claude March 2026 | From 2026-03-13, to 03-27 or 03-28 | Up to double outside weekdays 8:00 to 14:00 Eastern, on Free, Pro, Max and Team. Whether the weekly limit was spared is disputed | Press only, the official page is gone |
| Claude Code weekly | 2026-05-13 to 09-13 23:59 Pacific | Weekly limit 50% higher in Claude Code, 5-hour unchanged. 25% higher than before from 09-14, for good | [Official](https://support.claude.com/en/articles/15910845-claude-code-may-august-2026-weekly-limits-promotion) |
| Codex Pro | Extended 2026-04-09, to 05-31, start unconfirmed | Usage limits doubled on the $200 plan | Press only |

Two changes that are not offers: Claude Code's five-hour limits doubled for good
on [2026-05-06](https://www.anthropic.com/news/higher-limits-spacex), and the
[Fable 5.2 launch](https://support.claude.com/en/articles/17506494-claude-fable-5-2-launch-offers)
gave resets, which are [banked resets](banked-resets.md).

## Sources

- [`crates/tokengauge-core/src/promotions.rs`](../../crates/tokengauge-core/src/promotions.rs) (`PROMOTIONS`, `Meter`)
- [`crates/tokengauge-core/src/pace.rs`](../../crates/tokengauge-core/src/pace.rs) (`UsagePace::metered`)
- [`crates/tokengauge-core/src/window_history.rs`](../../crates/tokengauge-core/src/window_history.rs) (`burn`)
- [Holiday 2026 usage promotion](https://support.claude.com/en/articles/19096155-holiday-2026-usage-promotion)
