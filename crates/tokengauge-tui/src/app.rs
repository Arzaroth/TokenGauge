use std::path::PathBuf;
use std::sync::mpsc::{Receiver, TryRecvError};
use std::time::{Duration, Instant};

use anyhow::Result;
use crossterm::event::{self, Event, KeyCode, KeyEvent};
use ratatui::DefaultTerminal;
use tokengauge_core::i18n::tr;
use tokengauge_core::{
    ProviderFetchError, ProviderRow, load_config, payload_to_rows_with_costs, provider_urls,
    read_cache_full, read_waybar_state, retain_enabled, waybar_state_path,
};

use crate::refresh::{RefreshResult, spawn_refresh};
use crate::ui;

#[derive(Debug)]
pub struct AppState {
    pub rows: Vec<ProviderRow>,
    pub errors: Vec<ProviderFetchError>,
    pub cache_file: PathBuf,
    pub last_refresh: Instant,
    pub last_error: Option<String>,
    pub status_message: Option<String>,
    pub spinner_index: usize,
    pub active_tab: usize,
    pub token_tab: &'static str,
    pub reveal_tokens: bool,
    /// Lines scrolled off the top of the detail pane. It has no room to spare,
    /// and a provider with several credentials draws more than fits.
    pub detail_offset: u16,
    /// The pane's height at the last draw: what a page is.
    pub detail_page: u16,
    pub initial_provider: Option<String>,
    pub overlay: Overlay,
    pub remuda_serving: bool,
    /// The `[panel]` options the spec is drawn with, re-read with the rows.
    pub panel: tokengauge_core::PanelConfig,
}

/// What is drawn over the panel, and what owns the keyboard while it is.
///
/// One state rather than a flag plus an option: each overlay used to need its
/// own carve-out in both the key handler and the renderer, so a third would
/// have cost four.
#[derive(Debug, Default)]
pub enum Overlay {
    #[default]
    None,
    Help,
    /// Boxed: a `SyncView` carries a whole config, and `AppState` is cloned
    /// around the draw loop.
    Sync(Box<crate::sync_view::SyncView>),
    /// Boxed for the same reason: a resolved panel holds every range's points.
    History(Box<crate::history_view::HistoryView>),
}

impl AppState {
    pub(crate) fn new(cache_file: PathBuf) -> Self {
        Self {
            rows: Vec::new(),
            errors: Vec::new(),
            cache_file,
            last_refresh: Instant::now(),
            last_error: None,
            status_message: None,
            spinner_index: 0,
            active_tab: 0,
            token_tab: "",
            reveal_tokens: false,
            detail_offset: 0,
            detail_page: 1,
            initial_provider: None,
            overlay: Overlay::default(),
            remuda_serving: false,
            panel: tokengauge_core::PanelConfig::default(),
        }
    }

    fn next_tab(&mut self) {
        if !self.rows.is_empty() {
            self.active_tab = (self.active_tab + 1) % self.rows.len();
        }
    }

    fn prev_tab(&mut self) {
        if !self.rows.is_empty() {
            self.active_tab = if self.active_tab == 0 {
                self.rows.len() - 1
            } else {
                self.active_tab - 1
            };
        }
    }

    pub(crate) fn select_initial_provider(&mut self) {
        if let Some(provider) = self.initial_provider.take()
            && let Some(idx) = self
                .rows
                .iter()
                .position(|r| tokengauge_core::same_provider(&r.provider, &provider))
        {
            self.active_tab = idx;
        }
    }

    fn clamp_active_tab(&mut self) {
        if self.rows.is_empty() {
            self.active_tab = 0;
        } else if self.active_tab >= self.rows.len() {
            self.active_tab = self.rows.len() - 1;
        }
    }
}

#[derive(Clone, Copy)]
enum OpenWhich {
    Dashboard,
    Status,
}

pub struct App {
    state: AppState,
    config_override: Option<PathBuf>,
    pending_refresh: Option<Receiver<Result<RefreshResult>>>,
    last_cache_poll: Instant,
    last_launch_key: Option<Instant>,
    should_quit: bool,
}

