mod daemon;
mod doctor;
mod export;
mod render;
mod snapshot;
mod sync_cli;
mod table;

use daemon::*;
use doctor::*;
use render::*;
use snapshot::*;

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use anyhow::Result;
use clap::Parser;
use selvedge::update;
use tokengauge_core::now_ms;
use tokengauge_core::project::TOKENGAUGE;
use tokengauge_core::{
    TokenGaugeConfig, WaybarState, cache_is_stale, config_set_oauth_provider, config_set_primary,
    ensure_cache_dir, load_config, panel_open_wants_fetch, payload_to_rows_with_costs,
    read_waybar_state, refresh_in_progress, refresh_sentinel_path, signal_daemon_reload,
    waybar_state_path, write_default_config, write_waybar_state,
};

#[derive(Parser, Debug)]
// The package is still named for the Waybar module it grew out of, and clap
// takes its name from that unless told otherwise - so `--version` and every
// usage line would print the old binary name.
#[command(
    name = "tokengauge",
    version,
    about = "TokenGauge: usage, limits and costs for AI coding assistants"
)]
pub struct Args {
    #[arg(long, env = "TOKENGAUGE_CONFIG")]
    config: Option<PathBuf>,
    /// Rotate the provider shown in the waybar text and exit (no JSON output).
    #[arg(long, value_enum)]
    rotate: Option<RotateDir>,
    /// Wipe the cache file and exit. Next render will re-fetch usage and
    /// ccusage. Pair with a waybar signal so the bar repolls immediately.
    #[arg(long)]
    refresh: bool,
    /// A panel was opened: refresh when the snapshot is more than five minutes
    /// old, otherwise do nothing.
    #[arg(long)]
    panel_opened: bool,
    /// Internal: run the actual fetch in a detached worker spawned by --refresh.
    /// Not for direct use.
    #[arg(long, hide = true)]
    internal_refresh_worker: bool,
    /// Open the selected provider's dashboard or status page in the browser,
    /// or the page `remuda serve` is serving, optionally on its add-account
    /// sheet.
    #[arg(long, value_enum)]
    open: Option<OpenTarget>,
    /// Start a session for a provider, defaulting to the bar selection.
    #[arg(long, num_args=0..=1, default_missing_value="")]
    launch: Option<String>,
    /// Print a diagnostic checklist (deps, config, cache, providers, waybar wiring).
    #[arg(long)]
    doctor: bool,
    /// Run as a long-lived daemon serving state over a Unix socket. The waybar
    /// custom module should use --client-tail to subscribe (push-based) instead
    /// of polling on an interval.
    #[arg(long)]
    daemon: bool,
    /// Experimental: connect to the daemon socket, subscribe, and stream JSON
    /// updates to stdout (one line per change). Most waybar versions don't
    /// pick up streaming exec output - use the standard polling config instead.
    #[arg(long, hide = true)]
    client_tail: bool,
    /// Handle a waybar on-click event by launching the terminal TUI. Override
    /// the launcher with `[waybar] tui_command`.
    #[arg(long)]
    click: bool,
    /// Emit the full snapshot as one JSON object (rows, errors, enabled,
    /// primary, theme, window) for non-waybar frontends such as the KDE
    /// Plasma applet.
    #[arg(long)]
    json: bool,
    /// Print one waybar payload: what a waybar `custom/tokengauge` module
    /// runs. With no flag at all, tokengauge prints a table for a terminal.
    #[arg(long)]
    waybar: bool,
    /// Started as `tokengauge-waybar`, the name configs from before 0.23 run,
    /// where no flag still means the waybar payload.
    #[arg(skip)]
    waybar_alias: bool,
    /// Block until the snapshot on disk changes, then exit 0. Lets a frontend
    /// whose toolkit cannot watch a file long-poll (`--wait-change && --json`)
    /// instead of re-reading on a timer.
    #[arg(long)]
    wait_change: bool,
    /// Give up waiting after this many seconds and exit 0 anyway, so a caller
    /// that long-polls still re-reads on a slow schedule when nothing writes.
    #[arg(long, value_name = "SECS", default_value_t = 300)]
    wait_timeout: u64,
    /// Enable/disable an OAuth provider in the config, then reload the daemon.
    /// Format: `--set-provider claude=true`.
    #[arg(long, value_name = "NAME=BOOL")]
    set_provider: Option<String>,
    /// Pin the bar to a provider, or `highest` to clear the pin, then reload
    /// the daemon. e.g. `--set-primary claude` or `--set-primary highest`.
    #[arg(long, value_name = "NAME")]
    set_primary: Option<String>,
    /// Set one `[panel]` option, then reload the daemon:
    /// `active_credential_only=true|false`, `plans_total=weighted|absolute`, `language=auto|en|fr`,
    /// `split_bars=true|false`.
    #[arg(long, value_name = "KEY=VALUE")]
    set_panel: Option<String>,
    /// Download the latest matching release from GitHub and replace the
    /// installed binaries. Used by the GUI "Update" button too.
    #[arg(long)]
    update: bool,
    /// Query GitHub for the latest release, cache the result, and print it as
    /// JSON. Does not install anything.
    #[arg(long)]
    check_update: bool,
    /// Install a desktop frontend from the release this binary belongs to:
    /// `plasma`, `gnome`, `omarchy`, or `all`. Use it after switching desktops;
    /// `--update` already refreshes whichever are present.
    #[arg(long, value_name = "NAME")]
    install_frontend: Option<String>,
    /// Start a sync fleet: generate this machine's key and print it. Copy it to
    /// every other machine with `--sync-join`.
    #[arg(long)]
    sync_init: bool,
    /// Join the fleet a `--sync-init` key belongs to. Prefer `--sync-join -`,
    /// which reads the key from stdin: an argument lands in shell history and
    /// in `/proc/<pid>/cmdline`, and possession of the key is the only
    /// authentication there is. Stdin can also hold what `--sync-export`
    /// printed, which sets up the transport and its S3 keys too.
    #[arg(long, value_name = "KEY")]
    sync_join: Option<String>,
    /// Print everything another machine needs to join this fleet on its own,
    /// as JSON: the key, the `[sync]` transport and the S3 keys, never this
    /// device's id or label. Pipe it to `tokengauge --sync-join -` there.
    #[arg(long)]
    sync_export: bool,
    /// Store the S3 keys the bucket transport signs with, in a private file
    /// beside the fleet key: `--sync-s3-credentials -`, then the access key id
    /// and the secret access key on stdin, one per line.
    #[arg(long, value_name = "-")]
    sync_s3_credentials: Option<String>,
    /// Replace an existing fleet key. Every machine has to be re-keyed
    /// together: devices holding the old key stop being readable.
    #[arg(long)]
    sync_force: bool,
    /// Print what the last sync cycle did. Add `--json` for the raw object.
    #[arg(long)]
    sync_status: bool,
    /// Write a probe object, read it back and remove it, to check the transport
    /// and the key before trusting the figures.
    #[arg(long)]
    sync_test: bool,
    /// Drop a device from the fleet by label or id: deletes its object and
    /// forgets its buckets.
    #[arg(long, value_name = "DEVICE")]
    sync_forget: Option<String>,
    /// Fold a retired device's history into this machine's, then drop it from
    /// the fleet: the same machine before a reinstall gave it a new id. By
    /// label, hostname or id (or its first six digits or more); the id when the
    /// old entry shares the hostname.
    #[arg(
        long,
        value_name = "DEVICE",
        conflicts_with_all = ["sync_init", "sync_join", "sync_export", "sync_s3_credentials", "sync_status", "sync_test", "sync_forget", "sync_setup"]
    )]
    sync_adopt: Option<String>,
    /// Open the TUI on its sync screen, in a terminal.
    #[arg(long)]
    sync_setup: bool,
    /// Write the history store to stdout: one row per day, provider and model.
    /// `csv` when given no value, or `json`.
    #[arg(long, value_enum, value_name = "FORMAT", num_args = 0..=1, default_missing_value = "csv")]
    export: Option<ExportFormat>,
    /// Write the history store as remuda's usage page reads it: one JSON
    /// document, a row per day, provider, model, login and source, each rate
    /// priced.
    #[arg(long)]
    usage_json: bool,
    /// With `--usage-json`: a row per hour the store kept instead of per
    /// day, each saying when it ran, so spend splits where a quota window
    /// reset. Past hourly retention a row is a whole UTC day.
    #[arg(long)]
    by_hour: bool,
    /// Oldest day `--export` or `--usage-json` includes, as `YYYY-MM-DD`.
    /// Defaults to everything the store still holds.
    #[arg(long, value_name = "DATE")]
    since: Option<String>,
    /// Re-read every transcript still on disk into the history store. This runs
    /// once by itself, before the first fetch; the flag forces it again, which
    /// is what to reach for after restoring a machine's transcripts from a
    /// backup.
    #[arg(long)]
    backfill: bool,
}

