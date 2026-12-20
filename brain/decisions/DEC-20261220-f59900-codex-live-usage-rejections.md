# DEC-20261220-f59900 Codex live usage rejections

**Kind** ADR

**Status** active

**Who** The maintainer requested unattended recovery. The TokenGauge and Remuda task brief defines the v1 file and timing. Codex chose the publication lock, read limits and failure handling.

**When** 2026-12-20

**What** TokenGauge writes `tokengauge-codex-401.json` beside the configured snapshot on a live Codex OAuth usage HTTP 401. Version 1 carries the lowercase SHA-256 of the precise access token sent and the first and last response times in UTC milliseconds. A different token, backwards clock or gap over 30 minutes starts a new interval. A missing login or any other live outcome invalidates it. Remuda alone decides whether to recover the login.

**Why** A server can reject an access token before its declared expiry. A stale snapshot may survive the failure, or there may be no previous quota. Neither case tells a consumer which token the server rejected or when.

**Where** `crates/tokengauge-core/src/codex.rs#usage_for` `crates/tokengauge-core/src/codex/rejection.rs#Observation` `crates/tokengauge-core/src/providers.rs#fetch_with_cache` `crates/tokengauge-core/src/fetch.rs#fetch_all_providers` `crates/tokengauge-core/src/statefiles.rs#codex_rejection_path` `crates/tokengauge-core/Cargo.toml` `Cargo.lock` `brain/impact.json`

**Tests** `crates/tokengauge-core/src/codex/rejection_tests.rs#live_responses_match_the_shared_fixture_even_through_stale_fallback` `crates/tokengauge-core/src/codex/rejection_tests.rs#a_delayed_response_cannot_restore_a_reset_or_replace_a_new_login` `crates/tokengauge-core/src/codex/rejection_tests.rs#a_foreign_reset_file_survives_first_fetch_and_lock_timeout` `crates/tokengauge-core/src/codex/rejection_tests.rs#a_contended_401_does_not_cancel_another_writers_rejection` `crates/tokengauge-core/src/codex/rejection_tests.rs#a_contended_token_switch_ends_the_previous_interval` `crates/tokengauge-core/src/codex/rejection_tests.rs#restored_permissions_do_not_revive_a_reset_interval` `crates/tokengauge-core/tests/fixtures/tokengauge-codex-401.json` `crates/tokengauge-core/tests/state_files.rs`

**Evidence** The maintainer reported a live usage rejection while the access token still had days to run. The reason for rejection is unknown. The loopback tests reproduce the observable status independently of its cause. See [credentials](../architecture/credentials.md).

**History** On 2026-12-20 Codex reproduced five cases from PR #128 in `crates/tokengauge-core/src/codex/rejection_tests.rs`. Besides lock contention and mixed-case paths, a late PAT or key response could clear a newer login and a delayed 401 could look like a clock reversal. Compare the credential source and the last timestamp seen at request start to preserve concurrent results. A directory that lost write access also left readable evidence after a success. If removal fails, empty a verified v1 record on its checked writable handle. The tests cover this failure and protect unrelated contents and linked files. A later test showed that checking only the reset filename deleted an unrelated file on first fetch. Codex replaced the empty marker with a versioned flag that remains in place between timeouts.

**Revisit** Coordinate any format, token source or time-boundary change with Remuda.

**Alternatives** Parsing an error message loses the endpoint and credential source. Putting the digest in a payload exposes it to renderers. Retrying OAuth would give TokenGauge a second recovery path alongside Remuda.

**Consequences** A single response sets both timestamps equal. Remuda requires distinct ordered observations spanning its configured active_after interval and a last response at most 30 minutes old. Atomic replacement keeps the file private (0600 on Unix). A separate writer lock carries only a reset counter. A request spanning a reset cannot restore evidence. Lock waits stop after 100 ms. A contended OAuth 401 skips the write but preserves only evidence for the same token. Preserving every interval across timeouts could join two sessions for a returning token. Writers prepare a private reset marker before publishing evidence, without replacing an existing path. This makes the marker available during lock contention even if directory permissions change. Only an exact v1 marker can change between pending and idle. The writer updates the flag through the checked file handle and never unlinks it. Unrecognized markers prevent evidence publication. A writer outside the lock can only empty evidence it opened before signalling. If removal and truncation both fail, the marker stays pending so the next successful writer cannot extend the old interval. On Unix a verified 0400 record loses owner read access through the checked handle so a new reader cannot accept it before cleanup. If the filesystem also forbids permission changes, readers may still see it until cleanup or expiry. Snapshot names matching the evidence, lock or marker names in any ASCII case disable tracking. Reads of previous evidence and the publication check of the live login stop at 1 KiB and 1 MiB respectively. Failures discard evidence where possible without changing usage results. The snapshot, fleet data, API and ordinary expiry flow remain unchanged.
