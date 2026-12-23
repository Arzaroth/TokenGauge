# DEC-20261223-ff96c7 Mistral's allowances are read with an API key only

**Kind** Rule

**Status** active

**Who** The maintainer asked for Mistral support. The endpoint, the key order and the window mapping are agent defaults.

**When** 2026-12-23

**What** Mistral's row comes from the beta `GET /v1/billing/budget`, asked with an API key in `x-api-key`. The key is `MISTRAL_API_KEY`, then Vibe's saved one, then opencode's or pi's. Vibe's allowance fills the 5-hour, weekly and monthly gauges and the API allowance is an extra window. An allowance of zero draws nothing. Vibe's browser sign-in and the console's cookies are not read.

**Why** It is the only documented route to the included allowances that an ordinary key can ask. The console's own requests need browser cookies. A zero budget at 0% would draw as an allowance with everything left.

**Where** `crates/tokengauge-core/src/mistral.rs#fetch` `crates/tokengauge-core/src/mistral.rs#api_key` `crates/tokengauge-core/src/mistral.rs#to_payload`

**Tests** `crates/tokengauge-core/src/mistral.rs#vibe_fills_the_gauges_and_the_api_allowance_is_an_extra` `crates/tokengauge-core/src/mistral.rs#the_fullest_of_two_windows_of_one_name_is_drawn` `crates/tokengauge-core/src/mistral.rs#a_broken_or_empty_allowance_costs_only_itself` `crates/tokengauge-core/src/mistral.rs#vibes_env_file_gives_up_its_key`

**Evidence** [Mistral's Beta Billing reference](https://docs.mistral.ai/api/endpoint/beta/billing) for the fields. CodexBar's `MistralBudgetFetchStrategy.swift` for the header. On 2026-12-23 the route answered 401 to an invalid key and an unknown billing route 404. No answer to a valid key has been seen.

**Revisit** When the endpoint leaves beta, or if Vibe's browser sign-in proves to be accepted by it.
