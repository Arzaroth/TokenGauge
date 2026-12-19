# DEC-0010 Stream transcripts on the refresh thread

**Kind** Rule

**Status** active

**Who** The maintainer merged it in #114 after measuring the daemon's memory.

**When** 2026-12-15

**What** Read transcripts one line at a time, joining compressed frames below the line reader. Run the scan on the existing refresh thread while provider requests run in parallel. Keep the existing date and mtime filter, and rebuild the window on each read rather than keeping a persistent offset cache.

**Why** An offline Linux daemon reading a single 214 MiB rollout peaked around 217 MiB of anonymous memory. Across a full refresh, glibc retained tens of MiB of free space after the live heap had fallen below 1 MiB, and different worker completion orders spread that free space across more arenas. One scan thread avoids a global queue or allocator settings.

**Where** `crates/tokengauge-core/src/cost/jsonl.rs#read` `crates/tokengauge-core/src/cost/claude_code.rs#read_events` `crates/tokengauge-core/src/cost/codex_cli.rs#read_events` `crates/tokengauge-core/src/cost/grok_cli.rs#read_events` `crates/tokengauge-core/src/cost/kimi_cli.rs#read_events` `crates/tokengauge-core/src/fetch.rs#fetch_all_providers`

**Tests** `crates/tokengauge-core/tests/transcript_memory.rs` bounds peak memory for a large transcript with one call on Linux. `crates/tokengauge-core/src/cost/codex_cli.rs#frames_can_split_a_character_and_the_last_record_needs_no_newline` proves the frame join. `crates/tokengauge-core/tests/cost_fixture.rs#a_late_read_error_cannot_upgrade_a_call_or_move_its_session_start` proves partial reads are rejected. `scripts/bench-daemon-memory.py` is an advisory benchmark, not a gate.

**Evidence** Entry 0010 of the retired register, added in 2ca8520 on the daemon memory branch (#114, 2026-12-15). Commits 5c81470, 6877cbb and 3a46514 carry the change. See [measuring daemon memory](../architecture/cost.md#measuring-daemon-memory-on-linux).

**Revisit** If a transcript format makes line streaming impossible, or a read window grows enough that an offset cache pays for its bookkeeping.

**Alternatives** A global scan queue or allocator settings were not needed once the scan ran on one thread. A persistent offset cache would also need to track replacement, compression, copied requests, resumed counters and attribution changes.

**Consequences** Rebuilding the window keeps those decisions local to one read, and was faster than the old scan in the daemon benchmark.
