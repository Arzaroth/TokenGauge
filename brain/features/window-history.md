# Window history

How full each window has been since it opened, kept so a pace can follow how
fast a window has been filling lately rather than assume it filled evenly
([pace.md](pace.md)). remuda reads it too, to draw a window's trail
([DEC-0007](../decisions/DEC-0007-window-history-is-kept-beside-the-snapshot.md)).

## The trail

`tokengauge-window-history.json`, beside the snapshot (`history_path`), holds
one trail per provider, credential and window: `primary`, `secondary`,
`tertiary`, or an extra window's id (its title when it has none). A trail is
the window's current instance only. Each holds `windowMinutes`, the latest
`resetsAt`, `samples`, `[ms, percent]` pairs oldest first, and the
credential's `accountDigest` when it has one: a name re-captured for another
account starts its own trail.

- **Recorded on every snapshot write**: `write_cache_full` hands the payloads to
  `window_history::record` before serialising them, so the daemon, the TUI, the
  tray and `--refresh` all record without knowing it.
- **When each figure was first and last seen.** A new figure adds a sample, and
  the same figure seen again moves its last-seen sample forward, so a run of
  one figure is two samples at most. A trail only rises, so the figure held
  between two equal samples; between two that differ it moved at some point
  nobody saw, a gap the machine was off for included. A sample is
  timed by the payload's `updated_at` (never later than the write), not the
  write: a stored credential's
  figures are carried between its own fetches, and a carried figure is not a
  new sample. A stale payload adds nothing, and neither does a reading older
  than the trail's last sample, which an overlapping fetch can deliver late.
- **A trail ends when its window resets**: when its reset has passed, when
  the figure went down, which only a reset does (a banked one included), or
  when the reading's window opened after the trail's last sample, which is a
  reset that came early and was climbed past before the next fetch. A trail
  that went down with its reset still ahead, its window the same, was refilled
  in place: Claude's banked resets refill a week without moving its reset.
  The new trail records `openedAt`, the last moment the old one was seen, and
  the snapshot's window carries it ([pace.md](pace.md)). Trails
  whose window has reset are dropped, so a credential removed from the store
  leaves nothing behind for long.
- **A closed window leaves a record**: when a window of a day or longer ends,
  early or when due, `closed` gains its `provider`, `credential`, `window`,
  `windowMinutes`, `openedAt` (the trail's, else a whole window before its
  reset), `refilled: true` for an in-place refill, the `resetsAt` it was
  due at, `used`, the last
  figure seen, `seenAt`, when it was seen, and `samples`, the trail up to
  then, with the `accountDigest` when there was one. A record is kept a year
  after its reset, its `samples` eight weeks: enough for remuda to learn
  which hours of a usual week spend a login, not a year of them rewritten at
  every fetch. The same window closed on two machines keeps both their
  samples. A trail that ends
  because its name now holds another account leaves none: its week did not
  close. Five-hour windows
  leave none: they close five times a day, and nothing reads them once closed.
- At most 2000 samples per trail; a whole percent that only rises makes about
  two hundred.
- A file that is there but cannot be read is left alone rather than written
  over; one that does not parse starts afresh.
- Writing it does not bump `tokengauge-revision`: it changes nothing a frontend
  draws until the snapshot does.
