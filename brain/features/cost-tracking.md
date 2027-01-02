# Cost tracking

The COST and TOKENS sections: what was spent, read from local transcripts and
rated against LiteLLM's prices. Mechanism (readers, traps, pricing, ccusage):
[../architecture/cost.md](../architecture/cost.md).

## What the panel shows

- Enable `local = true` under `[providers]` with native or automatic tracking to count
  self-hosted Pi, Codex and OpenCode tokens. Local omits the COST and LIMITS
  sections and uses token counts for history bar heights.
- **COST** (`Rows`): today, month, 7-day rolling, the session cost and burn rate
  ($/hr) anchored to the active credential's real session window
  (`cost::anchor_burn_rates`), today vs the average of prior days (today
  excluded from the average). A `Sync` row when fleet sync is on.
- **TOKENS BY DAY / BY MODEL / BY DEVICE** (`Bars`): per-day and per-model shares;
  the device split appears only for a fleet-merged provider
  ([fleet-sync.md](fleet-sync.md)).
- Antigravity shows token totals for today and the month if any tokens in the
  month or rolling week lack a price, including models grouped under Other.
  A known zero rate keeps the cost display. The [panel test](../../crates/tokengauge-core/src/panel.rs)
  `unpriced_antigravity_keeps_token_counts_without_dollars` covers the labels and tooltips.
  Resuming an earlier conversation adds the new tokens without counting another
  session start ([reader and regression test](../../crates/tokengauge-core/src/cost/agy_cli.rs),
  `an_old_chunk_keeps_a_resumed_session_out_of_the_start_count`).
- OpenRouter's figures are its own billing numbers (`ReportedCost`), not a
  transcript estimate.
- A Claude message or Codex response whose prompt ran past the model's
  long-context threshold is rated at LiteLLM's long-context price; turns of
  several requests (Kimi, Grok, `codex exec`) and synced buckets stay at base
  ([../architecture/cost.md](../architecture/cost.md#pricing)).

## Usage by application

Choose **App** to compare monthly tokens and estimated spend by client.
GNOME, Plasma, Omarchy and the desktop tray show recorded aliases and
models on hover. Waybar and the TUI omit row tooltips. The JSON cost
record keeps these splits in `monthly_applications`. A known native reader identifies the
client. A Codex rollout can also identify T3 Code or the VS Code extension
from its originator. Proxy-only calls use a recognized application, then the selected
alias, then a short digest of the key ID. The same alias can serve different
providers. Earlier journals lack the alias, and unmatched historical
buckets appear as unattributed alongside identified clients.
See [proxy tests](../../crates/tokengauge-core/src/cost/remuda.rs) and
[panel tests](../../crates/tokengauge-core/src/panel.rs).

## Config

`ccusage_enabled` (master switch for cost figures), `cost_source`
(`auto` / `native` / `ccusage`), `ccusage_timeout_secs` (also the price-refresh
timeout).

For a single default Codex account, [OpenBot background calls](../../README.md#openbot-background-calls)
can supplement regular transcripts. Set `TOKENGAUGE_OPENBOT_USAGE` to the private
export file in the collector's environment. Compare OpenBot's displayed count
with Device's second value for the same dates and publication time. Both cost
estimates include cache reads.

## Known gaps

- Transcripts carry no credential, so spend is split by login only from what
  remuda recorded (decision 0006): before its ledger, and on a machine without
  remuda, spend is unattributed. The panel still shows cost per provider.
- A provider with no reader (GLM from z.ai's CLI, OpenRouter, opencode, Cursor)
  relies on ccusage or the vendor, and cannot sync.
- History and the per-device split are rated per bucket, never at a
  long-context tier, so on a long-context day they read a little under the
  COST row, never over it.
- Cost by project is a `TODO.md` idea: readers walk cwd-keyed trees but
  `UsageEvent` carries no project.

## Sources

- [OpenBot reader and tests](../../crates/tokengauge-core/src/cost/openbot.rs) and [host exporter](../../scripts/export-openbot.py)

- [`crates/tokengauge-core/src/cost/mod.rs`](../../crates/tokengauge-core/src/cost/mod.rs) (`build_report`, `anchor_burn_rates`), [`crates/tokengauge-core/src/cost/pricing.rs`](../../crates/tokengauge-core/src/cost/pricing.rs)
- [`crates/tokengauge-core/src/panel.rs`](../../crates/tokengauge-core/src/panel.rs) (`cost`, `tokens_by_*` sections)
- [`crates/tokengauge-core/src/openrouter.rs`](../../crates/tokengauge-core/src/openrouter.rs) (`ReportedCost`), [`crates/tokengauge-core/src/ccusage.rs`](../../crates/tokengauge-core/src/ccusage.rs)
