//! TokenGauge system-tray GUI for Windows and the macOS menu bar.
//!
//! A small always-available window drawing the same panel every other frontend
//! draws - limits, cost, tokens by day, tokens by model - from
//! [`tokengauge_core::panel_spec`], backed by a tray icon that renders the
//! favorite provider’s usage percentage. On Linux this is a stub (the Linux surfaces
//! are the Waybar module, KDE applet, GNOME extension and Quickshell widget).

// Build as a GUI (windowless) binary on Windows so launching it doesn't pop a
// console window - important when it runs at login / from the tray.
#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(all(test, any(windows, target_os = "macos")))]
#[path = "../../../tests/panel_recording.rs"]
mod recording;

#[cfg(not(any(windows, target_os = "macos")))]
fn main() {
    eprintln!(
        "tokengauge-tray runs on Windows and macOS; on Linux use the Waybar module, \
         the KDE applet, the GNOME extension or the Quickshell widget."
    );
}

#[cfg(target_os = "macos")]
fn main() {
    gui::mac::run();
}

#[cfg(windows)]
fn main() -> eframe::Result<()> {
    // A flyout, not a window: no title bar, no taskbar button, above whatever
    // it is opened over, and placed against the tray icon that opened it. It
    // used to be an ordinary decorated window sized 500x440, which is why it
    // read as an application someone had left running rather than as a panel.
    //
    // `--hidden` starts in the tray with nothing on screen, which is what the
    // run-at-login shortcut passes: a panel that opens itself on every login is
    // the one thing a tray app must not do.
    let hidden = std::env::args().any(|arg| arg == "--hidden");
    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_inner_size([gui::PANEL_WIDTH, gui::PANEL_HEIGHT])
            .with_decorations(false)
            .with_resizable(false)
            .with_taskbar(false)
            .with_always_on_top()
            .with_visible(!hidden)
            .with_title("TokenGauge"),
        ..Default::default()
    };
    eframe::run_native(
        "TokenGauge",
        options,
        Box::new(|cc| Ok(Box::new(gui::TrayApp::new(cc)?))),
    )
}

