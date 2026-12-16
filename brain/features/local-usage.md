# Local usage

[Fleet sync](fleet-sync.md) includes Local usage by default. To keep it on
this machine, set `local = false` under `[sync.providers]` first. A setup
bundle carries this setting to machines that join with it.

Enable `local = true` under `[providers]` with native or automatic
[cost tracking](cost-tracking.md). Local groups self-hosted sessions by the
runtime ID in Pi, Codex and OpenCode transcripts. A familiar cloud model
name can also identify a self-hosted model, so the runtime decides whether
to count API charges. Ollama cloud routes stay out of Local.

The [readers](../architecture/cost.md) count tokens and preserve the first
call of a resumed session. An unreadable source marks the Local row stale.
The first fetch after enabling Local adds older sessions to
[history](spend-history.md). The chart measures tokens.

Overview and the bar tooltip show the monthly token count. Overview reports
an empty state when there are no records. The [session launcher](session-launch.md)
can open Pi with the Omarchy local model.

The panel retains sync warnings and marks devices with partial coverage.
Auto skips a provider's ccusage fallback when that aggregate could count
the same self-hosted calls again.

## Sources

- [`crates/tokengauge-core/src/cost/local.rs`](../../crates/tokengauge-core/src/cost/local.rs), [`crates/tokengauge-core/src/cost/codex_cli.rs`](../../crates/tokengauge-core/src/cost/codex_cli.rs)
- [`crates/tokengauge-core/src/fetch.rs`](../../crates/tokengauge-core/src/fetch.rs), [`crates/tokengauge-core/src/statefiles.rs`](../../crates/tokengauge-core/src/statefiles.rs)
- [`crates/tokengauge-core/src/sync/bundle.rs`](../../crates/tokengauge-core/src/sync/bundle.rs), [`crates/tokengauge-core/src/panel.rs`](../../crates/tokengauge-core/src/panel.rs)
