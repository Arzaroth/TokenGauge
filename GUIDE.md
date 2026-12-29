# TokenGauge

How TokenGauge works lives in `brain/` (start at `brain/BRAIN.md`); this file
holds the rules a change can break. **The brain is load-bearing (hard rule):** a
change that makes a brain doc wrong fixes that doc in the same branch, and an
inconsistency you spot gets fixed with the code as the source of truth. See
"The brain (knowledge base)" below.

## Frontend parity (hard rule)

TokenGauge ships one gauge across six surfaces. **A user-facing feature lands
on all of them, or it is not done.**

| Surface    | Where                                        | Draws the panel |
| ---------- | -------------------------------------------- | --------------- |
| Waybar     | `crates/tokengauge-waybar` (bar + tooltip)    | yes - the tooltip *is* waybar's panel |
| Plasma     | `plasma/org.tokengauge.plasmoid`              | yes |
| GNOME      | `gnome/tokengauge@arzaroth.github.io` (TypeScript, see below) | yes |
| Quickshell | `omarchy/arzaroth.tokengauge`                 | yes |
| Tray (Windows, macOS menu bar) | `crates/tokengauge-tray` | yes |
| TUI        | `crates/tokengauge-tui`                       | yes - exempt from layout parity only |

Shipping a feature on one frontend and leaving the rest "for later" is the
failure mode to avoid: the desktop frontends install separately from the binary,
so a gap there is invisible from the crate that grew the feature.

Data belongs in `tokengauge-core`; `tokengauge --json` is the single
snapshot every non-Rust frontend renders from. A frontend never reads a
credential, a cache file, or a provider endpoint itself.

### The panel spec is the abstraction

`crates/tokengauge-core/src/panel.rs` resolves the whole panel once:
`panel_spec(&ProviderRow)` returns an ordered `Vec<Section>`, each carrying a
`SectionKind` and rows whose display strings, fractions, tones and tooltips are
already computed. Rust frontends call it directly; QML and JS frontends read it
off the `panel` field of each row in `--json`.

**Section order and content are decided there, never in a frontend.** A
frontend implements exactly three primitives and loops:

| `SectionKind` | Shape |
| ------------- | ----- |
| `Meters` | label + value on one line, full-width bar under it, then `footnote` and the tinted `badge`. The limit gauges. |
| `Bars` | one line per row with the share bar filling the row behind the text. Tokens by day, tokens by model. |
| `Rows` | label, value, tinted `badge`, dim `suffix` on one line, no bar. The cost figures. |

Canonical sections, in order (`panel::SECTION_IDS`), each dropped when it has no
data: `status`, `plans`, `limits`, `cost`, `tokens_by_day`, `tokens_by_model`,
`tokens_by_device`. `plans` and a repeated `limits` exist only for a provider
with several credentials (see below). `status` is how a stale row says why - the fetch error that
`apply_stale_fallback` drops rides on the payload as `stale_reason` and is
rendered as a section rather than as a per-frontend badge, because a `stale`
chip on its own is the same word whether the network blipped once or a
credential expired weeks ago.

Adding a section means editing `panel.rs` and nothing else. Adding a *kind*
means touching all six frontends - `panel::tests::every_panel_frontend_handles_every_section_kind`
reads each frontend's source and fails when one of them never mentions a kind,
which is the backstop for a rule no compiler enforces: `SectionKind` is a Rust
enum, a QML string and a TypeScript union, and none of the three makes a
frontend that never mentions a kind fail to build.

The TUI's exemption is *layout*, not content: it draws `tokens_by_day` as a bar
chart rather than a row list, and keeps its sidebar, gauges and keybindings, but
every string a user reads there is the spec's. It used to carry its own copies
of `Tone::for_pace` and `Tone::for_trend`, its own section labels and its own
money formatter, and all four had drifted from the spec by the time anyone
noticed.

What stays per-frontend is **chrome**, not content: the header, the update
banner, the provider selector, the settings pane and the input hints are
interactive and toolkit-shaped. Everything a user *reads* comes from `panel.rs`.

`Tone` is a semantic tier (`good` / `warn` / `critical` / `dim` / `normal`), not
a colour. Each frontend maps it onto its own palette - the Omarchy widget
deliberately collapses `good`/`warn` onto the bar foreground, because omarchy
themes carry a foreground and an urgent colour and nothing between them.

The Quickshell widget reads that palette as `Commons.Color` (`import qs.Commons
as Commons`), never bare `Color`. Qt 6.12 added a QtQuick `Color` type that
shadows the shell's whatever the import order, and every bare `Color.*` in the
panel read undefined; the alias works on older shells too.

### Chrome that is still content

The refresh control is chrome - every toolkit draws its own - but what it says
on hover is not. `panel::refresh_hint` turns a row's `updated_iso` into the one
sentence all six read, carried to the JSON frontends as `refresh_hint` on each
row and asserted by `panel::tests::every_frontend_says_when_it_last_refreshed`.
It is resolved per render for the same reason a reset countdown is: the age in
it keeps moving after the fetch that wrote the payload. Waybar has no button to
hover, so its tooltip carries the sentence as a line.

The bar icon is the same shape of problem. Every toolkit draws its own - a
plasmoid compact representation, a St label, a `WidgetButton`, a tray icon -
but what it says on hover is content, and it was the last piece of content no
frontend agreed on: Plasma picked the lines out of `panel` in QML, the tray
re-derived `session_used` / `weekly_used` in Rust and named only those, and
GNOME and the Quickshell widget said nothing at all, which reads as broken
rather than deliberate. `panel::bar_tooltip` resolves it - every limit window
with its tier, then today's spend - carried to the JSON frontends as
`bar_tooltip` on each row and asserted by
`panel::tests::every_frontend_with_a_bar_icon_says_the_same_thing_on_hover`.
It is built off `panel_spec`, not off the row, so the summary can never name a
window the panel under it does not draw. Waybar and the TUI are absent from
that test because neither has an icon to hover: waybar's tooltip *is* the
panel, so summarising it would be the same figures twice on one surface.

The instant is the *payload's*, never the process's. The TUI header measured
`Instant::elapsed` since its own last fetch and so read "updated just now" over
a snapshot ten minutes old - a refresh that finds the snapshot fresh serves the
cache, and that is still a refresh as far as the process is concerned.

### The GNOME extension is compiled

It is TypeScript against `@girs/gnome-shell`, and the only frontend in the
repository that is not installable as it sits. `scripts/build.sh` compiles it
and assembles all three desktop payloads under `build/frontends/<payload>` -
the release archive's own layout, so one path serves both. The `.ts` sources
are dropped from the payload; the GSettings schemas stay XML, because the
compiled blob belongs on the machine that runs the extension and
`selvedge::frontend`'s `install_into` is what builds it.

