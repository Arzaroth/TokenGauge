# DEC-20261218-25b72a A daemon fetches and pushes, frontends read

**Kind** ADR

**Status** active

**Who** The maintainer.

**When** 2026-05-26

**What** `tokengauge --daemon` runs as a long-lived user service: it fetches every `refresh_secs`, writes the snapshot, runs threshold notifications, and answers and pushes to clients over a socket beside the snapshot. SIGRTMIN+8 forces an immediate fetch. A client can subscribe with `--client-tail`; the shipped Waybar snippet instead runs `--waybar` every 60 seconds and on signal 8, which the daemon answers from its snapshot. The systemd user unit starts the daemon with the graphical session.

**Why** One long-lived fetcher serves every client from one snapshot. `--client-tail` was designed for a Waybar `exec` with no interval, removing 60s polling entirely, and SIGRTMIN+8 keeps existing `pkill -RTMIN+8 waybar` paths working.

**Where** `crates/tokengauge-waybar/src/daemon.rs#run_daemon` `crates/tokengauge-waybar/src/daemon.rs#daemon_fetch_loop` `crates/tokengauge-waybar/src/daemon.rs#socket_path` `crates/tokengauge-waybar/src/daemon.rs#run_client_tail` `scripts/tokengauge-daemon.service`

**Tests** `crates/tokengauge-waybar/src/daemon.rs#socket_subscribe_returns_update_then_receives_broadcasts` `crates/tokengauge-waybar/src/daemon.rs#the_fetch_wait_wakes_early_once_the_snapshot_goes_stale` prove the push and the schedule.

**Evidence** Introduced in b147dba (2026-05-26) "Daemon mode + push-based waybar tail client", whose message lists the socket, the signal and the removal of 60s polling. The unit's explicit PATH followed a CHANGELOG fix for a daemon that could not find a helper binary. See [operations](../operations.md).

**Revisit** If the platform's service manager cannot run a user daemon.

**Alternatives** Each Waybar invocation fetching on its own interval, which the daemon replaced.

**Consequences** A built binary run with no flags or `--json` talks to the installed daemon, so development needs a `--config` whose `cache_file` lives elsewhere.
