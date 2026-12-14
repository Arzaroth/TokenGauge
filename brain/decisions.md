# Decisions

The non-obvious design decisions and the "why" behind them: the things you cannot
recover by reading the code, only by reading the rationale. Grouped by area; each
entry links the doc that implements it. Entries numbered `0001`-`0004` were the
repository's ADRs (`docs/adr/NNNN-*.md` until the brain migration) and keep their
numbers so "ADR 000N" in commit history stays traceable. New
decisions with real alternatives get the next number; smaller ones are bullets.

## Fleet sync

### 0001 Fleet sync shape

**Decision.** Each device publishes **one file only it ever writes**, into storage
the user already has (a synced folder or an S3-compatible bucket), carrying
**token counts bucketed by UTC hour, provider and model**. No service.

**Why.** The machines are rarely awake at the same time, so sync must be
store-and-forward. Single-writer objects remove conflict resolution entirely, and
every hard part of a sync service (hosting, auth, multi-tenancy, uptime)
disappears with the service.

**Rejected.**
- *A hosted or self-hosted relay*: buys nothing a shared folder does not, costs
  auth, TLS, uptime and a place to run it. Earns its place only for a fleet that
  can share neither a folder nor a bucket.
- *P2P over LAN or Tailscale*: machines are on different networks and seldom
  awake together.
- *Daily totals on the wire*: the day would be the writer's. UTC hours let each
  reader bucket into its own calendar and keep the 5h session window and burn
  rate computable from peer data.
- *Dollars on the wire*: money is tokens times the reader's price table; a peer's
  stale `prices.json` would poison the total and one day would cost two amounts.

**Consequences.** A peer bucket becomes a synthetic `UsageEvent`, so
`build_report` is unchanged and the peer set is one more reader. A ccusage-sourced
provider has no events and cannot sync (Kimi and Grok gained readers since; GLM
still cannot). Sub-hour offsets misplace at most one hour across a day boundary.
See [architecture/sync.md](architecture/sync.md).

### 0002 Symmetric fleet key

**Decision.** One 32-byte symmetric key shared by every device
(XChaCha20-Poly1305), copied between machines the way a Syncthing device id is,
over per-device keypairs.

**Why.** A one-person fleet needs no key distribution, and every mechanism that
would give real revocation costs a flow larger than the feature.

**Consequences.**
- **No revocation.** A lost machine reads fleet usage until every remaining device
  is re-keyed by hand. The docs say so rather than letting "encrypted" imply
  "revocable". `--sync-rotate` is deliberately not built: the manual path
  (`--sync-init --sync-force`, `--sync-join` on each machine) is the honest shape.
  Re-keying starts a new fleet (see hazard 5 in the architecture doc).
- Object names are `HMAC(sync_key, device_id)`, so the storage holder cannot link
  an object to a machine. Fleet size (one object per device) and write timing
  still leak.
- Possession of the key is the only authentication: right for one person's
  machines, wrong for a team.

