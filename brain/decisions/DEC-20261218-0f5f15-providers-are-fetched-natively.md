# DEC-20261218-0f5f15 Providers are fetched natively, one module each

**Kind** ADR

**Status** active

**Who** The maintainer, in #7. The commits are co-authored by Claude.

**When** 2026-07-16

**What** Each provider's usage limits are fetched over HTTP by its own module in the core, using the credential its CLI already holds, instead of shelling out to the `codexbar` CLI (or Win-CodexBar on Windows). `providers.rs` registers every provider's metadata and dispatch, and `provider.rs` holds the lenient parsing every fetcher shares. A fetcher never refreshes or rewrites a stored credential.

**Why** unknown as a stated motive. The CHANGELOG records the result: no external CLI is needed on Linux or Windows. Before the change the daemon's unit once could not find `codexbar` on its PATH and silently served frozen usage.

**Where** `crates/tokengauge-core/src/providers.rs#PROVIDER_META` `crates/tokengauge-core/src/providers.rs#fetch_single_provider` `crates/tokengauge-core/src/provider.rs` `crates/tokengauge-core/src/claude.rs#fetch` `crates/tokengauge-core/src/codex.rs#fetch` `crates/tokengauge-core/src/copilot.rs#fetch` `crates/tokengauge-core/src/cursor.rs#fetch` `crates/tokengauge-core/src/deepseek.rs#fetch` `crates/tokengauge-core/src/glm.rs#fetch` `crates/tokengauge-core/src/grok.rs#fetch` `crates/tokengauge-core/src/kimi.rs#fetch` `crates/tokengauge-core/src/minimax.rs#fetch` `crates/tokengauge-core/src/muse.rs#fetch` `crates/tokengauge-core/src/opencode.rs#fetch` `crates/tokengauge-core/src/openrouter.rs#fetch` `crates/tokengauge-core/src/antigravity.rs#fetch`

**Tests** Each provider module carries unit tests for its response mapping. `crates/tokengauge-core/src/providers.rs#provider_auth_status_covers_all_providers` proves every provider is registered. `crates/tokengauge-core/src/provider.rs#a_number_is_read_whether_it_arrived_quoted_or_not` proves the shared lenient parsing.

**Evidence** e5334cd (#7, 2026-07-16) "dispatch to native fetchers, drop codexbar", with 2faac24 removing the CLI from the docs and installer. The 0.11.0 CHANGELOG entry (2026-07-16) says usage limits are fetched natively and the `codexbar` CLI is no longer required. Later providers followed the same shape. See [providers](../features/providers.md).

**Revisit** If a vendor offers no usable API and only a CLI can read its limits.

**Alternatives** Shelling out to the `codexbar` CLI, as the upstream project did, which every platform had to install separately (Win-CodexBar on Windows).

**Consequences** Adding a provider is one module plus a `PROVIDER_META` entry. Each fetcher must handle its vendor's wire changes itself.
