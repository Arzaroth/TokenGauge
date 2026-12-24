# DEC-20261224-61269c Claude's Retry-After is waited out, and each reset kind names its grant

**Kind** Rule

**Status** active

**Who** The user reported the 429s and approved waiting out `Retry-After` and publishing the grant ids. Claude proposed the one-hour cap, holding by account, and keeping the waits in a file of their own after review found the ways a wait kept on the cached figures was lost.

**When** 2026-12-24

**What** When Claude's usage endpoint answers 429 with a `Retry-After`, that account is not asked again before the time it gives, an hour at most, by any refresh, a manual one included. A login that is expired, signed out or without a plan says so, wait or not. A `Retry-After` that is absent, zero, past or unreadable holds nothing, and neither does a login whose account is unknown (an environment token). Each entry of `bankedResets.kinds` names in `grantId` the grant a spend of that kind should send.

**Why** Asking a throttled endpoint every refresh spends requests on answers known in advance. The hold follows the account digest because a switch moves a login between the live slot and the store. The waits sit in `tokengauge-holds.json`, not in the snapshot: an account can be refused before it has figures, an expired login replaces the figures it had, and a login with no store has no digest on its payload, where adding one would share its windows with the fleet. The cap keeps one odd header from freezing the figures for a day. The grant id lets remuda spend a reset without a usage request of its own, which failed on the same 429s.

**Where** `crates/tokengauge-core/src/provider.rs#RateLimited` `crates/tokengauge-core/src/holds.rs#Holds` `crates/tokengauge-core/src/credentials.rs#fetch_provider` `crates/tokengauge-core/src/claude.rs#banked_resets` `crates/tokengauge-core/src/payload.rs#BankedKind`

**Tests** `crates/tokengauge-core/src/provider.rs#a_429_is_waited_out_as_long_as_it_asks_and_an_hour_at_most` `crates/tokengauge-core/src/credentials.rs#an_account_told_to_wait_is_not_asked_before_its_time` `crates/tokengauge-core/src/credentials.rs#a_login_that_cannot_be_used_says_so_and_keeps_its_wait` `crates/tokengauge-core/src/credentials.rs#with_no_store_the_wait_is_the_signed_in_accounts` `crates/tokengauge-core/src/holds.rs#a_wait_ends_on_time_and_never_outlasts_the_cap` `crates/tokengauge-core/src/claude.rs#a_kind_names_the_grant_a_spend_should_send`

**Evidence** remuda's log on 2026-12-24: four resets failed on `usage endpoint answered 429` between 01:40 and 01:45. No `Retry-After` value from the endpoint was captured, so its usual length is unknown.

**Revisit** If the endpoint's `Retry-After` turns out to be missing or wrong, or another provider needs the same hold.
