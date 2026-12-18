# DEC-0007 Window history is kept beside the snapshot

**Kind** ADR

**Status** active

**Who** The maintainer adopted it on the window history branch.

**When** 2026-11-02

**What** TokenGauge records how full each window has been since it opened, one trail per provider, credential and window, in `tokengauge-window-history.json` beside the snapshot, and puts each window's recent `burn` in the snapshot. The pace projects at that burn. remuda reads both, under DEC-0003's snapshot contract.

**Why** A pace drawn from one snapshot can only assume a window filled evenly, so a morning's burst reads as a run-out the afternoon never brings. TokenGauge fetches every window, active and stored, and owns the figures; recording them where they are fetched gives every frontend the better projection through the panel spec, with no frontend change.

**Where** `crates/tokengauge-core/src/window_history.rs#history_path` `crates/tokengauge-core/src/window_history.rs#WindowHistory` `crates/tokengauge-core/src/payload.rs#Burn` `crates/tokengauge-core/src/pace.rs#UsagePace.for_window`

**Tests** `crates/tokengauge-core/src/window_history.rs#a_burst_then_a_quiet_spell_reads_as_quiet` `crates/tokengauge-core/src/window_history.rs#with_no_history_the_burn_is_the_average_since_the_window_opened` `crates/tokengauge-core/src/window_history.rs#the_keys_remuda_reads_are_spelled_as_decision_0003_says` `crates/tokengauge-core/src/snapshot.rs#the_writer_sets_the_burn_on_the_payloads_it_was_given` prove the burn, its fallback, the keys remuda reads and the snapshot field.

**Evidence** Entry 0007 of the retired register, added in fa98bb8 (2026-11-02). The number was later reused by "One translation table, in core, keyed by the English", which received a dated record. See [window history](../features/window-history.md).

**Revisit** When a frontend draws past windows, or remuda stops reading the snapshot.

**Alternatives** remuda recording it: `remuda serve` reads the snapshot every few seconds and could keep the history, but only remuda's page would gain, and the badge on every TokenGauge frontend would go on extrapolating the average. The trail inside the snapshot: every frontend reads the snapshot on a short cycle, and a week of samples per window is weight none of them draws. A history kept across resets: the burn needs the current instance only.

**Consequences** The history file and `burn` join the snapshot contract remuda reads. A reset starts a new trail.
