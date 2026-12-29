# Spend history

The panel answers "what have I spent today, this week, this month". History
answers "and before that": 30 days, 90 days or 12 months as a chart, on a
**second screen** behind a toggle, because a year of bars does not belong above
the limit gauges. Rules not to regress: `GUIDE.md` ("History is a second
screen, and the store is not sync's").

For [Local](local-usage.md), `history::build_series` scales each bar by its
token count. The panel displays `HistorySeries.token_summary` with total
tokens and the mean per completed step. `HistoryPanel.notes` identifies
the unit for all three ranges.

## The data was already there

The fleet store ([../architecture/sync.md](../architecture/sync.md)) keeps token
buckets for `STORE_RETENTION_DAYS` (400) and is the only record of a day once a
CLI rotates its transcript away. It used to be built only with `[sync] enabled`,
so a machine syncing with nobody had no past. It is now maintained on every fetch
(the gate is in `fetch.rs::native_costs`); sync gates only the cycle. History is a
rendering feature over that data, plus a backfill.

## Two granularities

Buckets stay hourly for `HOURLY_RETENTION_DAYS` (35), then roll up to one per UTC
day, provider and model (`Granularity::Day`): an hourly year is most of a
megabyte rewritten on every fetch. Two `const _: () = assert!(...)` bounds hold it:

- **Wider than the widest re-read** (31 days): `upsert_local` replaces this
  device's buckets from the window start on, so a rolled-up bucket inside that
  window would be landed beside, not replaced, and count twice.
- **No narrower than `WIRE_RETENTION_DAYS`**, so a contribution never carries a
  granularity no peer has seen.

A day bucket sits at **midday UTC**: at midnight `Hour::date_at` would read it as
the previous date for every reader west of the meridian. Offsets beyond +12 still
shift.

## A past month is rated at a past month's prices

History is stored as tokens, so money is a rating decision at render time. Rating
a year at today's prices lets a past month restate itself whenever LiteLLM moves
a number (`xai/grok-4` lost 6x of its output cost, `xai/grok-code-fast-1` gained
5x).

Most of what moves in that table is a missing field being filled in, not a vendor
change: `claude-sonnet-4-5` had no 1h cache-write price for its first year, so it
undercounted by about a quarter under a cache-heavy mix. For those, today's entry
is the better answer for the past too. So the **price archive**
(`cost/price-archive.json`) carries overrides only for prices a vendor really
moved, and a model it omits keeps today's price.

Enforced **field by field**: `PriceOverride` is sparse and merges onto today's
entry. A whole-entry override zeroed every field the old table lacked (the first
archive was missing `cache_read_input_token_cost` from 124 model-months).
`pricing::tests::the_vendored_archive_never_restates_a_current_price` guards it.
`scripts/make-prices.py` builds it from LiteLLM's git history (13 months, ~670
overrides, ~90 KiB), vendored rather than fetched. Months after the vendoring
release are rated at today's prices; `--doctor` says how far back it reaches.
The archive carries no long-context tiers: history is rated per hourly bucket,
which is never one request, so a tier is nothing it could apply
([../architecture/cost.md](../architecture/cost.md#pricing)).

## Backfill

A normal fetch covers the current month and the last seven days.
`cost::read_history` reaches back through the store's retention period.
`sync::backfill` saves this history on the first fetch and writes
`tokengauge-backfilled` even if it finds no events. The marker records
`cloud`, `local`, `mistral` and `antigravity` coverage separately (`statefiles::LATER_READERS`).
Antigravity coverage records the absence of the transcript root or a
fingerprint of its canonical path. When the root appears or changes, the next
eligible fetch backfills it. A marker from before root tracking also needs
one fresh read. Legacy timestamps cover cloud readers only. Enabling a missing group triggers
one more deep read.

When a transcript exists but cannot be read, `TranscriptRead.gaps` records it.
The store merges the available data and defers the next attempt for an hour
(`tokengauge-backfill-retry`), so the backfill completes once the tree reads
whole. Every fetch's re-read with a gap is merged into the record the same way
rather than replacing it
([../architecture/sync.md](../architecture/sync.md#the-fleet-store-is-the-durable-record)).
`--backfill` forces it again, e.g. after restoring transcripts. It replaces each
provider only from the oldest event its transcripts still hold, so the days
before that (rotated away, or adopted with `--sync-adopt`) survive, and a floor
inside a rolled-up day moves to the next.

## What the screens draw

`history::history_panel` resolves **every range at once**, each with finished
strings, a fraction per step and a tone, so switching range is a rebind. Each
frontend draws with its own primitive: ratatui `BarChart` (TUI, `H`), QML
`Canvas` (Plasma, Omarchy `.`), `St.DrawingArea` with Cairo (GNOME), egui
painting (Windows) and SwiftUI rectangles (macOS). The chart is the only part a frontend decides.

- A quiet step is a zero, not a missing bar.
- The step in progress is marked `partial` (dim tone, reduced alpha).
- The average excludes the partial step, as `CostInfo::avg_daily_cost` excludes
  today.
- **Waybar has no history screen, on purpose**: its tooltip cannot have a second
  screen; left-click opens the TUI.
  `every_frontend_with_a_second_screen_draws_the_history_series` records it.

`tokengauge --export [csv|json] [--since YYYY-MM-DD]` writes one row per day,
provider, model and device, through the same walk the chart uses.

`tokengauge --usage-json [--since YYYY-MM-DD]` is the record for remuda's usage
page (`FleetStore::usage_export`): one versioned document
(`inferfolio::usage::export`, which remuda parses with the same types) with a
row per local day, provider, model, login and source, summed across devices,
the sessions begun, and each rate priced at its month's prices
(`ModelPrice::cost_by_type`, the same arithmetic as `cost`). An unpriced
model's cost is `null`, a gap like `--export`'s empty cell. remuda runs it and
draws what it says, so the page and the panel never price a token two ways
([DEC-0006](../decisions/DEC-0006-spend-is-attributed-from-what-remuda-recorded.md)).

`--by-hour` splits each row by the stretch the store kept instead: an hour, or
the UTC day of a bucket past hourly retention, with `from` and `until` in ms
(the row's `date` stays the day export's: the local day of an hour at today's
offset, the UTC date of a rolled-up day). remuda's Value view asks for it, to
split a day's spend at the hour a weekly window reset; the hour (or rolled-up
day) the reset falls inside is still split by the clock.

The document's `devices` list when each device in the store last reported
(`DeviceSlice::updated_at_ms`), oldest first and with no id or label: this
machine's last read of its own transcripts, a peer's `writtenAtMs`. What a
device spent since is not in the rows, so remuda matches spend to quota
readings only up to the stalest device it still counts on. It is a last
report, not a promise: a peer publishes only when its data changes, so an
idle one looks as old as its last change, a read with gaps still stamps
now, and a peer's time is by its own clock.

## Hazards

1. **The store is the only copy.** A lost `tokengauge-fleet.json` is a year that
   will not come back; `--doctor` reports its size and reach.
2. **Zeros are ambiguous**: nothing spent, or no transcript survives. `covers`
   reports the read window rather than the oldest bucket.
3. **Retro-pricing is partial**: a change before the archive begins is rated at
   today's price; a field LiteLLM never filled is zero for every month.
4. **A fleet history mixes bases**: peer buckets are rated with this machine's
   archive, the reason dollars never cross the wire.

## Non-goals

Per-project history (needs a project key on every `UsageEvent`), editing or
annotating the past, budgets and forecasts, exports beyond the raw rows.

## Sources

- [Antigravity history](../../crates/tokengauge-core/src/history.rs) uses token heights and totals for a range with missing prices (`unpriced_antigravity_history_uses_token_heights`). [Backfill markers](../../crates/tokengauge-core/src/statefiles.rs) include Antigravity separately (`backfill_tracks_each_reader_group`, `antigravity_backfill_tracks_the_last_available_root`).

- [`crates/tokengauge-core/src/history.rs`](../../crates/tokengauge-core/src/history.rs) (`history_panel`, `covers`)
- [`crates/tokengauge-core/src/sync/fleet.rs`](../../crates/tokengauge-core/src/sync/fleet.rs) (retention constants, rollup, `upsert_local`), [`crates/tokengauge-core/src/sync/hour.rs`](../../crates/tokengauge-core/src/sync/hour.rs), [`crates/tokengauge-core/src/sync/run.rs`](../../crates/tokengauge-core/src/sync/run.rs) (`backfill`)
- [`crates/tokengauge-core/src/cost/mod.rs`](../../crates/tokengauge-core/src/cost/mod.rs) (`read_history`, `TranscriptRead`), [`crates/tokengauge-core/src/cost/pricing.rs`](../../crates/tokengauge-core/src/cost/pricing.rs), [`crates/tokengauge-core/src/cost/price-archive.json`](../../crates/tokengauge-core/src/cost/price-archive.json), [`scripts/make-prices.py`](../../scripts/make-prices.py)
- [`crates/tokengauge-tui/src/history_view.rs`](../../crates/tokengauge-tui/src/history_view.rs), [`crates/tokengauge-tray/src/main.rs`](../../crates/tokengauge-tray/src/main.rs) (`draw_history_chart`), [`crates/tokengauge-waybar/src/export.rs`](../../crates/tokengauge-waybar/src/export.rs)
