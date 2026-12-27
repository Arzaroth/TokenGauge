# DEC-20261227-3a3c2f Agy transcript tokens

**Kind** Rule

**Status** active

**Who** The maintainer asked about missing Antigravity counts. Codex chose the local source and deduplication key.

**When** 2026-12-27

**What** Read the CLI's planner responses under `$AGY_DIR/brain`, defaulting to `~/.gemini/antigravity-cli/brain`. Count input, cache reads and output separately, once per conversation and step. Apply the file age cutoff to whole conversations and the event date filter to individual steps. Keep the model under Antigravity, use the normal price lookup and backfill the new reader separately. Follow the normal fleet opt-out. Exclude agy from the ccusage comparison because there is no corresponding agent in the parser. Show token totals when a model or day has tokens and no spend, and scale history ranges with missing prices by tokens.

**Why** The full, regular and chunked transcripts repeat each step. A resumed conversation may have its first billed step only in an older chunk. Cached tokens can exceed input, and the quota percentage has no token conversion.

**Where** `brain/impact.json` `crates/tokengauge-core/src/cost/agy_cli.rs#read_events` `crates/tokengauge-core/src/cost/mod.rs#read_checked` `crates/tokengauge-core/src/antigravity.rs#sign_in_dir` `crates/tokengauge-core/src/providers.rs#PROVIDER_META` `crates/tokengauge-core/src/statefiles.rs#LATER_READERS` `crates/tokengauge-core/src/sync/config.rs#SyncProvidersConfig` `crates/tokengauge-core/src/sync/bundle.rs#export` `crates/tokengauge-core/src/panel.rs#panel_spec` `crates/tokengauge-core/src/history.rs#build_series` `crates/tokengauge-core/src/fetch.rs#worst_token_drift`

**Tests** `crates/tokengauge-core/src/cost/agy_cli.rs#counts_each_planner_step_once` `crates/tokengauge-core/src/cost/agy_cli.rs#an_old_chunk_keeps_a_resumed_session_out_of_the_start_count` `crates/tokengauge-core/src/sync/config.rs#antigravity_can_be_left_out_of_sync` `crates/tokengauge-core/src/panel.rs#unpriced_antigravity_keeps_token_counts_without_dollars` `crates/tokengauge-core/src/history.rs#unpriced_antigravity_history_uses_token_heights` `crates/tokengauge-core/src/fetch.rs#agy_has_no_ccusage_counterpart` `crates/tokengauge-core/src/statefiles.rs#backfill_tracks_each_reader_group`

**Evidence** On 2026-12-27 an agy conversation had fourteen planner steps with identical counts across four JSONL files. The session database also listed fourteen generations. The [PR 149 finding](https://github.com/Arzaroth/TokenGauge/pull/149#discussion_r5067561875) reproduced with separate chunks on either side of the cutoff.

**Revisit** Recheck the file names, step identifiers and counters if agy changes its transcript format.
