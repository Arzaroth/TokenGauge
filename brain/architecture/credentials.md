# Credentials

Where a provider's token comes from, how a provider holds several credentials,
and the contracts with [remuda](https://github.com/Arzaroth/remuda). TokenGauge
reads the credential store. Remuda can read the usage snapshot and the separate
[Codex rejection file](#live-codex-usage-rejections). The original store and
snapshot decision and its rejected alternatives are
[DEC-0003](../decisions/DEC-0003-credentials-under-a-provider.md);
the user view is [../features/several-plans.md](../features/several-plans.md).
Regression rules live in `GUIDE.md` ("A credential is where the tool put it"
and "A provider holds several credentials").

## Live credential sources

Each provider fetcher reads its CLI's own sign-in (table in
[../features/providers.md](../features/providers.md)). Claude is the subtle one:
`claude.rs` reads `TOKENGAUGE_CLAUDE_OAUTH_TOKEN`, then
`~/.claude/.credentials.json` (or `$CLAUDE_CONFIG_DIR`), then the OS store (macOS
keychain / Windows Credential Manager via `keyring`, compiled only there), and
takes the first that is **usable, not merely present**: Claude Code 2.1.x on
macOS and the Windows desktop app both leave the file a stub. An empty access
token is "not signed in - run `claude setup-token`", distinct from "expired".

- `--doctor` validates, never stats: `provider_auth_status` runs the same source
  walk offline.
- `claude_config_dir()` is the one resolver of `CLAUDE_CONFIG_DIR`, shared by the
  credential and transcript readers.
- On macOS the core serializes Claude, Cursor and Vibe Keychain reads. It
  disables interaction during each lookup and skips items that need a dialog.
  This includes the tray, daemon, manual refresh and diagnostics. Previously
  authorized items still work. Vibe uses the same in-process lookup. If a
  Keychain item is inaccessible, the reader still tries other Vibe sources
  and saved keys. With no usable fallback, fetch and diagnostics report the
  access problem and suggest `MISTRAL_API_KEY`.
  See [DEC-20261229-4b05cd](../decisions/DEC-20261229-4b05cd-quiet-keychain.md).
- On macOS a login under a config directory lives in its own keychain item,
  `Claude Code-credentials-` and the first 8 hex of the SHA-256 of the
  directory's NFC form, taken literally (`CLAUDE_SECURESTORAGE_CONFIG_DIR`
  first, set empty for the bare item), and the bare item is not read then
  (`macos_keyring_service`). Windows keeps the bare name.
- TokenGauge never refreshes a token, except Codex's in-place refresh of the
  **live** `auth.json` under `auth.json.lock` (remuda takes the same lock). It
  runs inside a margin before the token's `exp`, so a refresh that fails serves
  the token it has until that `exp` (`still_alive`).
- Antigravity's token is renewed by its owner: a fetch that finds it lapsed runs
  `agy usage` and reads the store again (`renewed_login`,
  [DEC-20261222-c255d4](../decisions/DEC-20261222-c255d4-agy-renews-its-own-token.md)).
  The login read is the one `agy` uses: the unified keyring item, the unified
  file, then the older item and file. A unified store whose marker file is
  missing comes last, since `agy` ignores it (`stores`). When that login has lapsed, a live
  token from a later store counts only if it names no other account (`chosen`,
  [DEC-20261225-48295b](../decisions/DEC-20261225-48295b-stored-agy-logins-are-read.md)).

## Live Codex usage rejections

A configured fetch observes the HTTP response from the live OAuth usage
request before error formatting and stale fallback. A 401 can therefore be
recorded even on the first fetch or when the previous quota stays visible.
The sibling `tokengauge-codex-401.json` has four fields in
[version 1](../../crates/tokengauge-core/tests/fixtures/tokengauge-codex-401.json).

- `version` is the integer 1.
- `accessTokenSha256` is lowercase hex SHA-256 of the access token bytes
  supplied to the request. The fixture uses ASCII `synthetic-access`.
