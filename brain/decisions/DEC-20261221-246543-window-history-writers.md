# DEC-20261221-246543 Window history writers

**Kind** ADR

**Status** active

**Who** The maintainer requested dated plan history. The implementing agent chose the lock and error handling after reproducing lost updates.

**When** 2026-12-21

**What** Hold an exclusive lock beside the history during each read, update and replacement, including rebuilding the derived fleet view. Report a failed history update through the snapshot writer after saving the current quota snapshot. Load peers inside that lock. Sync rebuilds the view only after saving its store. On a failed history replacement, derive pace and opening from the last saved local history.

**Why** A second writer starting from an older copy can erase a plan change. Live readings may have no replay source. Reading peers before waiting can overwrite a newer view. Publishing peers before the store save leaves a window where a snapshot can restore the old set. A failed history save should leave quota display available without presenting an uncommitted refill as saved.

**Where** `crates/tokengauge-core/src/window_history.rs#lock_history` `crates/tokengauge-core/src/window_history.rs#record` `crates/tokengauge-core/src/window_history.rs#refresh_fleet_view` `crates/tokengauge-core/src/snapshot.rs#write_cache_full` `crates/tokengauge-core/src/window_history.rs#record_snapshot` `crates/tokengauge-core/src/window_history.rs#apply_saved_pace` `crates/tokengauge-core/src/sync/run.rs#refresh_scoped`

**Tests** `crates/tokengauge-core/src/window_history.rs#a_waiting_writer_reads_the_history_after_the_lock_is_released` `crates/tokengauge-core/src/window_history.rs#failed_history_replacement_leaves_the_saved_reading_intact` `crates/tokengauge-core/src/window_history.rs#a_snapshot_can_display_usage_while_reporting_a_history_failure` `crates/tokengauge-core/src/window_history.rs#a_waiting_snapshot_uses_the_peer_store_saved_during_its_wait` `crates/tokengauge-core/src/window_history.rs#a_failed_refill_uses_saved_pace_and_removes_the_existing_view` `crates/tokengauge-core/src/window_history.rs#only_a_matching_saved_account_supplies_a_refill_opening_on_failure` `crates/tokengauge-core/tests/fleet_sync.rs#a_peers_limit_windows_reach_the_fleet_view_and_only_ours_reach_the_folder`

**Evidence** On 47142625 a competing writer completed before the first writer released the lock, and the snapshot writer returned success when history was unreadable. On 7f7e0e7a a waiting snapshot lost a peer plan and a failed store save published unsaved peers. Injecting a history replacement failure after extracting the writer also exposed an unsaved refill opening.

**Revisit** If storage moves to a transactional store or callers need separate outcomes for each state file.

**Alternatives** Atomic rename alone prevents partial files but permits stale replacements. Locking the history file itself would tie the lock to a file that gets replaced. The fleet store lock can cover slow network operations and is already held during sync.

**Consequences** Writers that use this protocol wait for one another. Older writers do not take the lock. A new snapshot can coexist with older history after an error. A caller that ignores the result can miss that failure.