impl App {
    pub fn new(config_override: Option<PathBuf>) -> Self {
        let config_path = config_override
            .clone()
            .unwrap_or_else(tokengauge_core::default_config_path);
        let loaded_config = config_path
            .exists()
            .then(|| load_config(Some(config_path)).ok())
            .flatten();
        if let Some(c) = &loaded_config {
            tokengauge_core::install_theme(c.theme.resolve());
        }
        let cache_file = loaded_config
            .as_ref()
            .map(|c| c.cache_file.clone())
            .unwrap_or_else(tokengauge_core::default_cache_file);
        let remuda_serving = loaded_config
            .as_ref()
            .is_some_and(|c| tokengauge_core::remuda::status(c).serving);
        let panel = loaded_config
            .as_ref()
            .map(|c| c.panel.clone())
            .unwrap_or_default();
        let config_primary = loaded_config.and_then(|c| c.waybar.primary);

        let mut state = AppState::new(cache_file.clone());
        state.remuda_serving = remuda_serving;
        state.panel = panel;
        state.initial_provider = read_waybar_state(&waybar_state_path(&cache_file))
            .selected
            .or(config_primary);

        // Force on open: the user asked for the current picture, so don't serve
        // a cache that's merely young. The spinner covers the fetch.
        let pending_refresh = Some(spawn_refresh(config_override.clone(), true));
        Self {
            state,
            config_override,
            pending_refresh,
            last_cache_poll: Instant::now(),
            last_launch_key: None,
            should_quit: false,
        }
    }

    pub fn open_sync(&mut self) {
        self.state.overlay = Overlay::Sync(Box::new(crate::sync_view::SyncView::open(
            self.config_override.clone(),
        )));
    }

    /// Open the history screen on whichever provider is in front.
    ///
    /// Nothing to open with no rows: the store may well hold a year, but the
    /// screen is scoped to a provider and there is none to scope it to.
    pub fn open_history(&mut self) {
        let Some(row) = self.state.rows.get(self.state.active_tab) else {
            return;
        };
        self.state.overlay = Overlay::History(Box::new(crate::history_view::HistoryView::open(
            self.config_override.clone(),
            &row.provider,
        )));
    }

    pub fn run(&mut self, terminal: &mut DefaultTerminal) -> Result<()> {
        while !self.should_quit {
            self.poll_refresh();
            self.maybe_repoll_cache();
            let is_refreshing = self.pending_refresh.is_some();
            terminal.draw(|frame| ui::draw(frame, &mut self.state, is_refreshing))?;
            self.handle_input()?;
            self.maybe_kick_refresh();
        }
        Ok(())
    }

    fn poll_refresh(&mut self) {
        let Some(receiver) = self.pending_refresh.as_ref() else {
            return;
        };
        match receiver.try_recv() {
            Ok(result) => {
                self.apply_refresh_result(result);
                self.pending_refresh = None;
            }
            Err(TryRecvError::Empty) => {
                self.state.spinner_index = self.state.spinner_index.wrapping_add(1);
            }
            Err(TryRecvError::Disconnected) => {
                self.state.last_error = Some("refresh thread disconnected".into());
                self.state.status_message = None;
                self.pending_refresh = None;
            }
        }
    }

    /// Rebuild the rows from the snapshot on disk, without fetching.
    ///
    /// This is what picks up a fetch another frontend or the daemon made, and
    /// it is also what makes the reset countdowns tick: they are counted
    /// against the clock at render time, so they only move when a row is built
    /// again. Reading the snapshot costs a file read, so the cycle is short.
    fn maybe_repoll_cache(&mut self) {
        if self.last_cache_poll.elapsed() < Duration::from_secs(15) {
            return;
        }
        self.last_cache_poll = Instant::now();
        let Ok(config) = load_config(self.config_override.clone()) else {
            return;
        };
        self.state.remuda_serving = tokengauge_core::remuda::status(&config).serving;
        self.state.panel = config.panel.clone();
        if self.pending_refresh.is_some() {
            return;
        }
        let Ok(cached) = read_cache_full(&config.cache_file) else {
            return;
        };
        let (mut payloads, mut errors, costs) = cached.into_parts();
        retain_enabled(&mut payloads, &mut errors, &config.providers);
        self.state.rows = payload_to_rows_with_costs(payloads, &costs);
        self.state.errors = errors;
        self.state.last_error = None;
    }

