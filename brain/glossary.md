# Glossary

One-stop definitions for the domain and technical terms used across the brain and
the code, grouped by area. Each term is the one to use in code, docs and
commits; the **Avoid** list names the synonyms that blur it.

## Usage and limits

- **Provider** - one coding-CLI vendor TokenGauge reads from, such as claude or
  codex. The unit of enable/disable everywhere in config, and of the cost
  readers and the brand. See [features/providers.md](features/providers.md).
  Avoid: backend, service, account.
- **Banked reset** - a limit reset the provider granted to spend later (Claude's
  grants, Codex's reset credits); one the account holds is named in the note
  under its limits title, with its reset kind when the provider says. See [features/banked-resets.md](features/banked-resets.md).
  Avoid: credit, free reset, grant (the wire's word for the allowance).
- **Reset kind** - what a banked reset clears, in Claude Code's words: `session`
  (the 5-hour window), `weekly`, `full`, or `fable` (the Fable limit, handing
  this week's Fable use back to the weekly limit). See
  [features/banked-resets.md](features/banked-resets.md). Avoid: scope, type
  (the wire's field, which a Fable reset sets to `full`).
- **Window** - a provider-reported rate limit over a fixed span, with a
  percentage used and a reset instant. Credential-scoped, so it reads the same on
  every machine. See [architecture/snapshot.md](architecture/snapshot.md).
  Avoid: quota, limit period.
- **Credential** - one set of tokens signed in to a provider, carrying its own
  windows and plan. A provider holds one or more. Its identity is how it is
  matched, and two credentials can share one. See
  [architecture/credentials.md](architecture/credentials.md).
  Avoid: account, auth file, login.
- **Active credential** - the credential the provider's own CLI is signed into
  right now, read from the CLI's live source. Avoid: current, default, primary.
- **Credential store** - the directory of every captured credential, a stored
  copy of the active one included, that a switcher tool (remuda) writes and
  TokenGauge only reads. Avoid: vault, keyring, pool.
- **Inactive credential** - a stored credential the CLI is not signed into.
  Asked on its own, at a slower cadence than the active one, and never refreshed
  by TokenGauge. Avoid: spare, secondary, other account.
- **Sidecar** - `<name>.meta.json` beside a stored credential: its `accountId`,
  `label`, `capturedAt` and `credsDigest`. Trusted only when `credsDigest`
  matches the credential file's bytes. See
  [architecture/credentials.md](architecture/credentials.md).
- **Credential state** - `expired`, `unverified` or `no_plan` on a stored
  credential's payload that was not asked: a payload, not an error.
- **Plan weight** - a plan's nominal multiplier against the provider's base paid
  plan (Claude Pro 1, Max 5, Ultra 10, Team 1.25 or 6.25; ChatGPT Plus 1,
  Pro 100 10, Pro 200 20, Pro 500 50; Cursor Pro 1, Pro+ 3, Ultra 20; Kimi Plus 1,
  Pro 2, Max 5, Ultra 10), its allowance in the provider's own unit (GLM weekly
  credits by thousand: Lite 10, Pro 60, Max 140), or, where none is published,
  its price (SuperGrok Lite 1, SuperGrok 3, SuperGrok Plus 10, Heavy 30). What the combined header weighs a
  credential by. Unknown for a plan sold as no multiple, which stays out of the
  total. See [features/several-plans.md](features/several-plans.md).
  Avoid: quota, share, capacity.
- **Combined header** - the `plans` section (titled ALL PLANS) drawn above a
  provider's credential groups: each window several weighted credentials report,
  in units of the largest plan. An estimate, and labelled as one.
  Avoid: total, aggregate, sum.
- **Split bar** - a combined-header meter drawn as one segment per credential,
  each as wide as its share of the total (never under a tenth) and filled to its
  own usage. `PanelRow.segments`. Avoid: stacked bar, multi-bar.
- **Pace** - where a window lands at reset if the current burn continues
  (`ends ~16%`, or `empty in 2h 15m`). Hidden until 3% of the window has
  elapsed. See [features/pace.md](features/pace.md).
- **Early pace** - `UsagePace.early`: the first 15% of a window with at most
  half of it used, where running ahead tints warn at most, never critical.
  Avoid: grace period, warm-up.

## Panel and frontends

- **[Overview](features/provider-overview.md)** compares the active login at
  each provider. **Details** shows one provider's accounts and usage.
  Avoid calling either view a dashboard, which refers to the provider's site.

- **Surface / frontend** - one of the six places the gauge is drawn: waybar,
  Plasma, GNOME, Quickshell (the Omarchy widget), the tray, the TUI. See
  [architecture/frontends.md](architecture/frontends.md).
- **Snapshot** - the single state file every frontend renders from, holding
  provider payloads, errors and costs as of the last fetch. State, not cache.
  See [architecture/snapshot.md](architecture/snapshot.md). Avoid: cache.
- **Panel spec** - the ordered sections and rows resolved once in `panel.rs`,
  carrying finished display strings, fractions and tones. The abstraction that
  keeps the six frontends in agreement. See
  [architecture/panel-spec.md](architecture/panel-spec.md).
  Avoid: layout, view model.
- **Section / SectionKind** - one block of the panel spec (`status`, `plans`,
  `limits`, `cost`, `tokens_by_day`, `tokens_by_model`, `tokens_by_device`), drawn
  with one of three primitives: `Meters`, `Bars`, `Rows`.
- **Tone** - a semantic tier a row carries (good, warn, critical, dim, normal)
  that each frontend maps onto its own palette. Avoid: colour, severity.
- **Chrome** - what stays per-frontend: header, update banner, provider selector,
  settings pane, input hints. Everything a user reads is content and comes from
  the core.
- **Revision file** - `tokengauge-revision`, rewritten on every snapshot write;
  frontends watch it and re-run `--json` when it moves.
- **Stale** - a payload served from the previous snapshot after its fetch failed,
  carrying `stale_reason`; also the fetch-or-serve verdict of `cache_is_stale()`.

## Cost

- **[Local](features/local-usage.md)** groups sessions that use a recognized
  self-hosted runtime. A shared server can host the model. Avoid using
  “local transcripts” as a synonym, since cloud sessions also write transcripts.

- **Usage event** - one billed call, produced by every transcript reader and
  consumed by everything downstream. Adding a source means adding a reader and
  nothing else. See [architecture/cost.md](architecture/cost.md).
  Avoid: record, entry, sample.
- **Reader** - a parser for one CLI's transcript tree that emits usage events.
  Avoid: parser, importer, collector.
- **Natively read** - `ProviderMeta.natively_read`: a reader exists for the
  provider. Gates fleet sync and the `--doctor` drift check.
- **ccusage** - the external cost tool, now the fallback and the cross-check, not
  the source.
- **Unpriced** - tokens for a model the price table does not carry; proof the
  table is behind, which buys one out-of-window refetch.
- **Long-context tier** - `ModelPrice.long_context`: the price LiteLLM bills
  every token of a request at once its prompt runs past a threshold
  (`_above_<N>k_tokens`). See [architecture/cost.md](architecture/cost.md#pricing).
  Avoid: 1M pricing, premium price, context surcharge.
- **Service tier** - `ServiceTier`: the speed a request was served at, priced
  apart by LiteLLM (`_priority`, `_flex`, `_ultrafast`). Codex's Fast mode is
  the priority tier. See [architecture/cost.md](architecture/cost.md#pricing).
  Avoid: fast pricing, speed multiplier, plan tier.
- **One request** - `UsageEvent.one_request`: the event's tokens are a single
  API call (a Claude message, a Codex response), the only unit a long-context
  tier applies to. A turn of several calls and a fleet bucket are not.
  Avoid: single call, atomic event.

## Fleet sync

- **Fleet** - the set of machines sharing one sync key, whose usage is summed into
  one panel. See [features/fleet-sync.md](features/fleet-sync.md).
  Avoid: cluster, group, team.
- **Device** - one machine in the fleet, identified by a derived id and a user-set
  label. Avoid: host, node, client.
- **Peer** - a device other than this one. Used only where the distinction
  changes behaviour. Avoid: remote, other.
- **Bucket** - tokens billed for one provider and model within one UTC hour (or,
  rolled up, one UTC day). The unit that crosses machines.
  Avoid: sample, slice, aggregate.
- **Contribution** - the encrypted document one device publishes, holding its own
  buckets and nothing else. See [architecture/sync.md](architecture/sync.md).
  Avoid: share, export, payload.
- **Fleet store** - the local table of buckets keyed by device and hour, covering
  every device including this one. The durable record; transcripts and
  contributions are its inputs. Kept whether or not sync is on: with sync off the
  fleet is just this machine, and the store is what history is read from.
  Avoid: peer cache, merge cache.
- **Session print** - one session's calls within one provider-hour, as a call
  count and an XOR of their folded dedup keys. Published, so a device reading a
  session another one counted can tell. See
  [architecture/sync.md](architecture/sync.md#the-fleet-store-is-the-durable-record).
  Avoid: fingerprint (that is the day digest), session digest.
- **Left out** - a call this device read and does not count, because a peer
  counted it first (decision 0009). Avoid: deduped, skipped, dropped (a dropped
  day is the whole-day fold's).
- **Sync key** - the symmetric secret shared by every device in a fleet.
  Possession of it is membership. Avoid: token, password, secret.
- **Envelope** - the sealed contribution format, `TGSYNC1` header plus
  XChaCha20-Poly1305 ciphertext. Its `key_id` lets a file under another key be
  skipped by name.
- **Transport** - where contributions live: `dir` (a synced folder) or `s3`.
- **Adopt** - fold a retired device's history into this one and drop it from the
  fleet (`--sync-adopt`): the same machine before a reinstall gave it a new id.
  The adopter lists it under `adopted`, so peers fold their own copy too. See
  [architecture/sync.md](architecture/sync.md#adopting-a-reinstalled-machine).
  Avoid: merge, import, migrate.

## History

- **Series** - one range of spend, resolved as an ordered list of steps with no
  gaps. The unit a chart draws. See
  [features/spend-history.md](features/spend-history.md).
  Avoid: dataset, chart data.
- **Step** - one bar of a series: a day or a month, carrying finished display
  strings, a fraction and a tone. Avoid: point, bucket, sample.
- **Range** - how far back a series reaches and what it steps by: 30 days, 90
  days, 12 months. The thing the pane's selector switches.
  Avoid: period, window (a window is a provider's rate limit).
- **Partial step** - the step still in progress. Marked so a chart does not end
  on a cliff the reader takes for a collapse. Avoid: current, incomplete, today.
- **Price archive** - per-month overrides for the models whose price a vendor
  actually moved, so a past month is rated at a past month's prices.
  Avoid: price history, old prices.
- **Backfill** - the one-time deep read of every transcript still on disk,
  filling the store with history a fetch's window never reaches. Left unmarked
  while a transcript root is unreadable, so it runs again.
  Avoid: import, initial sync, catch-up.

## Ecosystem

- **remuda** - the credential switcher ([Arzaroth/remuda](https://github.com/Arzaroth/remuda))
  that writes the credential store and serves a local page. See
  [features/remuda-page.md](features/remuda-page.md).
- **Inferfolio** - provider data, account IDs, plan arithmetic and usage records
  shared with remuda. See [several plans](features/several-plans.md).
- **selvedge** - the updater and payload-installer crate shared with TailGauge. See
  [architecture/distribution.md](architecture/distribution.md).
- **LiteLLM** - the upstream model price table `pricing.rs` follows.
- **CodexBar** - the macOS project the provider protocols and `pace.rs` were
  ported from; watched by the `upstream-check` skill.
