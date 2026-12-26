# DEC-20261226-c8ec9e Planned resets

**Kind** ADR

**Status** active

**Who** The maintainer requested advance pacing for announced resets in both projects. The implementing agent chose the private store file, one-hour grace period and confirmation rule.

**When** 2026-12-26

**What** Read Remuda's private `.planned-resets.json` array from the configured credential store. Match provider and optional login. Add optional plannedResets entries with at and created in Unix milliseconds and optional minutes to each matching snapshot payload. Apply the earliest earlier deadline to the render copy after checking real expiry, preserving the actual opening. Check for changes and due plans on the daemon freshness path, including a deadline crossed during a successful fetch. Use the provider's deadline and surface a doctor diagnostic if the plan file fails validation. Recheck inactive logins at ordinary refresh cadence until a matching opening at or after the expected time or one hour past it.

**Why** A shorter remaining period changes the pace marker and projected consumption. A prediction must never erase usage, create a historical refill or bypass an upstream hold.

**Where** `crates/tokengauge-core/src/lib.rs#planned` `crates/tokengauge-core/src/planned.rs#Forecast.apply` `crates/tokengauge-core/src/credentials.rs#plan_file` `crates/tokengauge-core/src/credentials.rs#fetch_provider` `crates/tokengauge-core/src/payload.rs#PlannedReset` `crates/tokengauge-core/src/snapshot.rs#cache_is_stale` `crates/tokengauge-core/src/snapshot.rs#write_cache_full` `crates/tokengauge-core/src/rows.rs#provider_to_row` `crates/tokengauge-core/src/panel.rs#overview` `crates/tokengauge-core/src/i18n.rs` `crates/tokengauge-waybar/src/daemon.rs#early_wake_armed` `crates/tokengauge-tui/src/ui.rs#render_overview` `brain/impact.json`

**Tests** `crates/tokengauge-core/src/planned.rs#planned_resets_change_the_forecast_only` `crates/tokengauge-core/src/planned.rs#planned_reset_expiry_never_clears_usage` `crates/tokengauge-core/src/credentials.rs#a_planned_reset_rechecks_an_inactive_login` `crates/tokengauge-core/src/credentials.rs#doctor_reports_invalid_plans_without_disclosing_their_contents` `crates/tokengauge-waybar/src/daemon.rs#a_plan_due_during_fetch_arms_early_wake_only_for_the_new_snapshot` `crates/tokengauge-tui/src/ui.rs#overview_keeps_a_pending_reset_visible_at_eighty_columns`

**Evidence** The maintainer's successive Codex reset example and Remuda's writer decision DEC-20261226-017c90.

**Revisit** When providers expose a reliable forward schedule or observed reset IDs.

**Alternatives** Replacing the provider deadline before recording history would manufacture a rollover. A separate setting in each frontend could leave the six projections inconsistent.

**Consequences** Existing snapshots and older readers continue to work. A shared login name follows the name in the local store. No scheduled quota is available to spend until real usage changes.