`Frontend.compiled` is what makes that safe: `payload_in` looks under `build/`
for a compiled frontend and never falls back to its source directory, so
`--install-frontend gnome` and `--update` from a checkout refuse instead of
landing TypeScript in `~/.local/share/gnome-shell/extensions`, which the shell
loads as an error. Release archives are unaffected - they carry the compiled
extension and resolve through the archive branch as before.

The `--json` contract is declared once, in `gnome/*/panel.ts`, by hand: the
other side is a Rust struct and there is nothing to generate them from, which
is why the fields are named exactly as the JSON names them and only the fields
this frontend reads are declared. The four `panel::tests` that grep frontend
sources read the `.ts`, not the build output.

### A sentence a user reads goes through the table

`i18n.rs` holds English and French, keyed by the English
(`brain/features/i18n.md`, decision 0007). In Rust that is `tr` and `tf!`, in QML
`usage.t` or `root.t`, in GNOME's extension `_`. `i18n::tests::every_sentence_has_a_translation`
reads those sources, so a new sentence with no French fails. It cannot see a plain
literal that skips the table, or a title a fetcher writes into a payload, which is
why Codex's `Monthly` shipped English until it was read in a real snapshot. Compare
against a section's `id` and never its title, which changes with the language. A test
that runs the binary sets `LC_ALL=C`, or it reads in the developer's language.

### Rows the spec drops

A window the provider does not report (`used: None`) and a `placeholder: true`
extra window are both omitted. Every panel used to disagree about this; now none
of them decide it.

### A balance carries its unit

`Credits.unit` says what a balance counts, and `panel.rs` alone turns it into
words. Codex's `credits.balance` is a count of Codex credits, and drawing it
through the money formatter read a 62,500-credit balance as `$62500.00` on
every surface. A fetcher that reports a balance sets the unit; USD is the
default, which is also what a snapshot written before the field reads as.

## Snapshot, staleness, and how a change reaches a frontend

The snapshot lives at `$XDG_STATE_HOME/tokengauge/tokengauge-usage.json`
(`cache_file`), and every other state file is derived from its **parent**: the
daemon socket, the refresh sentinel, the selected provider, the notify state,
`tokengauge-prices.json`, `tokengauge-prices-missed.json`,
`tokengauge-window-history.json`, and `tokengauge-revision`. It is state, not cache: it
holds the only record of past days' tokens and costs.

`cache_is_stale()` in core is the single fetch-or-serve decision. A snapshot is
stale when it is missing, older than `refresh_secs`, **or** was written before a
provider that is enabled now was switched on - `CacheMeta.providers` records the
set each fetch ran with - **or** a window it reported has reset since it was
written, because those percentages describe a window that no longer exists,
or a banked reset it reported has expired, which leaves its count unknown -
**or** the credential store changed under it (a credential added, removed or
renamed against `CacheMeta.credentials`, or a switch in remuda's
`.last-switch.json` after the write). Age
alone was the old rule, and it is why enabling a provider used to do nothing for
ten minutes. The rollover test compares against the write, not against now
alone: a provider reporting an instant already past reports the same one on the
next fetch, and asking again on every render would never stop. `retain_enabled()`
still handles the other direction, filtering a provider switched off out of a
snapshot that is otherwise fine.

Every write goes through `write_cache_full`, which writes atomically and then
rewrites `tokengauge-revision`. Frontends watch that file (Quickshell `FileView`,
GNOME `Gio.FileMonitor`, and `--wait-change` for the Plasma applet, whose toolkit
has no watcher) and re-run `--json` when it moves. Their poll timers stay: with
no daemon running, a poll is what ages the snapshot out and triggers the next
fetch.

### Rendering is not fetching

A reset countdown is measured against the clock at the moment `panel.rs` builds
the row, not against the fetch - the instant it counts down to is absolute, so a
snapshot minutes old still yields the right countdown. What that costs is a
render: a frontend that rebuilds its rows only when it refetches shows the
countdown it last rebuilt with, which is how "Resets in 6m" survived next to a
dashboard saying 3 minutes.

So every frontend re-renders on a **short** cycle while it is on screen, and
that cycle has nothing to do with `refresh_secs`: Omarchy, Plasma and GNOME
re-run `--json` every 30s while the panel is open, the TUI and the tray rebuild
from the snapshot every 15s, and the daemon renders each socket snapshot request
rather than replaying the output it rendered at its last fetch. None of that
asks a provider anything - `cache_is_stale()` alone decides that, which is why a
render can be cheap and frequent while a fetch stays rare.

**Who does the fetch matters as much as when.** `--json` asks the daemon over
the socket and only fetches in-process when there is no daemon to ask, because a
frontend's subprocess inherits the *compositor's* environment while the daemon
inherits the systemd unit's - and `environment.d`, where an S3 sync credential
usually lives, reaches the second and not the first. A frontend that fetched
wrote its own missing-credential error into the snapshot every other frontend
reads. The other half of that rule is in the daemon: its wait between fetches
re-checks `cache_is_stale()` every 15s rather than sleeping `refresh_secs`
blind, because a window resetting mid-cycle makes the snapshot stale at an
instant no timer wakes for, and the frontend polling every 30s used to be the
only thing that noticed.

Opening a panel asks for more than a render: `--panel-opened`, sent by Plasma,
GNOME, Omarchy and the tray, refreshes once the snapshot is five minutes old
(`panel::tests::every_panel_asks_for_current_figures_when_opened`). The floor is
the rule to keep. Claude's usage endpoint rate-limits, and every open with no
floor is another request per credential. For the same reason a 429 holds a
provider's figures current for thirty minutes (`apply_stale_fallback`) instead
of calling them stale for a wait the provider asked for. A fallback is never
figures for a different *known* account: the live login's `accountDigest`
rides on its payloads and its error, as a stored credential's does on its own,
and a key swapped for one that fails used to show the previous key's figures
under the new key's error. Only two known digests that differ are refused
(`fetch::tests::another_accounts_figures_are_not_a_fallback`). A side with no
digest (a snapshot written before the field, or Claude, Cursor and Copilot with
no stored credentials, which skip the identity read) still falls back, possibly
to another account's figures.

`--set-provider` fetches before it returns, because frontends run
`--set-provider && --json` in one subprocess and the `--json` has to see the new
provider. The daemon's SIGHUP reload then finds a snapshot that already covers
the new set and re-renders instead of fetching again.

## A credential is where the tool put it, which is not always a file