#[derive(clap::ValueEnum, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum ExportFormat {
    #[default]
    Csv,
    Json,
}

#[derive(clap::ValueEnum, Clone, Copy, Debug)]
enum OpenTarget {
    Dashboard,
    Status,
    Remuda,
    RemudaAdd,
}

#[derive(clap::ValueEnum, Clone, Copy, Debug)]
enum RotateDir {
    Next,
    Prev,
}

/// What one invocation does.
///
/// The flags are mutually exclusive, and clap cannot say so across this many of
/// them. Resolving them here rather than in a chain of early returns makes the
/// precedence a list you can read, and turns a combination nobody meant into an
/// error: `--set-provider x=true --json` used to emit the JSON and drop the
/// toggle on the floor, because `--json` happened to be tested first.
///
/// `--json` is a *modifier* on `--sync-status`, not an action, which is why the
/// sync commands are resolved before it.
enum Action {
    Doctor,
    Sync(sync_cli::SyncCommand),
    InternalRefreshWorker,
    Daemon,
    ClientTail,
    Click,
    WaitChange,
    Json,
    SetProvider(String),
    SetPrimary(String),
    SetPanel(String),
    CheckUpdate,
    InstallFrontend(String),
    Export(ExportFormat),
    UsageJson,
    Backfill,
    Update,
    Refresh,
    PanelOpened,
    Rotate(RotateDir),
    Open(OpenTarget),
    Launch(String),
    /// `--waybar`: emit one waybar payload and exit.
    Bar,
    /// No action flag: the table for a terminal.
    Table,
}

