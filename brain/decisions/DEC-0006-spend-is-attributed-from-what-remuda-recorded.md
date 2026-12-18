# DEC-0006 Spend is attributed from what remuda recorded

**Kind** ADR

**Status** active

**Who** The maintainer adopted it on the login attribution branch. remuda, whose records it reads, is also the maintainer's project. The commit is co-authored by Claude.

**When** 2026-11-01

**What** Each billed request carries the login that spent it, as an account digest, from what remuda writes into its store: its attribution ledger (`.attribution.jsonl`) and its proxy's request log (`.proxy-requests.jsonl`). Both formats, and the rule for reading the ledger, are `inferfolio::usage`, shared with the writer. In order: a request remuda's proxy logged takes the login the log names; a Codex request takes the seat its rollout names (`creator_user_id` and `creator_account_id` in `session_meta`, which remuda files as `<user>__<account>`); a Claude request whose session a `remuda run` claimed takes that run's login; anything else takes the login the ledger says the CLI's files held when it was billed; before the ledger's first line, nobody's. A proxied request that Claude Code's transcript also holds (same message id and request id) adds no tokens; one no transcript holds is an event of its own (`source: proxy`). Buckets carry `l` (the login), `s` (sessions begun in the bucket) and `src`, each left out when empty, so the wire format and `SCHEMA_VERSION` stay as they were and an older peer keeps the totals.

**Why** The usage page remuda draws wants spend per login, and the only process that knows which login a request spent is the one that installed it. Nothing is inferred backwards from the switch log: it cannot see `remuda run` sessions beside the live login, nor a login changed outside remuda.

**Where** `crates/tokengauge-core/src/cost/remuda.rs#attribute` `crates/tokengauge-core/src/cost/remuda.rs#merge_requests` `crates/tokengauge-core/src/sync/contribution.rs#Bucket` `crates/tokengauge-core/src/sync/contribution.rs#SCHEMA_VERSION`

**Tests** `crates/tokengauge-core/src/cost/remuda.rs` proves proxy and transcript merging, ledger order and that a run session beats the live login. `crates/tokengauge-core/src/sync/fleet.rs#each_login_keeps_its_own_buckets_through_the_roll_up` proves logins survive the roll-up.

**Evidence** Entry 0006 of the retired register, added in 27d5d03 (2026-11-01). It supersedes the "per-credential cost" rejection in DEC-0003. See [cost](../architecture/cost.md) and [spend history](../features/spend-history.md).

**Revisit** When remuda changes its ledger or proxy log format, or a CLI starts recording the login itself.

**Alternatives** Attributing the past from remuda's switch log is wrong for every run session and every outside change, and indistinguishable from right once written. A login per bucket from the device's live credential at read time fails because a read covers a month, across switches. The account id itself in the record fails because the record syncs between machines and no account id reaches anything written; the 16-hex digest is enough to match remuda's sidecars.

**Consequences** Spend is split by login from the ledger's first line onward. Older peers keep the totals but not the split.
