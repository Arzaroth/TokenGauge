# DEC-20261222-c255d4 agy renews its own token when TokenGauge finds it lapsed

**Kind** Rule

**Status** active

**Who** The maintainer approved running `agy usage` as an exception to the rule against refreshing credentials. Claude proposed it and chose the 20 second limit, the 15 minute wait and the order of the stores.

**When** 2026-12-22

**What** A fetch that finds agy's access token lapsed in every store runs `agy usage`, then reads the stores again. TokenGauge never sends the refresh token (it is read to match a stored login, [DEC-20261225-48295b](DEC-20261225-48295b-stored-agy-logins-are-read.md)), calls the token endpoint or writes the store. A renewal that leaves the token lapsed is not tried again for 15 minutes in that process, counted from the failure. The output of agy is discarded, so a server it leaves running cannot hold up the fetch. No other provider's CLI is run to renew a login.

**Why** The access token lasts an hour and only agy renews it, so the figures were stale for anyone who did not keep agy open, and the message read as a daily sign-in although the login was good.

**Where** `crates/tokengauge-core/src/antigravity.rs#renewed_login` `crates/tokengauge-core/src/antigravity.rs#run_agy_usage` `crates/tokengauge-core/src/antigravity.rs#chosen` `crates/tokengauge-core/src/fetch.rs#wait_with_timeout` `crates/tokengauge-core/src/providers.rs#antigravity_auth`

**Tests** `crates/tokengauge-core/src/antigravity.rs#a_lapsed_login_is_renewed_and_a_failed_renewal_waits` `crates/tokengauge-core/src/antigravity.rs#a_live_token_is_found_behind_a_lapsed_or_unreadable_store` `crates/tokengauge-waybar/tests/e2e.rs#a_lapsed_antigravity_login_runs_agy_usage_once`

**Evidence** Observed with agy 1.6.2 on 2026-12-23: `agy usage` took 4 seconds, moved the expiry an hour ahead in both the keyring and the file, and left no process behind. With no login and with a revoked refresh token it exited 1 and opened no browser. See [credentials](../architecture/credentials.md).

**Revisit** If `agy usage` starts to prompt, opens a browser or stops renewing the token.