impl Action {
    fn from_args(args: &Args) -> Result<Self> {
        // (what was asked for, how the user spelled it). Order is precedence,
        // and every entry is named so a second one can be reported rather than
        // silently losing to whichever came first.
        let mut asked: Vec<(&str, Action)> = Vec::new();
        macro_rules! add {
            ($flag:expr, $action:expr) => {
                asked.push(($flag, $action))
            };
        }

        if args.doctor {
            add!("--doctor", Action::Doctor);
        }
        let syncing = sync_cli::from_args(args);
        let has_sync = syncing.is_some();
        if let Some(command) = syncing {
            add!("--sync-*", Action::Sync(command));
        }
        if args.internal_refresh_worker {
            add!("--internal-refresh-worker", Action::InternalRefreshWorker);
        }
        if args.daemon {
            add!("--daemon", Action::Daemon);
        }
        if args.client_tail {
            add!("--client-tail", Action::ClientTail);
        }
        if args.click {
            add!("--click", Action::Click);
        }
        if args.wait_change {
            add!("--wait-change", Action::WaitChange);
        }
        // Only an action of its own when no sync command claimed it.
        if args.json && !has_sync {
            add!("--json", Action::Json);
        }
        if let Some(spec) = &args.set_provider {
            add!("--set-provider", Action::SetProvider(spec.clone()));
        }
        if let Some(name) = &args.set_primary {
            add!("--set-primary", Action::SetPrimary(name.clone()));
        }
        if let Some(spec) = &args.set_panel {
            add!("--set-panel", Action::SetPanel(spec.clone()));
        }
        if args.check_update {
            add!("--check-update", Action::CheckUpdate);
        }
        if let Some(spec) = &args.install_frontend {
            add!("--install-frontend", Action::InstallFrontend(spec.clone()));
        }
        if let Some(format) = args.export {
            add!("--export", Action::Export(format));
        }
        if args.waybar {
            add!("--waybar", Action::Bar);
        }
        if args.usage_json {
            add!("--usage-json", Action::UsageJson);
        }
        if args.backfill {
            add!("--backfill", Action::Backfill);
        }
        if args.update {
            add!("--update", Action::Update);
        }
        if args.refresh {
            add!("--refresh", Action::Refresh);
        }
        if args.panel_opened {
            add!("--panel-opened", Action::PanelOpened);
        }
        if let Some(dir) = args.rotate {
            add!("--rotate", Action::Rotate(dir));
        }
        if let Some(provider) = &args.launch {
            add!("--launch", Action::Launch(provider.clone()));
        }
        if let Some(target) = args.open {
            add!("--open", Action::Open(target));
        }

        if asked.len() > 1 {
            let flags: Vec<&str> = asked.iter().map(|(flag, _)| *flag).collect();
            anyhow::bail!(
                "{} each ask for a different thing; run them one at a time",
                flags.join(", ")
            );
        }
        // `--since` narrows the two exports and nothing else. Ignoring it in
        // silence is how someone runs `--since 2026-01-01 --json`, gets the
        // whole snapshot, and believes it was narrowed.
        if args.since.is_some() && args.export.is_none() && !args.usage_json {
            anyhow::bail!("--since only applies to --export and --usage-json");
        }
        if args.by_hour && !args.usage_json {
            anyhow::bail!("--by-hour only applies to --usage-json");
        }
        let default = if args.waybar_alias {
            Action::Bar
        } else {
            Action::Table
        };
        Ok(asked.pop().map(|(_, action)| action).unwrap_or(default))
    }
}

/// The daemon owns the sentinel while it is up, so ask it first and only fork
/// a worker when nothing answers.
fn request_refresh(config: &TokenGaugeConfig) {
    if try_send_command(config, &SocketCommand::Refresh).is_err() {
        handle_refresh_quick(config);
    }
}

