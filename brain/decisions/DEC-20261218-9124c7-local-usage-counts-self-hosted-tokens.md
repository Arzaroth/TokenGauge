# DEC-20261218-9124c7 Local usage counts self-hosted tokens without a bill

**Kind** Rule

**Status** active

**Who** The maintainer, in #113.

**When** 2026-12-14

**What** An optional Local row counts tokens from self-hosted runtimes found in Pi, Codex and OpenCode transcripts, grouped by runtime ID, with no API charge. The runtime, not a familiar model name, decides whether a call is local, and Ollama cloud routes stay out.

**Why** A self-hosted model can carry a cloud model's name, so only the runtime tells whether the call cost money.

**Where** `crates/tokengauge-core/src/cost/local.rs`

**Tests** `crates/tokengauge-core/src/cost/local.rs#cloud_routes_are_not_local_even_when_using_the_ollama_daemon` `crates/tokengauge-core/src/cost/local.rs#pi_and_both_opencode_formats_count_each_local_reply_once` `crates/tokengauge-waybar/tests/e2e.rs#local_transcripts_make_token_sections_without_a_bill_or_subscription` `crates/tokengauge-waybar/tests/e2e.rs#local_reports_disabled_tracking_instead_of_a_fresh_zero` prove the grouping and the empty state.

**Evidence** Introduced in 3d46044 (#113, 2026-12-14) "account for self-hosted Pi, Codex and OpenCode tokens without API charges". See [local usage](../features/local-usage.md).

**Revisit** When another runtime writes transcripts TokenGauge can read.
