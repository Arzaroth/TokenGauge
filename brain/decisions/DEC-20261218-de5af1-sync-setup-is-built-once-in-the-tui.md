# DEC-20261218-de5af1 Sync setup is built once, in the TUI

**Kind** Rule

**Status** active

**Who** The maintainer, with the fleet sync feature. The commit is co-authored by Claude.

**When** 2026-08-25

**What** Fleet sync setup lives in the TUI's sync screen and the CLI, not in a settings pane per desktop frontend.

**Why** Five implementations of a secret input are five chances to log one.

**Where** `crates/tokengauge-tui/src/sync_view.rs#SyncView` `crates/tokengauge-tui/src/app.rs#App.open_sync` `crates/tokengauge-core/src/launch.rs#tui_sync_command` `crates/tokengauge-waybar/src/sync_cli.rs#SyncCommand`

**Tests** `crates/tokengauge-tui/src/sync_view.rs` holds unit tests for the screen. No automated check proves that no frontend grows its own sync pane.

**Evidence** Bullet under "Other sync decisions" in the retired register, present since f2c66d7 (2026-08-25). See [fleet sync](../features/fleet-sync.md).

**Revisit** If a desktop frontend gains a shared, audited secret input.
