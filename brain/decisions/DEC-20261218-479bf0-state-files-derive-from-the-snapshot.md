# DEC-20261218-479bf0 Every state file is derived from the snapshot's location

**Kind** Rule

**Status** active

**Who** The maintainer, in #41.

**When** 2026-09-16

**What** The daemon socket, refresh sentinel, revision file, selected provider, notify state, price table and fleet store all live beside `cache_file`, so moving the snapshot moves all of them. The snapshot lives under `XDG_STATE_HOME`.

**Why** The snapshot is state, not cache: it holds the only record of past days' tokens and costs. Deriving every other file from its parent is how a developer runs a freshly built binary beside an installed daemon without the two fighting over one snapshot, and how the end-to-end tests get an isolated machine at all.

**Where** `crates/tokengauge-core/src/statefiles.rs#state_dir` `crates/tokengauge-core/src/statefiles.rs#default_cache_file` `crates/tokengauge-core/src/statefiles.rs#revision_path` `crates/tokengauge-core/src/statefiles.rs#refresh_sentinel_path` `crates/tokengauge-core/src/statefiles.rs#waybar_state_path`

**Tests** `crates/tokengauge-core/tests/state_files.rs` proves every state file is a sibling of the snapshot and moves with it.

**Evidence** The test file's documentation states the rule and the reason. It arrived in a5900cb (#41, 2026-09-16). AGENTS.md asks for a scratch cache and config in daemon tests. See [the snapshot](../architecture/snapshot.md).

**Revisit** If a state file must be shared between two snapshots.
