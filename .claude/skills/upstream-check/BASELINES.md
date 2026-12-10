# Upstream baselines

Rewritten at the end of every `upstream-check` run.

## Last checked: 2026-12-09

| Upstream | Baseline | Notes |
| --- | --- | --- |
| steipete/CodexBar | `v0.86.0` (2026-12-09) | v0.84.0-v0.86.0 triaged, 3 releases |
| basecamp/omarchy | `e828d50c` on `quattro` (2026-12-08) | Previous `9b525a93`. `v4.6.0` published 2026-12-05 and installed here, Qt 6.12.1. ~150 watched-path commits, none breaking |
| akitaonrails/ai-usagebar | `v1.58.0` (2026-12-07) | v1.48.2-v1.58.0 triaged, 19 releases |

## Where we forked from

- CodexBar: the native fetchers landed 2026-07-16..18 (`af11ce4`, `4c1c098`,
  `274a2dd`), against CodexBar v0.44.0 / v0.45.0. `pace.rs` (`b484b1e`) is a
  port of `UsagePace.swift`. Upstream changed it on 2026-10 (#4692, a daily
  target for monthly allowances), so the port is now one feature behind;
  `a0f3376f` (2026-11) fixed a DST day boundary inside that same feature.
- Omarchy: the widget landed 2026-08-21 (`efc16ae`), against omarchy
  `4.0.0.alpha`.

## Method notes

- The per-path `commits?path=` query **misses merge commits** (omarchy's
  `e78d89ee` surfaced only under `shell/Ui`). Cross-check with
  `compare/<base>...<head>` when its `files` count is under 300, otherwise
  scan the subjects of `commits?sha=quattro&since=`.
- Check the **installed** shell version (`/usr/share/omarchy/shell`) and the
  installed Qt, not only upstream HEAD: the Qt 6.12 break arrived through a
  distro Qt bump, not an omarchy one.
- One agent per upstream, each told to check our code before calling a gap,
  worked again. Omarchy's own commits are worth reading for **core** gaps too:
  the Codex `.jsonl.zst` change surfaced there (`ada0b511`) as well as in
  CodexBar.

## Backports 2026-12-09 (branch `fix/upstream-backports-2026-12`)

