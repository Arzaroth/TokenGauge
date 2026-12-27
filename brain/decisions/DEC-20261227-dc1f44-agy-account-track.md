# DEC-20261227-dc1f44 Agy account track

**Kind** Rule

**Status** active

**Who** The maintainer reported the discrepancy with agy. Codex chose to use the account track recorded by the CLI.

**When** 2026-12-27

**What** Send `X-Aicode-Account-Track: consumer` for both Cloud Code calls when the selected live or stored sign-in says `auth_method` is `consumer`. Leave the header absent for older and other logins.

**Why** Without the track, a Starter login received a generic model list with full balances and no project. With it, the same login received its project, exhausted Gemini week and reset.

**Where** `crates/tokengauge-core/src/antigravity.rs#post` `crates/tokengauge-core/src/antigravity.rs#usage_for`

**Tests** `crates/tokengauge-core/src/antigravity.rs#a_consumer_gets_the_exhausted_weekly_quota_on_its_own_project` `crates/tokengauge-core/src/antigravity.rs#other_logins_do_not_claim_the_consumer_track`

**Evidence** agy 1.6.4 sent this header to a loopback service with a synthetic consumer login. Repeating the quota requests with the header reproduced the week and reset in `agy usage --json` on 2026-12-27.

**Revisit** Check the track when agy changes its login format or sends a different account type.
