# Several plans per provider

One person can hold several plans at one vendor (a work Ultra and a personal
Pro). With [remuda](https://github.com/Arzaroth/remuda) keeping the logins,
TokenGauge shows every one of their limits, the active one first, and adds them
up by plan multiplier. The mechanism and the remuda contracts are
[../architecture/credentials.md](../architecture/credentials.md); the decision is
[0003 in ../decisions.md](../decisions.md#0003-credentials-under-a-provider).

## What the panel shows

- The provider stays one tab. Its panel gets one `limits` group per credential,
  titled with the store name, remuda's label, the plan and the markers (`active`,
  `not in total`), active first. The bar keeps showing the plan the CLI is signed
  into.
- An expired or unverified credential is a `Rows` group with one line saying
  which and why, not a provider error. So is a Claude credential with no plan
  (`no_plan`): remuda files a lapsed account with no `subscriptionType` and
  the `default_claude_ai` tier, labelled "Claude Free" and left out of the
  total. A live login still saying a plan Claude Code recorded (it never
  lowers one) is caught by the usage endpoint's 403
  `oauth_not_allowed_for_organization`, an error with no stale figures.
- A credential that reports credit figures and no window is a `Rows` group
  with the rows the COST section would draw for it, its balance and its key
  cap (`cost_rows`): DeepSeek, an OpenRouter key on an account with no
  purchased credit, or one whose cap is zero. An OpenRouter account with
  purchased credit, or a key with a cap above zero, has a window and draws
  its meters, its balance showing only in COST, for the active credential. A
  credential reporting neither, such as an uncapped OpenRouter key whose
  balance could not be asked, reads "Limits · none reported".
- **ALL PLANS** (the `plans` section, `Meters`): one meter per window label at
  least two weighted credentials report, valued `"<used>% of <capacity>%"` in
  units of the largest plan, filled to the pooled fraction
  `Σ used × weight ÷ Σ weight`, tinted by it, badge `estimate`. An Ultra and a
  Pro both spent read `110% of 110%`; Ultra at 50% beside Max at 100% reads
  `100% of 150%` (pooled 67%). Meters pool by window label, so a login missing
  a window (Ultra has no 5-hour session) leaves that meter rather than lending
  it another window's figure. Its reset is the earliest among them; the tooltip
  lists each credential's own figure and reset. A window that reset since its
  payload was written counts as empty, not spent, so a credential that is not
  asked again cannot hold the pool up (`rows::expire_elapsed`,
  [../architecture/snapshot.md](../architecture/snapshot.md#how-a-change-reaches-a-frontend)).
- Bar icon hover: the active group's windows, then the combined figures, then
  today's spend.
- Session cost and threshold notifications follow the active credential only.

## Plan weights

Nominal multipliers the plans are sold with, so the combined figure is an
estimate. A plan with no known weight stays out of the total and is marked
`not in total`, never guessed at 1x. The figures are `inferfolio::catalog`'s,
dated and sourced there, so remuda weighs a plan the same way; each provider
here only names the plan its wire or credentials report by the catalog's id.

| Provider | Base | Weights |
| --- | --- | --- |
| Claude (`claude.rs`) | Pro | Pro 1; Max (`_5x` tier) 5, Ultra (`_20x` tier) 10 (`inferfolio::plans::max_plan`: the `20x` was Ultra's 5-hour session, the week is 10x), another `Nx` tier N; Team standard 1.25, premium 6.25 (`inferfolio::plans::team_seat`): a `userRateLimitTier` naming an `Nx` is premium, else `oauthAccount.seatTier` when it is `team_premium` / `team_standard`, else the token. Enterprise none |
| Codex (`codex.rs`, wire `plan_type`) | Plus | `plus` 1, `prolite` (Pro 100) 10, `pro` (Pro 200) 20, `promax` (Pro 500) 50, `team` (Business) 1, `self_serve_business_prolite` 10, since OpenAI doubled the Pro tiers and Business Premium on 2026-10-29. `business` (Enterprise), free, Go, EDU none |
| GLM (`glm.rs`) | weekly credits / 1000 | Lite 10, Pro 60, Max 140 |
| Cursor (`cursor.rs`) | Pro | Pro 1, Pro+ 3, Ultra 20; team seats none |
| Kimi (`kimi.rs`, `membership.level`) | Plus | Plus 1, Pro 2, Max 5, Ultra 10; legacy `GOODS_VERSION_V1` none |
| Grok (`grok.rs`, `subscription_tier_display`) | price per $10 | SuperGrok Lite 1, SuperGrok 3, SuperGrok Plus 10, SuperGrok Heavy 30. X tiers and Free have no weight. A bare `Plus` stays unweighted because the display name alone cannot identify SuperGrok Plus. |
| opencode Go | | none (the tier is not on the wire) |
| Antigravity (`antigravity.rs`, `loadCodeAssist` tier id) | Pro | `g1-pro-tier` 1, `g1-ultra-lite-tier` (Ultra 5x) 5, `g1-ultra-tier` (Ultra 20x) 20, since the I/O 2026 split on 2026-05-19; free none. Both Ultra plans send the name `Google AI Ultra`, so the id alone tells them apart. No remuda store yet, so the weight has no second credential to add up with |

The arithmetic (units of the largest plan, half-even rounding, pooled fill,
split-bar widths) and the Team seat rule are `inferfolio::plans`, shared with
remuda's page.

## `[panel]` options

From `config.toml`, `tokengauge --set-panel KEY=VALUE`, or the settings pane of
Plasma, GNOME, Omarchy and the tray (waybar and the TUI use the file):

- `active_credential_only` (default `false`) - when `true` and one credential is
  marked active, hide every other group that is not stale, expired or
  unverified. When there is an ALL PLANS section, a group stays as well if any
  window it reports is missing from the meters, since that figure would show
  nowhere else. A group with
  no plan (a free account) is hidden even though it was not asked: it has no
  figures and nothing to fix. With no active credential, every group shows. The
  ALL PLANS meters are unchanged by the option and pool hidden credentials too.
  Once a group is hidden, a title says so. ALL PLANS adds how many credentials
  feed its meters, shown or hidden ("ALL PLANS · 5 credentials"). With no ALL
  PLANS section, the active group says how many groups are shown out of all of
  them ("1 of 2 shown"). A title one credential reports twice (two scoped
  windows with one name) is never pooled for that credential. The rule and its
  tests live in [GUIDE.md](../../GUIDE.md), under the `[panel]` options.
- `plans_total = "weighted" | "absolute"` - absolute counts every asked credential
  100% and needs no weight (five plans read `409% of 500%`).
- `split_bars = true` - one segment per credential under each ALL PLANS meter,
  each as wide as its share (a tenth at least) and filled to its own usage.

A value that does not parse reads as its default.

## Cadence and freshness

The live login is asked every refresh; an inactive credential every
`inactive_refresh_secs` (1800) or when a window resets, and as often as the live
login while its 5-hour window is past 10%, since that is another machine
spending from it. Adding a credential or
`remuda use` refreshes the panel immediately (the snapshot goes stale on a store
change). `--doctor` checks every stored credential offline.

## Sources

- [`crates/tokengauge-core/src/credentials.rs`](../../crates/tokengauge-core/src/credentials.rs), [`crates/tokengauge-core/src/rows.rs`](../../crates/tokengauge-core/src/rows.rs)
- [`crates/tokengauge-core/src/panel.rs`](../../crates/tokengauge-core/src/panel.rs) (the `plans` section, `Section.group`, `segments`, `tests::the_combined_header_weighs_each_plan_by_its_multiplier`)
- `crates/tokengauge-core/src/{claude,codex,glm,cursor,kimi,grok,antigravity}.rs` (`plan_weight` / plan tables)
- [`crates/tokengauge-core/src/config.rs`](../../crates/tokengauge-core/src/config.rs) (`PanelConfig`, `CredentialsConfig`)
