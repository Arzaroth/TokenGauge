# DEC-0106 Show self-hosted usage and offer a Local launcher

**Kind** Rule

**Status** active

**Who** The maintainer asked for a clearer Local row and a run button. Codex chose a monthly token total and the Omarchy helper.

**When** 2026-12-16

**What** Show recorded self-hosted tokens for the month or an explicit empty state. Preserve stale status. On Linux, resolve Local through `omarchy-agent --inline --agent local` when available. Honor a configured launcher on every platform and an empty command to disable it.

**Why** A self-hosted model has no plan percentage. The token total tells the user what Local tracks. The Omarchy helper already knows which model to open in Pi.

**Where** `crates/tokengauge-core/src/launch.rs` `crates/tokengauge-core/src/panel.rs` `crates/tokengauge-core/src/i18n.rs` `gnome/tokengauge@arzaroth.github.io/prefs.ts`

**Tests** `crates/tokengauge-waybar/tests/e2e.rs` `tests/gnome/extension.test.mjs` `tests/qml/views/omarchy.qml` `tests/qml/views/plasma.qml`

**Evidence** The [launcher contract](../features/session-launch.md) describes the command selection and the [Local guide](../features/local-usage.md) identifies the transcript sources.

**Revisit** When another platform offers a default local model launcher or Omarchy changes its interface.