fn main() -> Result<()> {
    let mut args = Args::parse();
    args.waybar_alias = std::env::args_os()
        .next()
        .and_then(|zero| {
            Path::new(&zero)
                .file_name()
                .map(|name| name == "tokengauge-waybar")
        })
        .unwrap_or(false);
    let config_path = args
        .config
        .clone()
        .unwrap_or_else(tokengauge_core::default_config_path);
    let action = Action::from_args(&args)?;

    // --doctor runs before any of the setup below. It reports on a machine
    // whose config may be missing or unparseable, and writing a default one as
    // a side effect of diagnosing it would hide the very fault being reported.
    if matches!(action, Action::Doctor) {
        std::process::exit(handle_doctor(&config_path));
    }

    if !config_path.exists() {
        write_default_config(&config_path)?;
    }

    let config = load_config(Some(config_path.clone()))?;
    tokengauge_core::install_theme(config.theme.resolve());
    ensure_cache_dir(&config.cache_file)?;
    tokengauge_core::ensure_revision(&config.cache_file);

    match action {
        Action::Doctor => unreachable!("handled before the config is touched"),
        Action::Sync(command) => sync_cli::run(command, &config, &config_path),
        Action::InternalRefreshWorker => {
            worker_do_refresh(&config);
            Ok(())
        }
        Action::Daemon => run_daemon(config, config_path),
        Action::ClientTail => run_client_tail(&config),
        Action::Click => {
            handle_click(&config);
            Ok(())
        }
        Action::WaitChange => {
            wait_for_change(&config, args.wait_timeout);
            Ok(())
        }
        Action::Json => emit_json(&config),
        Action::Launch(mut provider) => {
            if provider.is_empty() {
                let (rows, errors) = rows_from_cache(&config);
                let key = resolved_selection_key(&config, &rows, &errors).unwrap_or_default();
                let mut names = rows
                    .iter()
                    .map(|r| &r.provider)
                    .chain(errors.iter().map(|e| &e.provider));
                provider = names
                    .clone()
                    .find(|name| name.eq_ignore_ascii_case(&key))
                    .or_else(|| names.next())
                    .cloned()
                    .ok_or_else(|| anyhow::anyhow!("no selected provider"))?;
            }
            config.launch.start(&provider)
        }
        Action::SetProvider(spec) => handle_set_provider(&config_path, &spec),
        Action::SetPrimary(name) => handle_set_primary(&config, &config_path, &name),
        Action::SetPanel(spec) => handle_set_panel(&config, &config_path, &spec),
        Action::CheckUpdate => handle_check_update(&config),
        Action::InstallFrontend(spec) => handle_install_frontend(&spec),
        Action::Export(format) => export::run(&config, format, args.since.as_deref()),
        Action::UsageJson => export::usage(&config, args.since.as_deref(), args.by_hour),
        Action::Backfill => handle_backfill(&config),
        Action::Update => handle_update(&config),
        Action::Refresh => {
            request_refresh(&config);
            Ok(())
        }
        Action::PanelOpened => {
            // A snapshot already stale is fetched by the `--json` chained behind
            // this, or by the daemon's next check. A worker as well asks twice.
            if !refresh_in_progress(&refresh_sentinel_path(&config.cache_file))
                && panel_open_wants_fetch(&config)
                && !cache_is_stale(&config)
            {
                request_refresh(&config);
            }
            Ok(())
        }
        Action::Rotate(dir) => {
            let cmd = SocketCommand::Rotate {
                direction: match dir {
                    RotateDir::Next => "next".into(),
                    RotateDir::Prev => "prev".into(),
                },
            };
            if try_send_command(&config, &cmd).is_err() {
                handle_rotate(&config, dir)?;
            }
            Ok(())
        }
        // Open in *this* process, never via the daemon socket. waybar invokes
        // us with the full graphical session env (DISPLAY/WAYLAND_DISPLAY/
        // DBUS/BROWSER); the daemon is started from a stripped systemd env, so
        // a browser it spawns can't reach the running instance and silently
        // opens nothing. handle_open reads the cache directly - no daemon
        // needed to resolve the selected provider's URL.
        Action::Open(OpenTarget::Remuda) => open_remuda(),
        Action::Open(OpenTarget::RemudaAdd) => open_remuda_add(),
        Action::Open(target) => {
            handle_open(&config, target);
            Ok(())
        }
        Action::Bar => emit_bar(&config),
        Action::Table => emit_table(&config),
    }
}

