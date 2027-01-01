# DEC-20261231-1e2906 Proxy attribution

**Kind** ADR

**Status** active

**Who** The maintainer requested cross-client deduplication including fleet peers, alias attribution and application totals. The agent chose conservative matching, a monthly tab and pseudonymous key labels.

**When** 2026-12-31

**What** Match Claude by the client ID pair. For other clients require a unique session digest and token breakdown within the request interval allowing two seconds before and ten seconds after. Prefer a mapped transcript to an unresolved duplicate. Use transcript tokens unless empty, retain session metadata and use the proxy target and login. Clear the prior login on provider changes. Retire only attributable old usage. On 2027-01-01 the agent chose to keep per-call amounts and bucket identities locally for the hourly window because a stream can grow before its proxy receipt arrives. Defer route changes during partial reads or when an older cache cannot separate a known call from its neighbors. After journal rotation, update a growing Claude call on its retained route only with a unique matching receipt ID and a known prior contribution. A partial index cannot establish that an older call is absent when the indexed amounts leave part of the bucket unexplained. Exclude peer receipt matches before comparing session prints and compare receipted calls separately so peers cannot both yield the same call.

**Why** A scoped alias can resemble a different provider, and the proxy and transcript can run on separate devices.

**Where** `crates/tokengauge-core/src/cost/remuda.rs#matches` `crates/tokengauge-core/src/sync/fleet.rs#left_out` `crates/tokengauge-core/src/panel.rs#application_rows` `Cargo.lock` `Cargo.toml` `crates/tokengauge-core/src/ccusage.rs` `crates/tokengauge-core/src/cost/agy_cli.rs` `crates/tokengauge-core/src/cost/claude_code.rs` `crates/tokengauge-core/src/cost/codex_cli.rs` `crates/tokengauge-core/src/cost/grok_cli.rs` `crates/tokengauge-core/src/cost/kimi_cli.rs` `crates/tokengauge-core/src/cost/local.rs` `crates/tokengauge-core/src/cost/mod.rs` `crates/tokengauge-core/src/cost/openbot.rs` `crates/tokengauge-core/src/cost/remuda.rs` `crates/tokengauge-core/src/cost/vibe_cli.rs` `crates/tokengauge-core/src/fetch.rs` `crates/tokengauge-core/src/history.rs` `crates/tokengauge-core/src/i18n.rs` `crates/tokengauge-core/src/panel.rs` `crates/tokengauge-core/src/payload.rs` `crates/tokengauge-core/src/rows.rs` `crates/tokengauge-core/src/sync/contribution.rs` `crates/tokengauge-core/src/sync/fleet.rs` `crates/tokengauge-core/src/sync/run.rs`

**Tests** `crates/tokengauge-core/src/sync/fleet.rs#journal_rotation_refreshes_only_the_growing_call_on_its_resolved_route` `crates/tokengauge-core/src/sync/fleet.rs#a_partial_index_does_not_hide_an_older_call_in_the_same_hour` `crates/tokengauge-core/src/sync/fleet.rs#ambiguous_legacy_stream_waits_for_a_covering_read` `crates/tokengauge-core/src/sync/fleet.rs#stream_reattribution_retires_the_previous_amount` `crates/tokengauge-core/src/sync/fleet.rs#stream_reattribution_preserves_other_calls_in_the_bucket` `crates/tokengauge-core/src/sync/fleet.rs#concurrent_publications_keep_the_receipted_copy` `crates/tokengauge-core/src/sync/fleet.rs#partial_reads_keep_one_copy_across_proxy_provider_changes` `crates/tokengauge-core/src/sync/fleet.rs#journal_rotation_counts_only_retained_proxy_calls` `crates/tokengauge-core/src/sync/fleet.rs#receipt_exclusions_precede_moved_session_comparison` `crates/tokengauge-core/src/sync/fleet.rs#reattribution_preserves_unread_calls_in_the_same_and_later_hours` `crates/tokengauge-core/src/cost/remuda.rs#exact_ids_retain_proxy_login_without_proxy_tokens` `crates/tokengauge-core/src/cost/remuda.rs#proxy_routes_override_familiar_and_unknown_claude_aliases` `crates/tokengauge-core/src/sync/fleet.rs#a_remote_proxy_receipt_removes_only_the_matching_call_from_a_mixed_session` `crates/tokengauge-core/src/panel.rs#applications_sum_routes_and_keep_unknown_prices_unknown` `crates/tokengauge-core/tests/fleet_sync.rs` `crates/tokengauge-waybar/tests/e2e.rs`

**Evidence** Inferfolio provides optional journal attribution. Codex cumulative usage records lack Claude message IDs.

**Revisit** Revisit when clients expose stable response IDs or per-call sync metadata grows too large.

**Alternatives** Matching by model, timestamp or tokens alone can erase valid calls. Persisting raw keys or session IDs would expose private identifiers.

**Consequences** Hourly fleet buckets carry application, alias and digests with request times. Daily buckets retain receipts for backfills until the corresponding usage expires or the device is removed. Older readers ignore the extension. Without matching evidence both calls remain.