    fn maybe_kick_refresh(&mut self) {
        if self.pending_refresh.is_some() {
            return;
        }
        let Ok(config) = load_config(self.config_override.clone()) else {
            return;
        };
        if self.state.last_refresh.elapsed() >= Duration::from_secs(config.refresh_secs) {
            self.pending_refresh = Some(spawn_refresh(self.config_override.clone(), false));
        }
    }

    fn handle_input(&mut self) -> Result<()> {
        if !event::poll(Duration::from_millis(120))? {
            return Ok(());
        }
        let Event::Key(key) = event::read()? else {
            return Ok(());
        };
        if key.kind == event::KeyEventKind::Release {
            return Ok(());
        }
        self.handle_key(key, || {
            #[cfg(unix)]
            tokengauge_core::signal_daemon_reload();
        })
    }

    fn handle_key(&mut self, key: KeyEvent, reload: impl FnOnce()) -> Result<()> {
        // An overlay owns the keyboard while it is up. The sync screen includes
        // `q`, because it has text fields and a typed `q` must not quit.
        match &mut self.state.overlay {
            Overlay::Sync(sync) => {
                if !sync.on_key(key) {
                    self.state.overlay = Overlay::None;
                }
                return Ok(());
            }
            // Like the sync screen, this one owns `q`: it is a screen the user
            // backs out of, not one they quit the app from.
            Overlay::History(history) => {
                if !history.on_key(key) {
                    self.state.overlay = Overlay::None;
                }
                return Ok(());
            }
            Overlay::Help => {
                if should_exit(key) {
                    self.should_quit = true;
                } else {
                    self.state.overlay = Overlay::None;
                }
                return Ok(());
            }
            Overlay::None => {}
        }

        if should_exit(key) {
            self.should_quit = true;
            return Ok(());
        }
        if matches!(key.code, KeyCode::Char('r')) && self.pending_refresh.is_none() {
            self.pending_refresh = Some(spawn_refresh(self.config_override.clone(), true));
        }
        if key.code == KeyCode::Char('x')
            && !accept_launch(key, &mut self.last_launch_key, Instant::now())
        {
            return Ok(());
        }
        self.state.status_message = None;
        let tab = self.state.active_tab;
        match key.code {
            KeyCode::Char('o') | KeyCode::Enter
                if self.state.rows.len() > 1
                    && (key.code != KeyCode::Enter || self.state.panel.overview) =>
            {
                let path = self
                    .config_override
                    .clone()
                    .unwrap_or_else(tokengauge_core::default_config_path);
                let next = !self.state.panel.overview;
                match tokengauge_core::config_set_panel(
                    &path,
                    "overview",
                    if next { "true" } else { "false" },
                ) {
                    Ok(()) => {
                        self.state.panel.overview = next;
                        self.state.detail_offset = 0;
                        tokengauge_core::bump_revision(&self.state.cache_file);
                        reload();
                    }
                    Err(e) => self.state.status_message = Some(e.to_string()),
                }
            }
            KeyCode::Char('t') if !self.state.panel.overview || self.state.rows.len() == 1 => {
                if let Some(row) = self.state.rows.get(tab) {
                    let spec = tokengauge_core::panel_spec(row, &self.state.panel);
                    let tabs = tokengauge_core::panel::token_tabs(&spec);
                    if let Some(index) =
                        tokengauge_core::panel::selected_token_tab(&tabs, self.state.token_tab)
                    {
                        self.state.token_tab = tabs[(index + 1) % tabs.len()].value;
                        self.state.reveal_tokens = true;
                    }
                }
            }
            KeyCode::Char('x') => {
                if let Some(row) = self.state.rows.get(self.state.active_tab) {
                    self.state.status_message = load_config(self.config_override.clone())
                        .and_then(|cfg| cfg.launch.start(&row.provider))
                        .err()
                        .map(|e| e.to_string());
                }
            }
            KeyCode::Char('?') => self.state.overlay = Overlay::Help,
            KeyCode::Char('J') => {
                self.state.detail_offset = self.state.detail_offset.saturating_add(3)
            }
            KeyCode::Char('K') => {
                self.state.detail_offset = self.state.detail_offset.saturating_sub(3)
            }
            KeyCode::PageDown => {
                self.state.detail_offset = self
                    .state
                    .detail_offset
                    .saturating_add(self.state.detail_page);
            }
            KeyCode::PageUp => {
                self.state.detail_offset = self
                    .state
                    .detail_offset
                    .saturating_sub(self.state.detail_page);
            }
            KeyCode::Char('j') | KeyCode::Down | KeyCode::Tab => self.state.next_tab(),
            KeyCode::Char('k') | KeyCode::Up | KeyCode::BackTab => self.state.prev_tab(),
            KeyCode::Char('l') | KeyCode::Right => self.state.next_tab(),
            KeyCode::Char('h') | KeyCode::Left => self.state.prev_tab(),
            KeyCode::Char('g') | KeyCode::Home if !self.state.rows.is_empty() => {
                self.state.active_tab = 0;
            }
            KeyCode::Char('G') | KeyCode::End if !self.state.rows.is_empty() => {
                self.state.active_tab = self.state.rows.len() - 1;
            }
            KeyCode::Char('u') => self.open_active_url(OpenWhich::Dashboard),
            KeyCode::Char('s') => self.open_active_url(OpenWhich::Status),
            KeyCode::Char('S') => self.open_sync(),
            KeyCode::Char('H') => self.open_history(),
            KeyCode::Char('m') if self.state.remuda_serving => {
                self.open_remuda(tokengauge_core::launch::open_remuda);
            }
            KeyCode::Char('+') if self.state.remuda_serving => {
                self.open_remuda(tokengauge_core::launch::open_remuda_add);
            }
            _ => {}
        }
        if self.state.active_tab != tab {
            self.state.detail_offset = 0;
        }
        Ok(())
    }