- `firstRejectedAtMs` and `lastRejectedAtMs` are Unix UTC milliseconds at
  response time. They start equal. Another 401 for that same live token
  advances the last time. A gap over 30 minutes or a backwards clock starts
  a fresh interval.

TokenGauge checks the live token immediately before and after the atomic
replacement while holding the writer lock. It compares the login file's
modification time when available. On Unix it also checks the device, inode
and status change time. Elsewhere it checks creation time when available.
Any difference ends the interval, even if a rewrite kept the original token.
A switch away and back can escape detection if the token and all observed
metadata match at both checks.

A detected login change, missing login, successful response or other live outcome
invalidates prior evidence. Stored fetches leave it alone. PAT, API key and refresh responses
cannot establish it. A late PAT or key response leaves a newer OAuth login
alone. When two 401s finish out of order, the writer checks the last timestamp
it saw at the start of its fetch so a delayed result cannot roll back a newer
observation. A writer that times out while recording another OAuth 401
skips that observation. Only evidence for the same live token survives.
A writer that times out at the start, at completion or both signals a
reset if it finds evidence for a different token.

Writers prepare a private, versioned marker before publishing evidence.
They can then signal a reset on lock timeout even when the directory no
longer permits creation. The next lock holder advances the reset counter
and sets the marker back to idle before accepting another interval. TokenGauge never
deletes the marker. It changes only the final byte through the same file
handle that passed the privacy, size and format checks. An unrecognized file
at that path prevents publication and leaves ordinary usage available.

If the directory prevents deletion but the evidence file remains writable,
the writer validates and empties the v1 record through the same open handle.
A writer without the lock can empty only the record it opened before
signalling. On Unix, if deletion and truncation fail for a verified private
0400 record, the writer removes owner read access through that same handle.
A pending reset forces cleanup before reuse. If the filesystem denies even
permission changes, the old record can remain readable until cleanup or expiry.
Snapshot rewrites and peer merges never publish evidence.

Remuda checks that the current token matches and requires
`first < last <= now`, a last response at most 30 minutes old and a span of at
least `[refresh] active_after`. Missing or unsupported evidence gives no
reason for early recovery. Remuda owns that action. The existing Codex
expiry rules still use the access token. See
[DEC-20261220-f59900](../decisions/DEC-20261220-f59900-codex-live-usage-rejections.md).

## The credential store contract

- The store path is `[credentials] store`. Default
  `~/.local/share/remuda/credentials` on Linux and macOS (remuda's own fallback;
  `$XDG_DATA_HOME` and `$REMUDA_STORE` are deliberately not read, since the daemon
  and a frontend may see them differently), `%LOCALAPPDATA%\remuda\credentials`
  (via the known folder) on Windows. Empty string turns it off; a missing
  directory is no store; a leading `~` is home.
- Layout: `<store>/<provider>/<name>.json`, one file per credential, in the shape
  of the CLI's own file (`.credentials.json` for Claude, `auth.json` for Codex,
  Grok and cursor-agent, `credentials/kimi-code.json` for Kimi, the token file for
  Antigravity), so the existing
  parsers read it. GLM, opencode Go, DeepSeek and Copilot hold `{"key": "..."}`;
  MiniMax adds `region` (`global` or `cn`, the host its key answers on; absent
  reads as global), and OpenRouter an optional `management` key that adds the
  account balance beside the inference `key`. Claude's
  `mcpOAuth` block stays in the live file.
- `inferfolio::credentials` supplies the filename filter and byte digest. A credential file is a `.json` directly under `<store>/<provider>/`, not a
  dot-file and not `*.meta.json`. Dot-files (`.dirs.json`, locks, set-aside
  tokens, `.last-switch.json`) are remuda's own.
