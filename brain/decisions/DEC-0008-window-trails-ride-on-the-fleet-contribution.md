# DEC-0008 Window trails ride on the fleet contribution

**Kind** ADR

**Status** active

**Who** The maintainer adopted it on the fleet window trails branch. The commit is co-authored by Claude.

**When** 2026-11-05

**What** Each contribution carries its device's open trails and the windows it closed within the wire retention (`windows`), filed by account digest with the store name left out. The fleet store keeps each peer's as it last published them, and folds them with the local window history into a fleet view beside it (`tokengauge-window-fleet.json`): samples of one instance merge, the later refill wins, a drop between two machines' samples is a refill neither saw, a later instance replaces an older trail, and a closed window is filed once per instance. A machine publishes its own history only, never the view.

**Why** A window's figure is the same on every machine, but when it was watched is not: a machine that was off for days has a trail with a hole in it, and its burn and remuda's drain chart were measured across the hole. Another machine watched it fill. Keeping the fleet's apart from the history is what the token buckets already do: a peer's data lives in its slice, a key change drops the slices, and nothing seen under one key can reach another.

**Where** `crates/tokengauge-core/src/sync/contribution.rs#Contribution` `crates/tokengauge-core/src/window_history.rs#SharedWindows` `crates/tokengauge-core/src/window_history.rs#WindowHistory.fold` `crates/tokengauge-core/src/window_history.rs#refresh_fleet_view` `crates/tokengauge-core/src/window_history.rs#fleet_view_path` `crates/tokengauge-core/src/sync/fleet.rs#FleetStore.peer_windows`

**Tests** `crates/tokengauge-core/tests/fleet_sync.rs#a_peers_limit_windows_reach_the_fleet_view_and_only_ours_reach_the_folder` `crates/tokengauge-core/src/window_history.rs#the_fleets_samples_shape_the_burn_and_stay_out_of_this_machines_history` prove the view and that a machine publishes only its own history.

**Evidence** Entry 0008 of the retired register, added in cfde61b (2026-11-05). See [window history](../features/window-history.md).

**Revisit** When something draws past windows, or trails outgrow a few kilobytes per device.

**Alternatives** A trail object per device beside the contribution is a second object per machine to list, seal and drop, for data that is a few kilobytes. Folding at receipt only fails because an unchanged object is not read again, so a fold another writer raced away would stay lost until the peer next published. Folding into the history file gives one file for every reader, but a machine would then publish what it took in, and a key change could not tell the old fleet's samples from its own to forget them. Trails by store name fail because each machine names its logins its own way, and a name says nothing about which account it holds today. Summing or averaging figures across machines fails because they are one figure seen twice, not two to add. Past windows can be added when something draws them.

**Consequences** `burn`, the history file and the fleet view are part of DEC-0003's snapshot contract; remuda reads the view when it is there, pinned by `window_history::tests::the_keys_remuda_reads_are_spelled_as_decision_0003_says`. The file is written with the snapshot and does not bump the revision.
