# DEC-20261225-48295b Every agy login remuda stores is read, and the live one is agy's own

**Kind** Rule

**Status** active

**Who** The user asked for stored `agy` logins to be read the way Claude's are. Claude chose the order of the stores and that a live token of another account never stands in for a lapsed login.

**When** 2026-12-25

**What** Antigravity has a `StoreReader`, so each login under `<store>/antigravity/` is asked for its own usage with its own token. The live login is matched by refresh token, then access token, then the Google address in lower case. The refresh token is read for that comparison only and is never sent; this replaces the clause of DEC-20261222-c255d4 that it is never read. The first login found in the order `agy` reads its stores is the live one, and a unified store whose marker file is missing comes last, after the older stores, because `agy` ignores it. When it has lapsed, a live token from a later store is used only if it does not name another account. Figures of an account other than the one matched, after a switch during the fetch, are dropped.

**Why** remuda keeps several `agy` logins and compares them by TokenGauge's figures. The earlier rule took any live token from any store, which was safe with one account. With two it could report one account's usage while `agy` was signed in to the other, and remuda would switch on the wrong figures.

**Where** `crates/tokengauge-core/src/antigravity.rs#stores` `crates/tokengauge-core/src/antigravity.rs#chosen` `crates/tokengauge-core/src/antigravity.rs#live_login` `crates/tokengauge-core/src/antigravity.rs#fetch_stored` `crates/tokengauge-core/src/antigravity.rs#check_stored` `crates/tokengauge-core/src/credentials.rs#fetch_provider` `crates/tokengauge-core/src/providers.rs#PROVIDER_META`

**Tests** `crates/tokengauge-core/src/credentials.rs#figures_of_a_login_switched_to_meanwhile_are_not_filed_under_the_old_name` `crates/tokengauge-core/src/antigravity.rs#another_accounts_live_token_never_stands_in_for_a_lapsed_login` `crates/tokengauge-core/src/antigravity.rs#a_store_agy_trusts_is_read_before_one_it_ignores` `crates/tokengauge-core/src/antigravity.rs#the_live_login_is_found_in_the_store_after_its_token_was_renewed` `crates/tokengauge-core/src/antigravity.rs#a_stored_login_is_asked_with_its_own_token` `crates/tokengauge-core/src/antigravity.rs#a_lapsed_stored_login_is_not_asked_and_keeps_its_plan` `crates/tokengauge-waybar/tests/e2e.rs#each_stored_antigravity_login_answers_under_its_own_name`

**Evidence** Observed with agy 1.6.2 and synthetic logins: it ignores a unified keyring item or file whose `-session` marker is missing. The stored shape and address are remuda 0.54.0's. The usage requests were checked against a local mock, not with a real Google account. See [credentials](../architecture/credentials.md).

**Revisit** If agy changes where it keeps its login or which store it reads first, or remuda files Antigravity logins under another identity.
