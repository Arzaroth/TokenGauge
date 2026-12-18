# TODO

Ideas worth building, and gaps worth closing. Not a roadmap and not a
commitment - a place to keep the reasoning so it does not have to be
rediscovered.

Each entry says what it is, why it is worth doing *here* rather than in the
abstract, and what the nasty part is. Effort is S / M / L and deliberately
pessimistic.

Spend history came off this list and is in flight as
[#33](https://github.com/Arzaroth/TokenGauge/pull/33).

## Features

### Cost by project

A `tokens_by_project` section: which repos the spend went to, today and this
month, with the same per-day and per-device drilldown the model rows already
have.

Every reader already walks a tree keyed by working directory.
`cost/claude_code.rs` reads `~/.claude/projects/<encoded-cwd>/*.jsonl`, and
Codex's `session_meta` / `turn_context` carry `cwd` beside the model
`codex_cli.rs` already extracts. The data is under the parser's cursor and gets
thrown away: `UsageEvent` has `provider`, `model`, `date`, `at`, `tokens`, `key`
and no project. This is the most-asked question the tool holds the answer to and
does not answer.

**Effort: M.** One field on `UsageEvent`, four readers, one aggregation, one
section - `panel.rs` was built so a new section costs one file.

**The nasty part is the project key.** Claude Code encodes the cwd into a
directory name lossily (slashes to dashes), Codex stores a raw absolute path,
and the same repo checked out at two paths on two machines must not read as two
projects. Settle on a canonical key (git remote? basename? a user-configured
map?) *before* writing a reader. Keep it out of the sync wire format in v1:
adding a project to a bucket multiplies cardinality and is a fleet-wide
compatibility event.

### Threshold notifications on Windows and macOS

`fire_notification` (`crates/tokengauge-waybar/src/snapshot.rs`) shells out to
`notify-send`, and it lives in `tokengauge-waybar` - the Linux-only crate. So
the entire threshold-notification feature, a README headline, is silently absent
for every Windows tray user, even though the tray is a long-lived polling
process perfectly placed to fire it. This is a live violation of the frontend
parity rule in `GUIDE.md`.

The state machine is already portable: `statefiles::thresholds_to_fire` is in
core with fourteen tests behind it. Only the transport is not.

**Effort: S/M.** Move `fire_notification` into core behind a platform-dispatched
sender. The risk is dependency weight on the tray, and Windows toasts wanting a
registered AppUserModelID - which the MSI can now provide, since it already
writes a Start Menu shortcut.

### Spend budgets, and alerts that fire before the wall

`[budget] monthly_usd = 200`, rendered as a meter in the COST section, plus
notifications driven by *projection* rather than by the current percentage.

Two things already exist and are wired to nothing. `pace.rs` computes exactly
that projection - `ends ~16%`, `empty in 2h 15m` - for every window, and it
reaches the panel as a badge but never reaches the notifier, which only compares
a raw percentage against a threshold. And costs are a headline feature with no
ceiling anywhere in the config. "You crossed 80%" is strictly less actionable
than "at this rate you run out before the reset", and the second number is
already sitting there.

**Effort: S** for the pace-based alerts (a new trigger reading `UsagePace`,
reusing `NotifyState`). **M** for budgets, which need a config section, a
`Meters` row, and a decision about whether a budget is per-provider,
fleet-wide, or both. Worth little off Linux until the item above lands.

### GLM in fleet sync, and a GLM reader

GLM is the one provider with `natively_read: false`, and that flag gates two
real things: it cannot take part in fleet sync at all, and `--doctor`'s drift
check excuses it. A user on zcode.z.ai sees limits and a blank cost row.

There are two routes and the cheap one is not the obvious one:

1. **Ship day-granularity contributions.** `contribution.rs` has reserved
   `Granularity::Day` since the sync design specifically as the degraded shape a
   ccusage-sourced provider needs, and the sync design
   (`brain/architecture/sync.md`) always called the gap one that should not
   stay open long. History now *produces* day buckets locally (compaction rolls
   them up past 35 days), but they are still never sent: the compaction floor is
   deliberately at or above the wire retention. Emitting them would let GLM into
   sync with no reader at all. **Effort: S/M**, and the design already exists.
2. **Write a transcript reader.** Better cost figures and it flips
   `natively_read`, but **M with an unknown at the front**: confirm the z.ai CLI
   writes a parseable per-call transcript, and where, before scoping anything. If
   it does not, this is not buildable and ccusage stays the answer.

Do (1) first.

### The remaining providers, and what actually blocks each

`openrouter` and `opencode` landed in 0.32.0 and 0.33.0. The four below were
scoped at the same time; the research is here so it is not redone. CodexBar
ships all of them, but it is a macOS app with an embedded browser and automatic
cookie import, so *how* it reaches one says little about whether we can.
`akitaonrails/ai-usagebar` is the better precedent: same language, no browser.

**Cursor** shipped in this branch, and cost no dependency after all. The
`rusqlite` question was a false alarm: `state.vscdb` is one of *two* sources,
and the other is a plain `auth.json` the `cursor-agent` CLI writes. Reading the
IDE's SQLite is still the only route for someone who runs the desktop app and
never the CLI - worth adding behind an optional feature if anyone asks, and not
before.

**Devin** needs no new dependency and has the worst credential story: a bearer
token the user copies out of `app.devin.ai` by hand, which expires. CodexBar
offers nothing better. It does carry an "Extra usage balance" alongside ACU
consumption, which is a second `CreditLimit` case worth having. **Effort: S**
for the fetcher, and the paste-and-expire workflow is the real cost - decide
whether that is a provider worth shipping at all before building it.

**Meta (Muse Spark)** is **closed for now, and the check is done.** It is a
credits provider in the same shape as OpenRouter - per-token pricing, $20 of
credits on signup, a cheaper Contributor tier with a 100 rpm cap - so
`Credits`, `CreditLimit` and `ReportedCost` would have fitted it without new
vocabulary. But the Meta Model API is `https://api.meta.ai/v1/messages`, an
OpenAI-compatible chat endpoint with an API key, and **no credits or usage
endpoint is documented**: the balance lives in the dashboard. That is the same
position OpenAI's own API is in, and it is why there is no `openai` provider
here either.

Reopen it if any of these change: Meta documents a balance endpoint; the
dashboard is found to call one an ordinary key can reach; or the preview leaves
US-only with a fuller API. Nothing to build until then, and neither CodexBar
nor ai-usagebar has anything to copy.

**T3 Chat** is the one to leave. A cookie with no local file behind it, no API,
and message-count limits rather than anything the panel models. It is on the
upstream-check Noise list for that reason.

Meta's check is done and closed it. Cursor shipped. Devin is what is left, and
it is a judgement call about the paste-and-expire workflow rather than a
technical one.

### Two shipped providers report a balance TokenGauge throws away

`Credits` arrived with OpenRouter and Cursor, and Codex already filled it. The
five providers that predate it were swept against CodexBar to settle whether any
of them reports a balance that never reaches the wire. Two do.

**Claude carries `extra_usage` on the response we already fetch.** The OAuth
usage body at `api.anthropic.com/api/oauth/usage` has an `extra_usage` object -
`is_enabled`, `used_credits`, `monthly_limit`, `utilization`, `currency` - and
`UsageResponse` never names it, so it flattens into `rest` and is discarded.
That is the overage wallet: a user who has turned extra usage on is spending
money the panel cannot show. `is_enabled` gates it, and on an Enterprise account
`monthly_limit` is a spend limit rather than a cap, a distinction CodexBar draws
off the login method. **Effort: S, and no new request** - the bytes are already
in hand.

**Grok reports an on-demand cap, on an endpoint we do not call.** `grok.rs`
talks to `grok.com/grok_api_v2.GrokBuildBilling/GetGrokCreditsConfig` and scans
the protobuf for a percentage. CodexBar has moved off that endpoint: it now
wants a browser-held WKE keypair, and the bearer-token path is
`https://cli-chat-proxy.grok.com/v1/billing?format=credits` - plain JSON, the
same access token, plus `x-xai-token-auth: xai-grok-cli`. Its response carries
`onDemandCap` and `onDemandUsed` as `{ "val": n }`, which is
`CreditLimit { kind: OnDemand }` unchanged from Cursor. **Effort: M**, and the
deprecation is the better reason to do it: the endpoint we depend on is the one
upstream walked away from.

**Kimi and GLM are clear, and the negatives are the point.** Both look like they
carry a balance and neither does for the account TokenGauge tracks. Kimi's
`remaining` is a window denominator - `to_window` uses it to derive `used` from
`limit - remaining` and for nothing else - and the balance CodexBar shows under
Kimi's name belongs to a *different account*, the pay-as-you-go Open Platform
key it models as its own `Moonshot` provider. GLM's `CREDIT_LIMIT` is a
percentage quota window `is_quota_limit` already handles, and z.ai's balance
endpoint is BigModel CN-only, nil for the global region the coding plan sells.

### A macOS surface

macOS is the strangest hole in the project. `claude.rs` reads the macOS keychain
and `GUIDE.md` admits that path "is exercised only by the Windows CI job and
never on Mac" - code written *for* macOS, shipped, and never once compiled on
it. Meanwhile `release.yml` builds linux-x86_64, linux-aarch64 and windows-msvc
and nothing else, so a Mac user has no binary at all. Claude Code's largest user
population is on macOS.

**Effort: L, honestly.** Split it:

- **First slice, ~a day:** add `aarch64-apple-darwin` to CI and the release
  matrix. This alone earns its keep by *compiling* the keychain path, and gives
  Mac users the TUI. Mind selvedge's `arch_target` - `GUIDE.md` is emphatic that
  naming a new release asset carelessly breaks `--update` on machines whose
  binaries can no longer be changed.
- **Second slice:** a menu bar app. "Just reuse the tray" understates it - the
  crate is `cfg(windows)`-gated with Windows-only deps, and the flyout
  anchoring, icon rendering and notification path are all platform work.

### Distribution through package managers

`packaging/` contains exactly one thing: `windows/tokengauge.wxs`. Linux
installs are `curl | bash` into `~/.local/bin` with a hand-rolled self-updater,
on a tool whose primary audience is Omarchy and Hyprland users - which is to say
Arch users who install everything from the AUR.

**Effort: S** each for AUR and Homebrew (release-tag driven, mostly CI), **M**
for Nix if the QML/GJS frontends are packaged too. The ongoing cost is real: an
AUR package is a maintenance commitment and a second update path to keep
consistent with `--update`. A package-managed install should decline to
self-update, the way the MSI marker already teaches it to.

## Correctness gaps

These are not features. They make a number quietly wrong, which this project
treats as worse than visibly broken.

- **Sub-hour timezone offsets misplace up to an hour of tokens.** The bucket key
  is a whole UTC hour, so +05:45 and +09:30 land on the wrong side of a day
  boundary (`brain/architecture/sync.md`, the hourly bucket). Small
  population, real wrong numbers.
- **Partial transcript-tree overlap is undetectable.** The double-count check
  fingerprints whole days, so two machines sharing *some* of a day's transcripts
  double-count in silence (`brain/architecture/sync.md`, hazard 1). The README
  only says to turn the provider off.
- **No fleet key rotation.** Re-keying starts a new fleet rather than rotating
  one, and a lost machine can read the fleet until every other machine is
  re-keyed. Inherent to the symmetric-key choice
  ([DEC-0002](brain/decisions/DEC-0002-symmetric-fleet-key.md)), but the *recovery* story could be better than it is.
- **A history month of zeros is ambiguous** - nothing spent, or no transcript
  survives to say otherwise, and the data cannot tell you which. See
  `brain/features/spend-history.md` (Hazards).

## Chrome inconsistencies

Small, cheap, and the kind of thing that makes the set of frontends feel like
one product rather than five.

- **GNOME hides provider toggles in a separate Adwaita prefs window** while
  Plasma, Omarchy and the tray put them inline in the panel.
- **The TUI has no provider toggle and no pin**, despite owning the sync editor
  and the history screen.
- **Omarchy's scroll-rotate does not persist** to `config.toml` while waybar's
  does, so the same gesture means different things on two Linux bars.
- **The Omarchy widget still defaults `binary` to `tokengauge-waybar`**, with a
  note that it moves to `tokengauge` "a release after the rename". Check that
  against the rule in `GUIDE.md` about 0.22.x updaters before flipping it.
- **`--client-tail` is hidden and experimental** ("most waybar versions don't
  pick up streaming exec output"). Either make it work or retire it.
- **The Omarchy widget drops an action's stderr** into `console.warn` and
  banners "exited 1", where GNOME and Plasma show the message. A failed
  `--open=remuda` says why on those two and not here.

## Deferred from the history work

- **`--json` grew from ~10 KB to ~48 KB for two providers** (~95 KB at five)
  because all three history ranges ship resolved. Fine for a local subprocess
  reading a local file, and it is what makes switching a range a rebind rather
  than another `--json`. If it needs trimming, the levers are dropping
  `full_label` or serving only the selected range behind a `--history-range`
  flag.
- **Per-project history** would fall out of "cost by project" above, but needs
  the project key on `UsageEvent` first.
- **Two of the five history screens have still not been looked at.** The TUI,
  Plasma and Omarchy were checked after 0.30.0 shipped, and three real defects
  came straight out of it: an unreadable day axis, the current step drawn as a
  grey ghost, and charts leaving a third of the popup empty. Tests, clippy,
  qmllint and three review rounds had all been green on every one of them,
  because none of those render a chart. **GNOME and the Windows tray remain
  unseen**, and the tray cannot be compiled on a Linux machine at all - so its
  chart has never been drawn by anything.
- **No guard keeps header icon buttons labelled on hover.** GNOME and Plasma
  both shipped icon-only buttons nobody hovering could identify; a
  `panel::tests` source grep, like the remuda and refresh-hint ones, would
  stop the next one.
- **A long device name runs into its figure in the GNOME bar rows.**
  "axxone-mba4" + "2.3B" reads "axxone-mba42.3B" in tokens by device;
  `tests/gnome/shell/run.sh --live` shows it, and it can now show the GNOME
  history screen above as well.
- **Nothing tests the daemon's post-reload revision bump.** `--set-panel` and
  `--set-primary` wait on it so a chained `--json` sees the new config; a test
  would need a daemon in the e2e harness, which has none.
- **The QML harnesses never drive the split-bar delegates.** They load
  `Service.qml` and `Usage.qml` only, so `FullRep.qml`'s and `Panel.qml`'s
  segment Repeaters are checked by qmllint alone.
- **The tray's split bar floors each segment to 2px and gives its value a
  fixed 90px.** Harmless while segments are a tenth of the bar at least, but a
  long value can still run past the flyout's edge.
- **The combined header pools windows by label, not by length.** Codex labels
  its primary slot "Session" whatever fills it, including a synthesized credit
  pool (`individual_limit` / `spend_control`) with no window length, so a seat
  reporting only that pool beside a Plus would share one "Session" meter with a
  5h window. Unseen on a real account; `plan_rows` in `panel.rs` could key on
  `window_minutes` as well.
- **The macOS keychain and `CLAUDE_CONFIG_DIR` can name different logins.**
  The keychain entry is read under the fixed `Claude Code-credentials`
  service while `.claude.json` follows the config dir, so `live_account` and
  `live_seat_tier` can describe a login other than the token sent. Find how
  Claude Code names the service under a config dir and read the same one.
- **`--sync-adopt` and `--sync-forget` leave the snapshot as it was.** Only the
  fleet store is saved, so every frontend keeps the dropped device's row until
  the next fetch, up to `refresh_secs`. Ask the daemon for a refetch, or rebuild
  the costs in-process, before returning.
- **An adoption's wide publish lasts one cycle.** The next regular publish
  replaces it, so a peer that slept through that cycle gets only the wire
  retention plus its own copy of the retired device. Keep publishing the
  adopted range until every known peer has written since the adoption.
