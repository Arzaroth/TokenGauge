# DEC-20261221-246543 Window history writers

**Kind** ADR

**Status** active

**Who** The maintainer requested dated plan history. The implementing agent chose the lock and error handling after reproducing lost updates.

**When** 2026-12-21

**What** Hold an exclusive lock beside the history during each read, update and replacement, including rebuilding the derived fleet view. Report a failed history update through the snapshot writer after saving the current quota snapshot. Build the view only from committed history.

**Why** A second writer starting from an older copy can erase a plan change. Live readings may have no replay source. A failed history save should leave quota display available without presenting uncommitted observations as saved.

**Where** `crates/tokengauge-core/src/window_history.rs#lock_history` `crates/tokengauge-core/src/window_history.rs#record` `crates/tokengauge-core/src/window_history.rs#refresh_fleet_view` `crates/tokengauge-core/src/snapshot.rs#write_cache_full`

**Tests** `crates/tokengauge-core/src/window_history.rs#a_waiting_writer_reads_the_history_after_the_lock_is_released` `crates/tokengauge-core/src/window_history.rs#failed_history_replacement_leaves_the_saved_reading_intact` `crates/tokengauge-core/src/window_history.rs#a_snapshot_can_display_usage_while_reporting_a_history_failure`

**Evidence** On 47142625 a competing writer completed before the first writer released the lock, and the snapshot writer returned success when history was unreadable.

**Revisit** If storage moves to a transactional store or callers need separate outcomes for each state file.

**Alternatives** Atomic rename alone prevents partial files but permits stale replacements. Locking the history file itself would tie the lock to a file that gets replaced. The fleet store lock can cover slow network operations and is already held during sync.

**Consequences** Writers that use this protocol wait for one another. Older writers do not take the lock. A new snapshot can coexist with older history after an error. A caller that ignores the result can miss that failure.