The Claude token used to be read from `~/.claude/.credentials.json` and nowhere
else. That broke twice for the same reason: Claude Code 2.1.x moved the token
into the macOS keychain and left the file a stub, and the Windows desktop app
delegates auth to the app over an IPC socket and writes a stub too. A present
file says nothing about whether it holds a token. `claude.rs` now reads
`TOKENGAUGE_CLAUDE_OAUTH_TOKEN`, then the file, then the OS credential store
(macOS keychain / Windows Credential Manager, via `keyring`, gated off Linux so
no dbus is pulled), and takes the first that is **usable, not merely present** -
a hollow file must never shadow a good keychain entry. An empty access token is
"not signed in - run `claude setup-token`", a distinct state from "expired",
because re-login does not repopulate a file the desktop app owns.

The usage request's `USER_AGENT` is Claude Code's own (`claude-cli/<version>
(external, cli)`), not a TokenGauge name: the endpoint lists banked resets
(`cedar_ember`) only to a client it takes for the CLI, and `claude-code/2.1.0`
got `ineligible_reason: "surface"` on accounts holding one
([brain/features/banked-resets.md](brain/features/banked-resets.md)).

Two rules fall out of this and are easy to regress:

- `--doctor`'s Credentials check must **validate, not stat**. `provider_auth_status`
  for Claude runs the same source walk (no network) so a hollow file reads red,
  not green. A check that greenlights a credential the fetcher rejects is worse
  than no check.
- The credential reader and the transcript reader must agree on
  `CLAUDE_CONFIG_DIR`. They did not; the fix is `claude_config_dir()`. If you add
  a state file under `~/.claude`, route it through there.

On macOS the keychain item is not always the bare `Claude Code-credentials`.
The directory that names it is `CLAUDE_SECURESTORAGE_CONFIG_DIR` when set and
nonempty, else `CLAUDE_CONFIG_DIR`; `CLAUDE_SECURESTORAGE_CONFIG_DIR=""` selects
the bare item whatever `CLAUDE_CONFIG_DIR` says. With a directory, Claude Code
files the login under that name plus `-` and the first 8 hex of the SHA-256 of
the directory's NFC form, and never under the bare one, so a reader asking only
the bare item reads such a user as signed out, or as someone else.
`claude::tests::a_config_dir_login_is_in_its_own_keychain_item` asserts both.

The keychain / Credential Manager path is `cfg(any(windows, target_os =
"macos"))` and compiles away on Linux, so it is built only by the Windows and
macOS CI jobs - treat that path the way the tray crate is treated: build it on
the platform that has it, or it is unverified. CI compiles the macOS half; no
test reads a real keychain. Route all macOS provider password reads through
`credentials::keychain_password`. It suppresses interaction while the lookup
runs. A child process would lose that protection. Never retry with UI enabled.

## A provider holds several credentials, and TokenGauge only reads them

[DEC-0003](brain/decisions/DEC-0003-credentials-under-a-provider.md) is the design, and
`brain/architecture/credentials.md` holds the store and snapshot contracts with
[remuda](https://github.com/Arzaroth/remuda), which keeps every captured login
under `[credentials] store` and reads TokenGauge's snapshot back.
`credentials.rs` reads the store; `providers.rs` gives every provider remuda
stores a `StoreReader` (Mistral and Muse have none, because remuda stores neither); `fetch_all_providers`
asks the live login as before and every
other stored credential beside it, tagging each payload with `credential`,
`active`, `credentialState`, `credentialLabel` and `planWeight`.
`payload::tests::the_credential_keys_remuda_reads_are_spelled_as_decision_0003_says`
pins those names: renaming one is a change to that contract and to remuda.

Rules that are easy to regress:

- **Nothing here writes, moves or refreshes a stored credential.** A refresh
  token rotates on use; remuda owns the inactive ones and the CLI owns the
  active one. A stored credential whose token expired is the `expired` state,
  not a fetch error and not a reason to refresh.
- **The live login is found the way remuda finds it** - refresh token, then
  access token, then the identity - and an identity counts only when it
  describes the token actually sent: `.claude.json`'s `accountUuid` never for
  `TOKENGAUGE_CLAUDE_OAUTH_TOKEN`, the Codex seat claim never a PAT's
  workspace. `.claude.json` sits beside `~/.claude`, not in it.
- **A sidecar is trusted only when `credsDigest` matches the bytes that were
  read, and those bytes are the ones parsed.** Read the file once.
- **Every test config turns the store off** (`CredentialsConfig::off()`, or
  `[credentials] store = ""` in the e2e and fixture configs). The default is
  the developer's own store, and a test reading it depends on their logins -
  and, through `cache_is_stale`, makes the e2e binary fetch.
- **A provider is still one row.** `payload_to_rows_with_costs` groups the
  tagged payloads; the top level is the active credential's, so the bar text,
  refresh hint and notifications follow the plan in use, and the per-credential
  rows sit under `credentials`. `panel_spec` draws the `plans` header and one
  `limits` section per credential, told apart by `Section.group`. There is no
  new `SectionKind`: a group title carries its short markers, a long one
  (the banked resets) rides `Section.note` under it, and every frontend draws
  the result as it is.
- **Session cost and threshold notifications skip `active: false`.** One
  figure per provider, and it follows the plan being spent from.
- **remuda's page is opened by `remuda open` and nothing else** (decision
  0004, `brain/features/remuda-page.md`).
  `remuda::status` decides whether a page is up from `serve.json`, the pid's
  start time and a connect, and never reads `serve.url` beside it, which holds the page's
  token. It is resolved per render into `--json`'s `remuda`, not stored, and
  `json_snapshot` takes it as a parameter (the daemon through a probe on
  `DaemonState` its tests stub) so no test reads the developer's
  `$XDG_RUNTIME_DIR`; the e2e harness and `make-panel-fixture.sh` point that
  variable at a temporary directory for the same reason. The button is on four
  surfaces, not six: waybar has no button (`--open=remuda` is for a click
  binding) and the tray builds only where remuda does not run.
  `panel::tests::every_frontend_with_a_header_offers_remuda_while_it_serves`
  is the list. Its `+` beside it runs `remuda open --add` the same way: picking
  a provider and signing in are remuda's, and TokenGauge never grows a picker.