/// One waybar payload on stdout. The daemon answers if it is up; otherwise this
/// process does the work itself, because a user who never installed the unit
/// still has to get a bar.
fn emit_bar(config: &TokenGaugeConfig) -> Result<()> {
    if let Ok(snapshot) = try_get_snapshot(config) {
        println!("{snapshot}");
        return Ok(());
    }

    if refresh_in_progress(&refresh_sentinel_path(&config.cache_file)) {
        let (rows, errors) = rows_from_cache(config);
        let output = render_output(config, &rows, &errors, true);
        println!("{}", serde_json::to_string(&output)?);
        return Ok(());
    }

    let (payloads, errors, costs) = match maybe_refresh(config) {
        Ok(triple) => triple,
        Err(error) => {
            let output = WaybarOutput {
                text: "\u{27c2}".into(),
                tooltip: format!("<tt>TokenGauge: {}</tt>", pango_escape(&error.to_string())),
                class: "tokengauge-error".into(),
            };
            println!("{}", serde_json::to_string(&output)?);
            return Ok(());
        }
    };

    let rows = payload_to_rows_with_costs(payloads, &costs);
    let output = render_output(config, &rows, &errors, false);
    println!("{}", serde_json::to_string(&output)?);
    Ok(())
}

/// The table plain `tokengauge` prints. A refresh another process is running
/// is not waited on: the cache it will replace is what there is.
fn emit_table(config: &TokenGaugeConfig) -> Result<()> {
    let (rows, errors) = if refresh_in_progress(&refresh_sentinel_path(&config.cache_file)) {
        rows_from_cache(config)
    } else {
        let (payloads, errors, costs) = maybe_refresh(config)?;
        (payload_to_rows_with_costs(payloads, &costs), errors)
    };
    let ink = tokengauge_core::term::Ink::new(tokengauge_core::term::styled());
    table::render(&rows, &errors, &ink, &mut std::io::stdout().lock())?;
    Ok(())
}

/// `--set-provider NAME=BOOL`: toggle an OAuth provider in the config, fetch
/// the new set if the cache cannot answer for it, then signal the daemon to
/// reload. Backs every settings pane.
///
/// The fetch belongs here, not in the daemon: frontends run
/// `--set-provider && --json` in one subprocess, and a `--json` that read the
/// cache before anything refetched would answer with no row for the provider
/// just switched on - the toggle would look like it failed until some later
/// poll. Fetching first also leaves the daemon a cache that already covers the
/// new set, so its reload re-renders instead of fetching the same thing again.
fn handle_set_provider(config_path: &Path, spec: &str) -> Result<()> {
    let (name, val) = spec
        .split_once('=')
        .ok_or_else(|| anyhow::anyhow!("expected NAME=BOOL, got '{spec}'"))?;
    let enabled: bool = val
        .trim()
        .parse()
        .map_err(|_| anyhow::anyhow!("invalid bool '{val}' (want true/false)"))?;
    config_set_oauth_provider(config_path, name.trim(), enabled)?;
    let updated = load_config(Some(config_path.to_path_buf()))?;
    if cache_is_stale(&updated) {
        refresh_inline(&updated);
    } else {
        // Switching one off leaves the snapshot a valid superset, so nothing
        // rewrites it - and a frontend that only watches would keep drawing the
        // provider until its fallback poll. Tell them the config moved.
        tokengauge_core::bump_revision(&updated.cache_file);
    }
    signal_daemon_reload();
    Ok(())
}

/// `--set-primary NAME|highest`: pin the bar to a provider (or clear the pin),
/// then signal the daemon to reload.
fn handle_set_primary(config: &TokenGaugeConfig, config_path: &Path, name: &str) -> Result<()> {
    let primary = match name.trim().to_lowercase().as_str() {
        "highest" | "none" | "" => None,
        other => Some(other.to_string()),
    };
    config_set_primary(config_path, primary.as_deref())?;
    // Nothing refetches for a pin, but every frontend renders it.
    tokengauge_core::bump_revision(&config.cache_file);
    reload_daemon_and_wait(config);
    Ok(())
}

/// `--set-panel KEY=VALUE`: change how the panel is drawn. Nothing refetches;
/// every frontend re-renders off the revision bump.
fn handle_set_panel(config: &TokenGaugeConfig, config_path: &Path, spec: &str) -> Result<()> {
    let (key, value) = spec
        .split_once('=')
        .ok_or_else(|| anyhow::anyhow!("expected KEY=VALUE, got '{spec}'"))?;
    tokengauge_core::config_set_panel(config_path, key.trim(), value.trim())?;
    tokengauge_core::bump_revision(&config.cache_file);
    reload_daemon_and_wait(config);
    Ok(())
}