- **Sidecar** `<name>.meta.json`: `accountId` (Claude the account in its
  organization, `inferfolio::accounts::claude(accountUuid, organizationUuid)`,
  `<accountUuid>__<organizationUuid>`, or the bare `accountUuid` in a sidecar
  remuda wrote before it keyed on the organization; Codex the
  seat, `chatgpt_account_user_id`, not the workspace `tokens.account_id`; Grok the
  token `sub`; Kimi the `user_id` from `/me`; Cursor the id after `|` in `sub`;
  Antigravity the Google address, `id_token_email`, in lower case;
  an API key `key-` + first 16 hex of its SHA-256, computed by
  `inferfolio::accounts::api_key`), `email`, `capturedAt`, optional `label`, Claude's
  `oauthAccount` (TokenGauge reads only its `seatTier` and
  `userRateLimitTier`, for a Team seat's weight), and `credsDigest`.
- **`credsDigest`** is the SHA-256 of the credential file's exact bytes, 64
  lowercase hex. On mismatch the sidecar is not trusted for that credential (the
  group draws `unverified`, unasked). The bytes are read once and those bytes
  are parsed. A sidecar without the key predates it and is trusted.
- **Security (Unix).** Store root and provider directories owned by the user
  (the home directory's owner) and not group/other-writable; sidecars owned and
  not other-writable; credential files with no group/other bits. A failing
  directory is refused whole, a failing file skipped; both named by `--doctor`.
  No token reaches the snapshot, `--json`, `--doctor` or `stale_reason`, and
  `email` is never written anywhere.
- `<store>/.last-switch.json` is `{"<provider>": <epoch ms of last switch>}`. A
  missing or unreadable file, or a future-stamped entry, is no signal.
- `<store>/.attribution.jsonl` (the ledger) and `<store>/.proxy-requests.jsonl`
  (the proxy's request log) say which login spent what. Their lines are
  `inferfolio::usage::{ledger, requests}`, declared once for remuda's writer and
  this reader; read by `cost::remuda`
  ([DEC-0006](../decisions/DEC-0006-spend-is-attributed-from-what-remuda-recorded.md)).
  A file that cannot be read is a read gap, so the record is merged, not
  replaced.

## Matching the live login

Follows remuda's order: a stored credential whose refresh token, then access
token, equals the live one; else the verified sidecar whose `accountId` is the
live identity, else, for a store remuda keyed before organizations, the one
whose `accountId` is the live identity's bare account
(`inferfolio::accounts::claude_account`). An identity counts only when it
describes the token actually sent: Claude's `oauthAccount.accountUuid` and
`organizationUuid` in `.claude.json`, derived as the sidecar's is (which sits beside
`~/.claude`, or in `$CLAUDE_CONFIG_DIR`) only for a token from the file or the OS
store, never for the env override; Codex's seat claim only on a ChatGPT sign-in,
never a PAT's workspace; Antigravity's address comes from the same record as
the token. Kimi has no offline identity, so it matches by tokens
alone.

- A match makes the live payload that credential's; the stored copy is not
  fetched (the live source wins).
- A live fetch can name the account it asked for (`account_digest` on its
  payload; Antigravity does, since a renewal can take 20 seconds). When that is
  not the account matched, the login was switched meanwhile: the figures are
  dropped with an error, and the refresh after the switch asks again.
- A live login matching nothing is its own group, marked active; it counts in
  the combined figure only with an identity and no unverified stored credential.
- A credential file with no readable sidecar, or unparseable, is skipped. Two
  verified sidecars with one `accountId` read as one credential (the matched one,
  else first by name). All named by `--doctor`.

## Cadence

The live login is fetched every refresh. An inactive credential is fetched when
its last payload is older than `[credentials] inactive_refresh_secs` (1800,
remuda's refresh period, or `refresh_secs` while its 5-hour window is past 10%,
which means another machine or tool is spending from it; `in_use` in
`credentials.rs`), when one of its windows has reset, or when its name now
holds another account (`accountDigest`) or its text now says it has no plan;
otherwise the carried payload retains its usage, plan label and
`usage.updatedAt`. The current sidecar can update the panel weight.
An in-memory `carried` flag prevents the history writer from pairing
that weight with an older plan observation. A stored credential with an expired
access token is the `expired` state, not an error: remuda's timer refreshes
inactive credentials every 30 minutes, so expiry means that timer has not run.
An API key never expires; a refused key is an error.

An account whose last answer was a 429 with a `Retry-After` is not asked before
that time, live or stored, whether or not it has figures to show
([DEC-20261224-61269c](../decisions/DEC-20261224-61269c-wait-out-retry-after.md)).
The waits are kept by account digest in `tokengauge-holds.json` beside the
snapshot (`Holds`). A login that fails its offline checks reports that instead,
and its wait still stands once it is renewed. With no store, Claude's account
comes from `.claude.json` (`LiveHold.account`), and it is not put on the payload.
A token from `TOKENGAUGE_CLAUDE_OAUTH_TOKEN` names no account and is asked every
time, unless it is a stored login's, whose account then has the wait.

## From payloads to one row

`fetch_all_providers` tags each payload; `payload_to_rows_with_costs` groups a
provider's payloads into one `ProviderRow`. The top level is the active
credential's (bar text, refresh hint, notifications follow the plan in use; cost
attached once); `credentials` holds a row per credential, active first, then
store order. With no active credential the top level carries no figures.
`cost::anchor_burn_rates` and threshold notifications skip `active: false`.

## The snapshot contract (what remuda reads)

Each `payloads[]` entry gains:

- `credential` - the store `<name>`. Absent with no store, store off or empty,
  and for a live login matching nothing.
- `active` - on every payload of a provider remuda stores: `true` for the live
  login's fetch, `false` for a stored credential's. Absent for the others.
- `credentialState` - absent when usage was fetched; `"expired"`,
  `"unverified"` or `"no_plan"` when no request was made (no windows, `error` null). An unknown
  value is a state a reader cannot draw, not a failure.
- `credentialLabel` - the sidecar's `label`, when present and trusted.
- `planWeight` - the plan multiplier when known; an integer when whole, a
  fraction for Team seats (1.25, 6.25; remuda reads fractions from 0.10.0).
  Absent on an unmatched live login that cannot be told apart from a stored one.
- `usage.bankedResets` - on a Claude payload holding a usable banked reset:
  `available` (how many), `expiresAt` (the soonest grant's expiry, RFC 3339
  as Anthropic wrote it, or null) and `kinds`, the same count split by what a
  reset clears: `[{kind, count, expiresAt, clears, idle, grantId}]`, `kind` one of
  `session`, `weekly`, `full`, `fable`, `clears` the window keys every one of
  its grants resets (omitted when none are named), `idle` true when every one
  of them would clear nothing now (omitted otherwise), `grantId` the grant a
  spend of the kind should send (omitted when none is worth one), the whole list absent
  when the provider does not say (Codex).
  Absent otherwise
  ([../features/banked-resets.md](../features/banked-resets.md)).
- `usage.<window>.burn` - on each window with a reset and a duration (the
  extra windows' included): `perHour`, the percent of the window spent per
  hour lately, and `overMinutes`, the stretch it was measured over
  ([../features/window-history.md](../features/window-history.md)). Absent on
  a window without both, and on a snapshot from before 0.54.
- `usage.<window>.openedAt` - RFC 3339, on a window refilled in place with its
  reset left where it was (a banked Claude reset): when the instance opened.
  Absent otherwise ([../features/window-history.md](../features/window-history.md)).
- `accountDigest` - guards against carrying one account's figures under a name
  that now holds another. remuda compares it before spending a `grantId`.

Beside the snapshot, `tokengauge-window-history.json` holds `trails`, each
with `provider`, `credential` (absent for an unmatched live login), `window`
(`primary`, `secondary`, `tertiary`, or an extra window's id or title),
`windowMinutes`, `resetsAt` (RFC 3339) and `samples`, `[ms, percent]` pairs
oldest first, when each percent was first and last seen. A trail holds the
window's current instance only, and `openedAt` (RFC 3339) when it was refilled
in place. A trail may also carry `accountDigest`, TokenGauge's own as on the
payload. `closed` lists the windows of a day or longer that have ended, each
kept a year: `provider`, `credential` (absent for an unmatched live login),
`window`, `windowMinutes`, `openedAt` and `resetsAt` (RFC 3339, the reset it
was due at; a banked reset ends it sooner), `used` (the last percent seen),
`seenAt` (RFC 3339, when) and `accountDigest` when the trail had one. A trail
ended because its name now holds another account leaves no record. Absent
until a window has closed, and on a file from before 0.56.

With fleet sync on, `tokengauge-window-fleet.json` beside it has the same
shape: this machine's history with the trails and closed windows of the rest
of its fleet folded in. A reader that wants what the fleet saw reads it, and
falls back to `tokengauge-window-history.json` when it is absent, as it is
with sync off, no peer, or a history that cannot be read.

Each top-level `errors[]` entry gains `credential` and `active`; a stored
credential's message starts with its name (`perso: ...`). A payload served stale
after a failed fetch keeps `credential` and `active`, with `stale: true` and
`staleReason`. Fields remuda already read are unchanged. No payload or error
carries a token or an email.

`payload::tests::the_credential_keys_remuda_reads_are_spelled_as_decision_0003_says`
`payload::tests::the_banked_reset_keys_remuda_reads_are_spelled_as_decision_0003_says`
and `window_history::tests::the_keys_remuda_reads_are_spelled_as_decision_0003_says`
pin the names: renaming one is a change to decision 0003 and to remuda. Every
test config turns the store off (`CredentialsConfig::off()`, or
`[credentials] store = ""`).

## Planned resets

When the store is enabled, `plan_file` reads Remuda's private
`.planned-resets.json`. A missing file means no plans. An unsafe,
unreadable or malformed file also leaves provider deadlines in force.
`--doctor` reports the error without printing the contents. Provider
and optional login name select the payload. A due plan bypasses carrying
a matching inactive login until
the selected windows reopen or an hour passes. Existing rate-limit holds
and verification still apply. See [pace](../features/pace.md#planned-resets).

## Sources

- [Keychain guard and concurrency test](../../crates/tokengauge-core/src/credentials.rs) (`without_keychain_ui`, `parallel_keychain_reads_never_enable_dialogs`) and [Vibe lookup](../../crates/tokengauge-core/src/mistral/vibe.rs)

- [Planned reset reader and tests](../../crates/tokengauge-core/src/planned.rs)
- [Inactive refresh test](../../crates/tokengauge-core/src/credentials.rs) `a_planned_reset_rechecks_an_inactive_login`

- [Codex usage requests](../../crates/tokengauge-core/src/codex.rs) (`fetch_live`, `usage_for`), [evidence publication](../../crates/tokengauge-core/src/codex/rejection.rs) (`Observation`) and [loopback and filesystem tests](../../crates/tokengauge-core/src/codex/rejection_tests.rs)
- [`crates/tokengauge-core/src/credentials.rs`](../../crates/tokengauge-core/src/credentials.rs) (`StoreReader`, `key_login`, `an_inactive_credential_is_carried_until_it_is_due`, store walk, permission checks)
- [`crates/tokengauge-core/src/providers.rs`](../../crates/tokengauge-core/src/providers.rs) (`PROVIDER_META[].store`, `provider_auth_status`)
- `crates/tokengauge-core/src/{claude,codex,grok,kimi,cursor,glm,opencode,deepseek,minimax,openrouter,copilot,antigravity}.rs` (live login, stored fetch, `plan_weight`)
- [`crates/tokengauge-core/src/fetch.rs`](../../crates/tokengauge-core/src/fetch.rs), [`crates/tokengauge-core/src/rows.rs`](../../crates/tokengauge-core/src/rows.rs), [`crates/tokengauge-core/src/payload.rs`](../../crates/tokengauge-core/src/payload.rs)
- [`crates/tokengauge-core/src/snapshot.rs`](../../crates/tokengauge-core/src/snapshot.rs) (`CacheMeta.credentials`), [`crates/tokengauge-core/src/doctor.rs`](../../crates/tokengauge-core/src/doctor.rs)
