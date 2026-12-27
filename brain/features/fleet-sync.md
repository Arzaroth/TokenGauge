# Fleet sync

One set of figures across every machine you code on: the cost, token and burn
rows cover the whole fleet, with a TOKENS BY DEVICE section showing where the
spend came from, and each limit's history is filled in by whichever machine
was watching ([window-history.md](window-history.md)). No service, no account: each machine writes one encrypted
object only it ever writes, into a folder your sync tool handles or an
S3-compatible bucket. Mechanism: [../architecture/sync.md](../architecture/sync.md);
decisions [DEC-0001](../decisions/DEC-0001-fleet-sync-shape.md) and [DEC-0002](../decisions/DEC-0002-symmetric-fleet-key.md).

## Setup is built once

Settings panes are the highest-drift surface and this one handles S3 keys and a
fleet key, so setup is not reimplemented per desktop:

1. **Core commands**: `--sync-init` (generate and print the key), `--sync-join -`
   (key or fleet bundle from stdin; an argument lands in shell history and
   `/proc/<pid>/cmdline`), `--sync-export` (the bundle another machine joins
   with, [../architecture/sync.md](../architecture/sync.md#fleet-bundle)),
   `--sync-s3-credentials -` (S3 keys into a private file),
   `--sync-force`, `--sync-status [--json]`, `--sync-test` (probe round trip),
   `--sync-forget <device>`, `--sync-adopt <device>` (fold a reinstalled
   machine's old entry into this one, see
   [../architecture/sync.md](../architecture/sync.md#adopting-a-reinstalled-machine)).
2. **The TUI sync screen** (`S`, `sync_view.rs`): `e` enable, `d` folder, `x`
   switch to S3, `g` generate, `j` join, `t` test, live device list. The TUI is
   exempt from layout parity, so it hosts the multi-step flow.
3. **`tokengauge --sync-setup`** opens that screen in a terminal
   (`launch::tui_command_with`). Each desktop frontend's "Set up sync" button
   (Plasma settings, GNOME header, `y` in Omarchy settings, the tray menu) spawns
   it. The button is chrome, so it can land one frontend at a time.

Setup asks whether `~/.claude/projects` is itself synced; if so, turn that provider
off in `[sync.providers]` (hazard 1 in the architecture doc).

## Status is content

What a user reads comes from `panel.rs`, so every surface shows the fleet number
with no frontend code:

- Cost and token sections show fleet totals for the providers that sync, session
  cost and burn rate included (the 5h window is the active credential's, the same
  on every machine signed into it). A fleet whose machines are signed into
  different credentials of one provider is the case this gets wrong: these rows
  are per provider. Spend is split by login only where remuda recorded who spent
  it ([DEC-0006](../decisions/DEC-0006-spend-is-attributed-from-what-remuda-recorded.md)),
  which each bucket carries through sync and `--usage-json` reports.
- `tokens_by_device` shows each device’s month-to-date total as a bar.
  The suffix shows cost except for the Local provider. Remote devices also
  show the age of their last publication. Devices with incomplete coverage
  show `partial` in place of any age, including on the current machine.
  If any device has cache reads, the value shows total tokens followed by
  tokens excluding reads. The tooltip also gives the exact cache count.
  The section appears as soon as sync is on, even with one device.
- **Error-first**: the COST section ends with a `Sync` row (device count, a
  headline badge, the detail as suffix and tooltip, from `SyncNote`) that leads
  with a transport failure, an unreadable peer (foreign `key_id`, future schema)
  or a stale peer as `warn` / `critical`, because a total that is quietly too low
  is worse than one visibly missing. A transcript directory or file that exists
  but cannot be read is reported there too, and that read is merged into this
  device's record rather than replacing it
  ([../architecture/sync.md](../architecture/sync.md#the-fleet-store-is-the-durable-record)). A device has partial coverage when
  its `coversFromHour` falls after the start of the period.
- A transport failure never blanks totals; it ages them: `warn` past three pull
  intervals, `critical` past 24 hours. Session and burn rows get their own `warn`
  when a contributing device is stale, but keep it in, so the number does not
  jump when a laptop wakes.
- The `sync` object on `--json` (enabled, transport, per-device id, label,
  hostname, last update, partial, last error) backs `--sync-status`.

## Recovering background history

Upgrade every receiver before its first pull of OpenBot usage. An older
receiver loses the background flag when caching the buckets. Loading that
store after an upgrade cannot infer which calls came from the export.
[Sync](../../crates/tokengauge-core/src/sync/run.rs) skips unchanged objects
and `--sync-adopt` uses the saved slice without pulling first.

1. Before adoption or replay, back up the
   [fleet store](../../crates/tokengauge-core/src/sync/store.rs) on every
   affected receiver and upgrade each one.
2. Have the source publish fresh marked history starting at or before
   **00:00 UTC on the earliest affected date**. A receiver can hold a
   compacted day at noon UTC. A publication starting at 18:00 on that
   date leaves the noon bucket and adds the evening call a second time.
   Allow for the moving cutoff when increasing `retention_days` under
   `[sync]`. Publications default to 35 days. The source keeps up to 400
   days and may have less. A wider publication shares more history for
   every enabled provider.
3. Keep the whole interval available until **every affected receiver**
   has pulled and verified the repair, including any that were offline.
   Each new publication replaces the previous object. On each receiver,
   check the source's background buckets in `tokengauge-fleet.json` for
   `bg: true` and compare the source's Codex totals per affected UTC day
   against its own store. A marked bucket alone cannot rule out a duplicate.
   Only then restore normal retention. Adopt only after the source retires.
   Avoid `--sync-forget` for recovery because it deletes the source object.
4. If the source cannot supply the covered data, keep the devices separate.
   If adoption already happened, preserve the current store and recover
   from a known-good backup before replaying overlapping exports. An
   upgrade alone cannot separate an already merged total.

See `compacted_openbot_history_needs_a_full_day_on_each_receiver`,
`a_fresh_openbot_publication_repairs_an_older_receivers_cache` and
`adopted_openbot_history_is_replaced_on_restore` in
[fleet.rs](../../crates/tokengauge-core/src/sync/fleet.rs).

## Who takes part

Claude, Codex, Kimi, Grok, Antigravity, Mistral and Local have native transcript readers.
For Antigravity, set `antigravity = false` under `[sync.providers]` to exclude
the CLI's usage ([override and test](../../crates/tokengauge-core/src/sync/config.rs),
`antigravity_can_be_left_out_of_sync`).
Enabling Local includes its buckets in fleet sync by default. To keep them on the
current machine, set `local = false` under `[sync.providers]` before enabling
Local. Published data omits the whole-day fingerprint on dates that include
excluded providers. Other providers lack per-call events for sync.

## Sources

- [`crates/tokengauge-core/src/sync/report.rs`](../../crates/tokengauge-core/src/sync/report.rs), [`crates/tokengauge-core/src/panel.rs`](../../crates/tokengauge-core/src/panel.rs) (`device_rows`, the Sync row and the `local_usage_keeps_sync_failures_and_device_qualifications_without_spend` and `device_cache_reads_do_not_change_totals_or_freshness` tests)
- [`crates/tokengauge-core/src/sync/run.rs`](../../crates/tokengauge-core/src/sync/run.rs) (`refresh`, `gaps_error`), [`crates/tokengauge-core/src/cost/mod.rs`](../../crates/tokengauge-core/src/cost/mod.rs) (`TranscriptRead`)
- [`crates/tokengauge-waybar/src/sync_cli.rs`](../../crates/tokengauge-waybar/src/sync_cli.rs), [`crates/tokengauge-tui/src/sync_view.rs`](../../crates/tokengauge-tui/src/sync_view.rs), [`crates/tokengauge-core/src/launch.rs`](../../crates/tokengauge-core/src/launch.rs)
- [`crates/tokengauge-core/src/sync/config.rs`](../../crates/tokengauge-core/src/sync/config.rs) (`[sync]`, `[sync.providers]`, `[sync.dir]`, `[sync.s3]`)