- **With fleet sync on, other machines fill in a view of it.** This file holds
  only what this machine saw, and is all it publishes. The trails and closed
  windows the fleet published for the same accounts are folded with it into
  `tokengauge-window-fleet.json`, rewritten at every write and every sync
  cycle and removed when there is no fleet or the history cannot be read, so a machine that was off reads
  the samples the others took meanwhile. The burn and the opening are taken
  from the view ([../architecture/sync.md](../architecture/sync.md#window-trails),
  [DEC-0008](../decisions/DEC-0008-window-trails-ride-on-the-fleet-contribution.md)).

## Plan history

Codex and Claude report a plan in `loginMethod`. Each trail and closed
window can carry `plans`, with the first and last observation of each run
of the same name and nominal weight. `at` is the fetch time in Unix
milliseconds. A run's last observation keeps the intermediate timestamps
in `between`. A later backfill or fleet merge can then recover the run
boundaries even if the new evidence falls between two equal readings.
Stale, carried and out-of-order readings cannot change the plan.
A change alone has no effect on the meter or its reset. Old data may
lack this field. The plan observations survive sample expiry.

For a missing plan, put an array of dated observations in
`tokengauge-window-plans.json` beside the snapshot. Each item must match
the provider, account digest, window and reset, and fall between the
opening and last reading. Use only evidence for that account.

For an in-place refill, `openedAt` is the last reading before the drop.
The importer skips the uncertain gap until the first reading after the
drop. Once the samples expire, only evidence at the final reading can
be added to that refill. Scheduled windows can still accept evidence
from the start of the window, including before the first fetch.

```json
[{"provider":"codex","accountDigest":"example","window":"secondary",
  "resetsAt":"2026-10-12T00:00:00Z",
  "plan":{"at":1791162000000,"name":"ChatGPT Plus","weight":1}}]
```

The next snapshot write merges matching observations. Replays are
idempotent. Keep the private input as the recovery source. Current
writers [lock the history](../decisions/DEC-20261221-246543-window-history-writers.md)
before loading peer data and keep the lock through the update. If the
write fails, the current quota stays visible and a detected refill cannot
change the displayed opening until history records it. Older writers can still replace an import and the
next write can replay it. To retire the input, stop all writers,
wait for in-flight refreshes to finish, verify the observations in local
history and archive the input privately. Normal fleet rules apply to
the resulting history.

Before rolling back, stop the daemon and all other writers using this
cache. Back up `tokengauge-window-history.json` and any backfill input
privately. An older writer can drop all plan fields when it rewrites
history. Run the older version with its snapshot in a different directory.
Changing just the snapshot filename shares the same history file.
Keep the older writer disconnected from fleet sync to avoid replacing
this device's shared observations. Switch back to the original directory
after upgrading. See [the decision](../decisions/DEC-20261220-7dacca-window-plan-history.md).

## The burn

At the same write, each window a fresh payload reports with a figure, a
duration and a reset gets `burn`, on the payloads the caller goes on to draw as
well as in the snapshot. A stale payload gets none, nor does a reading taken
before its window opened or exactly as it opened, which has no time to measure
over, one at or after its reset, or a late reading from an account other than
the one its trail now follows. `burn` holds `perHour`, the percent of the window spent per hour, and `overMinutes`, the stretch it was
measured over. The stretch is the last seventh of the window, an hour at least:
the last hour of five, the last day of a week, or since the window opened
when that is sooner: its `openedAt` when it was refilled in place. The figure
at the stretch's start is read off the trail: held between two equal samples,
on a straight line between two that differ. A week left at 0% for three days
then climbing is measured over its last day, not from its opening.

A window is empty when it opens, so its opening counts as a sample every
trail has. With no history at all the line runs from there to the reading, so
the burn is the window's average since it opened, the rate the pace always
assumed. `perHour` is not rounded.

When a [usage promotion](usage-promotions.md) began or ended within the stretch,
`perHour` is what the same work burns at the rate in force at the reading.

## Sources

- [`crates/tokengauge-core/src/window_history.rs`](../../crates/tokengauge-core/src/window_history.rs) (`record`, `Trail`, `burn`, `fold`, `SharedWindows`, `plans_follow_fresh_readings_and_resets`, `backfill_matches_account_and_window_once`, `refill_backfills_start_at_the_first_confirmed_reading`, `a_corrected_deadline_cannot_turn_a_refill_into_a_scheduled_window`, `late_plan_evidence_restores_the_original_run_boundaries`, `fleet_plans_preserve_interleaved_readings_in_either_order`)
- [`crates/tokengauge-core/src/snapshot.rs`](../../crates/tokengauge-core/src/snapshot.rs) (`write_cache_full`)
- [`crates/tokengauge-core/src/payload.rs`](../../crates/tokengauge-core/src/payload.rs) (`UsageWindow.burn`, `Burn`)