    fn apply_refresh_result(&mut self, result: Result<RefreshResult>) {
        match result {
            Ok(refresh) => {
                self.state.rows = refresh.rows;
                self.state.errors = refresh.errors;
                if let Ok(config) = load_config(self.config_override.clone()) {
                    self.state.panel = config.panel;
                }
                self.state.last_error = None;
            }
            Err(error) => {
                self.state.rows.clear();
                self.state.errors.clear();
                self.state.last_error = Some(error.to_string());
            }
        }
        // A refresh writes a newer sync status; an open sync screen read its
        // copy once and would otherwise sit on the old device list until the
        // user pressed `r`.
        if let Overlay::Sync(sync) = &mut self.state.overlay {
            sync.reload();
        }
        self.state.select_initial_provider();
        self.state.clamp_active_tab();
        self.state.last_refresh = Instant::now();
    }

    /// Asks again before opening: the flag is up to 15s old, and `remuda open`
    /// on a page that stopped fails into /dev/null.
    fn open_remuda(&mut self, open: fn() -> bool) {
        let serving = load_config(self.config_override.clone())
            .map(|config| tokengauge_core::remuda::status(&config).serving)
            .unwrap_or(false);
        self.state.remuda_serving = serving;
        self.state.status_message = if !serving {
            Some(tr("remuda is no longer serving").into())
        } else if !open() {
            Some(tr("remuda is not installed (looked on PATH and in ~/.local/bin)").into())
        } else {
            None
        };
    }

    fn open_active_url(&self, which: OpenWhich) {
        let Some(row) = self.state.rows.get(self.state.active_tab) else {
            return;
        };
        let urls = provider_urls(&row.provider);
        let url = match which {
            OpenWhich::Dashboard => urls.dashboard,
            OpenWhich::Status => urls.status,
        };
        let Some(url) = url else { return };
        tokengauge_core::launch::open_url(url);
    }
}

fn accept_launch(key: KeyEvent, last: &mut Option<Instant>, now: Instant) -> bool {
    if !key.modifiers.is_empty() || key.kind == event::KeyEventKind::Release {
        return false;
    }
    let previous = last.replace(now);
    key.kind == event::KeyEventKind::Press
        && previous.is_none_or(|at| now.duration_since(at) >= Duration::from_millis(750))
}

