# Fleet sync (architecture)

How tokens and money spent on every machine reach one panel: the fleet store,
the contribution document, the envelope, the transports and the cycle. The user
view (setup, the by-device section, what crosses the wire) is
[../features/fleet-sync.md](../features/fleet-sync.md); the decisions are
[DEC-0001](../decisions/DEC-0001-fleet-sync-shape.md) and [DEC-0002](../decisions/DEC-0002-symmetric-fleet-key.md).

Status: built. `crates/tokengauge-core/src/sync/` holds the model, the envelope,
the transports and the cycle; `panel.rs` renders it; the TUI's sync screen sets
it up.

## Only costs are per-machine

| Data | Where it comes from | Scope |
| ---- | ------------------- | ----- |
| Rate windows, `credits`, plan label | the provider's API, for the credential | **already fleet-wide** |
| Cost and tokens (`CostInfo`, `cost/`) | transcripts on the local disk | **per-machine** |

A 5h window at 62% is 62% on every machine, because the provider counts the
credential, not the host. Merging limits would double-count them, so merging
applies to the cost side only and the `limits` section is untouched. What is
per-machine about a window is when it was watched: the contribution carries
each device's window trails so a machine that was off sees what the others
saw meanwhile ([below](#window-trails)), one figure seen twice, never added.

That is why this is not a snapshot sync. `tokengauge-usage.json` holds provider
payloads, error strings and account detail, none of which should leave the
machine. The synced document is purpose-built, carries token counts and nothing
else, so a leak has to be written on purpose rather than inherited.

## The unit is an hourly token bucket

Key `(utc_hour, provider, model, login, source, background, application, alias)`, value a `TokenCounts` (the
five fields of `cost::TokenCounts`, which is `inferfolio::usage::TokenCounts`)
and the sessions begun in it. The login (`l`, an account digest), the session
count (`s`) and the source (`src`, `proxy` for spend only remuda's proxy saw)
are left out when empty, so a bucket without them, from before attribution or
from an older peer, reads, writes and hashes as it always did, and an older
peer that reads one with them keeps its tokens and drops the split
([DEC-0006](../decisions/DEC-0006-spend-is-attributed-from-what-remuda-recorded.md)).

The optional `app` field includes application and selected alias.
Buckets also carry proxy receipts with ID or session-usage digests and
request start and end times. The reader excludes receipt matches before
comparing session prints so a copied session and its published subset agree.
A transcript call with a receipt, session and key has a separate session
print. When two devices publish concurrently, the bare transcript yields
to the receipt and cannot also displace the receipted call. Matching
session prints still break ties by device ID. Proxy-only calls have no
session print. Two copies of a proxy-only call can both count when their
devices have different day fingerprints.
See `concurrent_publications_keep_the_receipted_copy` in the replay tests below.
Daily compaction keeps the receipts with their device's buckets for deep
reads. Removing the peer also removes its evidence. Older peers and missing
evidence can leave duplicates.
See [bucket grouping](../../crates/tokengauge-core/src/sync/contribution.rs)
and [mixed-session replay tests](../../crates/tokengauge-core/src/sync/fleet.rs).

- **Hourly, in UTC, because the reader owns the calendar.** Each machine converts
  a bucket's hour into its own local day, so Paris and Montreal each see a
  "today" that matches their own panel. The hour also keeps the 5h session figure
  and the burn rate computable from peer data. Known limit: sub-hour offsets
  (+05:45, +09:30) misplace at most one hour of tokens across a day boundary.
- **Tokens, never dollars.** Money is tokens times the reader's price table (see
  [cost.md](cost.md)).
- **Granularity is a field.** A bucket carries `g: "hour"`; history rolls buckets
  older than `HOURLY_RETENTION_DAYS` (35) up to `g: "day"` locally (see
  [../features/spend-history.md](../features/spend-history.md)), but day buckets
  are not sent on a regular cycle: the rollup floor sits at or above
  `WIRE_RETENTION_DAYS`. The one exception is an adoption's wide publish (see
  [Adopting a reinstalled machine](#adopting-a-reinstalled-machine)). A
  ccusage-sourced provider has no per-call events, so it cannot produce hour
  buckets and does not sync: its `[sync.providers]` entry is accepted and
  ignored, it grows no `tokens_by_device` section, and `--doctor` names it. A
  degraded day-granularity contribution is the reserved way to let it in
  (tracked in `TODO.md`).
- **A peer bucket becomes a synthetic `UsageEvent`** (`at` = start of the hour,
  `date` = that instant in local time, `one_request: false`, so a bucket is
  never billed at a long-context tier; see [cost.md](cost.md#pricing)).
  `build_report` needs no changes: the peer set is one more reader.

`FleetStore::device_totals` adds the token categories after the provider,
model, date and duplicate filters. `DeviceCost.cacheReadTokens` is optional in
the snapshot for older clients. The fleet wire already carries cache reads.
See [device totals and their tests](../../crates/tokengauge-core/src/sync/fleet.rs)
and [DEC-20261220-4e5b07](../decisions/DEC-20261220-4e5b07-device-cache-reads.md).

## The fleet store is the durable record

A contribution cannot be regenerated from transcripts, because
`cost::window_start` reads back only to the start of the current month. Rebuilt
every cycle it would forget its own history on the first of each month, while
peers kept it.

So the durable thing is the local **fleet store**,
`<cache_file parent>/tokengauge-fleet.json`, keyed by `(device, hour, provider,
model)` and covering every device including this one. Transcripts and peer
contributions are both inputs, which makes self and peer one code path. It is
maintained on every fetch whether or not sync is on (the gate is in
`fetch.rs::native_costs`); sync gates only the cycle.

- A transcript re-read **replaces** self buckets provider by provider, from that
  provider's oldest event in the read window (`FleetStore::upsert_local`), and
  leaves older ones untouched, so a poll never double-counts. The deep re-read
  (`FleetStore::backfill_local`) does the same from its 400-day reach. A floor
  that lands inside a rolled-up day moves to the next day. A day no transcript
  mentions is unknown, not zero, and may hold rotated-away or adopted history,
  so `synthetic_events` counts the local buckets the read does not cover.
  After journal rotation, a local receipt can suppress a transcript only
  while its bucket survives replacement. If the read replaces the bucket,
  the transcript counts again. For a growing Claude stream, `refresh_rotated`
  updates the retained bucket only when one exact receipt and one indexed
  contribution identify the call. It replaces that contribution and preserves
  the route, login and other calls. Repeated or smaller counts have no effect.
  See `journal_rotation_refreshes_only_the_growing_call_on_its_resolved_route`
  and `rotation_requires_one_receipt_and_a_known_previous_amount`
  in [fleet.rs](../../crates/tokengauge-core/src/sync/fleet.rs).
- When Remuda identifies a route after an earlier read, `retire_transcript`
  uses the original bucket, five token counts, session digest and session
  start flag recorded for that call. The local `DeviceSlice.transcripts`
  index covers eligible keyed CLI calls and calls with matching receipt
  IDs. A complete read rebuilds its covered hours. A partial read adds new
  calls and can update an exact match on a retained route.
  The index stays off the wire and expires with the hourly buckets.
  Older stores without the index can identify a lone call from one
  provider-hour key, a matching single-call session print and one matching
  bucket. When the old call is present but its share of a bucket is
  ambiguous, the old total stands and the new route waits for a read
  covering that provider-hour. A partial read can index newer calls beside
  unindexed old ones. Compare the indexed amounts with the bucket total
  before treating an absent key as proof that the call was never stored.
  When the last tokens move, the bucket stays in usage exports if it still
  holds session starts. See `reattribution_preserves_a_zero_token_session_in_the_usage_export`.
  See `a_partial_index_does_not_hide_an_older_call_in_the_same_hour`,
  `ambiguous_legacy_stream_waits_for_a_covering_read`,
  `stream_reattribution_preserves_other_calls_in_the_bucket` and
  `stream_reattribution_index_is_local_and_expires_with_hourly_buckets`
  in [fleet.rs](../../crates/tokengauge-core/src/sync/fleet.rs).
- Codex transcripts and OpenBot exports have independent replacement
  boundaries, keys and session prints. The optional `bg` flag survives
  publication, adoption and daily rollups. A read of just one input cannot replace the
  other. A day partially reconstructed from the two inputs gets no new
  whole-day fingerprint. The [contribution](../../crates/tokengauge-core/src/sync/fleet.rs)
  keeps both under Codex and separates background session prints under
  `codex:bg`. The Codex provider filter covers both. Only marked buckets
  add the flag to the [content hash](../../crates/tokengauge-core/src/sync/contribution.rs).
  Upgrade before the first pull. [Recovery](../features/fleet-sync.md#recovering-background-history)
  requires a fresh publication with `coversFromHour` at or before midnight
  UTC on the earliest affected date. `FleetStore::compact` puts a rolled-up
  day at noon UTC and `FleetStore::absorb` preserves older buckets. Maintain
  that coverage until every affected receiver has pulled and verified it.
  See `compacted_openbot_history_needs_a_full_day_on_each_receiver`.
  See `adopted_openbot_history_is_replaced_on_restore` and
  `openbot_and_rollouts_have_independent_history` in
  [fleet.rs](../../crates/tokengauge-core/src/sync/fleet.rs).
- **One writer at a time.** Every writer loads the whole store and saves it
  back, so `refresh`, `backfill`, `forget` and `adopt` hold
  `tokengauge-fleet.lock` (`store::lock`) from load to save. The lock blocks
  while another writer holds it (the CLI says it is waiting); a filesystem
  that cannot lock at all leaves every writer unlocked alike.
- **A read with gaps is merged, not replacing.** The readers report what they
  could not open from their own walk (`cost::TranscriptRead.gaps`: a directory,
  entry or file that exists and cannot be read; `jsonl_files` and each reader's
  `read_file` push to it), and `sync::refresh` takes them as `gaps`. Skipped,
  such a path reads as nothing in it, and the replace would drop every day only
  it held, which a comparison of totals cannot see once new usage covers for
  it. So a read with any gap replaces nothing: `FleetStore::merge_local` adds
  only the calls the record has not counted. The local slice keeps the
  readers' dedup keys for its own hourly buckets (`DeviceSlice.counted`,
  never published, kept compact because the store is rewritten on every
  fetch) and, per provider, the hour from which that list is complete
  (`counted_from`); a whole read rewrites both with its replace and
  compaction prunes them with the hourly buckets. Keys in a shape the build
  cannot read are dropped with their `counted_from` on load
  (`fleet::StoredSlice`), never failing the store: the index rebuilds, the
  buckets beside it do not. Totals or a larger-of rule
  cannot do this: new usage covers for a missing hour, and distinct usage
  shares an hour with what is missing. Where the keys say nothing (before a
  whole read recorded them, or past the hourly window), a read with gaps only
  fills a day the record holds nothing for, so a retry or a rolled-up day
  cannot double it. A missing hour keeps its record, new usage still lands,
  and the report uses stored buckets for inputs in `SyncOutcome.held`.
  [Refresh](../../crates/tokengauge-core/src/sync/run.rs) and
  [merge_usage](../../crates/tokengauge-core/src/fetch.rs) apply the same
  input filter. Gaps confined to Local or OpenBot hold just those inputs,
  even when both fail together, with one exception. A provider change
  identified by a stored receipt or the original transcript key waits
  for a complete read. With sync on, the report uses stored usage for
  both providers during that interval. Other transcript gaps hold all
  recorded providers and any deferred destination. See
  `partial_reads_keep_one_copy_across_proxy_provider_changes` and `concurrent_local_and_openbot_gaps_leave_ordinary_calls_live`
  in [fleet.rs](../../crates/tokengauge-core/src/sync/fleet.rs). The sync
  status carries the error. `sync::backfill` merges a deep read with gaps the
  same way and leaves its marker off, deferring the next attempt an hour
  (`tokengauge-backfill-retry`, `statefiles::backfill_due`), so a lasting gap
  costs one deep read an hour and the backfill completes once the tree reads
  whole.
- **A call another device counted first is left out where it is read**
  (decision 0009). A session moved or copied between machines (t3cc `send`)
  keeps every call's dedup key, and only the device reading the transcript
  knows each call's tokens, so that device is the one that drops them: its
  buckets never hold a call a peer's buckets count, and every view adds the
  buckets up as they are. Each slice keeps a **session print** per provider,
  hour and session: the call count and an XOR of the folded keys
  (`DeviceSlice.session_prints`, published as `sessionPrints` for the hours a
  contribution carries). Prints are taken from hourly reads and kept as long
  as the buckets: compaction leaves them, the 400-day prune takes them, so a
  deep read of a session moved long after its calls still finds the peer's. `FleetStore::left_out` leaves a session-hour out of a read
  when a peer holds the same print, unless this device's own record holds it
  too and its id is the smaller: the first to publish keeps it, the smaller id
  wins a tie. The caller drops the same calls from what it rates
  (`SyncOutcome.left_out`), and a read with gaps records their keys as counted
  so a retry does not add them. Day digests are taken after, so the whole-day
  fold never drops a day twice. The slice remembers what it left out and for
  whom (`DeviceSlice.left_out`, local, kept as long as the buckets), which
  answers where the peer's prints are gone from the store (a wider republish
  replaces them with only those its contribution carries), so a deep read does
  not count them again. Only with sync on: off, the report is this machine alone.
  A peer the record names that leaves the store (forgotten, adopted, an old
  key) has its calls released (`release_left_out`) and the backfill runs again
  (`statefiles::redo_backfill`), since only a deep read reaches the hours past
  the window; `adopt` first re-points the record to the adopter for the hours
  that move with it. Not caught: a session-hour whose two copies differ (both
  machines carried on in the session within the hour of a `--copy`), a peer on
  an older build (no prints), and an hour this store never received the
  peer's print for (it joined the fleet after those calls left the wire).
  Kimi's session is the directory under the group or
  workspace (every agent of it shares one), Grok's the `sessionId` its turns
  name. For Antigravity the session is the conversation directory prefixed
  with `agy:`. The [provider override](../../crates/tokengauge-core/src/sync/config.rs)
  and its test `antigravity_can_be_left_out_of_sync` cover exclusion.
  [Setup bundles](../../crates/tokengauge-core/src/sync/bundle.rs) preserve that choice.
- Separate file from the snapshot on purpose: the snapshot is rewritten wholesale
  on every fetch; the store must not be.
- **Store retention and wire retention differ.** The store keeps
  `STORE_RETENTION_DAYS` (400) and prunes beyond that; the contribution carries
  `retention_days` (35 by default, `WIRE_RETENTION_DAYS`) because it is
  re-uploaded on every change. A device joining late sees 35 days of everyone
  else's history, which `coversFromHour` reports honestly.
- Read on the **fetch path only**; `--json` serves the snapshot, so the parse is
  per fetch, not per frontend poll.

## The contribution document

One file per device, written only by that device. Single-writer files remove
conflict resolution entirely.

```
<root>/v1/<HMAC-SHA256(sync_key, device_id) as 32 hex>.tgsync
```

The object name is keyed, not the raw machine id, so the storage holder cannot
link an object to a machine or carry a name across fleets. The real device id
travels inside the encrypted body; `--sync-forget` resolves a name locally
because this machine holds the key. Not hidden: **how many machines** (one object
each) and **when you work** (write timing).

Plaintext payload, before compression and encryption:

```json
{
  "schemaVersion": 1,
  "device": { "id": "9f3c...", "hostname": "boreas", "label": "desktop", "os": "linux" },
  "writtenAtMs": 1756123456789,
  "tzOffsetMinutes": 120,
  "coversFromHour": "2026-07-21T00",
  "providers": ["claude", "codex"],
  "buckets": [
    { "h": "2026-08-25T14", "p": "claude", "m": "claude-opus-5", "g": "hour",
      "i": 812, "o": 3122, "cw5": 15300, "cw1h": 0, "cr": 981233 }
  ],
  "days": [ { "d": "2026-08-25", "n": 812, "x": "5a1e9f3c00b47d21" } ],
  "adopted": [ { "id": "dd8008fc...", "atMs": 1792512000000 } ],
  "sessionPrints": { "claude": { "2026-08-25T14": "<12-byte records, base64>" } },
  "windows": {
    "trails": [ { "provider": "claude", "accountDigest": "3b1f...", "window": "secondary",
                  "windowMinutes": 10080, "resetsAt": "2026-11-07T08:00:00Z",
                  "samples": [[1792512000000, 12], [1792515600000, 14]] } ],
    "closed": [ { "provider": "claude", "accountDigest": "3b1f...", "window": "secondary",
                  "windowMinutes": 10080, "openedAt": "...", "resetsAt": "...",
                  "used": 81, "seenAt": "...", "samples": [[1792512000000, 12]] } ]
  }
}
```

- `coversFromHour` is the retention floor: absent buckets before it are *not
  covered*, not zero, which lets the panel mark a total as partial.
- `days[].n` / `days[].x` are an event count and an XOR-fold of `cost::dedup_key`
  values for the day, used only to catch a shared transcript tree (hazard 1).
  The key is a SHA-256 truncation, not `DefaultHasher`, whose output Rust does
  not keep stable across releases.
- `writtenAtMs` drives freshness display and the `devices` of `--usage-json`
  ([spend-history.md](../features/spend-history.md)), never merge order:
  nothing needs ordering.
- `adopted` lists the devices this one took over with `--sync-adopt`, each with
  the instant it did, omitted
  when empty (so the content hash of a device that adopted nothing is
  unchanged). Carried on every contribution, not only the first.
- `sessionPrints` holds, per provider and hour, one 12-byte record per session
  (session id folded to 32 bits, call count, XOR of the calls' folded keys),
  base64 like the counted keys. Omitted when empty, so a device with none
  hashes as before and an older peer, which ignores the field, reads the
  object as it always did. About 25 KB for a heavy month of Claude. Peers
  learn from it what buckets do not say: each hour's call count, the number
  of sessions active in it, and which hours share a session.
- `windows` holds the device's open trails and the windows it closed within
  the wire retention, for the providers taking part, omitted when empty (so
  the content hash of a device with none is unchanged). Only logins with an
  `accountDigest` are shared, and never under their store name. See
  [Window trails](#window-trails).
- Size: a heavy week is about 900 buckets, ~90 KB of JSON; 35 days stays under
  half a megabyte before gzip.

## Envelope and key

```
"TGSYNC1" | alg u8 | comp u8 | key_id [4] | nonce [24] | ciphertext
```

- `alg = 1` is XChaCha20-Poly1305 (`chacha20poly1305`, pure Rust); `comp = 1` is
  gzip.
- `key_id` is the first four bytes of `SHA256("tokengauge.sync.key-id.v1" || key)`,
  so a file under another key is skipped by name, not reported as a corrupt
  decrypt.
- AAD is the header plus the `device_id` from the filename, binding a file to its
  name: an object renamed over another device's is rejected.
- Nonce: 24 random bytes per write; XChaCha's nonce space makes random safe.

The key is 32 random bytes at `<state_dir>/tokengauge-sync-key`, mode 0600 on
Unix only (on Windows it inherits the profile directory's ACL), printed as
`tgsync1<base32>`. `--sync-init` generates it, `--sync-join -` installs it from
stdin, alone or inside a fleet bundle (below). No passphrase, no KDF. What it buys: the storage holder cannot read
counts, model names or hostnames. Not multi-user, no per-device revocation, and
possession of the key is the only authentication (decision 0002).

## Transports

`SyncTransport` (`sync/transport.rs`): `put`, `list` (name, version tag, size),
`get` (`None` = unchanged), `delete`.

- **`dir`** (default): atomic write, `read_dir`, unchanged by mtime and size.
  Covers Syncthing, Dropbox, Nextcloud, iCloud Drive, rclone, a NAS mount; the
  user's tool handles reachability and NAT.
- **`s3`** (`sync/s3.rs`): PUT/GET/LIST over `reqwest::blocking` with SigV4
  signed by hand (about 150 lines, tested against AWS's published vectors).
  Works with S3, R2, B2, MinIO, Garage. `aws-sdk-s3` is rejected: it pulls tokio
  and dozens of crates to sign three verbs. Peers are re-read with
  `If-None-Match`, so an idle poll costs one 304.

One transport is active; fan-out is a non-goal. Config lives under `[sync]`
(`enabled`, `transport`, `label`, `retention_days` 35, `peer_max_age_days` 30),
`[sync.providers]`, `[sync.dir] path`, `[sync.s3]` (`endpoint`, `region`,
`bucket`, `prefix`), parsed in `sync/config.rs`;
S3 credentials come from `[sync.s3]` `access_key_id` / `secret_access_key`, then
`<state_dir>/tokengauge-s3-credentials` (JSON, written 0600 by
`--sync-s3-credentials -` or a join), then `AWS_ACCESS_KEY_ID` /
`AWS_SECRET_ACCESS_KEY`, each field on its own (`s3::resolve_credentials`);
never the snapshot or a log, and `--doctor` redacts them.

## Fleet bundle

`--sync-export` prints a `SyncBundle` (`sync/bundle.rs`, `tokengauge_sync: 1`):
the key, `enabled`, `transport`, `retention_days`, `peer_max_age_days`, the
explicit `[sync.providers]`, `[sync.dir] path` with the home directory as `~/`,
the `[sync.s3]` place, and the S3 keys the transport would sign with when it is
`s3`. Never the device id (two machines would write one object) nor `label`.
`--sync-join -` reads a bundle where it would read a key: it stores the key
first through `store_key`, so a machine in another fleet is refused without
`--sync-force` before anything else is written, then writes those `[sync]`
fields (`config_join_sync`, leaving `label` alone) and the credentials file.
Another `tokengauge_sync` format is refused, naming the side to update.
remuda's `restore` drives it, so each tool writes only its own files.

## When it runs

The daemon owns sync wherever one runs. `--json` asks the daemon over the socket
rather than fetching in its own subprocess, because a credential exported through
`environment.d` reaches the systemd unit and not a panel spawned by the
compositor (see [snapshot.md](snapshot.md)). Without a daemon, the frontend's
subprocess is the only process and syncs itself. Keys in
`tokengauge-s3-credentials` reach it with no setup; keys taken from the AWS
variables must be visible to whatever launches the panel.

Each cycle that rebuilds costs, before `write_cache_full`:

1. Pull peers conditionally and merge them into the store, then fold every
   device a peer's `adopted` names (`settle_adoptions`) and drop the peers
   whose object vanished (`drop_vanished`, below).
2. Bucket local events, leaving out what a peer counted first. Pulling
   first lets a source that dropped a moved session hand it back in the
   same cycle.
3. Publish only if the content hash changed, so an idle machine writes
   nothing. A listing that lacked our own object puts it back here.
4. Save the store. On success, `sync::run::refresh_scoped` rebuilds the
   fleet view under the history lock with the saved peer windows. A
   snapshot writer takes that same lock before reading peers from disk
   (`window_history::record_snapshot`). A writer already holding the
   lock finishes before sync rebuilds the view. A waiting writer sees
   the newly saved store. Neither needs to acquire the store lock while
   holding the history lock.
5. Feed the store into `build_report` as synthetic events beside local ones.

The merged `CostInfo` lands in the snapshot where the local one did, so every
frontend shows the fleet number with no frontend code, and the revision file
carries a peer's new data to watchers by the existing path. `--doctor`'s ccusage
cross-check compares the **local slice** only, since ccusage sees one machine.

Failure is never fatal: a transport error keeps the last merged peer set,
surfaces in `--doctor`, the `sync` object on `--json` and the COST section's
`Sync` row, and the panel renders. The local peer cache means a cold start with
the network down still shows the fleet.

## Adopting a reinstalled machine

A reinstall writes a new `/etc/machine-id`, so the same machine joins the fleet
as a new device and its old entry freezes beside it with the same hostname. The
new device cannot rebuild the old history (`window_start`), so `--sync-forget`
on the old entry would delete days that exist nowhere else. `--sync-adopt
<device>` (`sync::adopt`, decision 0005) keeps one device with all of it:

1. **Resolve** the device like `--sync-forget` (label, hostname, id, or an id
   prefix of six digits or more), refusing this machine and an ambiguous name.
   The two entries share a hostname, so the error lists ids.
2. **Fold** (`FleetStore::adopt`): buckets and day digests strictly before the
   local slice's **oldest bucket** move over; from there the local data is
   authoritative. Not `covers_from`, which records how far a read looked and
   sits 400 days back after a backfill. Buckets at or after the edge, and a
   rolled-up day straddling it, are left out and counted (`Adoption.left_out`).
   The local `covers_from` takes the earlier of the two, and the slice records
   the id and the instant in `adopted`. Granularity is kept; `compact` and
   `prune` are idempotent over the result.
   A peer contribution carries session prints but omits the local call
   indexes. A single-call print identifies a restored call by its folded key.
   A multi-call print for the same provider, hour and session cannot rule out
   a duplicate. Both partial and whole reads defer the route change while
   the matching original bucket has usage the local index cannot explain.
   A new call in a fully indexed bucket can still be counted. A read covering
   the original provider replaces the old usage and applies the new route.
   This also applies after daily compaction. See
   `restored_route_counts_once_after_adopting_a_published_transcript`,
   `adopted_multi_call_routes_wait_for_a_covering_read`
   and `adopted_print_keeps_a_compacted_call_from_counting_twice_on_backfill`
   in [fleet.rs](../../crates/tokengauge-core/src/sync/fleet.rs).
3. **Publish wide**: the local contribution with `STORE_RETENTION_DAYS` rather
   than `retention_days`, day buckets included, so peers receive the history and
   not only this machine. A failed publish deletes nothing.
4. **Save, then delete** the old object, so the only other copy never goes
   first. A failed delete is an error; every later cycle deletes the leftover
   object of a device this machine adopted (unless it has written since), so
   the next one finishes the job.

With `[sync] enabled = false` only the fold runs: a key and a transport left in
the config are not used.

The next regular cycle publishes at the usual retention, and a peer's `absorb`
keeps everything older than that contribution's `coversFromHour`.

**Peers.** A peer that missed the wide publish still holds its own copy of the
old device. Every cycle folds each device a slice's `adopted` names into that
slice by the same rule (`settle_adoptions`), so its copy moves rather than
counting twice. Never this machine, and never a device that has written since
the adoption's instant: that one is live (a wrong id, or an old id restored
from a backup), and folding it away every cycle could not be undone.

Separately, a peer whose object this target **used to list** and no longer
does is dropped (`drop_vanished`), which also makes `--sync-forget` reach the
other machines. Guards, each against losing peer history past the wire
retention:

- `objects` starts over when the transport target changes (`list_target`), so
  a new folder lacking a peer that has not moved yet drops nobody.
- A listing without this machine's own object drops nobody, and the object is
  put back on the next cycle (`published_hash` is cleared), or peers would drop
  an idle machine.
- Nobody is dropped when every known peer is gone at once: an unmounted share
  lists only the object this cycle just wrote.
- A `dir` entry that cannot be stat'ed is still listed.

## Hazards

1. **A shared transcript tree or a moved session reads one call twice.**
   Between two current builds, session prints leave each shared session-hour
   out on all but one device (above), which covers a partial overlap too.
   Against an older peer, identical per-day `n` and digest on two devices mean
   the same event set: the day is kept from the device with the smaller id and
   `--doctor` names the pair, and a partial overlap is not caught. Escape
   hatch: `[sync.providers] claude = false`. Codex, Local and
   Mistral have the same switch
   ([`SyncProvidersConfig`](../../crates/tokengauge-core/src/sync/config.rs)).
2. **Clock skew is a non-issue**: buckets come from transcript timestamps and no
   merge orders by time.
3. **A peer model with no local price** counts tokens and no money.
4. **Retention truncation**: peer buckets age out on the local rule, not the
   peer's, so a machine gone for two months does not take its history with it.
5. **Re-keying starts a fleet rather than rotating one.** A store built under a
   different key keeps only this device; retired key ids are remembered so our
   own old objects are passed over silently, and the object published under the
   old key is deleted. The real cost is peer history older than `retention_days`.
6. **A retired machine** is reported quiet after `peer_max_age_days`, keeps its
   historical days, and leaves the by-device rows once it has no tokens in the
   period. `--sync-forget` deletes its object; every peer then drops it.
   **The same machine after a reinstall** is a new id: `--sync-adopt` folds the
   old entry's history into it instead.
7. **A cloned machine id** (VM template) shows as one id under two hostnames;
   `--doctor` warns. Cure: regenerate `/etc/machine-id`
   (`systemd-machine-id-setup`) or delete `tokengauge-device-id` beside the
   snapshot.
8. **Asymmetric per-provider config** silently excludes a machine from a
   provider's total; the by-device section shows who contributed and `--doctor`
   names a narrower provider set.
9. **Orphaned objects** are never auto-deleted; `--doctor` lists candidates older
   than `peer_max_age_days`, `--sync-forget` removes one.
10. **A lost machine cannot be revoked**, only out-run by re-keying (decision 0002).
11. **A future schema** is skipped with a named reason, never a parse crash.

## Window trails

A trail ([../features/window-history.md](../features/window-history.md)) is
filed by store name on its machine and by account digest on the wire. The
store keeps each peer's `windows` as last published (`DeviceSlice.windows`,
dropped once a trail's reset has passed), and they are folded with this
machine's history into `tokengauge-window-fleet.json`, the fleet view, at
every snapshot write and every cycle (`WindowHistory::fold` on a copy):

- Optional `plans` observations travel with trails and closed windows. The
  fleet expands the intermediate timestamps in `between` before splitting
  on refills and groups equal consecutive observations inside each instance.
  A plan through the refill boundary stays with the preceding instance even
  if its usage sample was compressed away. A peer with no plan history
  contributes no plan evidence.
- A peer trail joins a local trail of the same provider, account and window.
  A login no local trail holds is not taken in: remuda reads trails by name.
- **Same instance** (reset instants within a twentieth of the window, an hour
  at most): the samples merge. The later `openedAt` of the two wins, and what
  this machine held before it closes. A drop between the two sides' samples
  is a refill neither saw: the instance opens at the last sample before it.
- **A later instance** replaces the local trail under the local name, closing
  it; an earlier one is history already.
- **A closed window** matches on provider, account, window and duration,
  with the same time tolerance for the opening and reset. A closed
  window marked `refilled` stays a refill even if a corrected reset
  makes its opening look scheduled. For older records without that
  marker, an opening equal to reset minus duration indicates a scheduled
  window. Two scheduled windows can match even when one
  machine stopped reporting before the other opening. A scheduled window
  stays separate from a refill. Two refills need the same opening or
  overlapping ranges of actual readings. Without samples, only the final
  reading is known. Matching uses the original observations from each
  machine. A peer can connect two groups through a shared opening and
  overlapping readings. The fleet keeps the earliest opening together with
  its reset, joins samples and plans, and keeps the latest figure. For
  simultaneous readings it keeps the higher figure. A local account
  retains its local name.

The view is what the burn, the pace and remuda's drain chart read. It is never
published: a machine shares its own history only, as it shares its own token
buckets only, so nothing it took in is relayed. A key change drops every peer
slice (`adopt_key`), and the next cycle or write removes the view with them,
so nothing seen under the old key reaches the new fleet.

## Non-goals

Adding or averaging limits or credits across machines (wrong by construction;
a trail is one figure seen twice). Team or multi-user fleets.
Real-time push. P2P and LAN discovery. Several transports at once. A settings
pane per desktop. A hosted service.

## Tests that pin it

Events -> buckets -> synthetic events -> report equals the direct report; one
bucket set read at +02:00 and -07:00 lands in the expected local days; overlap
detection fires on identical day digests; a tampered envelope byte fails and a
foreign `key_id` is skipped by name; SigV4 matches AWS's vectors; merge tests run
against a fake transport (`crates/tokengauge-core/tests/fleet_sync.rs`). A call
counted on one device and read on another counts once in the report, the split,
both exports and the day rows; a tie stays with the smaller id; a session the
source dropped comes back; a copy both sides carried on counts each call once;
an older peer changes nothing; a peer leaving hands its calls back; a deep read
past the printed hours leaves them out again; an adoption moves the record
(`sync::fleet::tests`, and
`a_session_moved_from_a_peer_counts_once_on_the_first_refresh`).

## Sources

- [Backfill](../../crates/tokengauge-core/src/sync/run.rs) captures the enabled
  reader groups before scanning. After a successful save without read gaps the
  [marker](../../crates/tokengauge-core/src/statefiles.rs) retains only the latest
  Antigravity root fingerprint (`antigravity_backfill_tracks_the_last_available_root`).

- `crates/tokengauge-core/src/sync/{mod,contribution,fleet,hour,crypto,transport,s3,run,report,store,config}.rs` (`adopt`, `settle_adoptions`, `drop_vanished`, `store::lock`, `merge_local`, `KeySet`, `left_out`, `release_left_out`, `LeftOut`, `session_prints`, `PrintSet`)
- [`crates/tokengauge-core/src/window_history.rs`](../../crates/tokengauge-core/src/window_history.rs) (`SharedWindows`, `WindowHistory::fold`, `WindowHistory::fold_closed`, `original_refill_openings_still_match_after_an_earlier_peer_joins`, `a_peer_refill_preserves_plans_between_compressed_usage_samples`, `nominal_reset_drift_never_absorbs_a_refill_in_any_peer_order`, `overlapping_refill_estimates_need_overlapping_readings`, `nearby_closed_refills_stay_separate_despite_reset_jitter`, `record`, `refresh_fleet_view`)
- [`crates/tokengauge-core/src/fetch.rs`](../../crates/tokengauge-core/src/fetch.rs) (`native_costs`), [`crates/tokengauge-core/src/cost/mod.rs`](../../crates/tokengauge-core/src/cost/mod.rs) (`window_start`, `dedup_key`, `read_checked`, `TranscriptRead`)
- [`crates/tokengauge-core/src/device.rs`](../../crates/tokengauge-core/src/device.rs), [`crates/tokengauge-core/src/doctor.rs`](../../crates/tokengauge-core/src/doctor.rs), [`crates/tokengauge-core/src/statefiles.rs`](../../crates/tokengauge-core/src/statefiles.rs) (`redo_backfill`)
- [`crates/tokengauge-waybar/src/sync_cli.rs`](../../crates/tokengauge-waybar/src/sync_cli.rs), [`crates/tokengauge-tui/src/sync_view.rs`](../../crates/tokengauge-tui/src/sync_view.rs)
- [`crates/tokengauge-core/tests/fleet_sync.rs`](../../crates/tokengauge-core/tests/fleet_sync.rs)
