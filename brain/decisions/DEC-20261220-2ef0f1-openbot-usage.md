# DEC-20261220-2ef0f1 Import ephemeral OpenBot Codex usage through a private export

**Kind** ADR

**Status** active

**Who** The maintainer requested optional background accounting without double counting, cross-account exposure or sharing the database. Codex selected the export format, account guard and freshness interval.

**When** 2026-12-20

**What** Require an explicit single-default-account assertion and refuse named Codex accounts. Export only known ephemeral Codex sessions from OpenBot 0.92.0 using a read-only query and atomic file replacement. Import only the file named by TOKENGAUGE_OPENBOT_USAGE. Use stable session and record digests, the original instant normalized to UTC and separate token rates. Leave login unknown and use standard aggregate pricing. Flag missing or malformed exports and files older than 15 minutes or over one minute ahead as incomplete. Keep valid stale events. Exclude background tokens only from the transcript comparison because ccusage cannot see them.

**Why** Regular and routine sessions already have Codex transcripts. Background sessions can lack them. Usage records lack account identity, so a remuda login on the collector would be a guess. Three missed five-minute exports warrant an incomplete read. Codex allowed one minute of clock skew and separated the two local replacement boundaries after reproducing loss of rotated transcripts on 2026-12-20. A background-only read cannot establish ordinary transcript coverage for history, doctor or auto fallback.

**History** On 2026-12-20 Codex changed the original local-only marker after reproducing 54 tokens instead of 47 on adoption and a lost ccusage fallback on a peer. The receiving device needs the distinction to replace only the restored input. Keep any existing Other row in the daily tail so the merged split folds once.

On 2026-12-20 Codex verified that old receivers discard the marker on first cache. Require upgrade before the first pull or a new publication covering the affected hours before adoption. Codex also reproduced a missing month-start fallback and a naive merge that counted 187 weekly tokens instead of 147. Check ordinary coverage this month and skip already covered dates when merging the rolling week.

On 2026-12-20 Codex reproduced a priority call reverting to the standard rate on export failure. Retain the conservative store merge but hold only the affected inputs for rating when the errors are confined to OpenBot or Local. Recovery must cover the whole earliest UTC date until every affected receiver verifies it. A noon rollup otherwise survives an evening cutoff, and an offline receiver can miss the wider publication.

**Where** `crates/tokengauge-core/src/sync/run.rs#refresh_scoped` `crates/tokengauge-core/src/cost/mod.rs#GapScope` `crates/tokengauge-core/src/fetch.rs#merge_usage` `crates/tokengauge-core/src/cost/mod.rs#build_report` `crates/tokengauge-core/src/payload.rs#DayModelCost` `scripts/export-openbot.py#records` `crates/tokengauge-core/src/cost/openbot.rs#read` `crates/tokengauge-core/src/cost/mod.rs#read_checked` `crates/tokengauge-core/src/fetch.rs#worst_token_drift` `brain/impact.json` `crates/tokengauge-core/src/doctor.rs` `crates/tokengauge-core/src/sync/fleet.rs#replace_read` `crates/tokengauge-core/src/sync/contribution.rs#BucketKey` `crates/tokengauge-core/src/cost/mod.rs#UsageEvent`. The other inputs keep the export flag off in `crates/tokengauge-core/src/cost/claude_code.rs` `crates/tokengauge-core/src/cost/codex_cli.rs` `crates/tokengauge-core/src/cost/grok_cli.rs` `crates/tokengauge-core/src/cost/kimi_cli.rs` `crates/tokengauge-core/src/cost/local.rs` `crates/tokengauge-core/src/cost/remuda.rs`.

**Tests** Ordinary event and bucket fixtures in `crates/tokengauge-core/tests/fleet_sync.rs`, `crates/tokengauge-core/src/sync/run.rs` and `crates/tokengauge-core/src/history.rs` cover compatibility. Regression checks include `crates/tokengauge-core/src/fetch.rs#openbot_gaps_preserve_live_codex_pricing_and_saved_usage`, `crates/tokengauge-core/src/sync/fleet.rs#compacted_openbot_history_needs_a_full_day_on_each_receiver`, `crates/tokengauge-core/src/fetch.rs#background_usage_at_month_start_preserves_the_previous_week`, `crates/tokengauge-core/src/sync/fleet.rs#a_fresh_openbot_publication_repairs_an_older_receivers_cache`, `crates/tokengauge-core/src/sync/fleet.rs#adopted_openbot_history_is_replaced_on_restore`, `crates/tokengauge-core/src/fetch.rs#peer_background_usage_keeps_the_codex_fallback`, `crates/tokengauge-core/src/cost/openbot.rs#fallback_merges_folded_daily_models_once`, `crates/tokengauge-core/src/sync/fleet.rs#openbot_and_rollouts_have_independent_history`, `crates/tokengauge-core/src/fetch.rs#background_usage_alone_keeps_the_codex_fallback`, `crates/tokengauge-core/src/fetch.rs#background_usage_stays_out_of_transcript_drift`, `crates/tokengauge-core/src/cost/openbot.rs#only_ephemeral_codex_calls_supplement_rollouts` and `crates/tokengauge-core/src/cost/openbot.rs#incomplete_exports_cannot_replace_fleet_history`

**Evidence** The maintainer compared a device row and OpenBot usage. See [OpenBot observers](https://github.com/openbot-hub/openbot/blob/v0.92.0/src/backend/agent/usage-collection.ts#L178-L208) and [ephemeral threads](https://github.com/openbot-hub/openbot/blob/v0.92.0/src/backend/agent/profile-generation.ts#L265-L275).

**Revisit** Check session persistence, account attribution and the allowlist when upgrading OpenBot.

**Alternatives** Reading the database in the collector would expose conversations. Importing all Codex records would duplicate transcript usage.

**Consequences** Publish both inputs under Codex with an optional background bit and separate session prints in encrypted sync data. Older binaries cannot preserve the distinction on rewrite. When auto mode combines a ccusage estimate with background calls, keep the ccusage session estimate and omit unattributable device splits. Run an exporter beside OpenBot and share only its private output directory. Operators must verify the ownership of historical usage, including any removed accounts.
