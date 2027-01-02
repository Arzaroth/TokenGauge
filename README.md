# TokenGauge

[![GitHub release](https://img.shields.io/github/v/release/Arzaroth/TokenGauge)](https://github.com/Arzaroth/TokenGauge/releases) [![License: MIT OR WTFPL](https://img.shields.io/badge/License-MIT%20OR%20WTFPL-brightgreen.svg)](LICENSE)

Monitor token usage, costs, and limits for AI coding assistants from your Waybar, KDE Plasma panel, GNOME Shell panel, macOS menu bar, Windows tray, and TUI. Usage limits are fetched natively over HTTP for Claude, Codex, Kimi, Grok, GLM (z.ai), OpenRouter, opencode Go and Cursor, and costs are read natively too - straight from the transcripts the CLIs write, rated against [LiteLLM](https://github.com/BerriAI/litellm)'s price table. [ccusage](https://github.com/ryoppippi/ccusage) is optional, kept as a fallback and a cross-check. Built for [Omarchy](https://omarchy.org) ([GitHub](https://github.com/basecamp/omarchy)) but works with any Waybar setup on Linux.

| Waybar | TUI | KDE Plasma |
|--------|-----|------------|
| ![Waybar module](waybar.png) | ![TUI dashboard](tui.png) | ![KDE Plasma applet](plasma.png) |

## Features

- **[Overview and sessions](#overview-and-sessions)** let you compare active limits across providers and start an installed agent in a terminal.
- **[Local usage](#local-usage)** counts self-hosted tokens from Pi, Codex and OpenCode. Enable it when you want these sessions in your history.
- **Waybar module**: bar + percentage per provider with brand-colored icons, and a pango-markup tooltip that *is* the waybar panel - every section below, drawn with text bars
- **TUI dashboard** (ratatui): per-provider sidebar, Session / Weekly / Sonnet-only / Tertiary windows, Extra usage rates, cost breakdown
- **Spend history**: a second screen with 30 days, 90 days or 12 months as a chart, on every frontend that has room for one. Past months are rated at the prices that were in effect, not at today's. See [Spend history](#spend-history).
- **Fleet sync**: add up tokens and cost across every machine you code on. One encrypted object per machine, moved through a folder your sync tool already handles or an S3-compatible bucket. No service to run, no account to make. See [Fleet sync](#fleet-sync).
- **One panel, five surfaces**: the waybar tooltip, the KDE Plasma applet, the GNOME extension, the Quickshell widget and the tray window (Windows and the macOS menu bar) all render the same sections in the same order - LIMITS, COST, TOKENS BY DAY, TOKENS BY MODEL, TOKENS BY DEVICE, TOKENS BY APP - from a single layout resolved in `tokengauge-core`. Hovering the icon gets the same summary on the four that have one - Plasma, GNOME, Quickshell and the tray - each limit window with its tier, then one money line; the waybar module has no icon to hover, because its tooltip already is the panel. See [GUIDE.md](GUIDE.md) for the parity rule.
- **KDE Plasma 6 applet**: native panel widget (QML plasmoid) - brand-icon + percent in the panel, click-to-open popup with provider arrows, tier-tinted usage bars, cost rows, per-day and per-model token bars, and an inline settings pane (toggle OAuth providers, pin the bar). Shares the same config, cache, and daemon as the Waybar module; the Waybar module keeps working untouched.
- **Native cost tracking**: today, month, 7-day rolling, per-model split, burn rate $/hr anchored to the provider's real session window, 7-day chart, today's spend vs the average of the prior days
- **Multi-provider**: Claude, Codex, Kimi, Grok, GLM (z.ai), OpenRouter, opencode Go, Cursor, Copilot, Antigravity, DeepSeek, MiniMax, Mistral, Muse and Local
- **Several plans at one vendor**: with [remuda](https://github.com/Arzaroth/remuda) keeping your logins, every one of them gets its own limits in the panel, the active one first, and the plans are added up by their multiplier. See [Several plans per provider](#several-plans-per-provider).
- **GNOME Shell extension**: panel indicator for GNOME 45+ mirroring the Plasma applet - brand icon + percent in the panel, click-to-open popup with provider arrows, tier-tinted usage bars, cost rows, per-day and per-model token bars, and pin-to-bar, plus an Adwaita preferences window for the provider toggles. Shares the same config, cache, and daemon as the Waybar module.
- **Pace tracking**: every usage window - including Claude's model-scoped weeklies like `Fable only` - projects where it lands at reset from how fast it has been filling lately (`ends ~16%`, or `empty in 2h 15m` when it runs out first), read off a history of each window TokenGauge keeps beside its snapshot, shown next to each reset on every frontend (hidden until 3% of the window has elapsed)
- **Bar favorite**: pin a provider with the star or let the bar follow highest usage
- **Threshold notifications**: desktop alerts (`notify-send` on Linux, Notification Center on macOS) at 50/80/95% (configurable) - one-shot per threshold, resets on window roll-over
- **Daemon mode**: optional long-lived process for near-instant waybar polls, background notifications, and SIGHUP config reload
- **Self-update**: `tokengauge --update` pulls the arch-matching build from GitHub releases; the daemon checks periodically and notifies, and the desktop frontends expose an **Update** button
- **`--doctor`**: diagnostic checklist for credentials, cost source (including a native-vs-ccusage cross-check), notifications, providers, waybar wiring, click action launcher - on every platform, via `tokengauge --doctor` or `tokengauge-tui --doctor`
- **CSS tier classes**: waybar text class flips to `tokengauge-warn` / `tokengauge-crit` past usage thresholds for theme-driven coloring

## Supported Providers

| Provider | Type | Config | Credentials |
|----------|------|--------|-------------|
| Codex | OAuth | `codex = true` | `$CODEX_HOME/auth.json` (`codex` CLI) |
| Claude | OAuth | `claude = true` | `~/.claude/.credentials.json` (`claude` CLI), macOS keychain / Windows Credential Manager, or `TOKENGAUGE_CLAUDE_OAUTH_TOKEN` |
| Kimi | CLI / API key | `kimi = true` | `~/.kimi-code/credentials/kimi-code.json` (or the older CLI's `~/.kimi`) or `KIMI_CODE_API_KEY` |
| Grok | CLI | `grok = true` | `~/.grok/auth.json` (`grok login`) |
| GLM | API key | `glm = true` | `Z_AI_API_KEY` env (legacy `ZAI_API_TOKEN`) |
| OpenRouter | API key | `openrouter = true` | `OPENROUTER_API_KEY` env, plus `OPENROUTER_MANAGEMENT_KEY` for the account balance |
| opencode Go | API key | `opencode = true` | `OPENCODE_API_KEY` env, or the key `/connect` files in `$XDG_DATA_HOME/opencode/opencode.db` (opencode 2) or `auth.json` (opencode 1) |
| Cursor | CLI | `cursor = true` | `~/.config/cursor/auth.json` (`cursor-agent` CLI; `~/.cursor/auth.json` or the Keychain on macOS) or `CURSOR_ACCESS_TOKEN` |
| Copilot | Token | `copilot = true` | `COPILOT_QUOTA_TOKEN`, `COPILOT_GITHUB_TOKEN`, `GH_TOKEN`, `GITHUB_TOKEN`, or `gh auth token` |
| Antigravity | CLI | `antigravity = true` | `agy`'s sign-in (Secret Service keyring, or `~/.gemini/antigravity-cli/antigravity-oauth-token-unified`) |
| DeepSeek | API key | `deepseek = true` | `DEEPSEEK_API_KEY`, or the key opencode or pi saved |
| Muse | CLI | `muse = true` | `muse login` (`MUSE_AUTH_PATH`, or `~/.config/muse/auth.json`) |
| Local | Self-hosted | `local = true` | No login required. Reads Pi, Codex and OpenCode transcripts. |
| MiniMax | API key | `minimax = true` | `MINIMAX_API_KEY` (`MINIMAX_REGION=cn` for China), or the key opencode or pi saved |
| Mistral | Vibe CLI or API key | `mistral = true` | `MISTRAL_API_KEY`, or Vibe's login (saved key or browser sign-in), or the key opencode or pi saved |

All providers are read-only: TokenGauge never refreshes a token. Codex refreshes its own, and `agy` does when TokenGauge runs `agy usage`. For CLI-backed credentials, re-run the respective CLI (`claude`, `kimi`, `grok login`, `cursor-agent`) when a token expires. For env-key providers, update the variable instead: `KIMI_CODE_API_KEY` for Kimi (when set, it takes precedence over the CLI token), `Z_AI_API_KEY` (legacy `ZAI_API_TOKEN`) for GLM, `OPENROUTER_API_KEY` for OpenRouter and `OPENCODE_API_KEY` for opencode Go (when set, it takes precedence over the key opencode stored).

- **Claude**: three sources, tried in order, taking the first that holds a *usable* token - the `TOKENGAUGE_CLAUDE_OAUTH_TOKEN` env override, then `~/.claude/.credentials.json` (or `$CLAUDE_CONFIG_DIR`), then the macOS keychain / Windows Credential Manager entry Claude Code writes (`Claude Code-credentials`; on macOS with `CLAUDE_SECURESTORAGE_CONFIG_DIR` or `CLAUDE_CONFIG_DIR` set, the first winning, it is `Claude Code-credentials-<hash>` of that directory, and the bare item again when the first is set empty). "First usable, not first present" matters because Claude Code 2.1.x moved the token into the keychain on macOS and the Windows desktop app delegates auth over IPC, both leaving the file a stub. If nothing readable holds a token, run `claude setup-token` (it writes a real one back to the file) or set `TOKENGAUGE_CLAUDE_OAUTH_TOKEN`.
- **Kimi** (kimi.com/code): reuses the `kimi` CLI token, or set `KIMI_CODE_API_KEY`. `KIMI_CODE_HOME` overrides the CLI home; without it, a login under the older CLI's `~/.kimi` is read when `~/.kimi-code` holds none.
- **Grok** (x.ai build): reads the `grok login` token. `GROK_HOME` overrides the auth directory.
- **GLM** (z.ai / zcode.z.ai): the GLM Coding Plan has no local credential file, so set `Z_AI_API_KEY` (the same key you use for `ANTHROPIC_AUTH_TOKEN`). Set `Z_AI_API_HOST=open.bigmodel.cn` for the China BigModel region, or `Z_AI_QUOTA_URL` to override the full quota endpoint.
- **OpenRouter** (openrouter.ai): sells credit rather than a plan. `OPENROUTER_API_KEY` (or `OPENROUTER_KEY`) reads the key's own cap and spend; the account balance needs a management key from openrouter.ai/settings/keys in `OPENROUTER_MANAGEMENT_KEY`.
- **opencode Go** (opencode.ai): the key minted at opencode.ai/auth, from `OPENCODE_API_KEY` or from where opencode files it once pasted into the TUI with `/connect` (`opencode.db` in opencode 2, `auth.json` in opencode 1). Go only; Zen has no limits to draw.
- **Cursor** (cursor.com): reads the `cursor-agent` CLI login, or set `CURSOR_ACCESS_TOKEN` (which takes precedence). `CURSOR_CONFIG_DIR` overrides the CLI's directory. On macOS the CLI keeps its login in `~/.cursor/auth.json` or, more often, the Keychain, and both are read. The IDE's own login is not read, so an IDE-only user signs in with `cursor-agent` once.
- **Copilot**: the monthly allowance, from the endpoint the Copilot CLI reads. GitHub documents no personal-account usage API, so it may change without notice.
- **Antigravity**: session and weekly limits, including the Starter weekly quota.
  Native token counts come from `~/.gemini/antigravity-cli/brain` or `$AGY_DIR/brain`.
  Copies of a step count once. Unpriced models such as Gemini Helium still show token totals.
  TokenGauge only reads `agy`'s sign-in. Its access token lapses within the hour, and TokenGauge then runs `agy usage` in the background so `agy` renews it. The plan reads Pro, Ultra 5x or Ultra 20x, weighed 1, 5 and 20 against Pro.
- **DeepSeek**: the prepaid balance.
- **MiniMax**: Token Plan session and weekly limits.
- **Mistral**: the monthly Vibe allowance, with its 5-hour and weekly windows when the plan has them, and the monthly API allowance. The key needs Mistral's `see_org_inference_usage` permission to report the whole organization. With Vibe's browser sign-in the figures update while you use Vibe and stay at the last reading otherwise, because that sign-in lapses after 15 minutes; an API key keeps them current. Spend and token history come from Vibe's own session logs.
- **Muse**: session and weekly limits on a subscription. Pay-as-you-go accounts have no windows to show.

## Installation

```bash
curl -fsSL https://raw.githubusercontent.com/Arzaroth/TokenGauge/master/scripts/install.sh | bash
omarchy-restart-waybar
```

The installer detects `systemd --user`, drops in a `tokengauge-daemon.service`, and enables it. Pass `--no-daemon` to opt out and run in plain polling mode.

The same command installs on macOS, where it sets up the menu bar instead of Waybar. See [macOS](#macos).

The installer downloads the latest release and refuses an archive that does not match the release's `SHA256SUMS`. `bash -s -- --version v0.49.0` installs a given release instead (0.49.0 is the first to publish the checksums).

### Packages

Every release also carries a `.deb`, an `.rpm` and an Arch `tokengauge-bin` package for x86_64 and aarch64, built from the same archive `--update` installs. They run on Debian 12, Ubuntu 22.04, Fedora and Arch, and later releases of each:

```bash
sudo apt install ./tokengauge_0.49.0_amd64.deb        # Debian, Ubuntu
sudo dnf install ./tokengauge-0.49.0-1.x86_64.rpm     # Fedora
sudo pacman -U tokengauge-bin-0.49.0-1-x86_64.pkg.tar.zst
systemctl --user enable --now tokengauge-daemon.service
```

A package puts the binaries in `/usr/bin`, the daemon's user unit in `/usr/lib/systemd/user` (enable it yourself, a package cannot do it for every user), the Plasma widget and the GNOME extension under `/usr/share`, and the Waybar snippet in `/usr/share/doc/tokengauge`. The Omarchy widget is not in any package: Omarchy only loads third-party widgets from `~/.config/omarchy/plugins/`, so run `tokengauge --install-frontend omarchy` once. The release also attaches a `pkgbuild.tar.gz` with the `tokengauge` (from source) and `tokengauge-bin` PKGBUILDs, for an AUR helper or a local `makepkg`.

A packaged binary upgrades through its package manager: `--update` refuses it, and the panel's banner says so instead of offering to install.

From 0.49.0 the `.rpm`s and the Arch packages are signed and `SHA256SUMS.asc` signs the checksums, so any download can be checked against `tokengauge-release-key.asc`, whose fingerprint is `8B50428BFB8B6A9303EA8FEF0F78D1DAEC502262`:

```bash
gpg --import tokengauge-release-key.asc && gpg --verify SHA256SUMS.asc SHA256SUMS && sha256sum -c --ignore-missing SHA256SUMS
```

### Placement

By default the module is added to `modules-right` (before the tray on Omarchy). To put it on the left instead (right after `hyprland/workspaces`), run:

```bash
curl -fsSL https://raw.githubusercontent.com/Arzaroth/TokenGauge/master/scripts/install.sh | bash -s -- --placement=left
```

`TOKENGAUGE_PLACEMENT=left` also works. The choice is persisted in `~/.config/tokengauge/config.toml` under `[waybar] placement`; re-running the installer with a different `--placement` migrates the module to the other side.

## At a terminal

Plain `tokengauge` prints where every window stands:

```
provider      window  used                        resets
claude        5h      ████████████░░░░░░░░   58%  in 1h 52m
claude        weekly  ████████░░░░░░░░░░░░   36%  in 3d 4h
codex         5h      ███░░░░░░░░░░░░░░░░░   14%  in 4h 10m

at reset    claude 5h lands near 81%
this month  $41.20 across 3 machines
```

A provider with several stored logins gets a line per login (`claude/work`).
`at reset` is the window heading furthest past where it stands, and `this
month` the month's cost, across machines when fleet sync is on. It is
coloured on a terminal unless `NO_COLOR` is set. Waybar runs
`tokengauge --waybar` for its payload.

## Overview and sessions

With two or more providers, choose **Overview** to compare the active login at
each provider. Each bar shows usage, a pace marker when available and time to
reset. Providers without limits show a balance or status. Select a provider
name to see its plans, costs and token breakdown. With one provider you always
get details.

In Details, choose **Day** for the past seven days or **Model**, **Device**
and **App** for the current month. **App** shows tokens and estimated cost
by client when TokenGauge can identify the application. On GNOME, Plasma,
Omarchy and the desktop tray, hover over a client to see which model served
each recorded Remuda alias. Waybar and the TUI show totals without row
tooltips. For the breakdown, look for `monthly_applications` in the output
of `tokengauge --json`.

For example, if Claude Code uses a Remuda alias that routes to Codex,
a matching proxy record and transcript count once under Codex. The client
is still Claude Code. If the records don’t match, TokenGauge counts them
separately when it can identify a provider for each. It skips a Claude Code
entry with an unknown alias unless a matching proxy record identifies the
provider.

The tabs switch instantly from the same snapshot and
keep your selection across providers where available. A single breakdown
appears on its own. In Details, the static Waybar tooltip shows all breakdowns together.
Overview keeps just the provider summaries.

Use the arrows beside the provider icon in Details or History to step
through providers. On the tray, the arrows surround the name. The star
pins a provider to the bar. Clear it to follow the highest usage for the
configured window. A provider with only one window uses that window.
Hovering, scrolling and opening Details leave the bar alone.

On desktop, hover a provider to see exact percentages and the pin control.
Critical percentages stay visible. Hover a meter for its reset and forecast.
The vertical tick marks even pace. Halfway through a week, it sits at 50%.
If the fill extends past the tick, you have used a larger share of the
allowance than the share of time elapsed. The forecast uses recent usage
when available. Hover the header to reveal secondary actions. Waybar and
the TUI keep the numbers visible in text.

If a provider announces an early refill, use **Plan a reset** in Remuda's
Quota page or run `remuda reset plan codex --at "2026-12-26 16:00 PST"`.
With a shared credential store, TokenGauge marks the earlier reset as
planned and adjusts the pace tick and forecast. Actual usage stays visible.
An unconfirmed plan expires after an hour. Use `remuda reset list` and
`remuda reset cancel ID` to manage plans.

The view is shared across frontends. Newly generated configs start in
Overview. Existing configs keep Details until you switch. You can also use
`tokengauge --set-panel overview=true` or `overview=false`. The Waybar tooltip
follows this choice while the bar keeps its pinned provider.

The terminal button starts a session with the CLI's current login. TokenGauge
looks for `claude`, `codex`, `kimi`, `grok`, `copilot`, `cursor-agent` and `agy`.
The button appears when it can find a launcher. To start the bar selection
from Waybar, bind a click to `tokengauge --launch`. To pick a specific provider,
use `tokengauge --launch=codex`.

On Omarchy, sessions open with the Agents panel's window class
(`org.omarchy.agent`) by default. This lets Hyprland apply the same placement
rules. The CLI keeps its usual permissions. Set `window = "terminal"` under
`[launch]` for regular terminal placement. Other desktops and systems without
`omarchy-launch-tui` use the regular terminal automatically.

Use an executable name or a list of literal arguments in `config.toml`.
An empty string disables the provider's launcher. The optional directory
applies to all sessions.

```toml
[launch]
window = "agent"
directory = "/home/me/repos/my-project"
codex = ["codex", "--profile", "work"]
claude = "claude"
grok = ""
```

## Local usage

If fleet sync is enabled, it shares Local model names and token counts by
default. For machine-only tracking, set `local = false` under
`[sync.providers]` **before enabling Local**. The first refresh can publish
existing history immediately.

Run `tokengauge --set-provider local=true` or set `local = true` under
`[providers]`. Leave `ccusage_enabled = true` and use `cost_source = "auto"`
or `"native"` for transcript tracking.

TokenGauge identifies self-hosted sessions by the runtime recorded in Pi,
Codex or OpenCode. Recognized IDs include Ollama, LM Studio, llama.cpp,
vLLM and Omarchy's local and shared runtimes. Custom provider IDs may go
unrecognized. Local shows tokens by day and model, with history scaled by
tokens. Local usage adds no API charges. Overview shows this month's token
total or tells you when no self-hosted tokens have been recorded.

On Omarchy, the terminal button or `tokengauge --launch=local` opens Pi
with your configured local model through `omarchy-agent`. To use another
launcher on any desktop, set `local` under `[launch]` to the command you use
for your self-hosted model. The button appears when the command is available.

Use your model manager to install, start, stop or share models.

## OpenBot background calls

OpenBot can run Codex workflows, finish checks and other background tasks
without saving a Codex transcript. To include them, keep the existing Codex
session directories and enable the optional export on **one** collector.
This integration targets OpenBot 0.92.0.

**Upgrade all fleet receivers before enabling the export.** Older versions
drop the background marker the first time they cache Codex usage. Upgrading
just before `--sync-adopt` cannot recover that marker. Back up the fleet
store before downgrading.

Use it only if the entire Codex history belongs to a single default account.
OpenBot's usage records do not identify the account. The exporter refuses
registered named Codex accounts, but cannot detect a removed account or a
previous login. Leave it disabled if ownership is uncertain.

Run the [exporter](scripts/export-openbot.py) on the OpenBot host as the
owner of its data. Point it at the directory containing both the live
`openbot.db` and OpenBot's account registry, if present. For example, on Linux

```sh
install -d -m 700 "$HOME/.local/state/openbot-usage"
python3 scripts/export-openbot.py --default-codex-only \
  "$HOME/.config/OpenBot" "$HOME/.local/state/openbot-usage"
```

Schedule the export every five minutes. Set `TOKENGAUGE_OPENBOT_USAGE` in
the collector's environment to the absolute path of the resulting
`openbot.jsonl`, then restart the collector with Codex enabled and
`cost_source = "native"` or `"auto"`. For containers, mount only the export
directory read-only in addition to the Codex transcript directories. Use
the same UID for the export and collector. Mounting the directory lets the
collector see atomic file replacements. Keep the database and credentials
outside the collector.

The file carries hashed identifiers, timestamps, model names and token
counts. Ordinary chats and routines still come from transcripts. An export
failure leaves the previous file intact. Run `--doctor` to check the export
separately from ordinary transcripts. A missing or invalid file, one older
than 15 minutes, or one dated more than a minute ahead of the collector
marks the read incomplete. If only the export fails, TokenGauge keeps
the recorded background usage and still prices ordinary Codex requests
from their transcripts, including service tiers and long-context rates.

TokenGauge keeps separate history for the two inputs. Unsetting the
variable stops new imports and leaves previously recorded usage in history.
With Codex sync enabled, encrypted fleet data marks background buckets
separately so peers can restore exports without counting them twice.

If older receivers cached these calls, defer adoption and export replay.
Back up `tokengauge-fleet.json` beside the snapshot on each affected receiver
and upgrade them all. Have the original collector publish a fresh contribution
starting **at or before 00:00 UTC on the earliest affected date**. Compacted
days sit at noon UTC, even when the first call was later. Increase
`retention_days` under `[sync]` as needed and keep the whole date covered
until **every affected receiver**, including offline devices, has pulled
the repair. On each one, check the source's background buckets for
`bg: true` and compare the affected UTC day totals with the collector.
Restore the original retention setting only after all receivers agree.
If the original history is unavailable, keep the histories separate and
avoid replaying overlapping exports. See [fleet recovery](brain/features/fleet-sync.md#recovering-background-history).

If only background calls are available this month in `auto` mode, TokenGauge
still asks ccusage for ordinary usage. The rolling week counts prior-month
days with native Codex transcripts only once. A combined estimate has no per-device
breakdown because ccusage cannot attribute its totals to individual devices.
Use the native reader with both transcript directories for fleet accounting.

## Mouse + keyboard

### Waybar mouse buttons

| Action | Binding |
|--------|---------|
| Run click action (TUI by default; configurable, see below) | left click |
| Refresh now (forced) | right click |
| Open provider dashboard | middle click |
| Open provider status page | back button (mouse 8) |
| Browse providers in Details | scroll up / down |

Left-click goes through `tokengauge --click`, which launches the
terminal TUI. The waybar panel itself is the tooltip - hover the module.

### TUI keys

| Key | Action |
|-----|--------|
| `o` / Enter | Toggle Overview / open the selected provider's details |
| `t` | Cycle Day, Model and Device in Details |
| `x` | Start a session for the selected provider |
| `r` | Refresh now |
| `h` / `l` / `j` / `k` / arrows / Tab / Shift-Tab | Previous / next provider tab |
| `J` / `K` / PgDn / PgUp | Scroll the panel (three lines, or a page) |
| `g` / `G` / Home / End | First / last provider |
| `u` | Open active provider's usage dashboard |
| `s` | Open active provider's status page |
| `S` | Fleet sync setup |
| `H` | Spend history (`h` / `l` / Tab cycle the range, `q` / `Esc` back) |
| `m` | Open remuda's page, while `remuda serve` runs |
| `+` | Add an account in remuda, while `remuda serve` runs |
| `q` / `Esc` | Quit |

## Configuration

Edit `~/.config/tokengauge/config.toml`:

| Field | Description | Default |
|-------|-------------|---------|
| `refresh_secs` | Cache refresh interval (seconds) | `600` |
| `cache_file` | Snapshot location. The daemon socket, the selected provider and the refresh sentinel live beside it | `$XDG_STATE_HOME/tokengauge/tokengauge-usage.json` (`%LOCALAPPDATA%\TokenGauge\…` on Windows) |
| `timeout_secs` | Per-provider fetch timeout | `20` |
| `stagger_ms` | Delay (ms) between provider fetch starts, to avoid 429 bursts (0 = all at once) | `0` |
| `ccusage_enabled` | Master switch for cost figures | `true` |
| `cost_source` | `auto` (native, ccusage fallback), `native`, or `ccusage` | `auto` |
| `ccusage_timeout_secs` | Per-call ccusage timeout, and price-refresh timeout | `15` |
| `providers.codex` | Enable Codex (OAuth) | `true` |
| `providers.claude` | Enable Claude (OAuth) | `true` |
| `waybar.window` | Show `daily` or `weekly` usage in the bar | `daily` |
| `waybar.placement` | `left` or `right` in the waybar | `right` |
| `waybar.primary` | Favorite shown on the bar (unset = highest usage) | unset |
| `waybar.scroll_throttle_ms` | Debounce window for scroll-rotate | `250` |
| `waybar.click_action` | Left-click target. Only `tui` remains; `popover` still parses and resolves to the TUI | `tui` |
| `waybar.tui_command` | Override TUI launcher (empty = auto-detect) | unset |
| `notifications.enabled` | Send desktop notifications | `true` |
| `notifications.thresholds` | Percent thresholds to fire on | `[50, 80, 95]` |
| `credentials.store` | remuda's credential store, read to show every stored login. Empty turns it off | `~/.local/share/remuda/credentials` (`%LOCALAPPDATA%\remuda\credentials` on Windows) |
| `credentials.inactive_refresh_secs` | How long a credential the CLI is not signed into is carried before it is asked again (`refresh_secs` while its 5-hour window is past 10%) | `1800` |
| `update.check` | Daemon checks GitHub releases and notifies when a newer version exists | `true` |
| `update.check_interval_secs` | Seconds between daemon update checks | `21600` |

`refresh_secs` governs **fetching**, not drawing: a panel you are looking at
re-reads the snapshot every few seconds so its reset countdowns keep counting
down, and asks a provider for new percentages only once the snapshot has aged
past `refresh_secs`. Raising it makes the numbers older, never the clock.

`ccusage` is auto-detected on PATH (preferring a global install, then `bunx`, then `npx`).

## Spend history

The panel says what you have spent today, this week and this month. History says
what came before: 30 days, 90 days or 12 months, as a chart.

It is a second screen, not another panel section - a year of bars does not
belong above the limit gauges:

| Frontend | How to open it |
|----------|----------------|
| TUI | `H`, then `h` / `l` / Tab to change range |
| KDE Plasma | the chart button in the popup toolbar |
| GNOME | the chart button in the popup header |
| Omarchy | `.`, or the chart button (digits `1`-`3` pick a range) |
| Tray (Windows, macOS) | the **History** button in the flyout header |
| Waybar | none - left-click opens the TUI, which has it |

Waybar's tooltip is a hover surface with no second screen and no way to gain
one, so a waybar user's history is the TUI that left-click has always opened.

### Where the numbers come from

Nowhere new. TokenGauge already kept a durable table of token buckets for 400
days, because once a CLI rotates a transcript away that table is the only record
of the day. It used to be built only when fleet sync was on; it is now kept
either way.

On its first run TokenGauge reads back through every transcript still on disk to
fill it, so the first chart is worth opening instead of showing a fortnight. That
read is slow and happens exactly once. `tokengauge --backfill` forces it again,
which is what to reach for after restoring transcripts from a backup.

Buckets stay hourly for 35 days and are then rolled up to one per day, which is
all a history chart reads and keeps the file from becoming a megabyte rewritten
on every fetch.

### Past months are priced as they were

Money is tokens times a price table, so rating a year against *today's* table
would let a past month restate itself every time LiteLLM moved a number - and
over the last year `xai/grok-4` lost 6x of its output cost. TokenGauge ships a
small archive of per-month price overrides, built from LiteLLM's own git history,
and rates each bucket at the prices that were in effect.

The archive carries only prices a vendor actually changed. Most of what moves in
that table is a *missing field being filled in* - `claude-sonnet-4-5` had no 1h
cache-write price for its first year, and every read of it undercounted by about
a quarter as a result - and for those, today's entry is the better answer for a
past month too. `tokengauge --doctor` says how far back the archive reaches;
anything older is rated at today's prices.

### Exporting it

```bash
tokengauge --export                        # CSV to stdout
tokengauge --export json --since 2026-06-01
```

One row per day, provider, model and device, with the token split beside the
money it was rated from. It goes through the same walk the chart does, so it
drops the same double-read days and cannot disagree with what you see.

`tokengauge --usage-json [--since YYYY-MM-DD]` writes the same record as one
JSON document, for [remuda](https://github.com/Arzaroth/remuda)'s usage page:
one row per day, provider, model, login and source (`cli` or `proxy`), summed
across devices, with the sessions begun and the cost of each rate. A model
with no price that month has a `null` cost. `--by-hour` gives a row per hour
instead, each with `from` and `until` (a whole UTC day once the store keeps
only days). `devices` says when each synced device last reported: what one
spent since is not in the document yet. The format is
`inferfolio::usage::export`.

The design notes are in [brain/features/spend-history.md](brain/features/spend-history.md).

## Fleet sync

Two machines, one set of figures. Turn it on and the cost, token and burn rows
cover the whole fleet, with a **TOKENS BY DEVICE** section showing where the
spend came from. When cache reads are present, Device shows two counts.
The first includes all tokens. The second excludes cache reads, matching
OpenBot's display convention. Compare the same period and last publication
time. Prices include cache reads in both views.

There is no service and no account. Each machine writes **one encrypted object
that only it ever writes**, into storage you already have, and reads the others.
Single-writer objects are why there is no conflict resolution anywhere in this:
no two machines ever write the same thing.

### Setting it up

On the first machine:

```bash
tokengauge --sync-setup        # opens the TUI's sync screen in a terminal
```

Press `e` to turn sync on, `d` to point it at a folder your sync tool handles
(`~/Sync/tokengauge`, a Dropbox or Nextcloud folder, a NAS mount), `g` to
generate the fleet key, and `t` to check the round trip. Copy the key it shows.

On every other machine, the same screen, but press `j` and paste the key instead
of `g`. Or from a shell, reading the key from stdin:

```bash
tokengauge --sync-join -
```

Pass the key as an argument only in a script you trust: an argument lands in
shell history and in `/proc/<pid>/cmdline`, and possession of the key is the
only authentication there is.

To set a machine up in one step, transport and all, print the fleet with
`tokengauge --sync-export` on a machine already in it and pipe that to
`tokengauge --sync-join -` on the new one, through something private (an ssh
session, a wormhole). The bundle holds the key, the `[sync]` settings with your
home directory written as `~/`, and the S3 keys; never this machine's device id
or label.

The desktop frontends all have a button for this: the Plasma applet's settings
pane, the GNOME popup header, `y` in the Omarchy widget's settings, and the
tray menu.

### An S3-compatible bucket instead

Press `x` on the sync screen to switch, then set the endpoint, bucket, region
and prefix. Works with S3, Cloudflare R2, Backblaze B2's S3 endpoint, MinIO and
Garage. Store the credentials with `tokengauge --sync-s3-credentials -`, which
reads the access key id and the secret from stdin, one per line, into a private
file beside the fleet key (`tokengauge-s3-credentials`, mode 0600 on Unix).
`AWS_ACCESS_KEY_ID` and `AWS_SECRET_ACCESS_KEY` still work when that file is
absent, but they sit in every process's environment and claim the names every
other S3 client reads.

```toml
[sync]
enabled = true
transport = "s3"
label = "desktop"

[sync.s3]
endpoint = "https://<account>.r2.cloudflarestorage.com"
region = "auto"
bucket = "tokengauge"
prefix = "fleet/"
```

### What actually crosses the wire

Token counts, bucketed by UTC hour, provider and model. **Never dollars** -
money is tokens times each machine's own price table, so shipping a figure would
let a stale price table on one machine skew the fleet total. Never prompts, file
paths, project names or credentials.

For each hour, a print of every session's calls: how many, and a digest of
their ids, with the session id itself reduced to a 32-bit digest. That is how
a session moved or copied to another machine is counted once. It tells the
other machines what a bucket does not: how many calls each hour holds, which
of them came from one session, how many sessions were active in that hour, and
which hours belong to the same session. Whoever holds the folder or bucket sees
none of it, since the object is sealed.

Each limit's percent over time as this machine saw it, filed by a digest of the
account rather than the login's name, so a machine that was off for a week
still sees how the week filled and paces from it. A machine passes on only
what it saw itself, never what it took in from the others, so a new fleet key
leaves the old fleet's history behind.

Each object is sealed with XChaCha20-Poly1305 under the fleet key and named with
a keyed digest, so whoever holds the folder or bucket cannot read your usage or
tell which object belongs to which machine. Two things it does **not** hide:
there is one object per device, so they can count your machines, and write
timing is visible, so your working hours are too. And a symmetric key means there is
no revocation: a lost machine can read the fleet until you re-key every other
one with `--sync-init --sync-force` and `--sync-join`.

Re-keying starts a fleet, it does not rotate one in place. A machine that adopts
a new key drops the old fleet's devices from its panel, deletes the object it
published under the old key, and keeps its own history. The other machines
republish theirs on their next cycle, so what is actually lost is peer history
older than `retention_days`.

### If you sync `~/.claude/projects` yourself

Then both machines read the same transcripts. Each machine publishes a print of
every session's calls per hour, so a session another machine already counted is
counted once, which also covers a session moved or copied between machines.
Against a machine on an older TokenGauge it falls back to fingerprinting each
day and telling you when it sees this, counting the day once. Either way, the
cleaner setup is to leave that provider out:

```toml
[sync.providers]
claude = false
codex = true
```

GLM cannot sync yet: it has no transcript reader of its own - its spend is read
only when the plan is driven through Claude Code - and sync buckets per-call
events, so there is nothing behind it to bucket. Claude, Codex, Kimi, Grok, Antigravity,
Mistral and Local take part when enabled.

### Checking on it

```bash
tokengauge --sync-status          # what the last cycle did; --json for the raw object
tokengauge --sync-test            # write a probe, read it back, remove it
tokengauge --sync-forget laptop   # drop a machine you no longer use
tokengauge --sync-adopt dd8008fc  # keep a reinstalled machine's old history (id prefix from --sync-status --json)
```

The COST section also carries a **Sync** row that leads with problems: a
transport that is down, an object it could not use, a fleet gone stale.
Configured-but-not-working under-reports silently, and a total that is quietly
too low is worse than one that is visibly missing.

## Several plans per provider

If you hold more than one plan at a vendor - a work Ultra and a personal
Pro, say - and switch between them with
[remuda](https://github.com/Arzaroth/remuda), TokenGauge shows all of them. It
reads remuda's credential store (`[credentials] store`, which defaults to where
remuda keeps it) and never writes it: switching, signing in and keeping the
stored tokens alive are remuda's job.

The provider stays one tab. Its panel gets one group of limits per credential,
titled with the store name, remuda's label and the plan, the active one first
and marked; the bar keeps showing the plan the CLI is signed into. A Claude
account on a personal plan that also holds a seat on a Team counts as two
plans, one per organization; that needs remuda 0.45.0 or later, which files
them apart. An **ALL
PLANS** header above them adds the plans up by their multiplier, in
units of the largest: an Ultra and a Pro both spent read `110% of 110%`, an
Ultra at 50% beside a Max at 100% reads `100% of 150%`, and the bar fills to
the pooled share. A Claude Max counts as 5 Pros and an Ultra as 10: its tier
still says `20x`, but that was its 5-hour session, which Ultra no longer has. The multipliers are the nominal ones the plans are sold with,
so the header says `estimate`. A Team seat counts as 1.25 Pros (standard) or
6.25 (premium), as Anthropic sells them, going by what Anthropic's profile
reports for the login: a rate-limit tier naming a multiplier is a premium
seat, whatever the seat tier is called. Codex plans weigh against Plus: Pro 100, 200 and 500 count as 10,
20 and 50, a Business seat as 1 and a Business Premium seat as 10. A plan with no
known multiplier (Claude or ChatGPT Enterprise, ChatGPT Free) is left out of it
and marked `not in total`.

You can adjust these four `[panel]` options in `config.toml`, with
`tokengauge --set-panel KEY=VALUE`, or in the settings pane of the Plasma,
GNOME, Omarchy and tray panels.

```toml
[panel]
# Draw only the active credential's limits, plus any credential that is stale,
# expired or left out of the total. ALL PLANS still adds them all up, and its
# title says how many: "ALL PLANS · 5 credentials".
active_credential_only = false
# "weighted" by multiplier as above, or "absolute": every credential counts
# 100%, so five plans read "409% of 500%". Absolute needs no multiplier, so
# a plan with none (Enterprise) gets a header there too.
plans_total = "weighted"
# One bar segment per credential under each ALL PLANS meter, filled to its own
# usage and as wide as its share of the total (a tenth of the bar at least, so
# a small plan beside a big one stays readable), instead of one pooled bar.
split_bars = true
# The language the panel reads in: "auto" follows the locale, or "en" or "fr".
language = "auto"
# Project the pace with known usage offers, such as Claude's half-rate holidays.
# Turn it off for an account the offer leaves out. Not in the settings panes.
usage_promotions = true
```

The CLI's own login is asked on every refresh. A credential it is not signed
into is asked every `inactive_refresh_secs` (30 minutes, remuda's own refresh
period) or as soon as one of its windows resets. Once its 5-hour window is past
10%, something else is spending from it, another machine or another tool, and
it is asked as often as the CLI's own login. A stored credential whose
token has expired shows as expired rather than as an error: remuda's timer
refreshes it. Adding a credential or switching with `remuda use` refreshes the
panel straight away.

If the Codex usage endpoint rejects the active OAuth login with HTTP 401,
TokenGauge records a token fingerprint and response times in a private
`tokengauge-codex-401.json` file beside the snapshot. Compatible Remuda
versions can use repeated rejections to detect a problem before the token
expires. Only Remuda handles recovery. The file stays on this machine.

While `remuda serve` is running (by hand, or as remuda's
`remuda-serve.service`), the GNOME, Plasma and Omarchy panels show a button
that opens its page, and the TUI and the Omarchy panel open it with `m`. Waybar
has no button; bind `tokengauge --open=remuda` to a click in its config
instead. TokenGauge opens the page by running `remuda open`, so the page's
access token never passes through it. This needs a remuda newer than 0.4.2 on Linux, or 0.43.0 on macOS.

Beside it, a `+` button (`+` in the TUI and the Omarchy panel,
`tokengauge --open=remuda-add` for a waybar click) adds an account: it opens
remuda on its add-account sheet, where you pick the provider and sign in. A
remuda older than `--add` opens on its main page instead.

Every provider remuda keeps is read this way: Claude, Codex, Grok, Kimi,
Cursor (cursor-agent's login), Antigravity (`agy`'s login, with remuda 0.54.0 or
later), and the API keys of GLM and opencode Go. A
provider whose plans are not sold as multiples of one another has weights
that are estimates: Grok's tiers are weighed by price, and an opencode Go key
has none.

`tokengauge --doctor` checks every stored credential without asking anyone.
On Linux and macOS the store, its provider directories and its sidecars have
to be yours and not writable by anyone else, as remuda leaves them; a
credential file with any group or other permission bit is skipped.

## CSS tier classes (waybar theming)

In addition to the base `tokengauge` class, the module sets one of these based on state:

| Class | When |
|-------|------|
| `tokengauge-refreshing` | A manual refresh is in flight |
| `tokengauge-error` | All providers failed to fetch |
| `tokengauge-partial-error` | At least one provider failed |
| `tokengauge-stale` | At least one provider is showing last-good cached data after a failed fetch (added on top of the tier class) |
| `tokengauge-crit` | Max session usage ≥ 80% |
| `tokengauge-warn` | Max session usage ≥ 50% (< 80%) |

Style them in `~/.config/waybar/style.css`:

```css
#custom-tokengauge.tokengauge-warn  { background: #f9e2af; color: black; }
#custom-tokengauge.tokengauge-crit  { background: #f38ba8; color: black; }
#custom-tokengauge.tokengauge-error { background: #45475a; color: #f38ba8; }
#custom-tokengauge.tokengauge-stale { opacity: 0.6; }
```

## Daemon mode (optional, faster)

Run TokenGauge as a long-lived daemon to skip ccusage cold starts on every waybar tick and to centralise periodic fetches:

```bash
mkdir -p ~/.config/systemd/user
cp scripts/tokengauge-daemon.service ~/.config/systemd/user/
systemctl --user daemon-reload
systemctl --user enable --now tokengauge-daemon
```

(The bundled installer does this automatically when `systemctl --user` is available.)

When the daemon is running:

- The 60-second waybar polls become near-instant: `tokengauge --waybar` fetches the daemon's in-memory state via a Unix socket instead of fetching usage and spawning ccusage on every tick.
- Right-click refreshes usage. Scroll to browse Details. Middle and back clicks open the dashboard and status page for the bar provider.
- Threshold notifications fire from the daemon even if you never interact with waybar.

Waybar config is unchanged - same `exec: tokengauge --waybar` with `interval: 60`. The binary auto-detects the socket and uses it; without the daemon it falls back to direct fetch.

The daemon also reloads its config on `SIGHUP` (`pkill -HUP -f 'tokengauge(-waybar)? --daemon'` - the old binary name still
starts daemons from an existing unit) so theme / refresh_secs / providers / click action changes take effect without a restart.

## Click action

Left-click goes through `tokengauge --click`, which launches
`tokengauge-tui` in a terminal. It auto-detects
`omarchy-launch-or-focus-tui` when present, otherwise picks the first of
`$TERMINAL`, `ghostty`, `alacritty`, `kitty`, `wezterm`, `foot`, `ptyxis`,
`kgx`, `gnome-terminal`, `konsole`, `xterm` on `$PATH`. Override with
`[waybar].tui_command`, which the GNOME, Plasma and Omarchy panels read too,
not only Waybar.

`tokengauge --doctor` reports the resolved click target and warns
when its leading binary isn't on `$PATH`.

The bundled GTK4 popover was removed in 0.20.0: the waybar tooltip now
carries the full panel, so a second window showed nothing new. A config
still set to `click_action = "popover"` keeps loading and opens the TUI.

## KDE Plasma widget

On KDE Plasma 6, TokenGauge ships a native panel applet (a QML plasmoid) that
draws the same panel as every other frontend - it is additive, so your Waybar
module keeps working exactly as before. From a local checkout:

```bash
bash scripts/install-plasma.sh
```

The script builds the release binaries and registers the applet with
`kpackagetool6`. Then add it: right-click a panel or the desktop -> **Add
Widgets** -> search **TokenGauge**. If it doesn't show up yet, restart Plasma
(`kquitapp6 plasmashell && kstart plasmashell`).

The applet reads the same `~/.config/tokengauge/config.toml`, cache, and (when
running) daemon as the Waybar module. Under the hood it polls
`tokengauge --json` - a machine-readable snapshot of every provider's
usage, cost, and 7-day history - and drives shared actions (refresh,
open dashboard/status, provider toggles, pin) through the same
`tokengauge` binary, so the daemon stays the single source of truth and
threshold notifications keep firing.

Mouse behaviour matches the Waybar module: left-click opens the popup,
right-click refreshes, middle-click opens the dashboard, back-button opens the
status page, and scrolling browses Details. Point the applet at a non-default binary or change
its poll interval in the widget's own settings.

## GNOME Shell extension

On GNOME 45+, TokenGauge ships a Shell extension that puts the same panel
indicator and popup on GNOME - additive like the Plasma applet, so the Waybar
module keeps working. From a local checkout:

```bash
bash scripts/install-gnome.sh
```

The script compiles the extension's TypeScript, builds the release binaries,
copies the extension into
`~/.local/share/gnome-shell/extensions/tokengauge@arzaroth.github.io`, compiles
its GSettings schema, and enables it. Reload the shell afterwards - Alt+F2 then
`r` on Xorg, or log out and back in on Wayland.

The extension is written in TypeScript against `@girs/gnome-shell`, so a
checkout needs Node and pnpm (npm works, with the caveat in
`scripts/build.sh`). `scripts/build.sh` compiles it and assembles every
frontend payload under `build/frontends/`, which is the same layout the release
archive ships - `tokengauge --install-frontend gnome` reads it there rather
than from `gnome/`, so it never installs uncompiled sources. Release archives
carry the compiled extension, so none of this reaches a user installing from
one.

`tokengauge --install-frontend gnome` and `tokengauge --update` install the
same extension and compile the schema too, so both need `glib-compile-schemas`
on `PATH` (Debian/Ubuntu: `libglib2.0-bin`); without it they refuse rather than
leave an extension GNOME cannot enable.

The panel button shows the bar provider's icon and usage percent.
Scroll to browse Details, middle-click to force a refresh, or left-click for
the popup (provider arrows, tier-coloured usage bars with reset + pace, cost
rows, a 7-day chart, pin-to-bar, and the **Update** button when a release is
available). Binary path, refresh interval, panel percent, and the OAuth
provider toggles live in the extension's preferences
(`gnome-extensions prefs tokengauge@arzaroth.github.io`).

Like the Plasma applet it polls `tokengauge --json` and routes every
action back through the same binary, so the shared config, cache, daemon, and
threshold notifications are untouched.

## Diagnostics

Run `tokengauge --doctor` (Linux, macOS) or `tokengauge-tui --doctor` (any platform)
to print a grouped checklist:

```
Config        config loads
Credentials   Claude / Codex sign-in present
Cost source   native vs ccusage, price table, unpriced models
Dependencies  ccusage runner (notify-send + xdg-open on Linux)
Filesystem    resolved snapshot path + cache directory writable
Providers     enabled list + per-provider live fetch result
Bar wiring    module wired in config.jsonc      (tokengauge, Linux only)
Fleet sync    key + per-device status           (tokengauge, Linux only)
Updates       installed version, update available
Desktop UIs   Plasma / GNOME / Omarchy versions (tokengauge, Linux only)
```

Exit 0 if all pass, 1 if any fails - CI-friendly.

The report itself lives in `tokengauge-core`, so it is the same on every
platform. The `tokengauge` binary adds the sections only it can answer for -
bar wiring, the click-action launcher and fleet sync - and the Linux-only
checks (`notify-send`, `xdg-open`, the desktop frontends) are omitted on
Windows and macOS rather than reported as failures.

## Updates

The binaries self-update from GitHub releases, pulling the archive matching your
platform (`linux-x86_64` / `linux-aarch64` / `macos-x86_64` / `macos-aarch64` /
`windows-x86_64`):

```bash
# Linux, macOS
tokengauge --update        # download the latest release and swap the binaries
tokengauge --check-update  # just report the latest version (prints JSON)
```

```powershell
# Windows (no waybar binary - the TUI carries the updater)
tokengauge-tui.exe --update
tokengauge-tui.exe --check-update
```

When the daemon is running it checks GitHub every `update.check_interval_secs`
(default 6h) and fires a one-shot desktop notification when a newer version is
available (`notify-send` on Linux, Notification Center on macOS) - set
`update.check = false` to opt out. The desktop frontends surface an **Update**
button when a newer release is cached; clicking it runs `--update`. After a
Linux update the daemon is restarted automatically to load the new binary (falls back to printing the `systemctl --user restart
tokengauge-daemon.service` command when not managed by systemd). On macOS the
`org.tokengauge.daemon` LaunchAgent is kickstarted the same way. On Windows and
macOS the tray's **Update TokenGauge** menu item runs the updater; restart the
app to load the new binaries.

Set `TOKENGAUGE_REPO=owner/repo` to update from a fork's releases.

A binary installed by a package manager (a `.deb`, an `.rpm`, an Arch package) is that package manager's to replace: `--update` refuses it and says how to upgrade, the daemon's notification names the package manager, and the Plasma, GNOME and Omarchy banners do the same in place of the **Update** button.

The shell installers still work if you prefer them:

```bash
# Update TokenGauge
curl -fsSL https://raw.githubusercontent.com/Arzaroth/TokenGauge/master/scripts/update.sh | bash
```

## Manual waybar wiring

The install script writes the snippet below automatically. To wire it manually,
add this to `~/.config/waybar/config.jsonc`:

```jsonc
"custom/tokengauge": {
  "exec": "tokengauge --waybar",
  "return-type": "json",
  "interval": 60,
  "signal": 8,
  "on-click": "tokengauge --click",
  "on-click-right": "tokengauge --refresh",
  "on-click-middle": "tokengauge --open=dashboard",
  "on-click-backward": "tokengauge --open=status",
  "on-scroll-up": "tokengauge --rotate=next",
  "on-scroll-down": "tokengauge --rotate=prev"
}
```

`tokengauge --click` resolves the launcher itself: it prefers
`omarchy-launch-or-focus-tui` when present, otherwise auto-picks a terminal
from `$TERMINAL` / ghostty / alacritty / kitty / wezterm / foot / ptyxis /
kgx / gnome-terminal / konsole / xterm. To
override, set `[waybar].tui_command` in `config.toml`.

Other terminals: `alacritty -e tokengauge-tui`, `kitty -e tokengauge-tui`, `foot tokengauge-tui`, `ptyxis --new-window -- tokengauge-tui`.

## Manual Installation

1. Download the latest release from [GitHub Releases](https://github.com/Arzaroth/TokenGauge/releases)

2. Extract and install:
   ```bash
   tar -xzf tokengauge-<version>-linux-<arch>.tar.gz
   install -m 0755 tokengauge ~/.local/bin/
   install -m 0755 tokengauge-tui ~/.local/bin/
   # The binary was `tokengauge-waybar` before 0.23.0. Keep that name resolving
   # so an existing waybar config, systemd unit or frontend setting still works.
   ln -sf tokengauge ~/.local/bin/tokengauge-waybar
   ```

3. Create config:
   ```bash
   mkdir -p ~/.config/tokengauge
   cat > ~/.config/tokengauge/config.toml <<'EOF'
   refresh_secs = 600

   [providers]
   codex = true
   claude = true
   # kimi = true   # reads the `kimi` CLI token or KIMI_CODE_API_KEY
   # grok = true   # reads the `grok login` token
   # glm = true    # reads Z_AI_API_KEY (legacy ZAI_API_TOKEN)

   [waybar]
   window = "daily"
   placement = "right"

   [notifications]
   enabled = true
   thresholds = [50, 80, 95]

   [update]
   check = true
   EOF
   ```

4. Add the module to `~/.config/waybar/config.jsonc` (see the **Without Omarchy** section for the full JSON snippet). Place `"custom/tokengauge"` in either `modules-left` (after `"hyprland/workspaces"`) or `modules-right`.

5. Sign in to the providers you want and enable them under `[providers]`:
   - **Codex**: run `codex`; **Claude**: run `claude` (reads their OAuth credentials).
   - **Kimi**: run `kimi` to sign in, or set `KIMI_CODE_API_KEY`.
   - **Grok**: run `grok login`.
   - **GLM**: set `Z_AI_API_KEY` (legacy `ZAI_API_TOKEN`; add `Z_AI_API_HOST=open.bigmodel.cn` for the China BigModel region, or `Z_AI_QUOTA_URL` to override the full quota endpoint).

   Cost detail needs no extra tooling: TokenGauge reads the transcripts the CLIs already write. [ccusage](https://github.com/ryoppippi/ccusage) is optional, and only used as a fallback or a cross-check.

6. (Optional) Set up the daemon - see **Daemon mode** above.

7. Restart Waybar.

## macOS

Two ways in, for Apple silicon and Intel alike.

**The app.** Download `tokengauge-<version>-macos-universal.dmg` from
[GitHub Releases](https://github.com/Arzaroth/TokenGauge/releases), open it and
drag TokenGauge to Applications. Opening it puts the gauge in the menu bar,
with no Dock icon. It is signed and notarized, so macOS asks only its usual
first-open confirmation, not the unverified-developer warning. To start it at login, add it under System Settings >
General > Login Items. The app is the tray alone: no daemon, and the CLI and
the TUI stay inside the bundle. To update, its **Update TokenGauge** item opens
the latest release; download the new DMG and replace the app. Updating a
signed app in place would break its signature, so `--update` refuses to try.

**The installer**, for the daemon, the CLI and the TUI on your `PATH` as well:

```bash
curl -fsSL https://raw.githubusercontent.com/Arzaroth/TokenGauge/master/scripts/install.sh | bash
```

It puts `tokengauge`, `tokengauge-tui` and `tokengauge-tray` in `~/.local/bin`
and registers two LaunchAgents in `~/Library/LaunchAgents`:

- `org.tokengauge.daemon` runs `tokengauge --daemon`: the fetches, the
  threshold notifications and the update check.
- `org.tokengauge.tray` runs the [tray](#tray-gui-tokengauge-tray) in the menu
  bar, with no Dock icon, and starts it at login.

Pass `--no-daemon` or `--no-tray` to skip either. Config and state live where
they do on Linux, under `~/.config/tokengauge` and `~/.local/state/tokengauge`.
Logs go to `~/Library/Logs/org.tokengauge.*.log`. Add `~/.local/bin` to your
`PATH` to run the CLI and the TUI from a shell.

TokenGauge skips Claude, Cursor and Mistral Vibe Keychain entries that
would open a password dialog. If no other credential is available, usage
may stay stale or unavailable until TokenGauge can read the login silently.

The binaries are signed and notarized, so a copy downloaded with a browser
runs too. The first run of each asks Apple over the network to confirm it.

To uninstall the app, drag it from Applications to the Bin. To uninstall
what the installer put in place:

```bash
for agent in daemon tray; do
  launchctl bootout "gui/$(id -u)/org.tokengauge.$agent"
  rm ~/Library/LaunchAgents/org.tokengauge.$agent.plist
done
rm ~/.local/bin/tokengauge{,-waybar,-tui,-tray}
```

## Windows 10

The Waybar module, the KDE Plasma applet, the GNOME Shell extension and the
Quickshell/Omarchy widget are Linux-only (they depend on Waybar / Plasma /
GNOME Shell / Quickshell). On Windows two surfaces
are supported, both building and running natively on Windows 10: the
**TUI dashboard** (`tokengauge-tui.exe`) and a **system-tray GUI**
(`tokengauge-tray.exe`, see [Tray GUI](#tray-gui-tokengauge-tray) below).
Usage limits for every supported provider (Codex, Claude, Kimi, Grok, GLM) are
fetched natively over HTTP; sign in to the providers you enable so TokenGauge can
read their credentials. **Cost/token** detail is read natively too, from the
transcripts the CLIs write under `%USERPROFILE%\.claude`, `%USERPROFILE%\.codex`,
`%USERPROFILE%\.kimi-code` and `%USERPROFILE%\.grok`.
`ccusage` is optional: it covers a CLI TokenGauge does not parse yet, and
`--doctor` cross-checks against it. Neither source creates provider rows on its
own.

### Prerequisites

- **Sign in to the providers you enable** so TokenGauge can read their
  credentials and fetch usage natively: `codex` / `claude` (OAuth CLIs), `kimi`
  or `KIMI_CODE_API_KEY`, `grok login`, and `Z_AI_API_KEY` (legacy
  `ZAI_API_TOKEN`) for GLM.
- *(Optional)* **[Node.js](https://nodejs.org/)** (or [Bun](https://bun.sh/)).
  No longer needed for cost detail - TokenGauge reads the transcripts itself.
  Install `ccusage` only if you want the fallback for a CLI TokenGauge does not
  parse yet, or the `--doctor` cross-check. `npm i -g ccusage` is fastest.

### Install

**Quick install (PowerShell):** downloads the latest release, installs
`tokengauge-tui.exe` and `tokengauge-tray.exe`, adds them to your user `PATH`,
puts the tray GUI in the Start Menu, and writes a default config:

```powershell
irm https://raw.githubusercontent.com/Arzaroth/TokenGauge/master/scripts/install.ps1 | iex
```

Or run a local checkout with `powershell -ExecutionPolicy Bypass -File scripts\install.ps1`.
Add `-RunAtLogin` to start the tray GUI with Windows.

**MSI (uninstallable from Settings > Apps):** download
`tokengauge-<version>-win64.msi` from
[GitHub Releases](https://github.com/Arzaroth/TokenGauge/releases) and run it.
It is a per-user install and needs no administrator rights: it puts the same two
binaries in `%LOCALAPPDATA%\TokenGauge\bin`, adds that directory to your `PATH`
and **removes it again on uninstall**, and registers a Start Menu entry. To also
start the tray at login:

```powershell
msiexec /i tokengauge-<version>-win64.msi ADDLOCAL=Main,RunAtLogin
```

The MSI is unsigned, so Windows SmartScreen warns on first run and the Run
button sits behind **More info**; the PowerShell one-liner above trips nothing.
Both installers use the same directory, so switching between them is safe.

**Manual:**

1. Download `tokengauge-<version>-windows-x86_64.zip` from
   [GitHub Releases](https://github.com/Arzaroth/TokenGauge/releases) and unzip
   it. Put `tokengauge-tui.exe` somewhere on your `PATH` (or just run it from the
   unzipped folder).

2. Run it from **Windows Terminal**, **PowerShell**, or **cmd**:
   ```powershell
   tokengauge-tui.exe
   ```

On first run a default config is created at
`%APPDATA%\tokengauge\config.toml` and the usage snapshot is written to
`%LOCALAPPDATA%\TokenGauge\tokengauge-usage.json`. A minimal config:

```toml
refresh_secs = 600

[providers]
codex = true
claude = true
```

### Build from source (Windows)

With the [Rust toolchain](https://rustup.rs/) installed:

```powershell
cargo build --release -p tokengauge-tui
# binary at target\release\tokengauge-tui.exe
```

`cargo build` (no `--workspace`) only builds the cross-platform crates
(`tokengauge-core` + `tokengauge-tui`); the Linux-only crates are excluded via
`default-members`. Do **not** pass `--workspace` on Windows.

### Tray GUI (`tokengauge-tray`)

On macOS, click the menu-bar gauge to open a native popover below it.
On Windows, click the tray icon near the clock to open the egui panel.
Both show the same limits, costs and token breakdowns. The icon follows your
favorite provider or the highest usage when unpinned. The tray shares the
TUI's config and cache and refreshes in the background.

- Click again, click away or press Escape to close the panel. Windows also
  has a close button.
- Right-click for **Show**, **Refresh now**, fleet sync, **Update** and **Quit**.
  The Mac app bundle opens the releases page for updates. Standalone installs
  launch `tokengauge-tui --update`.
- Install with `scripts/install.ps1` on Windows or `scripts/install.sh` on
  macOS. To build locally, use `cargo build --release -p tokengauge-tray`.
  The Mac build uses the Swift compiler and macOS SDK selected by `xcrun`.
- It reads the same OAuth credentials as the TUI, so sign in to the `codex`
  and/or `claude` CLIs first. This crate runs on Windows and macOS; on Linux
  it builds a stub.

### Limits on Windows

Usage limits are fetched natively over HTTP on Windows, same as on Linux - no
extra binary is needed. Sign in to the `codex` and/or `claude` CLIs so
TokenGauge can read their OAuth credentials, then run `tokengauge-tui`.

## Acknowledgements

**[CodexBar](https://github.com/steipete/CodexBar)** by Peter Steinberger is
why most of this works. It is the macOS menu-bar app TokenGauge started from,
and the place the provider protocols were worked out: which endpoint answers
for a plan, what the payload looks like, where each CLI keeps its credential.
`pace.rs` is a port of its `UsagePace.swift`, the provider icons are its files,
and the credits model follows its `CreditsSnapshot`. MIT.

**[Orestis Ioannou](https://github.com/oorestisime)** started TokenGauge -
"Waybar & Tui support for codexbar" - and this fork's own history begins at
0.5.0. Everyone who has written part of it since is on the
[contributors page](https://github.com/Arzaroth/TokenGauge/graphs/contributors).

**[basecamp/omarchy](https://github.com/basecamp/omarchy)** is what the
Quickshell widget plugs into, and the widget is adapted from their own
`omarchy.agents` plugin - about a quarter of its lines are theirs. MIT, and a
third-party plugin rather than an endorsed one.

**[akitaonrails/ai-usagebar](https://github.com/akitaonrails/ai-usagebar)** is a
parallel implementation in the same language. Nothing is copied from it, but it
is read: a bug they fix is usually ours too. MIT.

Costs are rated against [LiteLLM](https://github.com/BerriAI/litellm)'s price
table, and [ccusage](https://github.com/ryoppippi/ccusage) remains the
cross-check.

`THIRD-PARTY.md` has the details, including what each licence requires.

## License

Dual-licensed: use it under **either** the [MIT License](LICENSE-MIT) **or** the
[WTFPL](LICENSE-WTFPL), whichever you prefer
(`SPDX-License-Identifier: MIT OR WTFPL`).

Work taken from other projects keeps its own terms - see
[THIRD-PARTY.md](THIRD-PARTY.md).