#[cfg(any(windows, target_os = "macos"))]
mod gui {
    #[cfg(target_os = "macos")]
    pub mod mac;

    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex, mpsc};
    use std::thread;
    use std::time::Duration;
    #[cfg(windows)]
    use std::time::Instant;

    #[cfg(windows)]
    use eframe::egui::{self, Color32, RichText, ViewportCommand};
    use tokengauge_core::{
        HistoryPanel, PROVIDERS, PanelConfig, PlansTotal, ProviderRow, Section, TokenGaugeConfig,
        cache_is_stale, config_set_oauth_provider, config_set_panel, config_set_primary,
        default_config_path, fetch_all_providers,
        i18n::{LanguageSetting, fill, tr},
        load_config, panel_open_wants_fetch, panel_spec, payload_to_rows_with_costs,
        read_cache_full, retain_enabled, write_cache_full, write_default_config,
    };
    #[cfg(windows)]
    use tokengauge_core::{SectionKind, Tone};
    #[cfg(windows)]
    use tray_icon::menu::{Menu, MenuEvent, MenuId, MenuItem};
    #[cfg(windows)]
    use tray_icon::{Icon, MouseButton, TrayIcon, TrayIconBuilder, TrayIconEvent};

    #[cfg(windows)]
    type DynErr = Box<dyn std::error::Error + Send + Sync + 'static>;

    // Keep contrast independent of bar fill. Reserve saturated colours for
    // usage, selection and actions that need attention.
    #[cfg(windows)]
    const BG: Color32 = Color32::from_rgb(28, 29, 33);
    #[cfg(windows)]
    const CARD: Color32 = Color32::from_rgb(39, 41, 46);
    #[cfg(windows)]
    const BORDER: Color32 = Color32::from_rgb(62, 65, 73);
    #[cfg(windows)]
    const TEXT: Color32 = Color32::from_rgb(244, 245, 248);
    #[cfg(windows)]
    const SUB: Color32 = Color32::from_rgb(180, 185, 196);
    #[cfg(windows)]
    const BLUE: Color32 = Color32::from_rgb(126, 186, 255);
    #[cfg(windows)]
    const GREEN: Color32 = Color32::from_rgb(100, 211, 171);
    #[cfg(windows)]
    const YELLOW: Color32 = Color32::from_rgb(247, 202, 110);
    #[cfg(windows)]
    const PEACH: Color32 = Color32::from_rgb(255, 164, 107);
    #[cfg(windows)]
    const RED: Color32 = Color32::from_rgb(255, 128, 132);
    #[cfg(windows)]
    const DARK: Color32 = Color32::from_rgb(18, 19, 22);

    /// Fixed width and maximum height in points. Short views fit their content.
    #[cfg(windows)]
    pub(crate) const PANEL_WIDTH: f32 = 420.0;
    #[cfg(windows)]
    pub(crate) const PANEL_HEIGHT: f32 = 600.0;
    /// Gap between the flyout and both the tray icon and the screen edges.
    #[cfg(windows)]
    const PANEL_MARGIN: f32 = 8.0;
    /// A tray click that lands within this of the panel hiding itself is the
    /// same click: Windows blurs the panel before delivering it. Reopening
    /// then makes the icon impossible to close the panel with.
    #[cfg(windows)]
    const REOPEN_GRACE: Duration = Duration::from_millis(400);

    /// A rendered provider row. The panel body is resolved by the core, so this
    /// window draws the same sections in the same order as every other
    /// frontend; only the chrome around them is egui's own.
    #[derive(Clone, Default)]
    struct Row {
        provider: String,
        plan: Option<String>,
        stale: bool,
        updated: String,
        /// What the Refresh button says on hover, resolved by the core on every
        /// rebuild - the age in it keeps moving after the fetch that wrote it.
        refresh_hint: String,
        /// What the tray icon says on hover, resolved by the core - the same
        /// summary the Plasma, GNOME and Quickshell icons carry.
        bar_tooltip: tokengauge_core::BarTooltip,
        percent: Option<u8>,
        panel: Vec<Section>,
        overview: Vec<tokengauge_core::panel::OverviewLine>,
        can_launch: bool,
        /// Every range, resolved by the core. The second screen behind the
        /// History button draws one of these and formats none of it.
        history: HistoryPanel,
    }

    /// The two files a history panel is resolved from, read once per rebuild.
    ///
    /// Once, not once per provider: both are files, there are five providers,
    /// and this runs every fifteen seconds while the flyout is open.
    struct HistoryInputs {
        store: tokengauge_core::sync::FleetStore,
        prices: tokengauge_core::cost::pricing::PriceTable,
        /// A store that would not parse. Carried onto every panel rather than
        /// swallowed: an empty chart that should not be empty has to say why.
        note: Option<String>,
    }

    impl HistoryInputs {
        fn load(config: &TokenGaugeConfig) -> Self {
            let (store, note) = tokengauge_core::sync::store::load(&config.cache_file);
            // Never over the network: this is a render, not a fetch.
            let prices = tokengauge_core::cost::pricing::load(
                &config.cache_file,
                std::time::Duration::from_secs(config.ccusage_timeout_secs),
                false,
            );
            Self {
                store,
                prices,
                note,
            }
        }

        fn panel(&self, provider: &str) -> HistoryPanel {
            let mut panel = tokengauge_core::history_panel_now(
                &self.store,
                provider,
                &self.prices,
                tokengauge_core::cost::pricing::archive(),
            );
            if let Some(note) = &self.note {
                panel.notes.push(note.clone());
            }
            panel
        }
    }

    fn to_row(r: &ProviderRow, history: &HistoryInputs, config: &TokenGaugeConfig) -> Row {
        let options = &config.panel;
        Row {
            provider: r.provider.clone(),
            plan: r.plan_label.clone(),
            stale: r.stale,
            updated: r.updated.clone(),
            refresh_hint: tokengauge_core::refresh_hint(
                r.updated_iso.as_deref(),
                tokengauge_core::now_ms(),
            ),
            bar_tooltip: tokengauge_core::bar_tooltip(r, options),
            percent: tokengauge_core::panel::bar_percent(r, &config.waybar.window),
            panel: panel_spec(r, options),
            overview: tokengauge_core::panel::overview(r),
            can_launch: config.launch.command(&r.provider).is_some(),
            history: history.panel(&r.provider),
        }
    }

    #[derive(Default, Clone)]
    struct Snapshot {
        rows: Vec<Row>,
        errors: Vec<String>,
        config_error: Option<String>,
        save_error: Option<String>,
        launch_error: Option<String>,
        launching: bool,
        fetching: bool,
        /// The providers currently enabled in the config. The settings pane
        /// draws a switch for every entry in `PROVIDERS` and tests membership
        /// here; the bar-pin chips list only these.
        enabled: Vec<String>,
        primary: String,
        /// The `[panel]` options, for the settings pane's switches to read.
        panel: PanelConfig,
        pending_overview: Option<bool>,
        overview_request: u64,
        pending_providers: Vec<(String, bool)>,
        config_generation: u64,
    }

    impl Snapshot {
        fn visible_errors(&self, settings: bool, history: bool) -> impl Iterator<Item = &String> {
            let config = self.config_error.as_ref().or(self.save_error.as_ref());
            let providers = self.errors.iter().filter(move |_| !settings && !history);
            config.into_iter().chain(providers)
        }

        fn publish(&mut self, generation: u64, rows: Vec<Row>, enabled: Vec<String>) -> bool {
            if generation != self.config_generation {
                return false;
            }
            self.rows = rows;
            self.enabled = enabled;
            let enabled = &self.enabled;
            self.pending_providers
                .retain(|(provider, on)| enabled.contains(provider) != *on);
            for (provider, on) in self.pending_providers.clone() {
                self.apply_provider(&provider, on);
            }
            true
        }

        fn config_written(&mut self) {
            self.config_generation += 1;
        }

        fn provider_saved(&mut self, provider: &str, ok: bool) {
            if !ok {
                self.pending_providers.retain(|(p, _)| p != provider);
            }
        }

        fn set_provider_enabled(&mut self, provider: &str, on: bool) {
            self.pending_providers.retain(|(p, _)| p != provider);
            self.pending_providers.push((provider.to_string(), on));
            self.apply_provider(provider, on);
        }

        fn apply_provider(&mut self, provider: &str, on: bool) {
            self.enabled.retain(|p| p != provider);
            if on {
                self.enabled.push(provider.to_string());
            } else {
                self.rows
                    .retain(|row| !tokengauge_core::same_provider(&row.provider, provider));
            }
        }
    }

    #[cfg(windows)]
    /// What the tray thread and the UI thread have to agree on to make the
    /// window behave like a flyout.
    #[derive(Default)]
    struct Flyout {
        /// Keep the clicked icon in physical pixels to re-anchor a resized
        /// panel above a bottom taskbar as well as below a menu bar.
        anchor: Option<(f64, f64, f64, f64)>,
        position_pending: bool,
        /// The panel has held focus since it was last shown. Losing focus only
        /// means "the user clicked away" once it has been focused at all -
        /// otherwise the window would dismiss itself before it appeared.
        focused_once: bool,
        /// When it last dismissed itself, so the click that dismissed it does
        /// not immediately bring it back.
        hidden_at: Option<Instant>,
    }

    /// A config mutation from the settings pane, applied on the fetch thread so
    /// the UI never blocks on a file write.
    enum Action {
        Refresh,
        PanelOpened,
        SetProvider(String, bool),
        SetPrimary(String),
        SetPanel(&'static str, &'static str, Option<u64>),
    }

    #[cfg(windows)]
    pub struct TrayApp {
        shared: Arc<Mutex<Snapshot>>,
        action_tx: mpsc::Sender<Action>,
        selected: usize,
        token_tab: &'static str,
        settings_open: bool,
        /// The history screen, and which range it is showing. A second screen
        /// over the panel like the settings pane: exactly one of the three is
        /// up at a time.
        history_open: bool,
        history_range: usize,
        quit: Arc<AtomicBool>,
        tray: Option<TrayIcon>,
        _items: Vec<MenuItem>,
        last_summary: (String, Option<u8>),
        cfg_path: std::path::PathBuf,
        last_cache_poll: Instant,
        flyout: Arc<Mutex<Flyout>>,
    }

    #[cfg(windows)]
    /// The tray menu's ids, bundled so the event loop takes one of them rather
    /// than one parameter per item.
    struct MenuIds {
        show: MenuId,
        refresh: MenuId,
        sync: MenuId,
        update: MenuId,
        quit: MenuId,
    }

    #[cfg(windows)]
    impl TrayApp {
        pub fn new(cc: &eframe::CreationContext<'_>) -> Result<Self, DynErr> {
            let ctx = cc.egui_ctx.clone();

            // egui keeps `↑` and `↓` - the arrows the cost trend badge is
            // written with - in Hack alone, and puts Hack in the monospace
            // family only. Every proportional string carrying one drew a tofu
            // box until Hack became the proportional family's last fallback.
            let mut fonts = egui::FontDefinitions::default();
            if let Some(family) = fonts.families.get_mut(&egui::FontFamily::Proportional) {
                family.push("Hack".to_owned());
            }
            ctx.set_fonts(fonts);

            let mut visuals = egui::Visuals::dark();
            visuals.panel_fill = BG;
            visuals.widgets.noninteractive.bg_stroke.color = BORDER;
            visuals.widgets.inactive.weak_bg_fill = CARD;
            visuals.widgets.hovered.weak_bg_fill = BORDER;
            visuals.selection.bg_fill = BORDER;
            visuals.window_fill = BG;
            visuals.override_text_color = Some(TEXT);
            // `set_visuals` writes the style of the *current* theme only. On a
            // machine running Windows in light mode this window kept its
            // hardcoded dark fills and drew every string without an explicit
            // colour in the light theme's near-black, which is most of what
            // "the UI is broken" turned out to mean.
            ctx.set_theme(egui::ThemePreference::Dark);
            ctx.set_visuals_of(egui::Theme::Dark, visuals.clone());
            ctx.set_visuals_of(egui::Theme::Light, visuals);

            let shared = Arc::new(Mutex::new(Snapshot::default()));
            let (action_tx, action_rx) = mpsc::channel::<Action>();

            let cfg_path = default_config_path();
            if !cfg_path.exists() {
                let _ = write_default_config(&cfg_path);
            }

            // Seed from the shared cache for an instant first paint.
            load_from_cache(&shared, &cfg_path);

            // Background fetch loop.
            let cfg_path_for_app = cfg_path.clone();
            {
                let ctx = ctx.clone();
                let shared = shared.clone();
                thread::spawn(move || {
                    fetch_loop(|| ctx.request_repaint(), shared, action_rx, cfg_path)
                });
            }

            // Tray icon + menu. Left-click shows the window (not the menu).
            let menu = Menu::new();
            let show_i = MenuItem::new(tr("Show TokenGauge"), true, None);
            let refresh_i = MenuItem::new(tr("Refresh now"), true, None);
            let sync_i = MenuItem::new(tr("Set up fleet sync"), true, None);
            let update_i = MenuItem::new(tr("Update TokenGauge"), true, None);
            let quit_i = MenuItem::new(tr("Quit"), true, None);
            menu.append(&show_i)?;
            menu.append(&refresh_i)?;
            menu.append(&sync_i)?;
            menu.append(&update_i)?;
            menu.append(&quit_i)?;

            let tray = TrayIconBuilder::new()
                .with_tooltip("TokenGauge")
                .with_icon(render_icon(None, BLUE))
                .with_menu(Box::new(menu))
                .with_menu_on_left_click(false)
                .build()?;

            let quit = Arc::new(AtomicBool::new(false));

            let flyout = Arc::new(Mutex::new(Flyout::default()));

            // Handle tray/menu events on their own thread so they work even
            // while the window is hidden (the egui loop may not tick then).
            {
                let ctx = ctx.clone();
                let action_tx = action_tx.clone();
                let quit = quit.clone();
                let flyout = flyout.clone();
                let ids = MenuIds {
                    show: show_i.id().clone(),
                    refresh: refresh_i.id().clone(),
                    sync: sync_i.id().clone(),
                    update: update_i.id().clone(),
                    quit: quit_i.id().clone(),
                };
                thread::spawn(move || tray_event_loop(ctx, action_tx, quit, ids, flyout));
            }

            Ok(Self {
                shared,
                action_tx,
                selected: 0,
                token_tab: "",
                settings_open: false,
                history_open: false,
                history_range: 0,
                quit,
                tray: Some(tray),
                _items: vec![show_i, refresh_i, sync_i, update_i, quit_i],
                last_summary: Default::default(),
                cfg_path: cfg_path_for_app,
                last_cache_poll: Instant::now(),
                flyout,
            })
        }

        /// Re-read the snapshot on a short cycle, so the countdowns in the
        /// panel tick and a fetch by the daemon or another frontend lands here.
        /// Nothing is fetched: this is a file read, and the fetch loop keeps its
        /// own cadence. egui stops ticking while the window is hidden, so this
        /// runs only when there is something on screen to be wrong.
        fn repoll_cache(&mut self) {
            if self.last_cache_poll.elapsed() < Duration::from_secs(15) {
                return;
            }
            self.last_cache_poll = Instant::now();
            // A fetch in flight is about to write both the snapshot and the
            // rows; loading the one it is replacing would flash the old figures.
            if self
                .shared
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .fetching
            {
                return;
            }
            load_from_cache(&self.shared, &self.cfg_path);
        }

        /// Dismiss the flyout on focus loss or Escape.
        fn track_flyout(&mut self, ctx: &egui::Context) {
            let mut flyout = self.flyout.lock().unwrap_or_else(|e| e.into_inner());

            let focused = ctx.input(|i| i.viewport().focused).unwrap_or(true);
            if focused {
                flyout.focused_once = true;
            }
            let dismissed = ctx.input(|i| i.key_pressed(egui::Key::Escape))
                || (!focused && flyout.focused_once);
            if dismissed {
                flyout.focused_once = false;
                flyout.hidden_at = Some(Instant::now());
                ctx.send_viewport_cmd(ViewportCommand::Visible(false));
            }
        }

        fn sync_tray(&mut self, snap: &Snapshot) {
            let Some(tray) = &self.tray else { return };
            let summary = tray_summary(snap);
            if summary != self.last_summary {
                let (tip, percent) = &summary;
                let color = percent.map(usage_color).unwrap_or(BLUE);
                let _ = tray.set_icon(Some(render_icon(*percent, color)));
                let _ = tray.set_tooltip(Some(tip));
                self.last_summary = summary;
            }
        }
    }

    #[cfg(windows)]
    impl eframe::App for TrayApp {
        fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
            BG.to_normalized_gamma_f32()
        }

        // Runs before each `ui`. Handles close-to-tray and keeps the tray icon
        // fresh; tray clicks are serviced by the dedicated thread.
        fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
            self.repoll_cache();
            let snap = self
                .shared
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .clone();
            self.sync_tray(&snap);
            self.track_flyout(ctx);

            // On real quit, let the close proceed so run_native returns and
            // TrayApp/TrayIcon drop cleanly (removing the tray icon). Otherwise
            // the window just hides to the tray.
            if ctx.input(|i| i.viewport().close_requested()) && !self.quit.load(Ordering::SeqCst) {
                ctx.send_viewport_cmd(ViewportCommand::CancelClose);
                ctx.send_viewport_cmd(ViewportCommand::Visible(false));
            }
            ctx.request_repaint_after(Duration::from_millis(750));
        }

        fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
            let snap = self
                .shared
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .clone();
            if self.selected >= snap.rows.len() {
                self.selected = 0;
            }

            // Outer padding so content doesn't touch the window edges.
            egui::Frame::group(ui.style())
                .fill(BG)
                .stroke(egui::Stroke::new(0.0, Color32::TRANSPARENT))
                .inner_margin(egui::Margin::symmetric(18, 14))
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing = egui::vec2(8.0, 8.0);

                    ui.allocate_ui_with_layout(
                        egui::vec2(ui.available_width(), 28.),
                        egui::Layout::left_to_right(egui::Align::Center),
                        |ui| {
                            ui.label(RichText::new("TokenGauge").size(16.0).strong());
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    ui.spacing_mut().item_spacing.x = 4.0;
                                    let action = |text: &str, active: bool| {
                                        egui::Button::new(RichText::new(text).color(if active {
                                            BLUE
                                        } else {
                                            SUB
                                        }))
                                        .frame_when_inactive(active)
                                        .min_size(egui::vec2(28.0, 28.0))
                                        .corner_radius(6)
                                    };
                                    if ui
                                        .add(action("×", false))
                                        .on_hover_text(tr("Hide (Esc)"))
                                        .clicked()
                                    {
                                        ui.ctx().send_viewport_cmd(ViewportCommand::Visible(false));
                                    }
                                    if ui
                                        .add(action("⚙", self.settings_open))
                                        .on_hover_text(tr("Settings"))
                                        .clicked()
                                    {
                                        self.settings_open = !self.settings_open;
                                        self.history_open = false;
                                    }
                                    if ui.add(action(tr("History"), self.history_open)).clicked() {
                                        self.history_open = !self.history_open;
                                        self.settings_open = false;
                                    }
                                    let mut btn =
                                        ui.add(action("⟳", false)).on_hover_text(tr("Refresh"));
                                    if let Some(row) = snap.rows.get(self.selected) {
                                        btn = btn.on_hover_text(row.refresh_hint.as_str());
                                    }
                                    if btn.clicked() {
                                        let _ = self.action_tx.send(Action::Refresh);
                                    }
                                    if snap.fetching {
                                        ui.spinner();
                                    }
                                },
                            );
                        },
                    );
                    ui.separator();

                    let body = egui::ScrollArea::vertical()
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            if snap.rows.is_empty() && !self.settings_open {
                                ui.add_space(24.0);
                                ui.vertical_centered(|ui| {
                                    ui.label(
                                        RichText::new(tr("No usage data yet"))
                                            .size(15.0)
                                            .color(SUB),
                                    );
                                    ui.label(
                                        RichText::new(tr(
                                            "Sign in with `codex` or `claude`, then refresh.",
                                        ))
                                        .small()
                                        .color(SUB),
                                    );
                                });
                            }

                            if let Some(error) = &snap.launch_error {
                                ui.label(RichText::new(error).color(RED));
                            }
                            self.panel_body(ui, &snap);

                            let mut errors = snap
                                .visible_errors(self.settings_open, self.history_open)
                                .peekable();
                            if errors.peek().is_some() {
                                egui::Frame::group(ui.style())
                                    .fill(Color32::from_rgb(0x2a, 0x1e, 0x26))
                                    .stroke(egui::Stroke::new(1.0, RED))
                                    .corner_radius(10)
                                    .inner_margin(egui::Margin::same(12))
                                    .show(ui, |ui| {
                                        ui.label(RichText::new(tr("Errors")).strong().color(RED));
                                        ui.add_space(4.0);
                                        for e in errors {
                                            ui.label(RichText::new(e).small().color(SUB));
                                        }
                                    });
                            }
                        });
                    let height = flyout_height(body.inner_rect.top(), body.content_size.y);
                    let ctx = ui.ctx();
                    let resize = (ctx.viewport_rect().height() - height).abs() >= 1.;
                    let size = egui::vec2(PANEL_WIDTH, height);
                    if resize {
                        ctx.send_viewport_cmd(ViewportCommand::InnerSize(size));
                    }
                    let mut flyout = self.flyout.lock().unwrap_or_else(|e| e.into_inner());
                    if (resize || flyout.position_pending)
                        && let Some(rect) = flyout.anchor
                    {
                        place_flyout(ctx, rect, size);
                        flyout.position_pending = false;
                    }
                });
        }
    }

    #[cfg(windows)]
    impl TrayApp {
        fn start_button(&self, ui: &mut egui::Ui, row: &Row) -> bool {
            if !row.can_launch {
                return false;
            }
            let mut snap = self.shared.lock().unwrap_or_else(|e| e.into_inner());
            let response = ui
                .add_enabled(!snap.launching, egui::Button::new(">_").small())
                .on_hover_text(tr("Start session"));
            if response.clicked() {
                snap.launching = true;
                snap.launch_error = None;
                let shared = self.shared.clone();
                let path = self.cfg_path.clone();
                let provider = row.provider.clone();
                let ctx = ui.ctx().clone();
                thread::spawn(move || {
                    let result =
                        load_config(Some(path)).and_then(|cfg| cfg.launch.start(&provider));
                    let mut snap = shared.lock().unwrap_or_else(|e| e.into_inner());
                    snap.launching = false;
                    snap.launch_error = result.err().map(|e| e.to_string());
                    ctx.request_repaint();
                });
            }
            response.has_focus()
        }

        fn set_overview(&self, ui: &egui::Ui, overview: bool) {
            let value = if overview { "true" } else { "false" };
            let mut snap = self.shared.lock().unwrap_or_else(|e| e.into_inner());
            let request = snap.overview_request.wrapping_add(1);
            if self
                .action_tx
                .send(Action::SetPanel("overview", value, Some(request)))
                .is_ok()
            {
                snap.overview_request = request;
                snap.pending_overview = Some(overview);
                ui.ctx().request_repaint();
            }
        }

        fn panel_body(&mut self, ui: &mut egui::Ui, snap: &Snapshot) {
            if self.settings_open {
                self.settings_pane(ui, snap);
            } else if !self.history_open
                && snap.pending_overview.unwrap_or(snap.panel.overview)
                && snap.rows.len() > 1
            {
                self.overview(ui, snap);
            } else {
                self.provider_navigation(ui, snap);
                if let Some(row) = snap.rows.get(self.selected) {
                    if self.history_open {
                        self.history_pane(ui, row);
                    } else {
                        self.provider_panel(ui, row);
                    }
                }
            }
        }

        fn overview(&mut self, ui: &mut egui::Ui, snap: &Snapshot) {
            for (index, row) in snap.rows.iter().enumerate() {
                ui.push_id(index, |ui| {
                    // Use the previous pass's actual bounds, including any
                    // wrapped message, instead of guessing the provider height.
                    let hover = ui.rect_contains_pointer(ui.response().rect);
                    let mut focus = false;
                    ui.horizontal(|ui| {
                        provider_mark(ui, &row.provider);
                        let details = ui.add(
                            egui::Button::new(
                                RichText::new(tokengauge_core::provider_label(&row.provider))
                                    .size(17.)
                                    .strong(),
                            )
                            .frame_when_inactive(false),
                        );
                        focus = details.has_focus();
                        if details.clicked() {
                            self.selected = index;
                            self.set_overview(ui, false);
                        }
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            focus |= self.start_button(ui, row);
                            let (pinned, choice) = star_choice(&snap.primary, &row.provider);
                            let mut star = RichText::new(if pinned { "★" } else { "☆" });
                            if !hover && !focus && !pinned {
                                star = star.weak();
                            }
                            let pin = ui.small_button(star).on_hover_text(tr("Pin to bar"));
                            focus |= pin.has_focus();
                            if pin.clicked() {
                                let _ = self.action_tx.send(Action::SetPrimary(choice));
                            }
                            if let Some(plan) = &row.plan {
                                ui.with_layout(
                                    egui::Layout::left_to_right(egui::Align::Center),
                                    |ui| {
                                        ui.add(
                                            egui::Label::new(
                                                RichText::new(plan).small().color(SUB),
                                            )
                                            .wrap(),
                                        );
                                    },
                                );
                            }
                        });
                    });
                    for line in &row.overview {
                        overview_line(ui, line, hover || focus);
                    }
                    if index + 1 < snap.rows.len() {
                        ui.add_space(4.);
                        ui.separator();
                    }
                });
            }
        }

        fn provider_navigation(&mut self, ui: &mut egui::Ui, snap: &Snapshot) {
            let Some(row) = snap.rows.get(self.selected) else {
                return;
            };
            ui.horizontal_wrapped(|ui| {
                provider_mark(ui, &row.provider);
                self.selected = provider_arrows(ui, &snap.rows, self.selected);
                if !self.history_open {
                    self.start_button(ui, row);
                    if snap.rows.len() > 1 && ui.button(tr("Overview")).clicked() {
                        self.set_overview(ui, true);
                    }
                }
                if row.stale {
                    ui.label(RichText::new(tr("stale")).small().color(PEACH));
                }
                if let Some(plan) = &row.plan {
                    ui.label(RichText::new(plan).small().color(SUB));
                }
            });
        }

        fn provider_panel(&mut self, ui: &mut egui::Ui, row: &Row) {
            ui.scope(|ui| {
                ui.spacing_mut().item_spacing.y = 5.;
                let tabs = tokengauge_core::panel::token_tabs(&row.panel);
                let active = tokengauge_core::panel::selected_token_tab(&tabs, self.token_tab)
                    .map(|index| tabs[index]);
                let mut first = true;
                for section in &row.panel {
                    let tabbed = tabs.iter().any(|tab| tab.value == section.id);
                    if tabbed && active.is_some_and(|tab| tab.value != section.id) {
                        continue;
                    }
                    if !first {
                        ui.add_space(5.);
                        ui.separator();
                    }
                    first = false;
                    ui.add_space(5.);
                    if let Some(selected) = active.filter(|_| tabbed) {
                        ui.horizontal_wrapped(|ui| {
                            ui.label(RichText::new(selected.heading).small().strong().color(SUB));
                            for tab in &tabs {
                                if ui
                                    .selectable_label(tab.value == selected.value, tab.label)
                                    .clicked()
                                {
                                    self.token_tab = tab.value;
                                }
                            }
                        });
                    } else {
                        ui.add(
                            egui::Label::new(
                                RichText::new(section.title.as_str())
                                    .small()
                                    .strong()
                                    .color(SUB),
                            )
                            .wrap(),
                        );
                    }
                    if let Some(note) = &section.note {
                        ui.add(
                            egui::Label::new(RichText::new(note.as_str()).small().color(SUB))
                                .wrap(),
                        );
                    }
                    ui.add_space(2.0);
                    for panel_row in &section.rows {
                        match section.kind {
                            SectionKind::Meters => meter_row(ui, panel_row),
                            SectionKind::Bars => bar_row(ui, panel_row),
                            SectionKind::Rows => key_row(ui, panel_row),
                        }
                    }
                }

                if !row.updated.is_empty() && row.updated != "\u{2014}" {
                    ui.add_space(6.0);
                    ui.allocate_ui_with_layout(
                        egui::vec2(ui.available_width(), 18.),
                        egui::Layout::right_to_left(egui::Align::Center),
                        |ui| {
                            ui.label(
                                RichText::new(fill(
                                    tr("Updated {when}"),
                                    &[("when", &row.updated)],
                                ))
                                .small()
                                .color(SUB),
                            );
                        },
                    );
                }
            });
            ui.add_space(8.0);
        }

        /// The history screen: a year of spend, as a chart.
        ///
        /// Every string is the core's; the chart is the only part egui decides.
        fn history_pane(&mut self, ui: &mut egui::Ui, row: &Row) {
            let history = row.history.clone();
            if self.history_range >= history.series.len() {
                self.history_range = 0;
            }
            card(ui, |ui| {
                ui.label(RichText::new(tr("HISTORY")).small().strong().color(SUB));
                ui.add_space(6.0);

                ui.horizontal_wrapped(|ui| {
                    for (at, series) in history.series.iter().enumerate() {
                        let selected = at == self.history_range;
                        let chip = egui::Button::new(
                            RichText::new(series.label).strong().color(if selected {
                                DARK
                            } else {
                                SUB
                            }),
                        )
                        .fill(if selected { BLUE } else { CARD })
                        .corner_radius(6);
                        if ui.add(chip).clicked() {
                            self.history_range = at;
                        }
                    }
                });

                let Some(series) = history.series.get(self.history_range) else {
                    ui.add_space(6.0);
                    ui.label(RichText::new(tr("No history yet")).color(SUB));
                    return;
                };

                ui.add_space(8.0);
                ui.label(
                    RichText::new(series.token_summary.clone().unwrap_or_else(|| {
                        format!(
                            "{}  \u{b7}  {} tokens  \u{b7}  avg {}",
                            series.total_usd, series.total_tokens, series.average_usd
                        )
                    }))
                    .color(TEXT),
                );

                if series.empty {
                    ui.add_space(6.0);
                    ui.label(
                        RichText::new(tr("Nothing spent in this range"))
                            .small()
                            .color(SUB),
                    );
                } else {
                    ui.add_space(8.0);
                    draw_history_chart(ui, series);
                    ui.horizontal(|ui| {
                        if let (Some(first), Some(last)) =
                            (series.points.first(), series.points.last())
                        {
                            ui.label(RichText::new(&first.full_label).small().color(SUB));
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    ui.label(RichText::new(&last.full_label).small().color(SUB));
                                },
                            );
                        }
                    });
                }

                ui.add_space(6.0);
                let mut notes = vec![history.covers.clone()];
                notes.extend(history.notes.iter().cloned());
                ui.label(RichText::new(notes.join("  \u{b7}  ")).small().color(SUB));
            });
            ui.add_space(8.0);
        }

        /// Provider toggles and the bar pin - the same two controls the other
        /// frontends put behind their gear button.
        fn settings_pane(&mut self, ui: &mut egui::Ui, snap: &Snapshot) {
            card(ui, |ui| {
                ui.label(RichText::new(tr("PROVIDERS")).small().strong().color(SUB));
                ui.add_space(4.0);
                for provider in PROVIDERS {
                    let mut on = snap.enabled.iter().any(|p| p == provider);
                    if ui
                        .horizontal(|ui| {
                            provider_mark(ui, provider);
                            ui.checkbox(&mut on, tokengauge_core::provider_label(provider))
                                .changed()
                        })
                        .inner
                    {
                        // The fetch thread only rewrites `enabled` once a whole
                        // fetch has finished. Without this the switch snaps back
                        // for the length of that fetch, and a second click
                        // computes `on` from the stale value.
                        self.shared
                            .lock()
                            .unwrap_or_else(|e| e.into_inner())
                            .set_provider_enabled(provider, on);
                        let _ = self
                            .action_tx
                            .send(Action::SetProvider((*provider).to_string(), on));
                    }
                }

                ui.small(tr(
                    "Local counts tokens from self-hosted models in Pi, Codex and OpenCode.",
                ));
                ui.add_space(12.0);
                ui.label(RichText::new(tr("PIN TO BAR")).small().strong().color(SUB));
                ui.add_space(4.0);
                let current = if snap.primary.is_empty() {
                    "highest"
                } else {
                    snap.primary.as_str()
                };
                ui.horizontal_wrapped(|ui| {
                    for choice in
                        std::iter::once("highest").chain(snap.enabled.iter().map(String::as_str))
                    {
                        let active = choice.eq_ignore_ascii_case(current);
                        let chip = egui::Button::new(
                            RichText::new(pin_label(choice)).strong().color(if active {
                                DARK
                            } else {
                                SUB
                            }),
                        )
                        .fill(if active { BLUE } else { CARD })
                        .corner_radius(6);
                        if ui.add(chip).clicked() {
                            {
                                let mut s = self.shared.lock().unwrap_or_else(|e| e.into_inner());
                                s.primary = if choice == "highest" {
                                    String::new()
                                } else {
                                    choice.to_string()
                                };
                            }
                            let _ = self.action_tx.send(Action::SetPrimary(choice.to_string()));
                        }
                    }
                });

                ui.add_space(12.0);
                ui.label(
                    RichText::new(tr("SEVERAL CREDENTIALS"))
                        .small()
                        .strong()
                        .color(SUB),
                );
                ui.add_space(4.0);
                let mut panel = snap.panel.clone();
                let mut changed: Option<(&'static str, &'static str)> = None;
                if ui
                    .checkbox(
                        &mut panel.active_credential_only,
                        tr("Active credential only"),
                    )
                    .changed()
                {
                    changed = Some((
                        "active_credential_only",
                        bool_str(panel.active_credential_only),
                    ));
                }
                if ui
                    .checkbox(&mut panel.split_bars, tr("Split ALL PLANS bars"))
                    .changed()
                {
                    changed = Some(("split_bars", bool_str(panel.split_bars)));
                }
                ui.horizontal(|ui| {
                    ui.label(RichText::new(tr("ALL PLANS")).color(SUB));
                    for (mode, label) in [
                        (PlansTotal::Weighted, "weighted"),
                        (PlansTotal::Absolute, "absolute"),
                    ] {
                        let active = panel.plans_total == mode;
                        let chip =
                            egui::Button::new(RichText::new(label).strong().color(if active {
                                DARK
                            } else {
                                SUB
                            }))
                            .fill(if active { BLUE } else { CARD })
                            .corner_radius(6);
                        if ui.add(chip).clicked() && !active {
                            panel.plans_total = mode;
                            changed = Some(("plans_total", label));
                        }
                    }
                });
                ui.horizontal(|ui| {
                    ui.label(RichText::new(tr("Language")).color(SUB));
                    for language in [
                        LanguageSetting::Auto,
                        LanguageSetting::En,
                        LanguageSetting::Fr,
                    ] {
                        let label = language.as_str();
                        let active = panel.language == language;
                        let chip =
                            egui::Button::new(RichText::new(label).strong().color(if active {
                                DARK
                            } else {
                                SUB
                            }))
                            .fill(if active { BLUE } else { CARD })
                            .corner_radius(6);
                        if ui.add(chip).clicked() && !active {
                            panel.language = language;
                            changed = Some(("language", label));
                        }
                    }
                });
                if let Some((key, value)) = changed {
                    // Same reason as the provider switches: the fetch thread
                    // only rewrites the snapshot once it has gone round.
                    self.shared.lock().unwrap_or_else(|e| e.into_inner()).panel = panel;
                    let _ = self.action_tx.send(Action::SetPanel(key, value, None));
                }
            });
            ui.add_space(8.0);
        }
    }

    #[cfg(windows)]
    /// The bars, painted rather than laid out: egui has no bar chart, and a
    /// row of widgets would carry spacing rules this does not want.
    fn draw_history_chart(ui: &mut egui::Ui, series: &tokengauge_core::HistorySeries) {
        let (rect, _) = ui.allocate_exact_size(
            egui::vec2(ui.available_width(), 150.0),
            egui::Sense::hover(),
        );
        let n = series.points.len();
        if n == 0 || rect.width() <= 0.0 {
            return;
        }
        let painter = ui.painter_at(rect);
        // Wide steps get a gap; ninety days of bars have none to spare.
        let gap: f32 = if n <= 12 {
            2.0
        } else if n <= 31 {
            1.0
        } else {
            0.0
        };
        let width = ((rect.width() - gap * (n as f32 - 1.0)) / n as f32).max(1.0);
        for (i, point) in series.points.iter().enumerate() {
            let fraction = point.fraction.clamp(0.0, 1.0) as f32;
            // A floor of one pixel: a step that spent a little must never draw
            // as a step that spent nothing.
            let height = if fraction > 0.0 {
                (fraction * rect.height()).max(1.0)
            } else {
                0.0
            };
            if height <= 0.0 {
                continue;
            }
            let x = rect.left() + i as f32 * (width + gap);
            let bar = egui::Rect::from_min_size(
                egui::pos2(x, rect.bottom() - height),
                egui::vec2(width, height),
            );
            // The fill stays the series colour; `partial` below carries the
            // "in progress" signal on its own. Taking the dim tone as well
            // drew that step as a ghost rather than as this month so far.
            let colour = if point.tone == Tone::Critical {
                RED
            } else {
                BLUE
            };
            // The step in progress is short because it is not over, so it is
            // drawn as unfinished rather than as a fall.
            let colour = if point.partial {
                colour.gamma_multiply(0.45)
            } else {
                colour
            };
            painter.rect_filled(bar, 0.0, colour);
        }
    }

    #[cfg(windows)]
    fn bool_str(b: bool) -> &'static str {
        if b { "true" } else { "false" }
    }

    #[cfg(windows)]
    fn tone_color(tone: Tone) -> Color32 {
        match tone {
            Tone::Good => GREEN,
            Tone::Warn => YELLOW,
            Tone::Critical => RED,
            Tone::Dim => SUB,
            Tone::Normal => TEXT,
        }
    }

    #[cfg(windows)]
    /// The spec pads its sub-tables with spaces, so a tooltip only lines up in
    /// a monospace face; egui's default hover text is proportional.
    fn hover_tooltip(response: &egui::Response, tooltip: &str) {
        if tooltip.is_empty() {
            return;
        }
        response.clone().on_hover_ui(|ui| {
            // on_hover_text caps the popup at this width on its own; a sync
            // error is long enough to need the cap that on_hover_ui drops.
            ui.set_max_width(ui.spacing().tooltip_width);
            ui.label(RichText::new(tooltip).monospace());
        });
    }

    #[cfg(windows)]
    fn overview_line(ui: &mut egui::Ui, line: &tokengauge_core::panel::OverviewLine, reveal: bool) {
        let response = ui.vertical(|ui| {
            let color = tone_color(line.tone);
            let Some(fraction) = line.fraction else {
                ui.add(
                    egui::Label::new(
                        RichText::new(format!("{} {}", line.label, line.value)).color(color),
                    )
                    .wrap(),
                );
                return;
            };
            ui.spacing_mut().item_spacing.y = 4.;
            // Lay out the reset first. Reserve the percentage even when
            // hidden so revealing it cannot reflow a long window name.
            ui.horizontal(|ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.scope(|ui| {
                        ui.set_max_width(ui.available_width() * 0.5);
                        ui.add(egui::Label::new(RichText::new(&line.reset).color(SUB)).truncate());
                    });
                    ui.with_layout(
                        egui::Layout::left_to_right(egui::Align::Center).with_main_wrap(true),
                        |ui| {
                            ui.add(egui::Label::new(&line.label).wrap());
                            ui.add_visible(
                                reveal || line.tone == Tone::Critical,
                                egui::Label::new(RichText::new(&line.value).color(color).strong())
                                    .extend(),
                            );
                        },
                    );
                });
            });
            usage_track(ui, fraction, color, line.marker);
        });
        hover_tooltip(&response.response, &line.tooltip);
    }

    #[cfg(windows)]
    fn usage_track(ui: &mut egui::Ui, fraction: f64, color: Color32, marker: Option<f64>) {
        let (track, _) =
            ui.allocate_exact_size(egui::vec2(ui.available_width(), 6.), egui::Sense::hover());
        fill_track(ui.painter(), track, fraction, color);
        if let Some(marker) = marker {
            ui.painter().vline(
                track.left() + track.width() * marker.clamp(0., 1.) as f32,
                track.expand(2.).y_range(),
                (1.5, TEXT),
            );
        }
    }

    #[cfg(windows)]
    fn fill_track(painter: &egui::Painter, track: egui::Rect, fraction: f64, color: Color32) {
        painter.rect_filled(track, 3., BORDER);
        if fraction > 0. {
            let mut used = track;
            used.set_width(track.width() * fraction.min(1.) as f32);
            painter.rect_filled(used, 3., color);
        }
    }

    #[cfg(windows)]
    fn meter_row(ui: &mut egui::Ui, row: &tokengauge_core::PanelRow) {
        let meter = ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 4.;
            let color = tone_color(row.tone);
            ui.horizontal(|ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(RichText::new(&row.value).size(14.).strong().color(color));
                    ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                        ui.add(
                            egui::Label::new(RichText::new(&row.label).size(14.).strong()).wrap(),
                        );
                    });
                });
            });
            if !row.segments.is_empty() {
                split_bar(ui, &row.segments);
            } else if let Some(fraction) = row.fraction {
                usage_track(ui, fraction, color, None);
            }
            if !row.footnote.is_empty() || !row.badge.is_empty() {
                ui.horizontal_wrapped(|ui| {
                    if !row.footnote.is_empty() {
                        ui.label(RichText::new(&row.footnote).size(12.).color(SUB));
                    }
                    if !row.badge.is_empty() {
                        ui.label(
                            RichText::new(&row.badge)
                                .size(12.)
                                .color(tone_color(row.badge_tone)),
                        );
                    }
                });
            }
        });
        hover_tooltip(&meter.response, &row.tooltip);
        ui.add_space(5.);
    }

    #[cfg(windows)]
    fn split_bar(ui: &mut egui::Ui, segments: &[tokengauge_core::Segment]) {
        let (rect, _) =
            ui.allocate_exact_size(egui::vec2(ui.available_width(), 6.), egui::Sense::hover());
        let painter = ui.painter_at(rect);
        let gap = 3.0_f32.min(rect.width() / (2. * segments.len() as f32));
        let usable = rect.width() - gap * (segments.len() - 1) as f32;
        let mut x = rect.left();
        for seg in segments {
            let w = seg.width as f32 * usable;
            let track =
                egui::Rect::from_min_size(egui::pos2(x, rect.top()), egui::vec2(w, rect.height()));
            fill_track(&painter, track, seg.fraction, tone_color(seg.tone));
            x += w + gap;
        }
    }

    #[cfg(windows)]
    /// One line per row with the share bar filling the row behind the text.
    fn bar_row(ui: &mut egui::Ui, row: &tokengauge_core::PanelRow) {
        let fraction = (row.fraction.unwrap_or(0.0) as f32).clamp(0.0, 1.0);
        let value = if row.suffix.is_empty() {
            row.value.clone()
        } else {
            format!("{}  \u{b7}  {}", row.value, row.suffix)
        };
        let height = 20.0;
        let (rect, response) = ui.allocate_exact_size(
            egui::vec2(ui.available_width(), height),
            egui::Sense::hover(),
        );
        let painter = ui.painter();
        painter.rect_filled(rect, 4.0, CARD);
        if fraction > 0.0 {
            let mut filled = rect;
            filled.set_width(rect.width() * fraction);
            painter.rect_filled(filled, 4.0, BORDER);
        }
        let color = if row.emphasized { TEXT } else { SUB };
        painter.text(
            rect.left_center() + egui::vec2(8.0, 0.0),
            egui::Align2::LEFT_CENTER,
            &row.label,
            egui::FontId::proportional(12.0),
            color,
        );
        painter.text(
            rect.right_center() - egui::vec2(8.0, 0.0),
            egui::Align2::RIGHT_CENTER,
            &value,
            egui::FontId::monospace(12.0),
            color,
        );
        hover_tooltip(&response, &row.tooltip);
    }

    #[cfg(windows)]
    fn key_row(ui: &mut egui::Ui, row: &tokengauge_core::PanelRow) {
        let line = ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 2.;
            ui.horizontal(|ui| {
                ui.label(RichText::new(&row.label).color(SUB));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(RichText::new(&row.value).strong());
                });
            });
            if !row.badge.is_empty() || !row.suffix.is_empty() {
                ui.horizontal_wrapped(|ui| {
                    if !row.badge.is_empty() {
                        ui.label(
                            RichText::new(&row.badge)
                                .size(12.)
                                .color(tone_color(row.badge_tone)),
                        );
                    }
                    if !row.suffix.is_empty() {
                        ui.label(RichText::new(&row.suffix).size(12.).color(SUB));
                    }
                });
            }
        });
        hover_tooltip(&line.response, &row.tooltip);
    }

    #[cfg(windows)]
    fn card<R>(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui) -> R) {
        egui::Frame::group(ui.style())
            .fill(CARD)
            .stroke(egui::Stroke::new(1.0, BORDER))
            .corner_radius(10)
            .inner_margin(egui::Margin::same(14))
            .show(ui, add);
    }

    #[cfg(windows)]
    /// Tray-icon palette for a usage percentage. `Tone::for_percent` owns where
    /// the tiers fall; the split inside critical is this icon's own, because a
    /// number on a 16px glyph needs the last stretch to read differently from
    /// the rest of the red band.
    fn usage_color(p: u8) -> Color32 {
        match Tone::for_percent(p) {
            Tone::Good => GREEN,
            Tone::Warn => YELLOW,
            Tone::Critical if p < 95 => PEACH,
            _ => RED,
        }
    }

    #[cfg(windows)]
    /// The pin picker's label for a choice. "highest" is the absence of a pin,
    /// and the four frontends called it four things - "Auto", "Highest",
    /// "Highest usage" and the raw id - for one setting.
    fn pin_label(choice: &str) -> String {
        if choice == "highest" {
            return tr("Highest usage").to_string();
        }
        tokengauge_core::provider_label(choice).to_string()
    }

    fn star_choice(primary: &str, provider: &str) -> (bool, String) {
        let pinned = !primary.is_empty() && tokengauge_core::same_provider(provider, primary);
        let choice = if pinned {
            "highest".into()
        } else {
            tokengauge_core::provider_id(provider)
                .map_or_else(|| provider.to_lowercase(), str::to_string)
        };
        (pinned, choice)
    }

    /// Only rasterize the bundled catalog. The Mac SVG parser misreads
    /// compact arc commands in some of these paths.
    fn raster_mark(name: &str) -> Option<resvg::tiny_skia::Pixmap> {
        let svg = tokengauge_core::provider_icon_svg(name)?;
        let tree = resvg::usvg::Tree::from_str(&svg, &Default::default()).ok()?;
        let mut pixels = resvg::tiny_skia::Pixmap::new(48, 48)?;
        let scale = 48. / tree.size().width().max(tree.size().height());
        let mut transform = resvg::tiny_skia::Transform::from_scale(scale, scale);
        transform.tx = (48. - tree.size().width() * scale) / 2.;
        transform.ty = (48. - tree.size().height() * scale) / 2.;
        resvg::render(&tree, transform, &mut pixels.as_mut());
        Some(pixels)
    }

    #[cfg(windows)]
    fn provider_mark(ui: &mut egui::Ui, name: &str) {
        let key = egui::Id::new(("provider-mark", name));
        let cached = ui.ctx().data(|d| d.get_temp::<egui::TextureHandle>(key));
        let texture = cached.or_else(|| {
            let pixels = raster_mark(name)?;
            let image = egui::ColorImage::from_rgba_premultiplied([48, 48], pixels.data());
            let texture = ui
                .ctx()
                .load_texture(name, image, egui::TextureOptions::LINEAR);
            ui.ctx().data_mut(|d| d.insert_temp(key, texture.clone()));
            Some(texture)
        });
        if let Some(texture) = texture {
            ui.image((texture.id(), egui::vec2(17., 17.)));
        } else {
            ui.label("●");
        }
    }

    #[cfg(windows)]
    fn provider_arrows(ui: &mut egui::Ui, rows: &[Row], selected: usize) -> usize {
        let count = rows.len();
        let mut next = selected;
        if count > 1
            && ui
                .button("‹")
                .on_hover_text(tr("Previous provider"))
                .clicked()
        {
            next = (selected + count - 1) % count;
        }
        ui.strong(tokengauge_core::provider_label(&rows[selected].provider));
        if count > 1 && ui.button("›").on_hover_text(tr("Next provider")).clicked() {
            next = (selected + 1) % count;
        }
        if next != selected {
            ui.ctx().request_discard("provider arrow");
        }
        next
    }

    fn bar_provider(snap: &Snapshot) -> (Option<&str>, Option<&Row>) {
        let favorite = snap
            .rows
            .iter()
            .find(|r| tokengauge_core::same_provider(&r.provider, &snap.primary));
        if favorite.is_none()
            && snap
                .enabled
                .iter()
                .any(|id| id.eq_ignore_ascii_case(&snap.primary))
        {
            return (Some(&snap.primary), None);
        }
        let row = favorite.or_else(|| snap.rows.iter().rev().max_by_key(|r| r.percent));
        (row.map(|r| r.provider.as_str()), row)
    }

    fn tray_summary(snap: &Snapshot) -> (String, Option<u8>) {
        let (provider, row) = bar_provider(snap);
        let Some(row) = row else {
            let title = provider
                .map(tokengauge_core::provider_label)
                .unwrap_or_else(|| tr("TokenGauge - no data"));
            return (title.into(), None);
        };
        let tip = &row.bar_tooltip;
        let mut lines = vec![tip.title.clone()];
        lines.extend(
            tip.lines
                .iter()
                .map(|line| format!("{}: {}", line.label, line.value)),
        );
        (lines.join("\n"), row.percent)
    }

    // --- Tray icon rendering (percentage drawn with a tiny 3x5 bitmap font) -------

    #[cfg(windows)]
    fn render_icon(number: Option<u8>, color: Color32) -> Icon {
        const W: usize = 32;
        const H: usize = 32;
        let mut px = vec![0u8; W * H * 4];
        // Rounded-ish filled square in `color`.
        for y in 0..H {
            for x in 0..W {
                let corner = !(3..W - 3).contains(&x) && !(3..H - 3).contains(&y);
                let i = (y * W + x) * 4;
                if !corner {
                    px[i] = color.r();
                    px[i + 1] = color.g();
                    px[i + 2] = color.b();
                    px[i + 3] = 255;
                }
            }
        }
        if let Some(n) = number {
            draw_number(&mut px, W, H, &n.to_string(), DARK);
        }
        Icon::from_rgba(px, W as u32, H as u32).expect("valid icon")
    }

    #[cfg(windows)]
    fn digit_rows(c: char) -> Option<[u8; 5]> {
        Some(match c {
            '0' => [0b111, 0b101, 0b101, 0b101, 0b111],
            '1' => [0b010, 0b110, 0b010, 0b010, 0b111],
            '2' => [0b111, 0b001, 0b111, 0b100, 0b111],
            '3' => [0b111, 0b001, 0b111, 0b001, 0b111],
            '4' => [0b101, 0b101, 0b111, 0b001, 0b001],
            '5' => [0b111, 0b100, 0b111, 0b001, 0b111],
            '6' => [0b111, 0b100, 0b111, 0b101, 0b111],
            '7' => [0b111, 0b001, 0b010, 0b100, 0b100],
            '8' => [0b111, 0b101, 0b111, 0b101, 0b111],
            '9' => [0b111, 0b101, 0b111, 0b001, 0b111],
            _ => return None,
        })
    }

    #[cfg(windows)]
    fn draw_number(px: &mut [u8], w: usize, h: usize, s: &str, color: Color32) {
        let len = s.chars().count().max(1) as i32;
        // Fit width `scale*(4*len-1) <= 28` and height `5*scale <= 24`.
        let scale = ((28 / (4 * len - 1)).min(24 / 5)).clamp(1, 6) as usize;
        let dw = 3 * scale;
        let gap = scale;
        let total = (len as usize) * dw + (len as usize - 1) * gap;
        let mut x0 = w.saturating_sub(total) / 2;
        let y0 = h.saturating_sub(5 * scale) / 2;
        for c in s.chars() {
            if let Some(rows) = digit_rows(c) {
                for (r, row) in rows.iter().enumerate() {
                    for col in 0..3 {
                        if row & (0b100 >> col) != 0 {
                            for dy in 0..scale {
                                for dx in 0..scale {
                                    let x = x0 + col * scale + dx;
                                    let y = y0 + r * scale + dy;
                                    if x < w && y < h {
                                        let i = (y * w + x) * 4;
                                        px[i] = color.r();
                                        px[i + 1] = color.g();
                                        px[i + 2] = color.b();
                                        px[i + 3] = 255;
                                    }
                                }
                            }
                        }
                    }
                }
            }
            x0 += dw + gap;
        }
    }

    #[cfg(windows)]
    fn show_window(ctx: &egui::Context) {
        ctx.send_viewport_cmd(ViewportCommand::Visible(true));
        ctx.send_viewport_cmd(ViewportCommand::Focus);
        ctx.request_repaint();
    }

    #[cfg(windows)]
    fn flyout_height(body_top: f32, content_height: f32) -> f32 {
        // Match the outer frame's bottom inset. Leave room for the empty
        // state and let the scroll area handle content beyond the cap.
        (body_top + content_height + 14.)
            .ceil()
            .clamp(150., PANEL_HEIGHT)
    }

    #[cfg(windows)]
    /// Put the panel against the tray icon it was opened from: centred on the
    /// icon and above it, which is where the taskbar is on all but a minority
    /// of setups. When there is no room above (a taskbar at the top), it drops
    /// below the icon instead, and either way it is kept on the monitor.
    ///
    /// The icon rectangle arrives in physical pixels and every viewport command
    /// speaks points, so nothing here is right on a scaled display without the
    /// conversion.
    fn place_flyout(ctx: &egui::Context, (x, y, w, h): (f64, f64, f64, f64), size: egui::Vec2) {
        let ppp = ctx.pixels_per_point().max(0.1);

        let icon_center_x = ((x + w / 2.0) as f32) / ppp;
        let icon_top = (y as f32) / ppp;
        let icon_bottom = ((y + h) as f32) / ppp;

        let mut pos = egui::pos2(
            icon_center_x - size.x / 2.0,
            icon_top - size.y - PANEL_MARGIN,
        );
        if pos.y < PANEL_MARGIN {
            pos.y = icon_bottom + PANEL_MARGIN;
        }
        if let Some(monitor) = ctx.input(|i| i.viewport().monitor_size) {
            pos.x = pos.x.clamp(
                PANEL_MARGIN,
                (monitor.x - size.x - PANEL_MARGIN).max(PANEL_MARGIN),
            );
            pos.y = pos.y.clamp(
                PANEL_MARGIN,
                (monitor.y - size.y - PANEL_MARGIN).max(PANEL_MARGIN),
            );
        } else {
            pos.x = pos.x.max(PANEL_MARGIN);
            pos.y = pos.y.max(PANEL_MARGIN);
        }
        ctx.send_viewport_cmd(ViewportCommand::OuterPosition(pos));
    }

    /// Open the TUI on its sync screen.
    fn spawn_sync_setup() {
        spawn_tui(&["--sync"]);
    }

    /// Run the TUI where the user can see it.
    ///
    /// On Windows it is spawned directly: the console it opens is the
    /// terminal. A macOS GUI child has no terminal at all, so it goes through
    /// the launcher every other frontend's "open" button uses.
    ///
    /// Whether anything was started, so the update item knows whether it may
    /// quit.
    fn spawn_tui(args: &[&str]) -> bool {
        #[cfg(windows)]
        {
            tui_command().args(args).spawn().is_ok()
        }
        #[cfg(target_os = "macos")]
        {
            load_config(Some(default_config_path())).is_ok_and(|config| {
                let command = tokengauge_core::launch::tui_command_with(&config, args);
                tokengauge_core::launch::spawn_shell(&command)
            })
        }
    }

    /// The installed TUI beside this binary, falling back to `PATH`.
    #[cfg(windows)]
    fn tui_command() -> std::process::Command {
        let beside = std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(|d| d.join("tokengauge-tui.exe")))
            .filter(|p| p.exists());
        match beside {
            Some(p) => std::process::Command::new(p),
            None => std::process::Command::new("tokengauge-tui"),
        }
    }

    /// Running from TokenGauge.app, which updates by being replaced whole: a
    /// binary swapped inside a signed bundle breaks its signature, and macOS
    /// then calls the app damaged.
    #[cfg(target_os = "macos")]
    fn in_app_bundle() -> bool {
        std::env::current_exe().is_ok_and(|exe| {
            exe.ancestors()
                .any(|dir| dir.extension().is_some_and(|ext| ext == "app"))
        })
    }

    /// Spawn `tokengauge-tui --update` (which owns the self-update code) to
    /// download the latest release and replace the installed binaries.
    fn spawn_update() -> bool {
        spawn_tui(&["--update"])
    }

    #[cfg(windows)]
    fn tray_event_loop(
        ctx: egui::Context,
        action_tx: mpsc::Sender<Action>,
        quit: Arc<AtomicBool>,
        ids: MenuIds,
        flyout: Arc<Mutex<Flyout>>,
    ) {
        let menu_rx = MenuEvent::receiver();
        let tray_rx = TrayIconEvent::receiver();
        loop {
            while let Ok(ev) = menu_rx.try_recv() {
                if ev.id == ids.show {
                    show_window(&ctx);
                    let _ = action_tx.send(Action::PanelOpened);
                } else if ev.id == ids.refresh {
                    let _ = action_tx.send(Action::Refresh);
                } else if ev.id == ids.sync {
                    spawn_sync_setup();
                } else if ev.id == ids.update {
                    // Quit as well: this binary is one of the two the update
                    // replaces. An MSI install goes through msiexec, which
                    // cannot replace a file this process holds open and would
                    // stop to ask about it; and even on the in-place path a
                    // tray left running keeps executing the old code until it
                    // is restarted anyway.
                    if spawn_update() {
                        quit.store(true, Ordering::SeqCst);
                        ctx.send_viewport_cmd(ViewportCommand::Close);
                        ctx.request_repaint();
                    }
                } else if ev.id == ids.quit {
                    // Ask the app to close so Drop runs (removes the tray icon)
                    // instead of exiting the process abruptly.
                    quit.store(true, Ordering::SeqCst);
                    ctx.send_viewport_cmd(ViewportCommand::Close);
                    ctx.request_repaint();
                }
            }
            while let Ok(ev) = tray_rx.try_recv() {
                if let TrayIconEvent::Click {
                    button: MouseButton::Left,
                    rect,
                    ..
                } = ev
                {
                    let mut flyout = flyout.lock().unwrap_or_else(|e| e.into_inner());
                    // Windows blurs the panel before it delivers the click that
                    // caused the blur, so the panel has already dismissed
                    // itself by now. Reopening it here would make the icon a
                    // button that can only ever open.
                    if flyout
                        .hidden_at
                        .is_some_and(|at| at.elapsed() < REOPEN_GRACE)
                    {
                        flyout.hidden_at = None;
                        continue;
                    }
                    flyout.hidden_at = None;
                    flyout.focused_once = false;
                    flyout.position_pending = true;
                    flyout.anchor = Some((
                        rect.position.x,
                        rect.position.y,
                        f64::from(rect.size.width),
                        f64::from(rect.size.height),
                    ));
                    drop(flyout);
                    show_window(&ctx);
                    let _ = action_tx.send(Action::PanelOpened);
                }
            }
            thread::sleep(Duration::from_millis(120));
        }
    }

    /// Rebuild the rows from the snapshot on disk, without fetching anything.
    ///
    /// Both the first paint and the tick below go through here: it is what
    /// picks up a fetch the daemon or another frontend made, and what makes the
    /// reset countdowns move. A countdown is measured against the clock at the
    /// moment a row is built, so it only advances when the rows are built
    /// again - the instant it counts down to is absolute, which is why a
    /// snapshot minutes old still yields the right one.
    fn load_from_cache(shared: &Mutex<Snapshot>, cfg_path: &std::path::Path) {
        let generation = shared
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .config_generation;
        let Ok(config) = load_config(Some(cfg_path.to_path_buf())) else {
            return;
        };
        let Ok(cached) = read_cache_full(&config.cache_file) else {
            return;
        };
        let (mut payloads, mut errors, costs) = cached.into_parts();
        retain_enabled(&mut payloads, &mut errors, &config.providers);
        let history = HistoryInputs::load(&config);
        let rows = payload_to_rows_with_costs(payloads, &costs)
            .iter()
            .map(|r| to_row(r, &history, &config))
            .collect();
        let mut s = shared.lock().unwrap_or_else(|e| e.into_inner());
        if !s.publish(
            generation,
            rows,
            config
                .providers
                .enabled_providers()
                .into_iter()
                .map(str::to_string)
                .collect(),
        ) {
            return;
        }
        s.primary = config.waybar.primary.clone().unwrap_or_default();
        s.panel = config.panel.clone();
        s.config_error = None;
        s.errors = errors.iter().map(ToString::to_string).collect();
    }

    fn fetch_loop(
        repaint: impl Fn(),
        shared: Arc<Mutex<Snapshot>>,
        action_rx: mpsc::Receiver<Action>,
        cfg_path: std::path::PathBuf,
    ) {
        // Include a visible launch in the first pass, even if a failed
        // cache write would make another open immediately look stale.
        let mut forced = !std::env::args().any(|arg| arg == "--hidden")
            && load_config(Some(cfg_path.clone()))
                .is_ok_and(|config| panel_open_wants_fetch(&config));
        loop {
            let mut refresh_secs = 600u64;
            let generation = shared
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .config_generation;
            match load_config(Some(cfg_path.clone())) {
                // A daemon, or the TUI, fetched recently enough: serve what it
                // wrote rather than asking every provider again.
                Ok(config) if !forced && !cache_is_stale(&config) => {
                    refresh_secs = config.refresh_secs.max(30);
                    load_from_cache(&shared, &cfg_path);
                }
                Ok(config) => {
                    shared.lock().unwrap_or_else(|e| e.into_inner()).fetching = true;
                    repaint();
                    refresh_secs = config.refresh_secs.max(30);
                    let mut result = fetch_all_providers(&config);
                    let _ = write_cache_full(
                        &config.cache_file,
                        &mut result.payloads,
                        &result.errors,
                        &result.costs,
                        &config,
                        Some(&result.sync),
                        Some(&result.store),
                    );
                    let errors = result.errors.iter().map(ToString::to_string).collect();
                    let history = HistoryInputs::load(&config);
                    let rows = payload_to_rows_with_costs(result.payloads, &result.costs)
                        .iter()
                        .map(|r| to_row(r, &history, &config))
                        .collect();
                    let mut s = shared.lock().unwrap_or_else(|e| e.into_inner());
                    if s.publish(
                        generation,
                        rows,
                        config
                            .providers
                            .enabled_providers()
                            .into_iter()
                            .map(str::to_string)
                            .collect(),
                    ) {
                        s.config_error = None;
                        s.errors = errors;
                        s.primary = config.waybar.primary.clone().unwrap_or_default();
                        s.panel = config.panel.clone();
                    }
                }
                // Surface a bad config instead of silently showing stale data -
                // there's no console to see the failure otherwise.
                Err(e) => {
                    let mut s = shared.lock().unwrap_or_else(|e| e.into_inner());
                    s.config_error = Some(format!("config: {e}"));
                }
            }

            {
                shared.lock().unwrap_or_else(|e| e.into_inner()).fetching = false;
            }
            repaint();

            // A settings change rewrites the config and falls straight through
            // to the next fetch, so the pane never shows a toggle the config
            // does not yet carry.
            // Every iteration of this loop costs a full fetch of every
            // provider, staggered by `stagger_ms` to stay clear of 429s. Taking
            // one action per iteration would make a user flipping three
            // switches pay for three fetch cycles, so drain whatever else is
            // already queued before falling through to the fetch.
            let queued: Vec<Action> = action_rx
                .recv_timeout(Duration::from_secs(refresh_secs))
                .into_iter()
                .chain(action_rx.try_iter())
                .collect();
            forced = queued.iter().any(|a| matches!(a, Action::Refresh))
                || (queued.iter().any(|a| matches!(a, Action::PanelOpened))
                    && load_config(Some(cfg_path.clone()))
                        .is_ok_and(|config| panel_open_wants_fetch(&config)));
            for action in queued {
                let view = match &action {
                    Action::SetPanel("overview", value, Some(request)) => {
                        Some((*value == "true", *request))
                    }
                    _ => None,
                };
                let result = match action {
                    Action::SetProvider(name, enable) => {
                        let saved = config_set_oauth_provider(&cfg_path, &name, enable);
                        shared
                            .lock()
                            .unwrap_or_else(|e| e.into_inner())
                            .provider_saved(&name, saved.is_ok());
                        saved
                    }
                    Action::SetPrimary(name) => {
                        config_set_primary(&cfg_path, (name != "highest").then_some(name.as_str()))
                    }
                    // Nothing refetches for a panel option, so the other
                    // frontends hear about it only through the revision.
                    Action::SetPanel(key, value, _) => config_set_panel(&cfg_path, key, value)
                        .inspect(|()| {
                            if let Ok(config) = load_config(Some(cfg_path.clone())) {
                                tokengauge_core::bump_revision(&config.cache_file);
                            }
                            // Only a Unix machine runs the daemon this reloads.
                            #[cfg(unix)]
                            tokengauge_core::signal_daemon_reload();
                        }),
                    Action::Refresh | Action::PanelOpened => continue,
                };
                let mut s = shared.lock().unwrap_or_else(|e| e.into_inner());
                s.config_written();
                if let Some((overview, request)) = view {
                    if result.is_ok() {
                        s.panel.overview = overview;
                    }
                    if s.overview_request == request {
                        s.pending_overview = None;
                    }
                }
                s.save_error = result.err().map(|e| format!("config: {e}"));
            }
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        fn row(provider: &str, percent: Option<u8>) -> Row {
            let mut row = Row {
                provider: provider.into(),
                percent,
                ..Default::default()
            };
            row.bar_tooltip.title = provider.into();
            row
        }

        // Recreate the same input as tests/qml/fixtures/panel.json without
        // a real provider, cache directory, network call or local credentials.
        #[test]
        fn recorded_panel_matches_the_native_tray() {
            tokengauge_core::i18n::with_language(tokengauge_core::i18n::Language::En, || {
                let cache: tokengauge_core::CachedData =
                    serde_json::from_str(&crate::recording::seed()).unwrap();
                let fixture = crate::recording::expected();
                let mut config = TokenGaugeConfig::default();
                config.waybar.window = tokengauge_core::WaybarWindow::Weekly;
                config.panel.overview = true;
                let history = HistoryInputs {
                    store: Default::default(),
                    prices: Default::default(),
                    note: None,
                };
                let rows = payload_to_rows_with_costs(cache.payloads().to_vec(), &cache.costs())
                    .iter()
                    .map(|r| to_row(r, &history, &config))
                    .collect::<Vec<_>>();
                let snap = Snapshot {
                    rows,
                    primary: "claude".into(),
                    enabled: vec!["claude".into(), "codex".into()],
                    panel: config.panel,
                    ..Default::default()
                };
                let expected = fixture["rows"].as_array().unwrap();
                assert_eq!(snap.rows.len(), expected.len());
                for (row, want) in snap.rows.iter().zip(expected) {
                    assert_eq!(row.provider, want["provider"]);
                    assert_eq!(row.plan.as_deref(), want["plan_label"].as_str());
                    assert_eq!(row.percent.map(u64::from), want["bar"]["percent"].as_u64());
                    assert_eq!(
                        row.overview.len(),
                        want["overview"].as_array().unwrap().len()
                    );
                    for (line, reference) in row
                        .overview
                        .iter()
                        .zip(want["overview"].as_array().unwrap())
                    {
                        assert_eq!(line.label, reference["label"]);
                        assert_eq!(line.value, reference["value"]);
                    }
                    let groups = want["panel"].as_array().unwrap();
                    assert_eq!(row.panel.len(), groups.len());
                    for (group, reference) in row.panel.iter().zip(groups) {
                        assert_eq!(group.id, reference["id"]);
                        assert_eq!(serde_json::json!(group.kind), reference["kind"]);
                        let lines = reference["rows"].as_array().unwrap();
                        assert_eq!(group.rows.len(), lines.len());
                        for (line, reference) in group.rows.iter().zip(lines) {
                            assert_eq!(line.label, reference["label"]);
                            assert_eq!(line.value, reference["value"]);
                            assert_eq!(serde_json::json!(line.segments), reference["segments"]);
                        }
                    }
                }
                #[cfg(target_os = "macos")]
                mac::check_recording(&snap);
                #[cfg(windows)]
                check_egui(&snap);
            });
        }

        #[test]
        fn the_tray_number_and_tooltip_follow_the_same_favorite() {
            let mut snap = Snapshot {
                rows: vec![
                    row("Codex", Some(37)),
                    row("Claude", Some(80)),
                    row("Local", None),
                ],
                primary: "codex".into(),
                ..Default::default()
            };
            assert_eq!(tray_summary(&snap), ("Codex".into(), Some(37)));
            snap.primary = "local".into();
            assert_eq!(tray_summary(&snap), ("Local".into(), None));
            snap.primary.clear();
            assert_eq!(tray_summary(&snap), ("Claude".into(), Some(80)));
            snap.primary = "Grok".into();
            assert_eq!(tray_summary(&snap), ("Claude".into(), Some(80)));
            snap.enabled.push("grok".into());
            assert_eq!(tray_summary(&snap), ("Grok".into(), None));
        }

        #[test]
        fn disabling_a_provider_drops_its_reading_from_the_tray_at_once() {
            let mut snap = Snapshot {
                rows: vec![row("Codex", Some(90)), row("Claude", Some(30))],
                enabled: vec!["codex".into(), "claude".into()],
                primary: "codex".into(),
                ..Default::default()
            };
            assert_eq!(tray_summary(&snap), ("Codex".into(), Some(90)));
            snap.set_provider_enabled("codex", false);
            assert_eq!(snap.enabled, ["claude"]);
            assert_eq!(tray_summary(&snap), ("Claude".into(), Some(30)));
            snap.primary.clear();
            assert_eq!(tray_summary(&snap), ("Claude".into(), Some(30)));
            snap.primary = "codex".into();
            snap.set_provider_enabled("codex", true);
            assert_eq!(tray_summary(&snap), ("Codex".into(), None));
        }

        #[test]
        fn a_fetch_in_flight_cannot_restore_a_provider_switched_off() {
            let fetched = || vec![row("Codex", Some(90)), row("Claude", Some(30))];
            let both = || vec!["codex".to_string(), "claude".to_string()];
            let mut snap = Snapshot::default();
            snap.publish(0, fetched(), both());
            snap.set_provider_enabled("codex", false);
            snap.publish(0, fetched(), both());
            assert_eq!(snap.enabled, ["claude"]);
            assert_eq!(tray_summary(&snap), ("Claude".into(), Some(30)));
            snap.provider_saved("codex", true);
            snap.publish(0, fetched(), both());
            assert_eq!(snap.enabled, ["claude"]);
            assert_eq!(tray_summary(&snap), ("Claude".into(), Some(30)));
            snap.publish(0, vec![row("Claude", Some(30))], vec!["claude".into()]);
            assert_eq!(tray_summary(&snap), ("Claude".into(), Some(30)));
            snap.publish(0, fetched(), both());
            assert_eq!(tray_summary(&snap), ("Codex".into(), Some(90)));
        }

        #[test]
        fn a_cache_read_from_before_a_save_cannot_restore_the_old_config() {
            let fetched = || vec![row("Codex", Some(90)), row("Claude", Some(30))];
            let both = || vec!["codex".to_string(), "claude".to_string()];
            let mut snap = Snapshot::default();
            snap.publish(0, fetched(), both());
            let cache_read = snap.config_generation;
            snap.set_provider_enabled("codex", false);
            snap.provider_saved("codex", true);
            snap.config_written();
            let fetch_read = snap.config_generation;
            assert!(snap.publish(
                fetch_read,
                vec![row("Claude", Some(30))],
                vec!["claude".into()]
            ));
            assert!(!snap.publish(cache_read, fetched(), both()));
            assert_eq!(snap.enabled, ["claude"]);
            assert_eq!(tray_summary(&snap), ("Claude".into(), Some(30)));
        }

        #[test]
        fn a_failed_provider_save_shows_the_saved_config_again() {
            let fetched = || vec![row("Codex", Some(90)), row("Claude", Some(30))];
            let both = || vec!["codex".to_string(), "claude".to_string()];
            let mut snap = Snapshot::default();
            snap.publish(0, fetched(), both());
            snap.set_provider_enabled("codex", false);
            snap.provider_saved("codex", false);
            snap.publish(0, fetched(), both());
            assert_eq!(tray_summary(&snap), ("Codex".into(), Some(90)));
        }

        #[test]
        fn the_tray_matches_ids_against_row_labels() {
            let label = tokengauge_core::provider_label("opencode");
            let mut snap = Snapshot {
                rows: vec![
                    row("Codex", Some(90)),
                    row(label, Some(80)),
                    row("Claude", Some(30)),
                ],
                enabled: vec!["codex".into(), "opencode".into(), "claude".into()],
                ..Default::default()
            };
            snap.primary = "opencode".into();
            assert_eq!(tray_summary(&snap), (label.into(), Some(80)));
            snap.primary.clear();
            snap.set_provider_enabled("opencode", false);
            snap.set_provider_enabled("codex", false);
            assert_eq!(tray_summary(&snap), ("Claude".into(), Some(30)));
        }

        #[test]
        fn the_overview_star_reads_and_pins_a_row_by_its_id() {
            assert_eq!(
                star_choice("opencode", "opencode Go"),
                (true, "highest".into())
            );
            assert_eq!(star_choice("", "opencode Go"), (false, "opencode".into()));
            assert_eq!(star_choice("claude", "Codex"), (false, "codex".into()));
        }

        #[test]
        fn settings_show_config_failures_without_provider_errors() {
            let mut snap = Snapshot {
                errors: vec!["Claude: unavailable".into()],
                ..Default::default()
            };
            assert!(snap.visible_errors(true, false).next().is_none());
            assert!(snap.visible_errors(false, true).next().is_none());
            assert!(snap.visible_errors(false, false).eq(&snap.errors));
            snap.save_error = Some("config: write failed".into());
            assert!(snap.visible_errors(true, false).eq(&snap.save_error));
            snap.config_error = Some("config: invalid TOML".into());
            assert!(snap.visible_errors(true, false).eq(&snap.config_error));
            snap.save_error = None;
            assert!(snap.visible_errors(true, false).eq(&snap.config_error));
        }

        #[cfg(windows)]
        #[test]
        fn flyout_fits_short_views_and_caps_long_ones() {
            assert_eq!(flyout_height(60., 0.), 150.);
            assert_eq!(flyout_height(60., 220.5), 295.);
            assert_eq!(flyout_height(60., 950.), PANEL_HEIGHT);
        }

        #[cfg(windows)]
        fn paint_row(draw: impl Fn(&mut egui::Ui)) -> Vec<egui::Shape> {
            egui::Context::default()
                .run_ui(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            egui::vec2(360., 200.),
                        )),
                        ..Default::default()
                    },
                    draw,
                )
                .shapes
                .into_iter()
                .map(|shape| shape.shape)
                .collect()
        }

        #[cfg(windows)]
        fn text_rect(shapes: &[egui::Shape], label: &str) -> Option<egui::Rect> {
            shapes.iter().find_map(|shape| match shape {
                egui::Shape::Text(text) if text.galley.text() == label => {
                    Some(text.visual_bounding_rect())
                }
                _ => None,
            })
        }

        #[cfg(windows)]
        fn check_egui(snap: &Snapshot) {
            let (action_tx, rx) = mpsc::channel();
            let shared = Arc::new(Mutex::new(snap.clone()));
            let mut app = TrayApp {
                shared: shared.clone(),
                action_tx,
                selected: 0,
                token_tab: "",
                settings_open: false,
                history_open: false,
                history_range: 0,
                quit: Default::default(),
                tray: None,
                _items: vec![],
                last_summary: Default::default(),
                cfg_path: Default::default(),
                last_cache_poll: Instant::now(),
                flyout: Default::default(),
            };
            let ctx = egui::Context::default();
            let mut frame = |events| {
                let input = egui::RawInput {
                    events,
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(PANEL_WIDTH, 1400.),
                    )),
                    ..Default::default()
                };
                let output = ctx.run_ui(input, |ui| {
                    let state = shared.lock().unwrap().clone();
                    app.panel_body(ui, &state);
                });
                output
                    .shapes
                    .into_iter()
                    .map(|s| s.shape)
                    .collect::<Vec<_>>()
            };
            let click = |shapes: &[egui::Shape], label| {
                let pos = text_rect(shapes, label).unwrap().center();
                let button = |pressed| egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: Default::default(),
                };
                vec![egui::Event::PointerMoved(pos), button(true), button(false)]
            };
            let marks = |shapes: &[egui::Shape]| {
                shapes
                    .iter()
                    .map(egui::Shape::texture_id)
                    .filter(|id| *id != egui::TextureId::default())
                    .collect::<Vec<_>>()
            };
            let fixture = crate::recording::expected();
            let text = |shapes: &[egui::Shape]| {
                shapes
                    .iter()
                    .filter_map(|s| match s {
                        egui::Shape::Text(t) => Some(t.galley.text()),
                        _ => None,
                    })
                    .collect::<Vec<_>>()
                    .join(" ")
            };
            let overview = frame(vec![]);
            let logos = marks(&overview);
            assert_eq!(logos.len(), 2);
            assert_ne!(logos[0], logos[1]);
            for row in &snap.rows {
                assert!(text_rect(&overview, &row.provider).is_some());
                let pos = text_rect(&overview, &row.provider).unwrap().center();
                let revealed = frame(vec![egui::Event::PointerMoved(pos)]);
                for limit in &row.overview {
                    assert!(
                        text_rect(&revealed, &limit.value).is_some(),
                        "{}",
                        limit.value
                    );
                }
            }
            frame(click(&overview, "Codex"));
            assert!(matches!(
                rx.try_recv(),
                Ok(Action::SetPanel("overview", "false", Some(1)))
            ));
            let codex = frame(vec![]);
            assert_eq!(marks(&codex), [logos[1]]);
            assert!(text_rect(&codex, "Codex").is_some());
            crate::recording::assert_details(&text(&codex), &fixture["rows"][1]);
            frame(click(&codex, "‹"));
            let claude = frame(vec![]);
            assert_eq!(marks(&claude), [logos[0]]);
            assert!(text_rect(&claude, "Claude").is_some());
            crate::recording::assert_details(&text(&claude), &fixture["rows"][0]);
            assert_eq!(shared.lock().unwrap().primary, "claude");
            assert!(rx.try_recv().is_err());

            let screen = |app: &mut TrayApp| {
                ctx.run_ui(Default::default(), |ui| app.panel_body(ui, snap))
                    .shapes
                    .into_iter()
                    .map(|s| s.shape)
                    .collect::<Vec<_>>()
            };
            app.history_open = true;
            let history = screen(&mut app);
            assert!(text(&history).contains("Nothing spent in this range"));
            assert_eq!(marks(&history), [logos[0]]);
            app.history_open = false;
            app.settings_open = true;
            let settings = screen(&mut app);
            assert_eq!(marks(&settings).len(), PROVIDERS.len());
            for provider in PROVIDERS {
                assert!(text(&settings).contains(tokengauge_core::provider_label(provider)));
            }
        }

        #[cfg(windows)]
        #[test]
        fn meter_values_clear_the_track_even_at_zero() {
            let mut row = tokengauge_core::PanelRow {
                label: "Session".into(),
                value: "0%".into(),
                fraction: Some(0.),
                footnote: "Resets in 2h".into(),
                badge: "On pace".into(),
                badge_tone: Tone::Good,
                tone: Tone::Good,
                emphasized: false,
                segments: vec![],
                suffix: String::new(),
                tooltip: String::new(),
            };
            for split in [false, true] {
                if split {
                    row.label = "Weekly (all models available in this organization with extended context and custom credits)".into();
                    row.segments = vec![
                        tokengauge_core::Segment {
                            width: 0.5,
                            fraction: 0.,
                            tone: Tone::Good
                        };
                        2
                    ];
                }
                let shapes = paint_row(|ui| meter_row(ui, &row));
                let tracks: Vec<_> = shapes
                    .iter()
                    .filter_map(|shape| match shape {
                        egui::Shape::Rect(rect) if rect.fill == BORDER => Some(rect.rect),
                        _ => None,
                    })
                    .collect();
                assert_eq!(tracks.len(), if split { 2 } else { 1 });
                let track = tracks[0].union(*tracks.last().unwrap());
                assert_eq!(track.width(), 360.);
                let value = text_rect(&shapes, "0%").unwrap();
                assert!(value.bottom() < track.top() && value.left() > 300.);
                let label = text_rect(&shapes, &row.label).unwrap();
                assert!(label.bottom() < track.top() && label.right() < value.left());
                if split {
                    assert!(label.height() > value.height());
                }
                assert!(text_rect(&shapes, "Resets in 2h").unwrap().top() > track.bottom());
                assert!(text_rect(&shapes, "On pace").unwrap().top() > track.bottom());
            }
        }

        #[cfg(windows)]
        #[test]
        fn overview_reveals_usage_without_moving_the_reset() {
            let mut line = tokengauge_core::panel::OverviewLine {
                label: "Weekly".into(),
                value: "37%".into(),
                tone: Tone::Good,
                fraction: Some(0.37),
                marker: Some(0.42),
                tooltip: String::new(),
                reset: "2d 3h".into(),
            };
            let rest = paint_row(|ui| overview_line(ui, &line, false));
            let hover = paint_row(|ui| overview_line(ui, &line, true));
            assert!(text_rect(&rest, "37%").is_none());
            assert!(text_rect(&hover, "37%").is_some());
            assert_eq!(
                text_rect(&rest, "2d 3h").unwrap(),
                text_rect(&hover, "2d 3h").unwrap()
            );
            line.tone = Tone::Critical;
            line.value = "99%".into();
            let critical = paint_row(|ui| overview_line(ui, &line, false));
            assert!(text_rect(&critical, "99%").is_some());
        }

        #[cfg(windows)]
        #[test]
        fn long_overview_names_keep_the_reset_and_percentage_in_bounds() {
            let mut line = tokengauge_core::panel::OverviewLine {
                label: "Weekly (models available in the workspace with extended context and custom credits)".into(),
                value: "97%".into(), tone: Tone::Warn,
                fraction: Some(0.97), marker: None, tooltip: String::new(), reset: "2d 3h".into(),
            };
            for reset in [
                "2d 3h",
                "An unusually long forecast for a planned reset of this usage window",
            ] {
                line.reset = reset.into();
                let rest = paint_row(|ui| overview_line(ui, &line, false));
                let hover = paint_row(|ui| overview_line(ui, &line, true));
                let time = text_rect(&hover, reset).unwrap();
                let label = text_rect(&hover, &line.label).unwrap();
                let percent = text_rect(&hover, "97%").unwrap();
                assert_eq!(text_rect(&rest, reset), Some(time));
                assert_eq!(text_rect(&rest, &line.label), Some(label));
                assert!(time.right() <= 360. && label.left() >= 0.);
                assert!(label.height() > percent.height());
                assert!(label.right() < time.left() && percent.right() < time.left());
            }
        }

        #[cfg(windows)]
        #[test]
        fn provider_arrows_wrap_in_both_directions() {
            let rows = [
                row("Codex", Some(37)),
                row("Claude", Some(80)),
                row("Local", None),
            ];
            let ctx = egui::Context::default();
            let mut selected = 0;
            let mut frame = |events| {
                let input = egui::RawInput {
                    events,
                    ..Default::default()
                };
                let _ = ctx.run_ui(input, |ui| {
                    ui.horizontal(|ui| selected = provider_arrows(ui, &rows, selected));
                });
                selected
            };
            let click = |x| {
                let pos = egui::pos2(x, 8.);
                let button = |pressed| egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: Default::default(),
                };
                vec![egui::Event::PointerMoved(pos), button(true), button(false)]
            };
            assert_eq!(frame(vec![]), 0);
            assert_eq!(frame(click(6.)), 2);
            frame(vec![]);
            assert_eq!(frame(click(60.)), 0);
        }

        #[cfg(windows)]
        #[test]
        fn an_arrow_click_paints_the_new_provider_in_the_same_frame() {
            let rows = [row("Codex", Some(37)), row("Claude", Some(80))];
            let ctx = egui::Context::default();
            let mut selected = 0;
            let mut frame = |events| {
                let input = egui::RawInput {
                    events,
                    ..Default::default()
                };
                ctx.run_ui(input, |ui| {
                    ui.horizontal(|ui| selected = provider_arrows(ui, &rows, selected));
                })
                .shapes
                .into_iter()
                .filter_map(|clipped| match clipped.shape {
                    egui::Shape::Text(text) => Some((
                        text.galley.text().to_owned(),
                        text.visual_bounding_rect().center(),
                    )),
                    _ => None,
                })
                .collect::<Vec<_>>()
            };
            let painted = frame(vec![]);
            let next = painted
                .iter()
                .find(|(text, _)| text == "›")
                .map(|(_, at)| *at)
                .expect("a next arrow");
            let button = |pressed| egui::Event::PointerButton {
                pos: next,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: Default::default(),
            };
            let painted = frame(vec![
                egui::Event::PointerMoved(next),
                button(true),
                button(false),
            ]);
            assert_eq!(selected, 1);
            let labels: Vec<&str> = painted
                .iter()
                .map(|(text, _)| text.as_str())
                .filter(|text| *text == "Codex" || *text == "Claude")
                .collect();
            assert_eq!(labels, ["Claude"]);
        }
    }
}