- **The combined header weighs by nominal plan multiplier** (`plan_weight` in
  `claude.rs` against Pro, `codex.rs` against Plus, keyed on the wire's
  `plan_type`: `prolite`, `pro` and `promax` are Pro 100, 200 and 500, and
  `business` is Enterprise, not a Business seat; `glm.rs` in weekly credits
  by thousand; `cursor.rs` against Pro; `kimi.rs` against Plus; `grok.rs` by
  price, since xAI publishes no multiplier; `antigravity.rs` against Pro,
  keyed on the tier id, since both Ultra plans send one name) unless `[panel] plans_total =
  "absolute"`, where every asked credential counts 100% and needs no weight.
  Weighted, a plan with no known weight is out of the total and says so,
  rather than guessed at 1x.
  A Claude Team seat's weight comes from the profile in `oauthAccount`
  (`.claude.json` for the live login, a verified sidecar for a stored one;
  a stored credential goes through `StoreReader.weigh`, which reweighs every
  payload a verified entry yields, carried ones included), because the
  profile names the seat where the token only hints. A premium seat reports
  `seatTier: "team_tier_1"` and a token tier of the organization's
  `default_raven`, so a tier naming an `Nx` makes it premium first -
  `userRateLimitTier`, or the token's own when the token says `team` (one
  that says nothing may be a Max) - then `seatTier` `team_premium` /
  `team_standard`, then the token.
  The rule is `inferfolio::plans::team_seat`, shared with remuda, and it
  applies only while the login's token is still on Team (`may_hold_seat`).
