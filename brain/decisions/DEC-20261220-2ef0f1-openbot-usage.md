# DEC-20261220-2ef0f1 Import ephemeral OpenBot Codex usage through a private export

**Kind** ADR

**Status** active

**Who** The maintainer requested optional background accounting without double counting, cross-account exposure or sharing the database. Codex selected the export format, account guard and freshness interval.

**When** 2026-12-20

**What** Require an explicit single-default-account assertion and refuse named Codex accounts. Export only known ephemeral Codex sessions from OpenBot 0.92.0 using a read-only query and atomic file replacement. Import only the file named by TOKENGAUGE_OPENBOT_USAGE. Use stable session and record digests, the original timestamp and separate token rates. Leave login unknown and use standard aggregate pricing. Flag missing, malformed or over-15-minute-old exports as incomplete. Keep valid stale events. Exclude background tokens only from the transcript comparison because ccusage cannot see them.

**Why** Regular and routine sessions already have Codex transcripts. Background sessions can lack them. Usage records lack account identity, so a remuda login on the collector would be a guess. Three missed five-minute exports warrant an incomplete read.

**Where** `scripts/export-openbot.py#records` `crates/tokengauge-core/src/cost/openbot.rs#read` `crates/tokengauge-core/src/cost/mod.rs#read_checked` `crates/tokengauge-core/src/fetch.rs#worst_token_drift` `brain/impact.json`

**Tests** `crates/tokengauge-core/src/fetch.rs#background_usage_stays_out_of_transcript_drift`, `crates/tokengauge-core/src/cost/openbot.rs#only_ephemeral_codex_calls_supplement_rollouts` and `crates/tokengauge-core/src/cost/openbot.rs#incomplete_exports_cannot_replace_fleet_history`

**Evidence** The maintainer compared a device row and OpenBot usage. See [OpenBot observers](https://github.com/openbot-hub/openbot/blob/v0.92.0/src/backend/agent/usage-collection.ts#L178-L208) and [ephemeral threads](https://github.com/openbot-hub/openbot/blob/v0.92.0/src/backend/agent/profile-generation.ts#L265-L275).

**Revisit** Check session persistence, account attribution and the allowlist when upgrading OpenBot.

**Alternatives** Reading the database in the collector would expose conversations. Importing all Codex records would duplicate transcript usage.

**Consequences** Run an exporter beside OpenBot and share only its private output directory. Operators must verify the ownership of historical usage, including any removed accounts.