See [architecture/sync.md](architecture/sync.md#envelope-and-key).

### 0005 Adopting a reinstalled machine

Status: shipped.

**Decision.** `--sync-adopt <device>` folds the retired device's days that
predate this machine's oldest bucket into this machine's slice, publishes once
with the whole store, deletes the retired object, and names the retired id with
the instant in an `adopted` list carried on every later contribution. Peers
fold their own copy by the same rule on every cycle, unless the retired device
has written since, and drop a peer whose object vanished from a target they
listed it on before, unless every known peer vanished at once.

**Why.** A reinstall changes the device id, and the retired entry holds history
no transcript can rebuild. Two entries for one machine double-count every day
whose digests differ.

**Rejected.**
- *Pruning vanished devices alone*: a peer that missed the wide publish (a
  laptop closed for a day) would drop its copy before receiving the history,
  and keep only the wire retention.
- *Always publishing the whole store*: doubles every upload to cover a one-off.
- *Keeping the retired object*: its days keep counting beside the adopted copy
  wherever the digests differ.
- *Merging inside the local window too*: the local device read those days from
  its own transcripts; a second copy can only double them.
- *`covers_from` as the edge*: it is how far a read looked, and a backfill on
  the reinstalled machine's first fetch sets it 400 days back, leaving nothing
  to move.
- *Bare ids in `adopted`*: an adoption that only grows cannot be undone, and a
  live device adopted by mistake would vanish from every peer.

**Consequences.** A peer on an older build ignores `adopted` and double-counts
until it updates or the retired slice ages out. A sync tool that propagates the
delete before the new object can still cost a peer its copy past the wire
retention. See [architecture/sync.md](architecture/sync.md#adopting-a-reinstalled-machine).

### Other sync decisions

- **Tokens, never dollars, cross machines.** Same rule as the cost fixture:
  compare token counts, never days or money. See
  [features/spend-history.md](features/spend-history.md) (a fleet history is
  rated with this machine's archive).
- **The fleet store is local, durable and not gated on sync.** A contribution
  cannot be rebuilt from transcripts (reads reach back to the month start), and a
  machine syncing with nobody still deserves a past. See
  [architecture/sync.md](architecture/sync.md#the-fleet-store-is-the-durable-record).
- **S3 is SigV4 by hand, not `aws-sdk-s3`**: the SDK pulls tokio and dozens of
  crates into a binary with no async runtime to sign three verbs.
- **Setup is built once, in the TUI**, not as a settings pane per desktop: five
  implementations of a secret input is five chances to log one. See
  [features/fleet-sync.md](features/fleet-sync.md).

## Credentials

- **Credentials are read where the tool put them, first usable not first
  present.** Claude Code 2.1.x and the Windows desktop app leave a stub file. See
  [architecture/credentials.md](architecture/credentials.md#live-credential-sources).

### 0003 Credentials under a provider

**Decision.** The **credential** is a sub-unit of the provider **for windows
only**, and inactive credentials are read from a **credential store** a separate
switcher (remuda) writes. TokenGauge reads the store and never writes, moves,
creates or refreshes anything in it.

**Why.** One person can hold several plans at a vendor and should see every one of
their limits, not only the plan the CLI is signed into. Switching, signing in and
keeping inactive tokens alive are the switcher's job.

**Rejected.**
- *TokenGauge switches and refreshes itself*: a refresh token rotates on use, so
  two refreshers lock one out, and a daemon on every machine is the worst place
  for that race. (Codex's in-place refresh of the live `auth.json` stays: it runs
  under `auth.json.lock`, which remuda also takes.)
- *Symlinking the CLI's file into the store*: a CLI that writes with temp file +
  rename replaces the symlink and the store silently stops following.
- *Per-credential cost*: transcripts carry no credential identity, so cost,
  events, buckets, history and sync stay provider-scoped. Superseded by
  [0006](#0006-spend-is-attributed-from-what-remuda-recorded): remuda now writes
  down which login spent what, and spend is split by login from then on.
- *A credential as its own provider* (`claude-2`): the provider is the unit of
  enable/disable, cost readers and brand, none of which multiply.

**Settled questions.**
- Who refreshes: TokenGauge never refreshes a stored credential; remuda leaves
  the active one to the CLI that owns it until its access token has been expired
  for remuda's `[refresh] active_after` (15 minutes, so no CLI is renewing it),
  then renews it in place; remuda's timer refreshes inactive ones every 30
  minutes, so an expired stored token is the `expired` state, not an error.
- Which identity counts: only one describing the token actually sent (never
  `.claude.json` for the env override, never a PAT's workspace for Codex).
- A Claude login is an account in an organization: one account on a personal
  plan and a Team seat is two logins, so `accountId` joins `accountUuid` and
  `organizationUuid` (`inferfolio::accounts`, shared with remuda's writer).
- Matching follows remuda's order (refresh token, access token, verified
  identity); a digest mismatch is `unverified`, unasked; an unmatched live login
  is its own group and counts in the total only when it cannot be a stored one.
- Store security: owner-only permissions on Unix, refusing a directory or skipping
  a file that fails; no token or email reaches anything written.
- Cadence: live every refresh, inactive every `inactive_refresh_secs` (1800, or
  `refresh_secs` while its 5-hour window is past 10%) or on a reset; a store change or `.last-switch.json` entry makes the snapshot stale.
- The config default does not read remuda's environment variables, which the
  daemon and a frontend can see differently.
- The panel spec input stays one `ProviderRow`; no new `SectionKind`, so six
  frontends draw it unchanged.
- **Weighting.** The combined header weighs each credential by its plan's nominal
  multiplier, not one vote each, in units of the largest plan, with the bar at the
  pooled fraction so an idle Pro cannot make busy plans look free. An unknown
  weight stays out of the total rather than guessed at 1x (which would understate
  a large plan silently). The header's reset is the earliest, when capacity first
  comes back. Team seats weigh 1.25 / 6.25 (Anthropic's first-party "What is the
  Team plan?"; they were 1 and 5 until that was found). The profile names the
  seat where the token only hints at it, so `oauthAccount` decides: off a
  sidecar whose digest matches its tokens, or off `.claude.json` for a live
  token from Claude Code's own stores, and only while the token is still on
  Team. A premium seat reports `seatTier: "team_tier_1"`, and its token the
  organization's `default_raven`, so a `userRateLimitTier` naming an `Nx`
  (`default_claude_max_5x`) is premium first, as is a token tier naming one on
  a token that says `team`; otherwise `seatTier`
  `team_standard` / `team_premium` decides, and no mapping is guessed for
  `team_tier_N`. Without either, the subscription type and an `Nx` tier
  decide. The rule is `inferfolio::plans::team_seat`, shared with remuda. A
  seat chosen by hand in remuda (`remuda seat`) outranked the profile for one
  release, while the profile read wrong; it went once the user tier was read.
  Codex first shipped
  without a table, then gained one when OpenAI split Pro into 5x / 10x / 25x Plus
  tiers named on the wire. Grok is weighed by price because xAI publishes no
  multiplier and a guessed 1x would hide a Heavy behind a SuperGrok. opencode Go
  has none (the tier is not on the wire).
- `CACHE_SCHEMA_VERSION` went to 2; it is written and never checked on read.

See [architecture/credentials.md](architecture/credentials.md) (store and snapshot
contracts) and [features/several-plans.md](features/several-plans.md).

### 0004 Opening remuda's page

Status: shipped (the ADR was still marked `proposed`).

**Decision.** Show a button **only while a page is served**, detect that from a
status file remuda writes, and open the page **only by running `remuda open`**.
TokenGauge never sees the page's URL or token.

**Why.** The panel is where a user notices a plan is close to its limit, so it is
where they want remuda's page. The page token exists so only the person who
started the page can drive it.

**Rejected.**
- *Detect an open port*: a listener on 7429 says nothing about whose it is, and the
  page refuses every request without the token.
- *Read `serve.url` and `xdg-open` it*: puts the page credential in TokenGauge's
  process, on a command line every local process can read, and in reach of every
  frontend.
- *Show the button whenever remuda is installed*: a button that fails for anyone
  without `remuda-serve.service` reads as broken. Can come later.

**Consequences.** Needs remuda after 0.4.2. Status is resolved per render, never
stored, so a page started after the last fetch shows on the next render; the
check never spawns `remuda`. Tests never read the developer's runtime directory.
See [features/remuda-page.md](features/remuda-page.md).

### 0007 Window history is kept beside the snapshot

**Decision.** TokenGauge records how full each window has been since it
opened, one trail per provider, credential and window, in
`tokengauge-window-history.json` beside the snapshot, and puts each window's
recent `burn` in the snapshot. The pace projects at that burn. remuda reads
both, under decision 0003's snapshot contract.

**Why.** A pace drawn from one snapshot can only assume a window filled
evenly, so a morning's burst reads as a run-out the afternoon never brings.
TokenGauge fetches every window, active and stored, and owns the figures;
recording them where they are fetched gives every frontend the better
projection through the panel spec, with no frontend change.

**Rejected.**
- *remuda records it*: `remuda serve` reads the snapshot every few seconds and
  could keep the history, but only remuda's page would gain, and the badge on
  every TokenGauge frontend would go on extrapolating the average.
- *The trail inside the snapshot*: every frontend reads the snapshot on a short
  cycle, and a week of samples per window is weight none of them draws.
- *A history kept across resets*: the burn needs the current instance only.

### 0008 Window trails ride on the fleet contribution

**Decision.** Each contribution carries its device's open trails and the
windows it closed within the wire retention (`windows`), filed by account
digest with the store name left out. The fleet store keeps each peer's as it
last published them, and folds them with the local window history into a
fleet view beside it (`tokengauge-window-fleet.json`): samples of one
instance merge, the later refill wins, a drop between two machines' samples
is a refill neither saw, a later instance replaces an older trail, and a
closed window is filed once per instance. A machine publishes its own history
only, never the view.

**Why.** A window's figure is the same on every machine, but when it was
watched is not: a machine that was off for days has a trail with a hole in
it, and its burn and remuda's drain chart were measured across the hole.
Another machine watched it fill. Keeping the fleet's apart from the history
is what the token buckets already do: a peer's data lives in its slice, a
key change drops the slices, and nothing seen under one key can reach
another.

**Rejected.**
- *A trail object per device beside the contribution*: a second object per
  machine to list, seal and drop, for data that is a few kilobytes.
- *Folding at receipt only*: an unchanged object is not read again, so a fold
  another writer raced away would stay lost until the peer next published.
- *Folding into the history file*: one file for every reader, but a machine
  would then publish what it took in, and a key change could not tell the old
  fleet's samples from its own to forget them.
- *Trails by store name*: each machine names its logins its own way, and a
  name says nothing about which account it holds today.
- *Summing or averaging figures across machines*: they are one figure seen
  twice, not two to add.
  Past windows can be added when something draws them.

**Consequences.** `burn`, the history file and the fleet view are part of
decision 0003's snapshot contract; remuda reads the view when it is there, pinned by
`window_history::tests::the_keys_remuda_reads_are_spelled_as_decision_0003_says`.
The file is written with the snapshot and does not bump the revision.

### 0009 A call read on two devices is left out where it is read

**Decision.** Each contribution carries a print per provider, hour and session:
the call count and an XOR of the calls' dedup keys folded to 32 bits. A device
whose read holds a session-hour a peer publishes the same print for leaves it
out of its buckets and of what it rates, unless it published that print first,
in which case the smaller id keeps it. The device remembers what it left out
and for whom, and a peer that leaves the store hands those calls back through
a fresh backfill.

**Why.** t3cc's `send` moves a Claude Code session between machines with every
call's dedup key intact, and `--copy` leaves both machines holding it. The
whole-day fold (hazard 1) only catches two devices whose days are identical,
and the source keeps buckets for days its read no longer covers. Only the
device reading the transcript knows each call's tokens, so a rule applied by
every reader ("smallest id keeps") cannot subtract a call from a source that
no longer has the file; leaving it out where it is read makes every device's
buckets disjoint, and the report, the split, both exports and the day rows
then agree with no rule of their own.

**Rejected.**
- *Publishing the counted keys*: exact per call, but 110,851 keys on a heavy
  month are about 450 KB gzipped per publish against 15 KB of buckets, keys do
  not compress, and a 32-bit match across two devices' hours drops a real call
  about once a year per pair.
- *A provenance marker written by t3cc*: nothing published, but only t3cc's
  moves are covered, and t3cc would have to know the source's device id.
- *A whole-session digest*: smaller still, but a `--copy` both sides carry on
  in changes it on both, and the whole copied history would count twice.
- *Deciding before the pull*: the target would hold out a session the source
  had just dropped for one cycle, counted nowhere.

**Consequences.** Additive and optional, no schema bump: an older peer reads
the object and ignores the prints, and with it the fleet behaves as before.
Prints are kept locally as long as the buckets, not dropped with the hourly
ones, so a deep read past the wire still finds them (about 200 KB a year per
heavy device, more as base64). Not caught: the hour of a `--copy` both sides
carry on in, and hours whose print never reached this store. See
[architecture/sync.md](architecture/sync.md#the-fleet-store-is-the-durable-record).

## Panel and frontends

- **[Overview](features/provider-overview.md) stays compact on every surface.**
  Waybar has no clickable tabs. Its Details tooltip stacks all breakdowns so
  users can inspect them without changing the purpose of Overview.
- **[Session launch](features/session-launch.md) leaves authentication to the CLI.**
  Omarchy's terminal helper supplies the window class. Using it directly keeps
  account selection and command permissions under the user's control.

- **One panel spec, resolved in core; frontends own chrome only.** Five toolkits
  each growing their own thresholds, labels and formatters drifted every time (the
  TUI's copies of `Tone::for_pace`, `for_trend`, labels and money formatter all
  had). See [architecture/panel-spec.md](architecture/panel-spec.md).
- **Source-grepping tests stand in for a compiler.** `SectionKind` is a Rust enum,
  a QML string and a TypeScript union; nothing else fails when a frontend never
  handles one.
- **A stale row says why, as a `status` section**, because a bare `stale` chip
  reads the same for a blip and a weeks-old expiry.
- **Waybar has no history screen and no remuda button**: its tooltip is the panel
  and a hover surface; left-click opens the TUI. See
  [features/spend-history.md](features/spend-history.md).
- **The GNOME extension is compiled TypeScript**, and `payload_in` refuses a
  source checkout rather than installing `.ts` the shell loads as an error. See
  [architecture/frontends.md](architecture/frontends.md).

## Snapshot and fetching

- **`cache_is_stale()` is the single fetch decision, and age is not the only
  input**: enabling a provider used to do nothing for ten minutes. See
  [architecture/snapshot.md](architecture/snapshot.md).
- **Rendering is not fetching.** A countdown rebuilt only on refetch showed
  "Resets in 6m" beside a dashboard saying 3.
- **`--json` asks the daemon** rather than fetching in the frontend's subprocess:
  the compositor's environment lacks `environment.d`, and a frontend's fetch wrote
  its missing-credential error into the shared snapshot.
- **The instant is the payload's, never the process's**: the TUI once said
  "updated just now" over a ten-minute-old snapshot.

## Cost and history

- **Costs are read from transcripts, ccusage is the cross-check.** Token counts
  must equal ccusage's. See [architecture/cost.md](architecture/cost.md).
- **Unpriced tokens buy one out-of-window price refetch**, recorded so a model
  upstream never carries cannot force a download every fetch.
- **History is a second screen**, not a panel section: a year of bars does not
  belong above the limit gauges.
- **A past month is rated at its own prices, but the archive carries only prices a
  vendor moved**, merged field by field; filled-in missing fields keep today's
  value. See [features/spend-history.md](features/spend-history.md).
- **Hourly buckets roll up to days after 35 days, at midday UTC.** An hourly year
  is a megabyte rewritten per fetch; midnight would shift west-of-UTC readers a
  day.

### 0010 Stream transcripts on the refresh thread

An offline Linux daemon reading a single 214 MiB rollout peaked around
217 MiB of anonymous memory. Across a full refresh, glibc retained tens of
MiB of free space after the live heap had fallen below 1 MiB. Different
worker completion orders spread that free space across more arenas.

Read one line at a time, joining compressed frames below the line reader.
Run the scan on the existing refresh thread while provider requests run in
parallel. This keeps the scheduled scan on one thread without a global queue
or allocator settings. Keep the existing date and mtime filter. A persistent
offset cache would also need to track replacement, compression, copied
requests, resumed counters and attribution changes. Rebuilding the window
keeps those decisions local to one read and was faster than the old scan in
the [daemon benchmark](architecture/cost.md#measuring-daemon-memory-on-linux).

## Distribution

- **The binary is `tokengauge`, the legacy `tokengauge-waybar` name is kept** for
  0.22.x updaters that only know the old name. See
  [architecture/distribution.md](architecture/distribution.md).
- **The updater is selvedge, shared with TailGauge**: both projects had the same
  1,500 lines and fixed the same bug twice. Gaps are fixed there, not worked
  around here. `inferfolio::plans` holds the ALL PLANS arithmetic and the Team seat
  rule so remuda's page cannot print different figures.
- **macOS keeps XDG paths**, so installer, binaries and docs name one place on
  every Unix. The `.app` does not self-update (it would break the seal).
- **Windows installs into one directory**, `%LOCALAPPDATA%\TokenGauge\bin`, and an
  MSI install upgrades through `msiexec`: a stray binary elsewhere is how a July
  build survived twenty releases. The MSI is named `win64` so old updaters'
  substring match cannot pick it.
- **Packages are made from the release archive** (0005 below).
- **No upstream-polling timer in the product**: a monthly omarchy check shipped in
  0.17.0 and was removed in the same branch; it stays the `upstream-check` skill.

### 0005 Packages are made from the release archive

**Decision.** The `.deb`, the `.rpm` and `tokengauge-bin` repackage the per-arch
`linux-<arch>` archive: its binaries, its built payloads and its unit, installed
under `/usr`. The Omarchy widget is left out, and a packaged binary is never
replaced by `--update`. The source `tokengauge` PKGBUILD ships beside them, built
once in CI to prove it.

**Why.** The archive is what `--update` installs, so a package cannot carry
different bytes. TailGauge made the same call (its decision 0007). Omarchy reads
third-party plugins from the user's config and nowhere else, and a package must
not write into a home.

**Rejected.**
- *Build each package from source in its distribution*: a toolchain per
  distribution in CI, and packages whose bytes differ from the archive's.
- *A static musl binary, as TailGauge ships*: TailGauge needed it because its
  native build asked for glibc 2.38. TokenGauge's `cross` build already runs on
  Debian 12 and Ubuntu 22.04, and musl's allocator is slow on the transcript
  parsing the daemon does all day.
- *Install the schema XML into `/usr/share/glib-2.0/schemas` and let the
  distribution compile it*: the shell reads an extension's own `schemas/` first
  and fails when it holds no compiled blob.

### 0006 Spend is attributed from what remuda recorded

**Decision.** Each billed request carries the login that spent it, as an
account digest, from what remuda writes into its store: its attribution
ledger (`.attribution.jsonl`) and its proxy's request log
(`.proxy-requests.jsonl`). Both formats, and the rule for reading the ledger,
are `inferfolio::usage`, shared with the writer. The rule, in order:

1. a request remuda's proxy logged takes the login the log names;
2. a Codex request takes the seat its rollout names (`creator_user_id` and
   `creator_account_id` in `session_meta`, which remuda files a login under as
   `<user>__<account>`);
3. a Claude request whose session a `remuda run` claimed takes that run's
   login;
4. anything else takes the login the ledger says the CLI's files held when it
   was billed;
5. before the ledger's first line, nobody's.

A proxied request that Claude Code's transcript also holds (same message id
and request id) adds no tokens; one no transcript holds is an event of its own
(`source: proxy`). Buckets carry `l` (the login), `s` (sessions begun in the
bucket) and `src`, each left out when empty, so the wire format and
`SCHEMA_VERSION` stay as they were and an older peer keeps the totals.

**Why.** The usage page remuda draws wants spend per login, and the only
process that knows which login a request spent is the one that installed it.
Nothing is inferred backwards from the switch log: it cannot see `remuda run`
sessions beside the live login, nor a login changed outside remuda.

**Rejected.**
- *Attributing the past from remuda's switch log*: wrong for every run session
  and every outside change, and indistinguishable from right once written.
- *A login per bucket from the device's live credential at read time*: a read
  covers a month, across switches.
- *The account id itself in the record*: the record syncs between machines, and
  no account id reaches anything written; the 16-hex digest is enough to match
  remuda's sidecars.

### 0007 One translation table, in core, keyed by the English

Five frontends in three languages each had a route to translation: KDE catalogues,
GNOME gettext, Rust crates. Taking them would mean one set of files per toolkit and
the same sentence translated up to five times. So `i18n.rs` holds the only table,
keyed by the English sentence, and `--json` hands it to the frontends that cannot call
it. English needs no table, and a missing entry reads in English rather than breaking.
What it costs: no plural rules beyond one key per form, and GNOME's preferences and
Plasma's configuration dialog stay English because they are built before any snapshot
is read. French is reviewed by hand, so more languages are added when someone can
review them, not machine-translated in bulk.