/// Frontends run `--set-* && --json` in one subprocess, and while a daemon is
/// up it is the daemon that answers the `--json` - with the config it held
/// before the SIGHUP, unless its reload has landed. It moves the revision once
/// it has, so wait for that, briefly: a reload that refetches takes longer,
/// and its own write moves the revision the watchers are parked on anyway.
fn reload_daemon_and_wait(config: &TokenGaugeConfig) {
    let before = tokengauge_core::read_revision(&config.cache_file);
    signal_daemon_reload();
    if daemon::connect_socket(config).is_err() {
        return;
    }
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
    while std::time::Instant::now() < deadline
        && tokengauge_core::read_revision(&config.cache_file) == before
    {
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
}

/// selvedge takes the cached-status path as an argument, and TokenGauge's is
/// derived from the snapshot's parent like every other state file rather than
/// from the crate's own default. The GUIs read this file; they have to be
/// looking at the one written here.
fn update_cache(config: &TokenGaugeConfig) -> std::path::PathBuf {
    tokengauge_core::update_status_path(&config.cache_file)
}

/// `--check-update`: live GitHub check, cache result, print JSON status.
fn handle_check_update(config: &TokenGaugeConfig) -> Result<()> {
    let status = update::check(&TOKENGAUGE, &update_cache(config))?;
    println!("{}", serde_json::to_string(&status)?);
    Ok(())
}

/// `--update`: download the latest release and swap the installed binaries.
fn handle_update(config: &TokenGaugeConfig) -> Result<()> {
    let current = TOKENGAUGE.version;
    println!("Current version: {current}");
    println!("Checking for updates...");
    let applied = update::apply(&TOKENGAUGE, &update_cache(config))?;
    if !update::version_gt(&applied.version, current) {
        println!("Already up to date ({current}).");
        report_frontend_skew(current);
        return Ok(());
    }

    println!("Updated to {}.", applied.version);
    if restart_daemon() {
        println!("Restarted the daemon.");
    } else {
        println!("Restart to load it: {RESTART_HINT}");
    }
    report_frontends(&applied.frontends);
    Ok(())
}

/// The desktop frontends are QML and JavaScript installed outside the binary
/// directory, so an update that only swapped binaries used to leave them behind
/// - silently, since they report the binary's version rather than their own.
fn report_frontends(outcomes: &[update::FrontendOutcome]) {
    if outcomes.is_empty() {
        return;
    }
    println!();
    for f in outcomes {
        match &f.error {
            Some(e) => eprintln!("{}: NOT updated - {e}", f.label),
            None => match &f.version {
                Some(v) => println!("{} updated to {v}.", f.label),
                None => println!("{} updated.", f.label),
            },
        }
    }
    let hints: Vec<&update::FrontendOutcome> =
        outcomes.iter().filter(|f| f.error.is_none()).collect();
    if hints.is_empty() {
        return;
    }
    println!();
    for f in hints {
        let urgency = if f.needs_session_restart {
            "required"
        } else {
            "to load it"
        };
        println!("  {} ({urgency}): {}", f.label, f.restart_hint);
    }
}

/// An installed frontend that disagrees with the binary is the failure this all
/// exists to catch, so say so even on the path where nothing was updated.
fn report_frontend_skew(binary: &str) {
    for f in selvedge::frontend::installed(&TOKENGAUGE) {
        match f.installed_version() {
            Some(v) if v == binary => {}
            Some(v) => println!(
                "{} is still v{v} - update it: tokengauge --install-frontend {}",
                f.label, f.id
            ),
            None => println!(
                "{} has no readable version - reinstall it: tokengauge --install-frontend {}",
                f.label, f.id
            ),
        }
    }
}

/// Re-read every transcript into the history store, and say what came back.
///
/// The first fetch does this by itself. The flag is for the second time it is
/// wanted: transcripts restored from a backup, or a store thrown away.
fn handle_backfill(config: &TokenGaugeConfig) -> Result<()> {
    let today = chrono::Local::now().date_naive();
    let outcome = tokengauge_core::sync::backfill(config, today);
    if let Some(error) = outcome.error {
        anyhow::bail!("{error}");
    }
    println!("read {} calls back to {}", outcome.events, outcome.since);
    Ok(())
}

fn handle_install_frontend(spec: &str) -> Result<()> {
    use selvedge::frontend;

    // Same normalization `find` applies, so `ALL` and a stray space behave.
    let spec = spec.trim().to_lowercase();
    let wanted: Vec<&'static frontend::Frontend> = if spec == "all" {
        TOKENGAUGE.frontends.iter().collect()
    } else {
        vec![frontend::find(&TOKENGAUGE, &spec).ok_or_else(|| {
            let ids: Vec<&str> = TOKENGAUGE.frontends.iter().map(|f| f.id).collect();
            anyhow::anyhow!("unknown frontend '{spec}' (known: {}, all)", ids.join(", "))
        })?]
    };

    let version = TOKENGAUGE.version;
    for target in &wanted {
        println!("Installing the {} from v{version}...", target.label);
    }

    let outcomes = update::install_frontends(&TOKENGAUGE, &wanted, version)?;
    report_frontends(&outcomes);

    // The error is returned rather than printed here: main prints it once.
    let failed: Vec<&str> = outcomes
        .iter()
        .filter(|o| o.error.is_some())
        .map(|o| o.id)
        .collect();
    if failed.is_empty() {
        Ok(())
    } else {
        Err(anyhow::anyhow!(
            "{} frontend(s) failed to install: {}",
            failed.len(),
            failed.join(", ")
        ))
    }
}

