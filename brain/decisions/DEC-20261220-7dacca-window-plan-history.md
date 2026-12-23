# DEC-20261220-7dacca Window plan history

**Kind** Rule

**Status** active

**Who** The maintainer requested plan-aware Value history. The implementing agent chose the representation and fallback rules.

**When** 2026-12-20

**What** Keep the refill marker when a trail closes. Compare original readings and openings before merging groups. Separate scheduled windows from refills. For different refill openings require overlapping readings. Import a refill plan only from the first retained reading onward. Keep the first and last timed observations of each successive Codex or Claude plan label and weight on a window. Retain intermediate timestamps for late evidence. Import dated local evidence only for matching account windows. Exclude carried readings because the current seat weight can differ from the fetch-time weight.

**Why** The last sample before a drop only bounds the refill time. Merging or assigning evidence in this gap can put two plans on the same week. A quota percentage can buy a different amount after an upgrade. Current credentials cannot identify the plan in effect last week.

**Where** `crates/tokengauge-core/src/window_history.rs#same_instance` `crates/tokengauge-core/src/credentials.rs#fetch_provider` `crates/tokengauge-core/src/payload.rs#CredentialInfo` `crates/tokengauge-core/src/window_history.rs#record` `crates/tokengauge-core/src/window_history.rs#backfill` `crates/tokengauge-core/src/window_history.rs#add_plans`

**Tests** `crates/tokengauge-core/src/window_history.rs#original_refill_openings_still_match_after_an_earlier_peer_joins` `crates/tokengauge-core/src/window_history.rs#a_corrected_deadline_cannot_turn_a_refill_into_a_scheduled_window` `crates/tokengauge-core/src/window_history.rs#nominal_reset_drift_never_absorbs_a_refill_in_any_peer_order` `crates/tokengauge-core/src/window_history.rs#refill_backfills_start_at_the_first_confirmed_reading` `crates/tokengauge-core/src/credentials.rs#an_inactive_credential_is_carried_until_it_is_due` `crates/tokengauge-core/src/window_history.rs#nearby_closed_refills_stay_separate_despite_reset_jitter` `crates/tokengauge-core/src/window_history.rs#fleet_plans_preserve_interleaved_readings_in_either_order` `crates/tokengauge-core/src/window_history.rs#plans_follow_fresh_readings_and_resets` `crates/tokengauge-core/src/window_history.rs#backfill_matches_account_and_window_once` `crates/tokengauge-core/src/sync/fleet.rs` `crates/tokengauge-core/tests/fleet_sync.rs`

**Evidence** On 2026-12-21 the implementing agent reproduced lost refill identity after a deadline correction and split observations after merging an earlier opening on 47142625. On 2026-12-21 the implementing agent reproduced order-dependent fleet merges and ambiguous imports on 3d61afd and chose conservative matching. The implementing agent refined the storage and carry rules on 2026-12-21 after reproducing the loss of interleaved readings and the stale pairing in PR #132. Maintainer request on 2026-12-20 to distinguish usage before and after a Codex upgrade and backfill the observed change.

**Revisit** When more providers expose stable plan labels independent of their sign-in method.