Everything below landed, one layer each, except item 8 (remuda first) and
the Antigravity policy question (the user's call):

1. **Grok sends a foreign key to grok.com** (ai-usagebar 1.58.0, `e059e5420`,
   `0d3bd0a8a`, `ce48d07a4`, #735). Grok Build's unified sign-in writes a
   `cursor::session` entry into `auth.json`; `grok.rs:146-168` `sent_entry`
   (and `preferred`, `87-92`) fall back to the first keyed entry when the
   `https://auth.x.ai::` one is missing or expired. Upstream accepts only
   `auth.x.ai::<client>` or the older `https://accounts.x.ai/sign-in`, rejects
   a non-xAI `oidc_issuer`, expires at min(`expires_at`, JWT `exp`).
2. **serde_json RUSTSEC-2026-0649 / -0650** (ai-usagebar `2c3d2e1e6`).
   `Cargo.lock` pins 1.0.149, patched in 1.0.157. No CI advisory audit.
3. **Claude keychain item under `CLAUDE_CONFIG_DIR` on macOS** (CodexBar #5278,
   ai-usagebar `9b30eab40`): service `Claude Code-credentials-<sha256(dir)[:8]>`,
   dir from `CLAUDE_SECURESTORAGE_CONFIG_DIR` else `CLAUDE_CONFIG_DIR`. We read
   only the bare name (`claude.rs:100`, `226`). Windows keeps the bare name.
4. **Copilot token-billed seat reads 0%** (CodexBar #5291): `percent_remaining:
   100`, `credits_used: 0`, `overage_count > 0` is unavailable, not unused
   (`copilot.rs:84-96`).
5. **Antigravity** (all three together): Ultra has no Gemini group, so
   `antigravity.rs:254`'s `unwrap_or(0)` shows Claude/GPT as the plan's gauges
   (omarchy `16738704`); `1970-01-01` resets mean not started, not "Resets now"
   (`to_window`, `213-223`, ai-usagebar `d10eed44b`); the bare `antigravity`
   User-Agent (`318`) hides some quota groups, upstream sends
   `antigravity/hub/2.38.0 <os>/<arch>` (CodexBar #5288).
   **Policy question, open:** ai-usagebar 1.56.0 made direct `cloudcode-pa`
   calls opt-in, "for users whose agreement with Google permits direct
   access", reading `agy`'s own local quota sources instead. Ours has no other
   source.
6. **Claude banked resets gated on CLI version** (CodexBar #5273, issue #5260):
   `cedar_ember` now answers `ineligible_reason: "cli_version"` for an old
   User-Agent. Data points: 2.1.100 and 2.1.281 refused, 2.1.319 and 2.1.335
   accepted. Landed as a bump to 2.1.337 plus `BankedResets.client_too_old`,
   which the note draws as "Update TokenGauge to see banked resets".
7. **Uncapped Enterprise spend-only Claude seat** (CodexBar #5266): null
   `monthly_limit` is dropped (`claude.rs:936`), then "no usage windows"
   (`965-972`) keeps the row stale forever.
8. **One Claude account in two organizations** (ai-usagebar 1.55.2,
   `8aff07b98`, #694): sidecar `accountId` is `accountUuid`, so
   `credentials.rs:401-440` dedups a personal plan and a Team seat into one.
   **Not landed:** remuda keys every entry on `accountId` (capture, switch,
   export, `commands.rs`, `ops.rs`), so it already merges the two before
   TokenGauge reads the store. The fix starts in remuda (account +
   `organizationUuid`), then decision 0003's `accountId`, then `resolve`.
9. Codex keeps a still-valid access token when the refresh fails
   (`still_alive`, ai-usagebar #656); a changed key that fails is not served
   the previous key's figures when both digests are known and differ
   (`accountDigest` on the live payload and error,
   `StoreReader.live_is_cheap`, #721/#728/#738). Not taken: a changed env-var
   key still does not make the snapshot stale, so the old figures stay current
   until the next fetch.

### Already covered (checked this run)

Codex `pro`/`prolite`/`promax` (`codex.rs:958-960`), Fast/Ultrafast tiers
(`cost/pricing.rs:59-86`), symlinked transcript roots (`cost/mod.rs:132-176`,
subdirectories not followed), Claude request-id dedupe, weekly-only plans,
Cursor monthly labels (`cursor.rs:504`), Kimi `limits: null` (`kimi.rs:178`) and
new monthly shape (`431-439`), Claude `<synthetic>` (`cost/claude_code.rs:89`),
expired Grok login (`grok.rs:157`), Codex `reset_at` anchoring, DeepSeek
currency. `claude-mythos-5-2` is online but not in the vendored `prices.json`;
the next regeneration fixes it.

### Omarchy surfaces (2026-12-09)

qmllint (Qt 6.12.1) against the installed 4.6.0 shell resolves every symbol the
widget uses; manifest keys unchanged (`0810fdb9`, `4918a612`, `cbc96b06`
harden the scan only). The installed widget loads clean apart from one
`IpcHandler ... another handler is registered` warning per extra monitor.
Additive: `b2b38a2b` `omarchy plugin add --section/--index/--before/--after`
(README install line), `b02dd992`/`703e2e63` bar tooltips, `4e633234` batched
Style, `cbd7139a` services before widgets, `7e2c163e` upstream qmllint CI.

Adoption pass, now possible (all exist in 4.6.0):

- `ShellIpc` / `IpcRegistry.leads`: landed as a guarded `enabled` on the plain
  `IpcHandler`, which still loads on pre-4.5 shells; 4.5.0's registry has no
  `leads` / `touch` (4.6.0 added them), so the guard checks the functions too.
- `KeyboardPanel.content` lazy load (`Panel.qml:567`): waits until pre-4.5
  shells are dropped, since an unknown property fails the whole widget there.
- `BarWidget.fixedEdge`: root is `Ui.Panel`, so declare the property and anchor
  the button; low value.
- `Commons.Translations`: skip, a second sentence table beside `i18n.rs`.
  `Commons.I18n.language` could feed `[panel] language = "auto"`, but needs a
  per-request language hint since the daemon answers `--json`.

Their agents widget: schema unchanged, 23 providers. Ideas: account name as
tooltip on the plan (`1706b03d`, our `credentialLabel`), model-scoped
allowance as a tick on its parent (`a895a06f`). Omarchy agent accounts
(`9e74d57d`, `4beb2a15`) now park inactive Claude logins in
`~/.local/state/omarchy/agent-accounts/accounts/claude/`; a remuda question.

### Worth considering (features, not defects)

- Claude `seven_day_breakdown.rows`, weekly share per product (CodexBar #5170).
- DeepSeek Platform spend (CodexBar #5057).
- Carried from 2026-11-04: Codex banked resets, Claude cloud session credits
  and `spend.balance`, SuperGrok on-demand spend, `pace.rs` daily target,
  Kimi monthly split, opencode Go cost history, Claude Desktop token,
  `schema_version` on `--json`.
- New providers upstream: CodexBar added Morse, TrustedRouter, MiMo Token Plan,
  Notion AI, Google Developer Program credits, SiliconFlow, Tripo; ai-usagebar
  added Mistral, Experiential Labs, Fireworks, MartLLM. Earlier list:
  Vercel AI Gateway, Ollama Cloud, Synthetic, Cline, Devin, Model Studio,
  DeepInfra, Nous, Fireworks, DeepRelay, Factory Droid, Qwen.

## Deliberately not taken

- The rest of CodexBar `#2900` (ChatGPT dashboard spend controls, needs a
  browser cookie).
- Every macOS-only source: browser-cookie imports, claude-swap, iCloud sync,
  Claude Desktop Cowork transcripts (#3209, #4712, would also break ccusage
  parity).
- Omarchy's `agents` manifest sync settings: our fleet sync is in
  `config.toml`.
- In-panel account sign-in, autoswitch and device-code login: remuda owns
  credentials, TokenGauge only reads them (decision 0003).
- z.ai BigModel CN prepaid CNY balance (CodexBar #4796), ai-usagebar's MCP
  server and `--priorities` ranking.
- xAI management-API prepaid balance (CodexBar #5180), Codex promotional
  date-bounded rates (LiteLLM's table is the source).

## Earlier runs

2026-11-04 (branch `fix/upstream-backports-2026-11`): opencode 2 `opencode.db`
login, Codex credits unit, Codex `.jsonl.zst` and `archived_sessions`, GLM key
redaction, Codex Fast mode, Cursor X Subscription pool, vendored entries
LiteLLM dropped, Omarchy reduced motion.
2026-10-20 (branch `fix/upstream-backports-2026-10`): Omarchy `Commons.Color`
under Qt 6.12, Kimi ratio pools and older CLI home, `provider::lenient_list`,
Cursor macOS auth / WAF 403 / Enterprise team spend, Claude extra usage, Codex
spend cap, elapsed windows, Grok monthly period, early-window pace, unreadable
transcript root, long-context tiers, rustls 0.23.46. 2026-09-14: z.ai
implausible reset, `format_tokens` 1000.0K, 403 vs 401, Codex subagent history
boundary, the `null`-for-a-list serde trap. 0.30.x (2026-09-02): QML
`PlainText`, Codex #3120, Codex JWT expiry. 0.29.x: z.ai `CREDIT_LIMIT`, Codex
PATs, `spend_control`, Codex monthly window, Kimi lane names. See git history
of this file.