// ============================================================================
// Daemon + client (Unix socket)
// ============================================================================

fn handle_open(config: &TokenGaugeConfig, target: OpenTarget) {
    // Scoped to the enabled set like every other consumer of the snapshot: the
    // selection resolves by index, so an unfiltered read opens the dashboard of
    // whatever provider the user just switched off.
    let (rows, _) = rows_from_cache(config);
    let Some(idx) = selected_provider_for_tooltip(config, &rows) else {
        // No selection: use first row if any.
        if rows.is_empty() {
            return;
        }
        return open_url_for_provider(&rows[0].provider, target);
    };
    open_url_for_provider(&rows[idx].provider, target);
}

fn open_url_for_provider(provider: &str, target: OpenTarget) {
    let urls = tokengauge_core::provider_urls(provider);
    let url = match target {
        OpenTarget::Dashboard => urls.dashboard,
        OpenTarget::Status => urls.status,
        OpenTarget::Remuda | OpenTarget::RemudaAdd => None,
    };
    if let Some(url) = url {
        tokengauge_core::launch::open_url(url);
    }
}

/// Waited on rather than spawned, so a frontend chaining `&& --json` behind it
/// sees remuda's own "not serving" on stderr and a failed exit status.
fn open_remuda() -> Result<()> {
    let Some(mut command) = tokengauge_core::launch::remuda_open_command() else {
        anyhow::bail!("remuda is not installed (looked on PATH and in ~/.local/bin)");
    };
    let status = command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .status()?;
    if !status.success() {
        anyhow::bail!("`remuda open` failed ({status})");
    }
    Ok(())
}

/// Waited on like `open_remuda`, with remuda's stderr passed on, except that of
/// a flag it rejected and recovered from.
fn open_remuda_add() -> Result<()> {
    let Some(output) = tokengauge_core::launch::run_remuda_open_add() else {
        anyhow::bail!("remuda is not installed (looked on PATH and in ~/.local/bin)");
    };
    let output = output?;
    if !output.status.success() {
        eprint!("{}", String::from_utf8_lossy(&output.stderr));
        anyhow::bail!("`remuda open` failed ({})", output.status);
    }
    Ok(())
}

fn handle_click(config: &TokenGaugeConfig) {
    let cmd = resolve_click_command(config);
    if cmd.is_empty() {
        return;
    }
    let _ = Command::new("sh")
        .arg("-c")
        .arg(&cmd)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
}

/// Resolve the shell command that the waybar `on-click` should run, based
/// on the user's `[waybar].click_action` plus the matching override field.
/// Empty return = nothing to spawn.
///
/// Terminal discovery lives in the core so every frontend's "open" button can
/// be a spawn of the binary rather than toolkit-specific terminal knowledge.
fn resolve_click_command(config: &TokenGaugeConfig) -> String {
    // The GTK popover is gone, so both actions land on the TUI. A config still
    // set to "popover" resolves here rather than doing nothing on click.
    tokengauge_core::launch::tui_command(config)
}

fn handle_rotate(config: &TokenGaugeConfig, dir: RotateDir) -> Result<()> {
    // Scoped to the enabled set, or scroll would still stop on a provider the
    // user disabled and pin the selection to a row nothing else will render.
    let (rows, _) = rows_from_cache(config);
    if rows.is_empty() {
        return Ok(());
    }

    let state_path = waybar_state_path(&config.cache_file);
    let state = read_waybar_state(&state_path);

    let now = now_ms();
    if now - state.last_rotated_ms < config.waybar.scroll_throttle_ms as i64 {
        return Ok(());
    }

    let current_key = state
        .selected
        .clone()
        .or_else(|| config.waybar.primary.clone());
    let current_idx = current_key
        .as_deref()
        .and_then(|key| {
            let lower = key.to_lowercase();
            rows.iter().position(|r| r.provider.to_lowercase() == lower)
        })
        .unwrap_or(0);

    let len = rows.len();
    let next_idx = match dir {
        RotateDir::Next => (current_idx + 1) % len,
        RotateDir::Prev => (current_idx + len - 1) % len,
    };
    let new_state = WaybarState {
        selected: Some(rows[next_idx].provider.to_lowercase()),
        last_rotated_ms: now,
    };
    write_waybar_state(&state_path, &new_state)?;
    Ok(())
}

// ============================================================================
// Tests
// ============================================================================

#[cfg(test)]
mod tests {
    use super::*;

