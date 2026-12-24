# DEC-20261223-ff96c7 Mistral's allowances are read with a key or Vibe's sign-in

**Kind** Rule

**Status** active

**Who** The maintainer asked for Mistral's session and weekly usage, as Claude and Codex have it, and questioned leaving out Vibe's browser sign-in. The endpoint, the key order and the window mapping are agent defaults.

**When** 2026-12-23

**What** Mistral's row comes from the beta `GET /v1/billing/budget`, asked with an API key in `x-api-key` or with the ID token of Vibe's browser sign-in and the organization stored beside it. The order is `MISTRAL_API_KEY`, Vibe's saved key, a live Vibe sign-in, then opencode's or pi's key. The sign-in lapses with its ID token, 15 minutes after Vibe renewed it. A lapsed one is reported and never refreshed. Vibe's allowance fills the 5-hour, weekly and monthly gauges and the API allowance is an extra window. An allowance the plan does not include draws nothing, and a plan with neither is reported as no plan, so older figures are not kept. The console's cookies are not read.

**Why** It is the only documented route to the included allowances that an ordinary key can ask, and Vibe asks it with either login. Browser sign-in is Vibe's default, so a key alone would miss most Vibe users. Its refresh token rotates, so spending it here would sign Vibe out. The console's own requests need browser cookies. A zero budget at 0% would draw as an allowance with everything left.

**Where** `crates/tokengauge-core/src/mistral.rs#fetch` `crates/tokengauge-core/src/mistral.rs#credential` `crates/tokengauge-core/src/mistral/vibe.rs#login` `crates/tokengauge-core/src/mistral.rs#to_payload`

**Tests** `crates/tokengauge-core/src/mistral.rs#vibe_fills_the_gauges_and_the_api_allowance_is_an_extra` `crates/tokengauge-core/src/mistral.rs#the_fullest_of_two_windows_of_one_name_is_drawn` `crates/tokengauge-core/src/mistral.rs#a_broken_or_empty_allowance_costs_only_itself` `crates/tokengauge-core/src/mistral.rs#included_decides_once_the_amount_is_gone` `crates/tokengauge-core/src/mistral.rs#a_plan_without_either_allowance_is_told_from_an_unreadable_answer` `crates/tokengauge-core/src/mistral.rs#a_free_plan_draws_its_month_alone` `crates/tokengauge-core/src/mistral.rs#a_lapsed_sign_in_yields_to_a_saved_key` `crates/tokengauge-core/src/mistral/vibe.rs#vibes_env_file_gives_up_its_key` `crates/tokengauge-core/src/mistral/vibe.rs#the_newest_browser_sign_in_for_mistral_is_taken` `crates/tokengauge-core/src/mistral/vibe.rs#a_sign_in_names_its_organization` `crates/tokengauge-core/src/mistral/vibe.rs#a_sealed_bundle_opens_with_its_own_key_only`

**Evidence** [Mistral's Beta Billing reference](https://docs.mistral.ai/api/endpoint/beta/billing) for the fields. CodexBar's `MistralBudgetFetchStrategy.swift` for the key header. Vibe's source at commit 41cad90 for the token storage and the end of `initial_budget`: `vibe/app_server/_billing.py`, `vibe/setup/auth/_oidc_credentials.py`, `vibe/setup/auth/_oidc_key.py`. On 2026-12-23 the route answered 401 to an invalid key and an unknown billing route 404. The same day a free account's browser sign-in (Vibe 3.2.9, Linux keyring) answered 200 with the ID token and the organization header, and 401 with the access token or without the header. No answer to a valid key has been seen, nor a plan with 5-hour or weekly windows.

**Revisit** When the endpoint leaves beta, or if Vibe moves its token bundle.