fn should_exit(key: KeyEvent) -> bool {
    matches!(key.code, KeyCode::Esc | KeyCode::Char('q'))
}

#[test]
fn only_a_deliberate_launch_key_starts_a_session() {
    let now = Instant::now();
    let mut last = None;
    let key = KeyEvent::new(KeyCode::Char('x'), event::KeyModifiers::NONE);
    for modifiers in [event::KeyModifiers::CONTROL, event::KeyModifiers::ALT] {
        assert!(!accept_launch(
            KeyEvent { modifiers, ..key },
            &mut last,
            now
        ));
    }
    assert!(accept_launch(key, &mut last, now));
    assert!(!accept_launch(
        KeyEvent {
            kind: event::KeyEventKind::Repeat,
            ..key
        },
        &mut last,
        now
    ));
    assert!(!accept_launch(
        key,
        &mut last,
        now + Duration::from_millis(450)
    ));
    assert!(accept_launch(key, &mut last, now + Duration::from_secs(2)));
}

#[cfg(test)]
#[path = "../../../tests/panel_recording.rs"]
mod recording;

#[test]
fn recorded_panel_follows_the_keyboard_without_moving_the_pin() {
    use ratatui::{Terminal, backend::TestBackend};
    tokengauge_core::i18n::with_language(tokengauge_core::i18n::Language::En, || {
        let cache: tokengauge_core::CachedData = serde_json::from_str(&recording::seed()).unwrap();
        let recording = recording::expected();
        // Never reuse a previous run's directory or follow a config symlink there.
        let mut scratch = tempfile::Builder::new();
        scratch.prefix("tg-panel-");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            scratch.permissions(std::fs::Permissions::from_mode(0o700));
        }
        let dir = scratch.tempdir().unwrap();
        let config = dir.path().join("config.toml");
        std::fs::write(
            &config,
            "[waybar]\nprimary = 'claude'\n[panel]\noverview = true\n",
        )
        .unwrap();
        let mut state = AppState::new(dir.path().join("cache.json"));
        state.rows = payload_to_rows_with_costs(cache.payloads().to_vec(), &cache.costs());
        state.panel.overview = true;
        let mut app = App {
            state,
            config_override: Some(config.clone()),
            pending_refresh: None,
            last_cache_poll: Instant::now(),
            last_launch_key: None,
            should_quit: false,
        };
        let draw = |app: &mut App| {
            let mut terminal = Terminal::new(TestBackend::new(140, 64)).unwrap();
            terminal
                .draw(|frame| ui::draw(frame, &mut app.state, false))
                .unwrap();
            terminal
                .backend()
                .buffer()
                .content()
                .iter()
                .map(|cell| cell.symbol())
                .collect::<String>()
        };
        let key = |app: &mut App, code| {
            app.handle_key(KeyEvent::new(code, event::KeyModifiers::NONE), || {})
                .unwrap()
        };
        let overview = draw(&mut app);
        for row in recording["rows"].as_array().unwrap() {
            for field in ["glyph", "label", "plan_label"] {
                assert!(
                    overview.contains(row[field].as_str().unwrap()),
                    "{}",
                    row[field]
                );
            }
            for line in row["overview"].as_array().unwrap() {
                assert!(
                    overview.contains(line["value"].as_str().unwrap()),
                    "{}",
                    line["value"]
                );
            }
        }
        key(&mut app, KeyCode::Right);
        key(&mut app, KeyCode::Enter);
        assert!(!app.state.panel.overview);
        assert_eq!(app.state.active_tab, 1);
        let codex = draw(&mut app);
        recording::assert_details(&codex, &recording["rows"][1]);
        key(&mut app, KeyCode::Left);
        assert_eq!(app.state.active_tab, 0);
        let claude = draw(&mut app);
        recording::assert_details(&claude, &recording["rows"][0]);
        assert!(!claude.contains("83%"));
        let saved = std::fs::read_to_string(config).unwrap();
        assert!(saved.contains("claude") && saved.contains("overview = false"));
    });
}
