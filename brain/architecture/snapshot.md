# Snapshot, staleness and the daemon

The one state file every frontend renders from, the single decision about when
to fetch, and how a change reaches a frontend. The regression rules with their
incidents are in `GUIDE.md` ("Snapshot, staleness, and how a change reaches a
frontend").

## The snapshot and its siblings

The snapshot lives at `$XDG_STATE_HOME/tokengauge/tokengauge-usage.json`
(`cache_file`; `%LOCALAPPDATA%\TokenGauge\...` on Windows). It is state, not
cache: it holds the only record of past days' tokens and costs. Every other
state file is derived from its **parent** (`statefiles.rs`), so pointing
`cache_file` elsewhere moves the whole set and a test gets a directory of its
own:

| File | What |
| --- | --- |
| `tokengauge.sock` | the daemon socket (Unix) |
| `tokengauge-revision` | bumped on every write; what frontends watch |
| `tokengauge-refreshing` | the refresh sentinel (a fetch is in flight) |
| `tokengauge-codex-401.json` | [Live Codex OAuth rejections](credentials.md#live-codex-usage-rejections) for Remuda, private to this machine |
| `tokengauge-codex-401.lock` | Serializes evidence updates and counts resets across writers |
| `tokengauge-codex-401.reset` | Private v1 flag for a pending reset, kept idle after consumption |
| `tokengauge-holds.json` | the accounts a 429 said to leave alone and until when ([credentials.md](credentials.md)), private to this machine |
| `tokengauge-notify-state.json` | which notification thresholds already fired |
| `tokengauge-window-plans.json` | private replay source for [plan backfill and rollback](../features/window-history.md#plan-history), read on snapshot writes |
| `tokengauge-window-history.lock` | Serializes window history updates and fleet view rebuilds |
| `tokengauge-window-history.json` | each window's trail since it opened ([../features/window-history.md](../features/window-history.md)); written with the snapshot, without a revision bump |
| `tokengauge-prices.json`, `tokengauge-prices-missed.json` | the fetched price table and the unpriced set ([cost.md](cost.md)) |
| `tokengauge-fleet.json`, `tokengauge-fleet.lock`, `tokengauge-backfilled`, `tokengauge-backfill-retry` | the fleet store, its writer lock, the backfill marker, and when a backfill whose read had gaps may run again ([sync.md](sync.md)) |
| `tokengauge-device-id`, `tokengauge-sync-key` | device identity and fleet key |
| `tokengauge-update.json` (`update_status_path`) | the cached update check ([distribution.md](distribution.md)) |
| `tokengauge-waybar-state.json` | the selected provider and waybar scroll state (keeps its old name) |

`CACHE_SCHEMA_VERSION` is 2 (payloads name their credential). It is written and
never checked on read.

The live Codex fetch replaces its evidence atomically (0600 on Unix).
The writer invalidates the record if the token or [login file metadata](credentials.md#live-codex-usage-rejections)
differ across the replacement. A switch back with identical values can go
undetected. File metadata stays in memory.
The file stays outside the snapshot, revision notifications, logs, renderers
and fleet sync. Failure to publish leaves the usage result unchanged.
An empty evidence file means the writer invalidated a record it could
not delete. Readers treat it as missing. On Unix the writer can also revoke
read access to an undeletable 0400 record. The next publication creates
fresh evidence with mode 0600.
If the configured snapshot name matches any of the three reserved names,
ignoring ASCII case, the fetch skips rejection tracking to protect the snapshot.
The first writer creates the reset file only if absent. An unrelated file at that
path stays untouched, even when the writer times out again.

## `cache_is_stale()` is the single fetch-or-serve decision

A snapshot is stale when it is:

- missing, or older than `refresh_secs` (default 600);
- written before a provider enabled now was switched on (`CacheMeta.providers`);
- reporting a window that has **reset since the write** (compared against the
  write, not against now alone, or a provider reporting a past instant would
  refetch on every render);
- older than a credential-store change: a credential added, removed or renamed
  against `CacheMeta.credentials`, or a switch in remuda's `.last-switch.json`
  later than `credentialsAtMs` (see [credentials.md](credentials.md)).

`retain_enabled()` handles the other direction, filtering a disabled provider out
of an otherwise fresh snapshot. `apply_stale_fallback` serves the last good
payload when a fetch fails, marked `stale` with `stale_reason`. A 429 is the
exception: figures under thirty minutes old stay current through it
(`RATE_LIMIT_GRACE_MINUTES`). An account with no plan is the other: its error
(`provider::no_plan`) stays, and the figures of the plan that lapsed are not
served. Nor are another known account's: the live login's
`credential.accountDigest` rides on its payloads and its error (a stored
credential's on its own payload and error), and a cached
payload whose digest differs from the error's is no fallback, so a key swapped
for one that fails shows its error. A provider whose live login is an env var or a file
(`StoreReader.live_is_cheap`) reads it even with no store for this; Claude,
Cursor and Copilot do not (keychain prompt, `gh` spawn). When either side has
no digest (those three with no store, or a snapshot written before the field),
the fallback is taken as before and may be another account's figures.

Opening a panel is the one other reason to fetch: `--panel-opened` (the tray's
`Action::PanelOpened`) refreshes when `panel_open_wants_fetch` finds the snapshot
at least `PANEL_OPEN_FETCH_AFTER` (five minutes) old. It sits beside
`cache_is_stale`, not inside it, so a render never fetches for this reason.

## How a change reaches a frontend

Every write goes through `write_cache_full`: atomic write, then rewrite
`tokengauge-revision`. Frontends watch it (Quickshell `FileView`, GNOME
`Gio.FileMonitor`, and `--wait-change` long-polling for Plasma, whose toolkit has
no watcher) and re-run `--json`. Their poll timers stay: with no daemon, a poll
is what ages the snapshot out and triggers the next fetch.

If the [window history update](../decisions/DEC-20261221-246543-window-history-writers.md)
fails, `write_cache_full` still saves the current quota snapshot and bumps
the revision when possible. It returns the history error to the caller.
On a failed replacement, `window_history::apply_saved_pace` uses the last
saved local trail for the same account and window. With no match it
estimates pace from the current figure alone and keeps any opening the
payload already carried. It discards the derived fleet view when possible.

**Rendering is not fetching.** Reset countdowns are measured when `panel.rs`
builds the row, so every frontend re-renders on a short cycle while visible
(Omarchy, Plasma, GNOME re-run `--json` every 30s; TUI and tray rebuild every
15s; the daemon renders each socket request fresh). None of that asks a provider
anything.

A window whose reset passed **after the payload's `updated_at`** is read as the
empty window that replaced it (0%, no reset time) when rows are built
(`rows::expire_elapsed`), the same predicate as `snapshot::rolled_over`. For the
live login the refetch is seconds away, but a stored credential that is expired
is never asked again and a failing fetch keeps its old payload; without this
their spent figures fed the combined plans header. A reset already past when the
provider reported it keeps its figure.

## The daemon

`tokengauge --daemon` (systemd user unit `scripts/tokengauge-daemon.service`, or
the `org.tokengauge.daemon` LaunchAgent on macOS) is optional: it serves the bar,
the tooltip and `--json` over the socket, runs threshold notifications and the
update check, and reloads config on SIGHUP (`signal_daemon_reload` matches
`tokengauge(-waybar)? --daemon`).

- **Who fetches matters.** `--json` asks the daemon and fetches in-process only
  when there is none, because a frontend's subprocess inherits the compositor's
  environment while the daemon inherits the unit's, and `environment.d` (where an
  S3 credential lives) reaches only the latter.
- The daemon's wait between fetches re-checks `cache_is_stale()` every 15s rather
  than sleeping `refresh_secs`, so a mid-cycle window reset is noticed.
- **Setters.** `--set-provider` fetches before it returns, so a chained
  `--set-provider && --json` sees the new provider. `--set-panel` and
  `--set-primary` wait (two seconds at most) for the daemon to move the revision
  after its SIGHUP reload, or a switch reads back its old state.
- Dev trap: a freshly built binary run with no flags or `--json` proxies to the
  **installed** daemon. Point `--config` at a config whose `cache_file` lives
  elsewhere to exercise new panel code.

## Planned deadlines

A matching payload carries optional `plannedResets` alongside unchanged
provider usage. The writer attaches the list after recording history.
A plan change or a deadline crossed since fetch start makes the snapshot
stale. If the deadline passes during a fetch, the daemon checks again
on its next tick. It verifies the snapshot came from the current fetch
cycle before doing so, so a failed write cannot cause repeated retries.
The render path checks real expiry first. [Pace](../features/pace.md#planned-resets)
uses plans on a private copy.

## Sources

- [Planned deadline comparison and tests](../../crates/tokengauge-core/src/planned.rs)

- [Private Codex evidence](../../crates/tokengauge-core/src/codex/rejection.rs) and [publication tests](../../crates/tokengauge-core/src/codex/rejection_tests.rs)
- [`crates/tokengauge-core/src/snapshot.rs`](../../crates/tokengauge-core/src/snapshot.rs) (`cache_is_stale`, `write_cache_full`, `retain_enabled`, `CacheMeta`, `CACHE_SCHEMA_VERSION`)
- [`crates/tokengauge-core/src/statefiles.rs`](../../crates/tokengauge-core/src/statefiles.rs), [`crates/tokengauge-core/src/config.rs`](../../crates/tokengauge-core/src/config.rs)
- [`crates/tokengauge-core/src/fetch.rs`](../../crates/tokengauge-core/src/fetch.rs) (`fetch_all_providers`, `apply_stale_fallback`)
- [`crates/tokengauge-core/src/rows.rs`](../../crates/tokengauge-core/src/rows.rs) (`expire_elapsed`)
- [`crates/tokengauge-waybar/src/daemon.rs`](../../crates/tokengauge-waybar/src/daemon.rs), [`crates/tokengauge-waybar/src/snapshot.rs`](../../crates/tokengauge-waybar/src/snapshot.rs), [`crates/tokengauge-waybar/src/main.rs`](../../crates/tokengauge-waybar/src/main.rs)
- [`crates/tokengauge-core/tests/state_files.rs`](../../crates/tokengauge-core/tests/state_files.rs)
