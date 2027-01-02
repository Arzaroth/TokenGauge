# Cost readers and pricing

Costs are read from the transcripts the CLIs already write and rated against
LiteLLM's price table; ccusage is the fallback and the cross-check, not the
source. The regression rules and the five traps are also in `GUIDE.md` ("Costs
are read, not shelled out for"). User-facing figures:
[../features/cost-tracking.md](../features/cost-tracking.md).

## Readers

`crates/tokengauge-core/src/cost/` holds one reader per transcript tree:

| Reader | Tree |
| --- | --- |
| `claude_code.rs` | `~/.claude/projects` (through `claude_config_dir()`) |
| `codex_cli.rs` | `~/.codex/sessions` and `~/.codex/archived_sessions`, `.jsonl` and `.jsonl.zst` |
| `openbot.rs` | Optional `TOKENGAUGE_OPENBOT_USAGE` file for background Codex calls |
| `kimi_cli.rs` | `~/.kimi-code/sessions/**/wire.jsonl` and `~/.kimi/sessions` (`KIMI_DATA_DIR` overrides) |
| `grok_cli.rs` | `~/.grok/sessions/**/updates.jsonl` |
| `agy_cli.rs` | `$AGY_DIR/brain/*/.system_generated/logs` (default `~/.gemini/antigravity-cli/brain`) |
| `vibe_cli.rs` | Mistral Vibe sessions under `$VIBE_HOME/logs/session` (or `[session_logging] save_dir`): `unified/<id>/` since Vibe 2.25, `session_*/meta.json` before |
| `local.rs` | Pi sessions under `$PI_CODING_AGENT_DIR/sessions` (default `~/.pi/agent/sessions`) and OpenCode's read-only SQLite `message` and `session_message` tables |

The [OpenBot exporter](../../scripts/export-openbot.py) reads the live database
in read-only mode on the OpenBot host. It selects only Codex workflow, finish
check, thread title, memory review, follow-up, web search and voice summary
sessions with UUIDs. Routine and ordinary sessions stay with the rollout reader.
The JSONL file contains disjoint token counts, model, event time and hashes of
the session and composite record key. Each record is a delta. Cache creation
uses the standard write rate. The reader runs after remuda attribution to avoid
assigning the collector's login to an OpenBot call. The [doctor check](../features/doctor.md)
subtracts background tokens only when comparing with ccusage. A missing or malformed
export adds a gap and contributes no partial rows. A valid export older than
15 minutes or dated more than a minute ahead contributes its rows and a gap.
When only OpenBot fails, [GapScope](../../crates/tokengauge-core/src/cost/mod.rs)
keeps the warning and merges the read into history. The report uses the
stored background buckets and rates ordinary calls from the live read,
preserving request-level thresholds and service tiers. See
`openbot_gaps_preserve_live_codex_pricing_and_saved_usage` in
[fetch.rs](../../crates/tokengauge-core/src/fetch.rs) for both sync modes.
The exporter converts timezone-aware timestamps to UTC RFC 3339 before
replacement. The reader marks background events explicitly, independent of
the session name. In auto mode, [build_report](../../crates/tokengauge-core/src/cost/mod.rs)
allows the [ccusage fallback](../../crates/tokengauge-core/src/fetch.rs)
when month-to-date Codex events are all background calls, even if the
rolling week contains prior-month transcripts. It also keeps the fallback
when the only events are previous-month background calls. The weekly merge
skips dates already covered by ordinary native Codex events. See
`background_usage_at_month_start_preserves_the_previous_week` and
`peer_background_usage_keeps_the_codex_fallback`. The [daily model
ranking](../../crates/tokengauge-core/src/payload.rs) keeps any previous
folded tail last so the two inputs produce one Other row. The regression
`fallback_merges_folded_daily_models_once` checks both tokens and cost.
The [combination](../../crates/tokengauge-core/src/cost/openbot.rs) adds the
two inputs by day and model, keeps ccusage's session estimate and omits the
device split when the fallback has no attribution. See
[DEC-20261220-2ef0f1](../decisions/DEC-20261220-2ef0f1-openbot-usage.md).

The live read, diagnostics and history backfill apply `TranscriptRead::with_local`.
When enabled it adds Pi and OpenCode events, deduplicating copied Pi messages
and migrated OpenCode IDs. Codex reuses its existing rollout reader with
`session_meta.model_provider`. When Local is disabled its events are dropped.
`local::self_hosted` recognizes runtime IDs and excludes Ollama cloud tags.
`PriceTable::for_provider` gives Local zero rates even if a model name also
appears in the cloud pricing table.

Every reader emits the same unit, a `UsageEvent` (`provider`, `model`, `date`,
`at`, `tokens`, `key`, `one_request`, `service_tier`, `session`,
`starts_session`, `login`, `source`), so **a new CLI is one more reader**: add a field to
`cost::Roots` (filled by the reader's `roots()` in `Roots::discover`, listed in
`Roots::all`), call the reader from `read_events_from`, flip its
`ProviderMeta.natively_read` (below), and `build_report` does the rest. A fetch reads from `cost::window_start` (the start of the month,
widest re-read 31 days) through `read_window`; `read_history` is the one-time deep
read behind the backfill (see [../features/spend-history.md](../features/spend-history.md)).
`jsonl_files` (and `transcript_files`, the same walk for the files a reader
names) leans on an mtime filter that a deep read defeats, so the deep read
never runs on a poll.

Vibe keeps no lasting per-call count. Its journal rotates, and what stays is the
session's running total at a few dated points, in the kept generations and the
journal's tail. [vibe_cli.rs](../../crates/tokengauge-core/src/cost/vibe_cli.rs)
spreads each increase evenly over the replies made between two points, which
`chunks/` still dates. The session total is exact and so are the turns still in
the journal; an older turn's own share is an estimate, which can move tokens
between days only for a session resumed on another day. A turn's key is its
time, so it survives the rotation. See
[the decision](../decisions/DEC-20261223-a76986-mistral-history-from-running-totals.md).

Antigravity records planner steps in `transcript.jsonl`, `transcript_full.jsonl`
and their numbered chunks. The conversation directory and `step_index` identify
one call across all copies. Files are read in sorted path order. If copies
disagree, the first billed record from a file read successfully to EOF supplies
the counts. A later copy can supply a missing step. The reader skips a
conversation only if all its
transcript files predate the file cutoff. For an active conversation, older
chunks establish the first billed step. Only steps within the requested date
range contribute tokens. A `PLANNER_RESPONSE` has disjoint input, cached
reads and output. Each model stays under Antigravity, including models from
another vendor. See the [reader decision](../decisions/DEC-20261227-3a3c2f-agy-transcript-tokens.md).

Claude, Codex, Kimi, Grok, Antigravity and Vibe share the line buffer in `cost/jsonl.rs`.
Each reader reuses one string for its whole scan. A file contributes its
events, dedup keys, earliest session times and any cumulative counters only
after EOF. A malformed JSON record is still skipped individually. See
[the streaming decision](../decisions/DEC-0010-stream-transcripts-on-the-refresh-thread.md)
and the read failure rule in `GUIDE.md`.

Codex compresses a finished rollout to `.jsonl.zst` (decoded with `ruzstd`,
frames back to back) and deletes the plain file, and `/archive` moves a session
under `archived_sessions`. Both roots' files are read in the order of their
names (`rollout-<ISO timestamp>-<id>`), so a session resumed after it was
archived continues from the archived rollout. A rollout is read once, keyed by
its Codex home and its plain path under either root: the plain copy over the
compressed one, and `sessions` over `archived_sessions`, as ccusage's
`collect_deduped_codex_usage_files` does, and a copy that cannot be read falls
to the next, with a gap only when none could. A rollout with no `session_meta`
takes its id from its plain file name, so compressing or archiving it keeps the
dedup keys built from that id.

Claude and Codex events also carry their session id, and a session counts
once, on its earliest request (`starts_session`), found across the whole
read, so a session begun before the window counts nowhere in it. With
remuda's store (`Roots.remuda`, from `[credentials] store`), `cost::remuda`
reads both journal generations. Claude message and request IDs identify a call
even if its alias is unknown. After matching, the [reader](../../crates/tokengauge-core/src/cost/mod.rs)
drops Claude entries that still lack a provider. Other clients need the same session digest,
the same five token counts and a unique time match from two seconds before
the request through ten seconds after completion. Ambiguous matches with known providers remain
separate. Auto excludes providers moved by the proxy or left for a peer
from the aggregate fallback. If an alias changes providers, a complete
read subtracts the counts previously stored for that key from the original
hourly bucket. A stream that grows from 15 to 60 tokens therefore contributes
60 after the move. Other calls in that hour and later hours survive.
See [stream reattribution tests](../../crates/tokengauge-core/src/sync/fleet.rs).
A partial read keeps the stored route until a complete read can replace it.
After journal rotation, a [surviving receipt](sync.md) still identifies the
same call in a Claude transcript or a Codex rollout. If the Claude stream
grows, an exact ID match and the previous indexed amount let the retained
hourly bucket reflect the increase on the original route.
A mapped Claude message wins over an unresolved duplicate. Exact IDs
let an empty proxy record supply a login or an empty transcript recover
the proxy counts. Otherwise the transcript supplies counts and session
details. The proxy supplies the resolved model and provider. A provider
change clears the previous login before attribution. Missing proxy
logins use the ledger as in [DEC-0006](../decisions/DEC-0006-spend-is-attributed-from-what-remuda-recorded.md).
See [matching and ambiguity tests](../../crates/tokengauge-core/src/cost/remuda.rs).
`--doctor`'s drift check reads without it, since ccusage sees no proxy log.

A read reports what it could not open (`TranscriptRead.gaps`, from
`read_window`, `read_history` and `read_checked`): `jsonl_files` pushes a
directory, entry or file type it cannot read (any error but `NotFound`), and
each reader's `read_file` a file it cannot open. Skipped, those read as empty,
and the fleet store, replacing a provider from the oldest event the read
still found, would drop every day only they held, so the sync layer merges a
read with gaps instead of replacing with it ([sync.md](sync.md#the-fleet-store-is-the-durable-record)). A root that
does not exist is a CLI never used and reads as empty.

`ProviderMeta.natively_read` marks the providers with a reader (codex, claude,
kimi, grok, antigravity, mistral and [Local](../features/local-usage.md)). It gates fleet sync and
the `--doctor` drift check. The comparison skips Antigravity because the ccusage parser has no matching agent.

## The five traps

Each has a test named after it:

- A **streamed message is written repeatedly**, each record restating
  `(message.id, requestId)` with more `output_tokens`. A duplicate upgrades the
  event; keeping the first loses 46% of some models' daily output.
- Codex `total_token_usage` is **cumulative for the session**; its delta is the
  billed unit. `last_token_usage` re-fires with the cumulative unchanged.
- Codex `cached_input_tokens` is **inside** `input_tokens` (Anthropic reports
  cache reads beside them); Grok's `cachedReadTokens` / `cacheCreationTokens` are
  inside `inputTokens` the same way.
- A Kimi `usage.record` scoped to the **session** restates the running total;
  only `usageScope: "turn"` is a billed call.
- Grok's per-turn `usage` totals are the **sum of its `modelUsage` map**; taking
  both bills every turn twice.

## Pricing

`pricing.rs` fetches LiteLLM's table, caches it beside the snapshot
(`tokengauge-prices.json`), and vendors `prices.json` for a cold or offline
machine (regenerated by `scripts/make-prices.py`).

- The table is served 24h without asking. `refetch_for_unpriced` treats tokens
  with no price as proof the table is behind and buys one download outside the
  freshness window. The unpriced set is recorded
  (`tokengauge-prices-missed.json`) so a model upstream never carries cannot turn
  every fetch into a re-download.
- A transcript names the bare model; LiteLLM keys by seller (`zai/glm-4.6`,
  `xai/grok-4`, `moonshot/kimi-k2-thinking`). `price_candidates` walks from one to
  the other and `attribute_price_key` mirrors it to decide what the vendored table
  carries; the two must agree. A provider sold under another namespace needs a
  `vendor_prefixes` entry, or it is rated at a zero that hides itself.
- **Price archive** (`price-archive.json`): sparse per-month `PriceOverride`s,
  only for prices a vendor moved, merged field by field onto today's entry. Built
  by `scripts/make-prices.py` from LiteLLM's git history. See
  [../features/spend-history.md](../features/spend-history.md#a-past-month-is-rated-at-a-past-months-prices).
- **Long-context tier** (`ModelPrice.long_context`, a `LongContext`): LiteLLM's
  `<field>_above_<N>k_tokens` prices, the lowest threshold that reprices input
  (service-tier suffixes such as `_priority` are ignored). `cost_of_request`
  bills every token of a request whose prompt (input plus cache reads and
  writes) ran past `above` at the tier, a zero tier price falling back to base.
  It applies only to a `UsageEvent` with `one_request`: a Claude message, and a
  Codex rollout delta that is exactly the reading's `last_token_usage` (across
  a skipped reading it is several responses). A Kimi or Grok turn, a `codex exec` row and a fleet
  bucket are several requests summed and stay at the base price, so history
  and the device split can read a little under the row on a long-context day,
  never over it. Token counts are untouched, so ccusage parity holds.
  `make-prices.py` keeps tier fields in `prices.json` and leaves them out of
  the archive (history rates per bucket), and an archived override that moves
  a base price drops today's tier (`PriceOverride::apply`). The rule is in
  `GUIDE.md`.
- **Service tier** (`ModelPrice.tiers`, `ServiceTier`): LiteLLM's `_priority`,
  `_flex` and `_ultrafast` prices, each with its own long-context tier
  (`<field>_above_<N>k_tokens_<tier>`); `_batches` is not read. Codex records
  the tier a thread runs on in `thread_settings_applied`
  (`thread_settings.service_tier`; `fast` is priority), and the reader stamps
  each call with the tier in force; settings naming no tier leave it, an
  unknown name resets it to standard. A tier listing any base or cache price
  counts. `ModelPrice::at_tier` takes a price the tier lists, moves one it
  leaves out with the tier's input price, or its output price when it lists
  no input (a long-context one from the standard long-context tier, which
  moves whole when the tier has none), and keeps the standard price for a
  model with no tier prices. A fleet bucket rates at standard, like a
  long-context tier. Every other reader's events are standard.
- **A model LiteLLM dropped keeps its price.** A download, or a table read from
  the cache, is topped up with the vendored price of every model it resolves
  under no vendor path (`PriceTable::or_vendored`), so a model LiteLLM moved
  keeps the downloaded price. A key the table already has is never replaced.
  `make-prices.py` keeps the entries upstream dropped, unless upstream lists the
  model under another of its maker's vendor paths. It compares names as
  written, without the aliases and suffixes a lookup strips:
  `moonshot/kimi-k2-thinking` left LiteLLM in 2026-10 while Moonshot still
  sells it.
- **A model LiteLLM never carried is priced by hand** in `prices.json`, and the
  same top-up and `make-prices.py` keep it until LiteLLM lists the name under
  any vendor key.
  `xai/grok-4.7-build-fast` (added 2026-12-24) is $4 in, $1 cached and $12 out
  per million, twice `grok-4.7`. Those rates reproduce the `costUsdTicks` (1e10
  to the dollar) Grok returned for three requests. The recorded cost itself is
  not read: the fleet store keeps token counts, so history and the device split
  could not show it. Proven by `groks_fast_model_costs_what_grok_records`.

## ccusage

`cost_source` picks `auto` (default: native, asking ccusage only about enabled
providers the readers found nothing for, such as a GLM plan driven from z.ai's
own CLI), `native` or `ccusage`. `ccusage` is found on `PATH` (global, then
`bunx`, then `npx`).

Token counts must match ccusage exactly. Three checks at widening cost:
`crates/tokengauge-core/tests/cost_fixture.rs` diffs the readers against a
checked-in ccusage golden (CI), `cost::tests::agrees_with_ccusage_on_real_transcripts`
(`#[ignore]`d) does it on the developer's home, and `--doctor` does it on a
user's machine (local slice only when fleet sync is on). Regenerate the fixture
with `scripts/make-cost-fixture.py`: emit **compact JSON** (ccusage prefilters by
string match) and **compare token counts, never days or money**. The generator
refuses a fixture that stopped covering the traps.

## Measuring daemon memory on Linux

Build the two revisions with `cargo build --release --locked -p tokengauge-waybar`
and keep a copy of each binary. Use Python 3.10 or later and bubblewrap.
Point `--home` at the same private copy of the transcript trees on both runs,
preserving modification times. The default is the current home.

```sh
python3 scripts/bench-daemon-memory.py target/release/tokengauge \
  --home "$TRANSCRIPT_HOME" --interval 10 --cycles 10
```

The script mounts the Claude, Codex and Grok trees read-only, disables
networking, and gives each run its own socket, state and directory fleet.
Provider logins are absent. Use `--prices PATH` for a fixed copy of the price
table. Use `--backfill` for a first history scan, `--interval 300` for the
five-minute schedule or `--force --interval 300 --cycles 30` to exercise the
signal worker without waiting between scans.

Compare the largest sampled `RssAnon` (5 ms sampling), idle `RssAnon` 250 ms
after each fetch, process-wide peak RSS, CPU time per cycle and the daemon's
own fetch duration. Peak RSS includes file-backed pages. The longest JSON
record, the decoder window, billed events and fleet data still take space.

## Sources

- [Native aggregation](../../crates/tokengauge-core/src/cost/mod.rs) sets
  [`CostInfo.has_unpriced`](../../crates/tokengauge-core/src/payload.rs) for
  missing prices in the current month or rolling week before grouping smaller
  models under Other. See `antigravity_keeps_missing_prices_across_the_daily_fold`.

- [Antigravity reader and tests](../../crates/tokengauge-core/src/cost/agy_cli.rs) (`read_events`, `counts_each_planner_step_once`, `the_first_readable_copy_supplies_the_step_counts`, `an_old_chunk_keeps_a_resumed_session_out_of_the_start_count`, `a_bad_tail_leaves_the_step_to_the_readable_copy`).

- [OpenBot reader and regression tests](../../crates/tokengauge-core/src/cost/openbot.rs) cover the exporter with SQLite, transcript coexistence, duplicates, account refusal and incomplete reads.

- `crates/tokengauge-core/src/cost/{mod,jsonl,pricing,claude_code,codex_cli,kimi_cli,grok_cli,remuda}.rs` (`TranscriptRead`, `UsageEvent.one_request`, `UsageEvent.service_tier`, `ModelPrice::cost_of_request`, `ModelPrice::at_tier`, `PriceTable::or_vendored`, `mark_starts`)
- [`crates/tokengauge-core/src/cost/prices.json`](../../crates/tokengauge-core/src/cost/prices.json), [`crates/tokengauge-core/src/cost/price-archive.json`](../../crates/tokengauge-core/src/cost/price-archive.json)
- [`crates/tokengauge-core/src/ccusage.rs`](../../crates/tokengauge-core/src/ccusage.rs), [`crates/tokengauge-core/src/providers.rs`](../../crates/tokengauge-core/src/providers.rs) (`natively_read`)
- [`crates/tokengauge-core/tests/cost_fixture.rs`](../../crates/tokengauge-core/tests/cost_fixture.rs), `crates/tokengauge-core/tests/fixtures/`
- [`crates/tokengauge-core/src/fetch.rs`](../../crates/tokengauge-core/src/fetch.rs), [`crates/tokengauge-core/tests/transcript_memory.rs`](../../crates/tokengauge-core/tests/transcript_memory.rs), [`scripts/bench-daemon-memory.py`](../../scripts/bench-daemon-memory.py)
- [`scripts/make-prices.py`](../../scripts/make-prices.py), [`scripts/make-cost-fixture.py`](../../scripts/make-cost-fixture.py)