- **opencode 2 keeps its login in `opencode.db`.** The variable wins, then the
  database (opened read-only), then `auth.json`. opencode 2 imports
  `auth.json` once (the `*_import_legacy_credentials` migration) and never
  reads it again, so a database past that import is the only answer, even an
  empty one: a stale `auth.json` beside it would name a key opencode no longer
  uses. A database before the import (no `migration` table, or no such row)
  reads as no login and `auth.json` is asked; one that exists and cannot be
  read is an error, never that fallback. Per integration
  (`opencode-go` before opencode 1's `opencode` id) the login is the row
  opencode itself selects, `active` first, then newest `time_created`, then
  `id`: an imported row has `active` NULL, and requiring `active = 1` missed
  it. remuda switches the key in that same row, so the two must agree. An
  OAuth login counts only inside `expires`, and its access token names no
  account: it rotates, and a digest of it would be a new login each refresh.
- **An API key is filed under a digest of itself.** GLM, opencode Go, DeepSeek,
  MiniMax, OpenRouter and Copilot have no account behind a key (a Copilot
  token is a GitHub token, but asking GitHub whose it is costs a request), so
  remuda names one `key-` and the first 16 hex digits
  of its SHA-256, and `credentials::key_account` must say the same, or the
  live key never matches its stored copy.
- **The `[panel]` options are content, so `panel_spec` reads them**, never a
  frontend: `panel_spec(row, &config.panel)`, and `bar_tooltip` the same.
  `active_credential_only` drops only a *healthy* inactive group - one that
  is stale, was not asked, or (when there is an ALL PLANS section) reports a
  window none of its meters draws stays, and `status` keeps
  every group's reason - because a hidden group's figures still feed the
  header, and hiding why they are old is the failure. A `NoPlan` group is
  the one unasked group it drops: a free account has no figures and nothing
  will give it any, so keeping it only repeated "no plan" under the active
  one forever (`panel::tests::active_only_drops_a_credential_with_no_plan`).
  The header's title carries the count it pools, not the count of groups
  (`panel::tests::the_total_counts_only_the_credentials_it_pools`), and a
  group with a window no meter draws stays
  (`panel::tests::active_only_keeps_a_credential_with_a_window_no_meter_draws`).
  ALL PLANS pools windows by title, so a title one credential reports twice
  (Claude's scoped weeklies can share one) leaves that credential out of the
  meter rather than merging its two figures
  (`panel::tests::a_title_one_credential_reports_twice_is_never_pooled`).
  `split_bars` rides on `PanelRow.segments`, a field no compiler makes a
  frontend read - `panel::tests::every_panel_frontend_draws_split_bars` is the
  backstop, and it matches each frontend's drawing call, not the word. The
  pixel frontends draw `Segment.width`; waybar and the TUI draw in cells
  through `panel::segment_cells`, which fills the bar exactly so a split bar
  lines up with the plain ones. The settings panes flip the options through
  `--set-panel` (the tray through `config_set_panel`) and read them back from
  `--json`'s `panel_options`;
  `panel::tests::every_settings_pane_offers_the_panel_options` is the list.
  Waybar and the TUI have no pane, so theirs is `config.toml`. A `[panel]`
  value that does not parse reads as its default, so a hand-edited typo
  cannot take the config down with it.
- **A setter waits for the daemon.** Frontends run `--set-* && --json` in one
  subprocess, and with a daemon up the daemon answers the `--json`. The
  daemon moves the revision once a SIGHUP reload has swapped the config in,
  and `--set-panel` / `--set-primary` wait (two seconds at most) for that
  before returning, or a switch reads back its old state.

## Costs are read, not shelled out for

`crates/tokengauge-core/src/cost/` parses the transcripts the CLIs already
write - `~/.claude/projects`, `~/.codex/sessions` and `archived_sessions`,
`~/.kimi-code/sessions/**/wire.jsonl`, `~/.grok/sessions/**/updates.jsonl`,
`~/.gemini/antigravity-cli/brain/*/.system_generated/logs` and
`~/.vibe/logs/session` -
and rates them against LiteLLM's price table (`pricing.rs`: fetched, cached
beside the snapshot, with `prices.json` vendored in for a cold or offline
machine, regenerated by `scripts/make-prices.py`). The table is served for 24h
without asking, so a model released inside that window would be counted and
rated at nothing - a $0 that reads as a cheap day rather than as a gap.
`refetch_for_unpriced` makes tokens with no price the proof that the table is
behind, the way a window that has reset is proof the snapshot is, and buys one
download outside the freshness window. The unpriced set is recorded beside the
cache, so a model upstream will never carry - a local one, or a provider sold
under a namespace `vendor_prefixes` misses - cannot turn every fetch into a
re-download. Every reader produces the same unit, a `UsageEvent`, so **a new CLI
is one more reader and nothing else**: add a field to `cost::Roots`, call it from
`read_events_from`, and `build_report` does the rest.

The model in a transcript is the bare id the CLI was configured with, and LiteLLM
keys a model by the vendor selling it - `zai/glm-4.6`, `xai/grok-4`,
`moonshot/kimi-k2-thinking`. `pricing::price_candidates` walks from one to the
other, and `attribute_price_key` is its mirror, deciding what the table carries;
the two must agree, or a model is either unpriced or dead weight in the binary.
A provider whose models are sold under someone else's namespace needs an entry in
`vendor_prefixes` or it is counted and rated at zero - and that zero hides
itself, because the `auto` fallback only asks ccusage about providers the readers
found *nothing* for.

**A long-context tier is a fact about one request.** `ModelPrice.long_context`
bills every token of a request past its threshold at the tier, so
`cost_of_request` runs only on a `UsageEvent` with `one_request` (a Claude
message, a Codex rollout response). A Kimi or Grok turn, a `codex exec` row and
a fleet bucket are sums of requests: tiering one bills all of it at the premium.

**A service tier is a fact about a thread.** Codex's Fast mode is the priority
tier, billed 2x to 2.5x, and the only record of it is the
`thread_settings_applied` event in the rollout, so the reader stamps every call
with the tier in force (`UsageEvent.service_tier`) and `ModelPrice::at_tier`
rates it. A fleet bucket carries no tier and rates at standard, as it does for
long-context tiers. Ignoring the tier read a `/fast` user's spend at about half.

**Stream transcripts and publish each file only at EOF.** A single 214 MiB
rollout once added that much RAM to every refresh, and glibc kept freed
buffers across workers. Keep transcript text out of the scan result. A late
read, UTF-8 or decompression error must leave no events, dedup keys, session
starts or cumulative totals behind. Otherwise a readable fallback copy
inherits the failed copy's counters. The regression tests are
`a_late_read_error_cannot_upgrade_a_call_or_move_its_session_start` for Claude
and `a_bad_tail_leaves_the_archived_copy_its_keys_and_cumulative_baseline`
for Codex. On Linux,
`a_large_transcript_with_one_call_does_not_need_a_file_sized_buffer`
checks peak memory. See `brain/architecture/cost.md` for the daemon benchmark.

**A Codex rollout is read once, whatever form it is in.** Codex 0.163 compresses
a finished rollout to `.jsonl.zst` and deletes the plain file, and `/archive`
moves it to `archived_sessions`. Neither was read, and the fleet store,
replacing from the oldest event a read found, would have dropped those days.
The plain copy wins over the compressed one and `sessions` over
`archived_sessions`, keyed by the path under either root, which is ccusage's
rule: read both and the counts drift from it.

**A model LiteLLM dropped keeps its price.** LiteLLM removed
`moonshot/kimi-k2-thinking` while Moonshot still sells it, which rated it at
$0 online. A download is topped up from the vendored table
(`PriceTable::or_vendored`) and `make-prices.py` keeps dropped entries; take
either out and the zero comes back.

The token counts must match ccusage exactly - they come from the same files.
Three things assert it, at widening cost: `tests/cost_fixture.rs` diffs the
readers against a checked-in ccusage golden (no Node, no network, runs in CI),
`cost::tests::agrees_with_ccusage_on_real_transcripts` (`#[ignore]`d) does it
against the developer's own home directory, and `--doctor` does it at runtime on
a user's machine. If they drift, a transcript format changed and a reader missed
it.

Regenerate the fixture with `scripts/make-cost-fixture.py`. Two rules it learned
the hard way: **emit compact JSON** (ccusage prefilters lines with a string match
against compact separators, so pretty-printed input reads as an empty file), and
**compare token counts, never days or money** (days depend on the reader's
timezone, money on whichever price table each side fetched). The generator
refuses to write a fixture that has stopped covering the traps - verified by
reverting the dedup fix and watching it fail.

Five traps are load-bearing, each with a test named after it:

- A **streamed message is written repeatedly**, each record restating the same
  `(message.id, requestId)` with more `output_tokens`. A duplicate upgrades the
  event; keeping the first loses 46% of some models' daily output.
- Codex `total_token_usage` is **cumulative for the session**. Its delta is the
  billed unit - `last_token_usage` re-fires with the cumulative unchanged and
  summing it roughly doubles the total.
- Codex `cached_input_tokens` is **inside** `input_tokens`, where Anthropic
  reports cache reads beside them. Grok's `cachedReadTokens` and
  `cacheCreationTokens` are inside `inputTokens` the same way.
- A Kimi `usage.record` scoped to the **session** restates the running total of
  the turns beside it. Only `usageScope: "turn"` is a billed call.
- Grok's per-turn `usage` totals are the **sum of its `modelUsage` map**, so a
  reader taking both bills every turn twice.

ccusage is now the fallback and the cross-check, not the source. `cost_source`
picks: `auto` (default) reads natively and asks ccusage only about enabled
providers the readers found nothing for - a GLM plan driven from z.ai's own CLI
writes into no tree we parse, and a Kimi or Grok CLI on a format this build does
not recognise reads the same way.

`ProviderMeta.natively_read` says which providers have a reader behind them. It
gates two things: fleet sync, which buckets per-call events and so has nothing to
publish without one, and `--doctor`'s drift check, which excuses a provider only
ccusage can see. Flip it when a reader lands, or the reader ships without either.

## History is a second screen, and the store is not sync's

`crates/tokengauge-core/src/history.rs` resolves 30 days, 90 days and 12 months
of spend into finished strings, fractions and tones - the same contract as
`panel.rs`, but drawn on a **second screen** behind a toggle rather than in the
panel's scroll. A year of bars does not belong above the limit gauges.

Five frontends draw it, each with its own chart primitive. **Waybar draws none,
deliberately**: its tooltip is a hover surface that cannot have a second screen,
so a waybar user's history is the TUI that left-click has always opened.
`panel::tests::every_frontend_with_a_second_screen_draws_the_history_series`
records that decision and is the list to add waybar to if it is ever revisited.

The data is the fleet store, which is **no longer gated on `[sync] enabled`**.
It always was the only record of a day once a CLI rotates its transcript away;
building it only for sync users meant a machine that syncs with nobody had no
past. Sync now gates the cycle only - publishing, pulling, peer events, and the
`by_device` split whose presence is what says the figures cover more than this
machine. The gate that actually mattered was a level above `sync::refresh`, in
`fetch.rs::native_costs`.

Three invariants are easy to regress:

- **`HOURLY_RETENTION_DAYS` (35) must stay above the widest re-read (31) and at
  or above `WIRE_RETENTION_DAYS`.** `upsert_local` replaces buckets from `from`
  on at the earliest (per provider, from its oldest event in the read), so a
  rolled-up bucket at or after that mark would be landed beside rather than
  replaced and the day would count twice. Both bounds are
  `const _: () = assert!(...)` beside the constant, not tests.
- **A rolled-up day bucket sits at midday UTC.** At midnight `Hour::date_at`
  reads it as the previous date for every reader west of the meridian.
- **The price archive carries only prices a vendor moved.** Most of what changes
  in LiteLLM's table is a missing field being filled in - `claude-sonnet-4-5`
  had no 1h cache-write price for a year - and for those today's entry is the
  *better* answer for a past month, so a model the archive omits keeps it.
  `scripts/make-prices.py` builds both files; mirror any `attribute_price_key`
  change there as before.

The first fetch runs a one-time deep read (`cost::read_history`) behind
`tokengauge-backfilled`, because a fetch's window reaches back only to the start
of the month and the feature would otherwise ship empty for a year. It defeats
the mtime filter `jsonl_files` leans on, so it must never run on a poll. It
replaces each provider only from the oldest event that provider's transcripts
still hold, never from its 400-day reach and never from the oldest event
overall: either erased every day whose transcript had been rotated away (one
provider keeping sessions forever says nothing about another deleting them),
and would erase a `--sync-adopt`ed history the same way.

**A read with gaps never replaces.** A transcript directory or file that exists
and cannot be read reads as nothing in it, so the readers report it
(`TranscriptRead.gaps`, from their own walk) and such a read never replaces:
it adds only the calls whose dedup key the store has not counted
(`DeviceSlice.counted`), and where no keys cover an hour it only fills an empty
day. Totals and a larger-of-the-two rule were both tried and both lose usage:
new usage covers for a missing hour, and distinct usage shares an hour with
what is missing. Only call identity tells overlap from new. The backfill merges a read with gaps the same way and leaves its
marker off, retrying behind `tokengauge-backfill-retry` an hour later rather
than on the next fetch.

Four fleet-store rules came in with `--sync-adopt` (decision 0005,
`brain/architecture/sync.md`):

- **Every writer holds `store::lock` from load to save.** The store is read and
  written whole, so an adoption saved while the daemon was mid-cycle would come
  back undone with the retired object already deleted, and the next cycle would
  drop the retired slice for good.
- **A peer is dropped for a vanished object only when this target listed it
  before, the listing holds our own object, and some other known peer is still
  listed.** A new folder or bucket lacks every peer that has not moved yet, and
  a cycle that publishes into an unmounted share lists only its own fresh
  object; dropping on either loses peer history past the wire retention.
  `list_target` is what starts `objects` over.
- **The adoption edge is the adopter's oldest bucket, never `covers_from`.**
  A backfill sets `covers_from` 400 days back, and the first review of this
  feature caught it moving nothing and deleting the retired history.
- **`adopted` rides on every contribution, not only the wide one, and carries
  its instant.** A peer that was offline for the wide publish folds its own copy
  on the marker; without it, that peer would drop the retired slice as vanished
  and keep 35 days of it. A device that writes after the instant is live and is
  not folded.

A session moved between machines (t3cc `send`, decision 0009) keeps its calls'
dedup keys, and the whole-day fold missed it: the two days differed by each
side's other usage, so the fleet counted the moved calls twice. Rules:

- **A call a peer counted first is left out where it is read, never at read
  time.** Only the device holding the transcript knows each call's tokens, so
  `FleetStore::left_out` drops it from that device's buckets and
  `SyncOutcome.left_out` from what it rates; every fleet view then sums the
  buckets with no rule of its own. A new view needs nothing, and a new path
  that folds a read into the store has to take a `LeftOut` or it counts the
  call again.
- **The decision is made after the pull.** Before it, a source that dropped a
  moved session leaves it counted nowhere for a cycle.
- **What was left out is remembered, and handed back when its holder goes.**
  Prints are kept as long as the buckets, and `compact` must not take them:
  a session moved long after its calls is read only by a deep read, and with
  the peer's prints compacted away that read counted it twice. Where they are
  gone anyway, the deep read finds the call in `DeviceSlice.left_out`; a holder
  that leaves the store releases its calls and reruns the backfill, and
  `adopt` re-points the record first.
- **Only with sync on.** Off, the report is this machine alone, and a call held
  out for a peer it does not show is counted nowhere.

Design notes in `brain/features/spend-history.md`, vocabulary in
`brain/glossary.md`.

## Three frontends are driven, not just read

`qmllint` and `tsc` read these files. Three harnesses run them, each against
the same recording of what `--json` prints, so a frontend and the binary can
never quietly disagree about it:

| Harness | What it loads | What it covers |
| ------- | ------------- | -------------- |
| `crates/tokengauge-waybar/tests/e2e.rs` | the shipped binary | config, cache, staleness, `panel_spec`, the JSON |
| `tests/qml/run.sh` | `Usage.qml`, `Service.qml` | bindings, the snapshot read back, the next command |
| `tests/gnome/run.sh` | the compiled `extension.js` | all of that, plus the widget tree it draws |
| `tests/gnome/shell/run.sh` | the compiled extension, in a real GNOME Shell | what the shell does with that tree: GJS errors, sizing, scrolling |

None of them touches a network, a credential or a daemon. The binary's tests
seed a fresh snapshot, so `cache_is_stale()` says serve and the run never
fetches; the frontends' stubs answer a command by its command line rather than
spawning anything. The one test that wants a fetch backdates the write and
lands in the credential walk, because a provider with no token says so before
it asks anyone.

`scripts/make-panel-fixture.sh` records `tests/qml/fixtures/panel.json` off the
same seeded snapshot the binary's tests use, so the two cannot drift. Its
machine has no fleet store on purpose: the history comes out empty, which is
the state every user is in before their first recorded day and the one a
frontend most easily gets wrong by drawing nothing at all.

Two things follow from this and are easy to regress:

- **A frontend's data layer has to be instantiable on its own.** Plasma's
  `main.qml` is a `PlasmoidItem` that sets the attached `Plasmoid.icon`, which
  no QML stub can provide, so the half that owns the subprocess lives in
  `Service.qml` and imports no plasmoid module. `main.qml` re-exposes it under
  the names the representations already call. Keep new data work on that side
  of the line or it drops out of the harness.
- **The GNOME harness runs the compiled extension, not the TypeScript**, for
  the same reason CI's syntax check does: what ships is the JavaScript. It
  needs `scripts/build.sh` to have run, and says so rather than passing
  vacuously.

Waybar and the tray are absent: waybar's surface is the binary's own output,
which the e2e tests already assert, and the tray is Rust that only builds on
Windows and macOS.

The stubs see the tree the extension builds, not what the shell does with it.
`tests/gnome/shell/run.sh` runs a real GNOME Shell, headless in a container,
against the compiled extension. It screenshots the popup and fails when the
extension throws, the popup runs off the monitor, or its content is squeezed
instead of scrolled. It is local and opt-in, since it pulls a Fedora image, so
it is not in CI. Run it after a change to how the GNOME popup draws or sizes:
with `--live` for a panel that has token breakdowns and several credentials,
and with `--gnome 45` as well as the default 51, because the two shells'
scroll views differ (45's is an St.Bin, and its box lays rows out at their
minimum height). The fixture carries no `bars` section, so the stubs and that
fixture together missed a crash that cut the GNOME panel off at COST from
0.30.0 to 0.39.0. The St stub now throws on an `undefined` initializer
property, as GJS does.

## The binary is `tokengauge`, the crate is not

`crates/tokengauge-waybar` still builds the shared backend every frontend shells
out to, but its `[[bin]]` is named `tokengauge` - the crate grew out of a Waybar
module and the name outlived the scope. Clap is told the name explicitly, or
`--version` reports the package instead.

`tokengauge-waybar` survives as a **symlink** beside it, and release archives
carry a real copy under that name as well. Both are deliberate: the updater
performing an upgrade is the *old* binary, and it only knows to look for the old
name. Drop the duplicate copy once 0.22.x updaters are gone, and only then.

Frontend settings still default to `tokengauge-waybar` for the same reason -
after an upgrade driven by a 0.22.x updater, that is the only name on disk.
Flip those defaults in the release *after* the duplicate copy goes away, never
in the same one.

Two things that are not the binary and must not be renamed with it:
`tokengauge-waybar-state.json` (the waybar scroll selection, a state file users
already have) and the `[waybar]` config section, which really is Waybar-specific.
`signal_daemon_reload()` matches `tokengauge(-waybar)? --daemon`, because a
daemon started before the rename is the same process to reload.

## The updater is a crate, and it is not in this repository

Fetching a release, replacing the installed binaries, and reinstalling the
desktop payloads out of the same archive is
[selvedge](https://github.com/Arzaroth/selvedge). TailGauge runs
on the same crate, which is the point: both projects had the same 1,500 lines
and both had to fix the same bug twice.

What stays here is `crates/tokengauge-core/src/project.rs`, and it is only
declarations: the binaries, the repository, the aliases, the frontends, the MSI
marker key. `TOKENGAUGE` is threaded into every selvedge call rather than read
from a global there.

Inferfolio provides the shared provider data. `inferfolio::plans` is the ALL PLANS
arithmetic - units of the largest plan, half-even rounding, the pooled fill,
split-bar widths, and which seat a Claude Team login holds (`team_seat`) -
which `panel.rs` and `claude.rs` call and remuda shares, so the two cannot
print different figures for the same plans. A change to how plans add
up is made and tested there, tagged and pinned in both applications. `panel.rs` keeps
only the words around the numbers.

Three things are easy to get wrong:

- **The cached update status is at TokenGauge's path, not selvedge's.** The
  crate would put it at `$XDG_CACHE_HOME/<binary>/update.json`; here it is
  `update_status_path`, beside the snapshot like every other state file,
  because the waybar binary writes it and the GUIs read it. Every selvedge
  entry point takes the path as an argument, so pass it. A disagreement about
  this path stops the update prompt working and fails nowhere.
- **`self-update` is a feature that maps, not one that ends.**
  `self-update = ["selvedge/self-update"]`, and the crate is taken with
  `default-features = false`, so `frontend` and `state` arrive without
  `self_update` behind them. A default build still links reqwest - that is
  ponytail, not the updater - so the check that means anything is
  `cargo tree -p tokengauge-core -e normal | grep self_update`, which must come
  back empty.
- **A gap in the machinery is fixed in selvedge, not worked around here.**
  Change it there, add a test there, cut a tag, repin. TailGauge pins the same
  crate, so a breaking change is two repositories. The Windows half compiles
  only in selvedge's CI, which has a `windows-latest` job for exactly that
  reason.

## Linux packages are the release archive, repackaged

The `.deb`, the `.rpm` and `tokengauge-bin` are made from the `linux-<arch>`
archive (`scripts/package.sh`, `scripts/arch.sh`, decision 0005), so a package
and `--update` cannot install different bytes. `brain/architecture/distribution.md`
has the layout. Rules that are easy to regress:

- **A packaged binary is its package manager's.** selvedge's `update::owner`
  makes `--update` refuse it, so `--json` carries `update.upgraded_by` and every
  frontend with an Update button shows that name instead
  (`panel::tests::every_frontend_with_an_update_button_hides_it_for_a_packaged_install`).
  A new button that runs `--update` reads it too.
- **The unit and the schemas are rewritten for `/usr`.** The unit's `ExecStart`
  names `%h/.local/bin`, and each packager seds that one line; the GNOME schemas
  ship as XML and each packager compiles them, because the shell refuses a
  `schemas/` with no blob. Change either in the source and the packagers'
  pattern stops matching - `project::tests` pins both.
- **No Omarchy widget in a package**: Omarchy loads third-party plugins only from
  `~/.config/omarchy/plugins`, and a package does not write into a home.
- **Package names stay clear of `linux-<arch>`**, for the same reason the MSI is
  `win64` (see Windows below).
- **The release workflow rehearses on pull requests** that touch it or the
  packaging: everything a tag would build and verify, unsigned, published
  nowhere. A tag is never moved, so the first run of a changed release must not
  be the one that ships. `publish` needs `verify`, which installs every package on
  a clean Debian 12, Ubuntu 22.04, Fedora and Arch.
- **Signing switches on with `packaging/tokengauge.asc`.** Once it is committed a
  tag without the `TOKENGAUGE_GPG_KEY` / `TOKENGAUGE_GPG_PASSPHRASE` secrets
  refuses to publish, and a secret that is not that key's fails the run.
- **`install.sh` checks `SHA256SUMS`**, so the sums are taken after every asset is
  in (and signed), and a release without them cannot be installed by it.

## macOS is two LaunchAgents

On macOS `scripts/install.sh` installs the `tokengauge` binary, the TUI and the
tray into `~/.local/bin`, like Linux, and registers two LaunchAgents in place
of the systemd unit: `org.tokengauge.daemon` (`tokengauge --daemon`) and
`org.tokengauge.tray` (the menu-bar tray, `--hidden`). The daemon label is also
`LAUNCHD_LABEL` in `daemon.rs`, which `--update` kickstarts to load the new
binary. The two have to agree, and a disagreement fails nowhere: the update
succeeds and the old daemon keeps running.

Config and state stay on the XDG paths rather than moving to
`~/Library/Application Support`, so install.sh, the binaries and the docs
all name one place on every Unix. Everything else the daemon does is shared
with Linux: `launch::notify` and `launch::open_url` use `osascript` and `open`
there, and opening the TUI with no `TERMINAL` set goes to Terminal.app through
AppleScript.

### The DMG is the same binaries, sealed

`scripts/package-macos.sh` signs the per-architecture binaries the tarballs
ship, then `lipo`s them into `TokenGauge.app` (the tray as the main executable,
the CLI and the TUI beside it) and wraps that in a DMG. The release job imports
the Developer ID certificate from `MACOS_CERTIFICATE_P12` and notarizes with
the `APPLE_API_KEY_*` secrets; without them it still releases, unsigned. A bare
binary cannot carry a stapled ticket, so the tarballs are notarized online and
only the DMG is stapled. PR CI runs the same script unsigned on a debug build,
so a broken bundle fails a PR rather than a tag.

The bundle cannot self-update. A binary swapped inside a signed `.app` breaks
its seal and macOS calls the app damaged, so selvedge refuses under
`.app/Contents/` the way it refuses a Homebrew keg, and the tray's Update item
opens the latest release instead of running `--update`.

## Windows installs itself three ways, into one directory

`scripts/install.ps1`, `packaging/windows/tokengauge.wxs` and selvedge's
`update::apply` all write to `%LOCALAPPDATA%\TokenGauge\bin`. That is a
contract, not a coincidence: the updater replaces the binaries *beside the
running one*, so an installer that chose a different directory would leave two
copies on disk and only one of them would ever update. A user with a stray
binary above that folder is exactly how a July build survived twenty releases.

The MSI is per-user (`Scope="perUser"`), which is what lets it install without
elevation and manage the `PATH` entry through `<Environment>` so uninstall takes
it back. It records its `ProductCode` under `HKCU\Software\TokenGauge`, and that
marker is what `--update` reads to decide *how* to upgrade: with it, the upgrade
goes through `msiexec` so MSI stays the owner of what is on disk; without it,
the binaries are replaced in place as before. Replacing them underneath MSI is
the thing to avoid - Windows would keep describing a version nobody is running,
a repair would restore the old one, and the next MSI would compare against it.

selvedge's `msi_upgrade` returns while the installer is still running, and has
to: the package replaces the executable calling it. That is why a caller seeing
`Applied.installer_launched` exits promptly rather than reporting a version, and
why the tray quits when it launches an update.

**Adding a release asset is a compatibility event.** `asset_for` matches by
substring, so every updater already shipped takes whatever asset happens to
match first. The MSI is named `win64`, not `windows-x86_64`, purely so old
updaters cannot see it; new ones ask for selvedge's `ARCHIVE_SUFFIX`
explicitly. Name the
next Windows asset carelessly and you break `--update` on machines whose
binaries you can no longer change.

WiX only runs properly on Windows, so the `.wxs` is compiled in CI's
`build-windows` job as well as the release one. Do not trust a build of it on
Linux: it reports false errors on plain `Directory/@Name` values, though it does
still catch schema mistakes.

## The brain (knowledge base)

`brain/` is the committed knowledge base describing how TokenGauge works:
architecture, features, decisions, glossary. It exists so a developer or AI can
understand the project **without reading the source**. `brain/BRAIN.md` is the
entry index - it links to the `architecture/` and `features/` sub-indexes, which
link to leaf docs. Read it before hunting for where something lives, and
navigate via the indexes rather than grepping the whole tree. The `brain` skill
is the procedure.

- It is load-bearing: keep it TRUE to the code. When a change makes a brain doc
  wrong, fix the doc in the same branch, as its own docs layer on top of the
  behaviour commit.
- The code is the source of truth. If the brain disagrees with reality, reality
  wins: correct the brain.
- New feature -> add `brain/features/<name>.md`, plus a row in
  `brain/features/index.md` and the features table in `brain/BRAIN.md`. New
  cross-cutting subsystem -> add or update a `brain/architecture/*.md` and its
  index rows.
- Capture the WHY as a record in `brain/decisions/` (`mise run decision new <slug>`,
  with `--adr` for a decision with real alternatives; the former ADRs keep their
  numbers there) and new or renamed terms in `brain/glossary.md`, with an
  `Avoid:` list, as they happen.
- A new rule a future change could break, with the incident that taught it, goes
  in the matching section of this file; the brain doc links to it rather than
  repeating the incident.
- Don't restate code: cite source paths, end every leaf with `## Sources`, and
  cross-link sibling docs with relative markdown links. Dense, skimmable,
  present tense, no em-dashes.

## Conventions

- `CHANGELOG.md` is the source of truth for GitHub release notes. Update
  `[Unreleased]` with every user-facing change.
- Before finishing: `cargo fmt --all`, `cargo clippy --workspace --all-targets`,
  `cargo test --workspace`. For QML run `qmllint`, for the GNOME extension
  `pnpm typecheck` and then `scripts/build.sh`, and then the two frontend
  harnesses: `tests/qml/run.sh` and `tests/gnome/run.sh`. CI's `frontends` job
  runs all of them, so they are enforced rather than remembered. A change to
  the GNOME popup's layout also gets `tests/gnome/shell/run.sh --live`, at
  `--gnome 45` and 51, which nothing enforces.
- `scripts/coverage.sh` runs `cargo llvm-cov` over the workspace and then ranks
  the files by uncovered lines; `--html` opens the browsable report. The Linux CI job measures Rust lines across the workspace. The gaps it keeps
  pointing at are the process surfaces (event loops, `main`, the daemon accept
  loop) and they stay uncovered on purpose; what is worth reading is a *logic*
  file drifting down the list.
- `tokengauge-tray` is gated to Windows and macOS, with GUI deps only there,
  so it does not type-check on Linux. CI's Windows and macOS jobs run clippy
  on it and are the authority. To check a change locally before pushing,
  temporarily lift the `[target.'cfg(any(windows, target_os = "macos"))'.dependencies]`
  header in its `Cargo.toml` and swap the three
  `#[cfg(any(windows, target_os = "macos"))]` / `#[cfg(not(any(...)))]`
  attributes in `main.rs` for `#[cfg(all())]` / `#[cfg(any())]`, run
  `cargo clippy -p tokengauge-tray`, then revert both. eframe and tray-icon do
  build on Linux. What that leaves unchecked is the per-platform code inside:
  the Windows TUI spawn and the macOS Dock policy.
- A running `tokengauge --daemon` (the installed binary in
  `~/.local/bin`) serves the bar, the tooltip and `--json` over
  `<cache_file parent>/tokengauge.sock`, so a freshly built binary invoked with
  no flags - or with `--json` - proxies to the **old** daemon. To exercise new
  tooltip or panel code, point `--config` at a copy of the config whose
  `cache_file` lives elsewhere.
