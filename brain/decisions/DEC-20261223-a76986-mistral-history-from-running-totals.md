# DEC-20261223-a76986 Mistral history comes from Vibe's running totals

**Kind** Rule

**Status** active

**Who** The maintainer asked for Mistral's spend and token history and to research the log format online. The method is an agent default.

**When** 2026-12-23

**What** `vibe_cli.rs` reads the dated running totals (`tokenUsage`) Vibe keeps in a session's generations, journal and `meta.json`. Each increase is spread evenly over the replies made between two totals, and a reply's time is its key. Sessions from before Vibe 2.25 count once, at their end time. `contextUsage` and Vibe's own `session_cost` are not used. A model neither of its names ties to Mistral is left out, whoever's it is. A session that cannot be read or parsed is a gap, so the fleet store merges instead of replacing what it had counted.

**Why** Vibe's journal rotates, so adding up its per-call records loses older turns, and dating a session's whole total at its end moves a resumed session's past days to today. The totals never lose a call. While another session is a gap, a merge can count redistributed shares twice; the next complete read replaces them. Replies keep their time in `chunks/` after rotation, so a turn keeps its day and its key.

**Where** `crates/tokengauge-core/src/cost/vibe_cli.rs#read_events` `crates/tokengauge-core/src/cost/vibe_cli.rs#roots`

**Tests** `crates/tokengauge-core/src/cost/vibe_cli.rs#rotated_turns_are_spread_over_their_replies_and_the_total_is_exact` `crates/tokengauge-core/src/cost/vibe_cli.rs#a_turn_keeps_its_key_when_the_journal_rotates` `crates/tokengauge-core/src/cost/vibe_cli.rs#an_older_session_and_its_agents_count_once_each_at_their_end` `crates/tokengauge-core/src/cost/vibe_cli.rs#a_model_is_named_by_whichever_name_says_whose_it_is` `crates/tokengauge-core/src/cost/vibe_cli.rs#a_session_that_cannot_be_read_is_a_gap_and_an_empty_one_is_not`

**Evidence** On 2026-12-23 Vibe 3.2.9 was run against a local model server that reported known counts: a new session, one resumed four times and a 2.24.3 session imported from [session-migrate's corpus](https://github.com/xhluca/session-migrate). The export matched them, 19,190 tokens and $0.027360, and the import started from zero. [CodeBurn's notes](https://github.com/getagentseal/codeburn/blob/main/docs/providers/mistral-vibe.md) describe the same layout. Sessions of Vibe 2.25 to 3.1, subagents and forks were not run.

**Revisit** When Vibe logs each call's tokens for good, or if a fork proves to start from its parent's total.