    fn test_config(cache_file: PathBuf) -> TokenGaugeConfig {
        TokenGaugeConfig {
            sync: Default::default(),
            refresh_secs: 600,
            timeout_secs: 10,
            stagger_ms: 0,
            ccusage_enabled: false,
            ccusage_timeout_secs: 15,
            cost_source: tokengauge_core::CostSource::Native,
            cache_file,
            providers: Default::default(),
            waybar: Default::default(),
            notifications: Default::default(),
            theme: Default::default(),
            update: Default::default(),
            credentials: tokengauge_core::CredentialsConfig::off(),
            panel: Default::default(),
            launch: Default::default(),
            unknown: Default::default(),
        }
    }

    fn action_for(argv: &[&str]) -> Result<Action> {
        let mut full = vec!["tokengauge"];
        full.extend_from_slice(argv);
        Action::from_args(&Args::parse_from(full))
    }

    #[test]
    fn usage_json_takes_since_and_nothing_else_beside_it() {
        assert!(matches!(
            action_for(&["--usage-json", "--since", "2026-01-01"]),
            Ok(Action::UsageJson)
        ));
        assert!(action_for(&["--usage-json", "--export"]).is_err());
    }

    #[test]
    fn by_hour_goes_with_usage_json_only() {
        assert!(matches!(
            action_for(&["--usage-json", "--by-hour", "--since", "2026-01-01"]),
            Ok(Action::UsageJson)
        ));
        let error = match action_for(&["--by-hour", "--json"]) {
            Err(error) => error.to_string(),
            Ok(_) => panic!("--by-hour was silently dropped"),
        };
        assert!(error.contains("--by-hour"), "{error}");
    }

    #[test]
    fn since_without_export_is_refused_rather_than_ignored() {
        let error = match action_for(&["--since", "2026-01-01", "--json"]) {
            Err(e) => e.to_string(),
            Ok(_) => panic!("--since was silently dropped"),
        };
        assert!(error.contains("--since"), "{error}");
        assert!(
            action_for(&["--export", "--since", "2026-01-01"]).is_ok(),
            "--since belongs with --export"
        );
    }

    /// The precedence used to be the order of an if-chain nobody had written
    /// down, and a flag that lost simply vanished.
    #[test]
    fn two_actions_at_once_are_refused_rather_than_one_silently_dropped() {
        let error = match action_for(&["--json", "--set-provider", "claude=true"]) {
            Err(e) => e.to_string(),
            Ok(_) => panic!("two actions were accepted"),
        };
        assert!(error.contains("--json"), "{error}");
        assert!(error.contains("--set-provider"), "{error}");
    }

    /// `--json` is `--sync-status`'s output format, not a second action - the
    /// pairing is what `--sync-status --json` means and is documented as such.
    #[test]
    fn json_is_a_modifier_on_sync_status_and_not_a_rival_action() {
        assert!(matches!(
            action_for(&["--sync-status", "--json"]).expect("one action"),
            Action::Sync(_)
        ));
    }

    /// No flags is a person at a terminal; waybar asks with --waybar, or
    /// through the old `tokengauge-waybar` name.
    #[test]
    fn no_flags_prints_the_table_and_waybar_asks_for_its_payload() {
        assert!(matches!(action_for(&[]).expect("default"), Action::Table));
        assert!(matches!(
            action_for(&["--waybar"]).expect("bar"),
            Action::Bar
        ));
        assert!(action_for(&["--waybar", "--json"]).is_err());
        let mut alias = Args::parse_from(["tokengauge-waybar"]);
        alias.waybar_alias = true;
        assert!(matches!(
            Action::from_args(&alias).expect("alias"),
            Action::Bar
        ));
    }

    #[test]
    fn resolve_click_command_popover_falls_back_to_tui() {
        // A config left on the removed popover action still opens something.
        let mut cfg = test_config(PathBuf::from("/tmp/x"));
        cfg.waybar.click_action = tokengauge_core::ClickAction::Popover;
        cfg.waybar.tui_command = "  my-term -e tokengauge-tui  ".into();
        assert_eq!(resolve_click_command(&cfg), "my-term -e tokengauge-tui");
    }

    #[test]
    fn resolve_click_command_tui_uses_explicit_override() {
        let mut cfg = test_config(PathBuf::from("/tmp/x"));
        cfg.waybar.click_action = tokengauge_core::ClickAction::Tui;
        cfg.waybar.tui_command = "alacritty -e tokengauge-tui".into();
        assert_eq!(resolve_click_command(&cfg), "alacritty -e tokengauge-tui");
    }

    /// A configured command is used verbatim. Auto-detect is deliberately not
    /// asserted on: it scans PATH, so what it picks is the runner's business,
    /// and the test this replaces called it and asserted nothing at all.
    #[test]
    fn a_configured_click_command_is_used_as_written() {
        let mut cfg = test_config(PathBuf::from("/tmp/x"));
        cfg.waybar.tui_command = "kitty -e tokengauge-tui".into();
        assert_eq!(resolve_click_command(&cfg), "kitty -e tokengauge-tui");
    }
}
