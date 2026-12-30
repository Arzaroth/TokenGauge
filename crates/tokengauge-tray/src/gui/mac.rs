//! Private, synchronous bridge to the AppKit main thread. Only display data
//! crosses it. Provider access, config writes and session launch stay in Rust.
use super::*;
use base64::{Engine, engine::general_purpose::STANDARD};
use serde_json::json;
use std::ffi::{CStr, CString, c_char, c_void};
use std::time::{Duration, Instant};

type Dispatch = unsafe extern "C" fn(*mut c_void, *const c_char, *const c_char) -> *const c_char;

unsafe extern "C" {
    fn tg_run(context: *mut c_void, dispatch: Dispatch, hidden: bool);
    #[cfg(test)]
    fn tg_can_decode(data: *const c_char) -> bool;
}

struct Controller {
    shared: Arc<Mutex<Snapshot>>,
    changed: Arc<AtomicBool>,
    tx: mpsc::Sender<Action>,
    last_poll: Instant,
    startup_open: bool,
    output: CString,
}

pub fn run() {
    let path = default_config_path();
    if !path.exists() {
        let _ = write_default_config(&path);
    }
    let hidden = std::env::args().any(|arg| arg == "--hidden");
    let (mut controller, rx) = Controller::new(hidden);
    let shared = controller.shared.clone();
    load_from_cache(&shared, &path);
    let changed = controller.changed.clone();
    thread::spawn(move || fetch_loop(|| changed.store(true, Ordering::Release), shared, rx, path));
    // SAFETY: tg_run borrows this stack frame for the synchronous NSApp.run.
    // Its main-thread controller stops the timer and detaches before returning.
    unsafe { tg_run(std::ptr::from_mut(&mut controller).cast(), dispatch, hidden) };
}

unsafe extern "C" fn dispatch(
    context: *mut c_void,
    key: *const c_char,
    value: *const c_char,
) -> *const c_char {
    // SAFETY: Swift passes two borrowed NUL-terminated strings. Calls are
    // serial on the main thread. Swift copies output before the next call.
    let (app, key, value) = unsafe {
        (
            &mut *context.cast::<Controller>(),
            CStr::from_ptr(key),
            CStr::from_ptr(value),
        )
    };
    let (Ok(key), Ok(value)) = (key.to_str(), value.to_str()) else {
        return std::ptr::null();
    };
    if !app.handle(key, value) {
        return std::ptr::null();
    }
    let snap = app.shared.lock().unwrap_or_else(|e| e.into_inner()).clone();
    app.output = display(&snap);
    app.output.as_ptr()
}

impl Controller {
    fn new(hidden: bool) -> (Self, mpsc::Receiver<Action>) {
        let (tx, rx) = mpsc::channel();
        (
            Self {
                shared: Default::default(),
                changed: Arc::new(AtomicBool::new(true)),
                tx,
                last_poll: Instant::now(),
                startup_open: !hidden,
                output: CString::default(),
            },
            rx,
        )
    }

    fn handle(&mut self, key: &str, value: &str) -> bool {
        match key {
            // The first successful show of a visible launch is already
            // covered by fetch_loop. Still return the latest display data.
            "open" if std::mem::take(&mut self.startup_open) => true,
            "tick" => {
                if value == "open" && self.last_poll.elapsed() >= Duration::from_secs(15) {
                    self.last_poll = Instant::now();
                    if !self
                        .shared
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .fetching
                    {
                        load_from_cache(&self.shared, &default_config_path());
                        return true;
                    }
                }
                self.changed.swap(false, Ordering::AcqRel)
            }
            "sync" => {
                spawn_sync_setup();
                false
            }
            "update" => {
                if in_app_bundle() {
                    let repo = tokengauge_core::project::TOKENGAUGE.repo();
                    tokengauge_core::launch::open_url(&format!(
                        "https://github.com/{repo}/releases/latest"
                    ));
                } else if spawn_update() {
                    std::process::exit(0);
                }
                false
            }
            "launch" => {
                let mut snap = self.shared.lock().unwrap_or_else(|e| e.into_inner());
                if snap.launching
                    || !snap
                        .rows
                        .iter()
                        .any(|r| r.can_launch && r.provider == value)
                {
                    return false;
                }
                snap.launching = true;
                snap.launch_error = None;
                let shared = self.shared.clone();
                let changed = self.changed.clone();
                let provider = value.to_owned();
                thread::spawn(move || {
                    let result = load_config(Some(default_config_path()))
                        .and_then(|cfg| cfg.launch.start(&provider));
                    let mut snap = shared.lock().unwrap_or_else(|e| e.into_inner());
                    snap.launching = false;
                    snap.launch_error = result.err().map(|e| e.to_string());
                    changed.store(true, Ordering::Release);
                });
                true
            }
            _ => {
                let mut snap = self.shared.lock().unwrap_or_else(|e| e.into_inner());
                action(&mut snap, key, value).is_some_and(|action| self.tx.send(action).is_ok())
            }
        }
    }
}

fn action(s: &mut Snapshot, key: &str, value: &str) -> Option<Action> {
    let flag = || value.parse::<bool>().ok();
    let boolean = |key, b| Action::SetPanel(key, if b { "true" } else { "false" }, None);
    Some(match key {
        "open" => Action::PanelOpened,
        "refresh" => Action::Refresh,
        "enable" | "disable" if PROVIDERS.contains(&value) => {
            let on = key == "enable";
            s.set_provider_enabled(value, on);
            Action::SetProvider(value.into(), on)
        }
        "pin" if value == "highest" || PROVIDERS.contains(&value) => {
            s.primary = if value == "highest" {
                String::new()
            } else {
                value.into()
            };
            Action::SetPrimary(value.into())
        }
        "overview" => {
            let on = flag()?;
            s.overview_request = s.overview_request.wrapping_add(1);
            s.pending_overview = Some(on);
            Action::SetPanel(
                "overview",
                if on { "true" } else { "false" },
                Some(s.overview_request),
            )
        }
        "active_credential_only" => {
            s.panel.active_credential_only = flag()?;
            boolean("active_credential_only", s.panel.active_credential_only)
        }
        "split_bars" => {
            s.panel.split_bars = flag()?;
            boolean("split_bars", s.panel.split_bars)
        }
        "plans_total" => {
            let (mode, name) = match value {
                "weighted" => (PlansTotal::Weighted, "weighted"),
                "absolute" => (PlansTotal::Absolute, "absolute"),
                _ => return None,
            };
            s.panel.plans_total = mode;
            Action::SetPanel("plans_total", name, None)
        }
        "language" => {
            s.panel.language = match value {
                "auto" => LanguageSetting::Auto,
                "en" => LanguageSetting::En,
                "fr" => LanguageSetting::Fr,
                _ => return None,
            };
            Action::SetPanel("language", s.panel.language.as_str(), None)
        }
        _ => return None,
    })
}

fn catalog() -> &'static [serde_json::Value] {
    static CATALOG: std::sync::OnceLock<Vec<serde_json::Value>> = std::sync::OnceLock::new();
    CATALOG.get_or_init(|| {
        PROVIDERS
            .iter()
            .map(|id| {
                let png = raster_mark(id).and_then(|image| image.encode_png().ok());
                json!({
                    "id": id, "name": tokengauge_core::provider_label(id),
                    "image": png.map(|bytes| STANDARD.encode(bytes)),
                    "template": tokengauge_core::provider_icon(id).mark_hex.is_none(),
                })
            })
            .collect()
    })
}

fn display(s: &Snapshot) -> CString {
    let (tip, percent) = tray_summary(s);
    let rows = s
        .rows
        .iter()
        .map(|r| {
            let (pinned, pin) = star_choice(&s.primary, &r.provider);
            let updated = if r.updated.is_empty() || r.updated == "—" {
                String::new()
            } else {
                fill(tr("Updated {when}"), &[("when", &r.updated)])
            };
            json!({
                "id":r.provider,"providerId":tokengauge_core::provider_id(&r.provider), "name":tokengauge_core::provider_label(&r.provider),
                "plan":r.plan,"stale":r.stale,"updated":updated,"hint":r.refresh_hint,
                "canLaunch":r.can_launch,"pinned":pinned,"pin":pin,
                "panel":r.panel,"tabs":tokengauge_core::panel::token_tabs(&r.panel),
                "overview":r.overview,"history":r.history
            })
        })
        .collect::<Vec<_>>();
    let labels = [
        "Show TokenGauge",
        "Refresh now",
        "Set up fleet sync",
        "Update TokenGauge",
        "Quit",
        "History",
        "Settings",
        "Overview",
        "Refresh",
        "Start session",
        "Pin to bar",
        "stale",
        "Previous provider",
        "Next provider",
        "No usage data yet",
        "Sign in with `codex` or `claude`, then refresh.",
        "No history yet",
        "Nothing spent in this range",
        "PROVIDERS",
        "PIN TO BAR",
        "Highest usage",
        "avg",
        "Active credential only",
        "Split ALL PLANS bars",
        "ALL PLANS",
        "Weighted",
        "Absolute",
        "Language",
        "Local counts tokens from self-hosted models in Pi, Codex and OpenCode.",
    ]
    .into_iter()
    .map(|label| (label, tr(label)))
    .collect::<std::collections::BTreeMap<_, _>>();
    let model = json!({
        "barId":bar_provider(s).0.and_then(tokengauge_core::provider_id),
        "rows":rows,"providers":catalog(), "enabled":s.enabled,"labels":labels,"tip":tip,"percent":percent,
        "errors":s.errors,"issues":s.visible_errors(true,false).chain(s.launch_error.iter()).collect::<Vec<_>>(),
        "launching":s.launching,"fetching":s.fetching,
        "overview":s.pending_overview.unwrap_or(s.panel.overview),
        "primary":if s.primary.is_empty() {"highest"} else {&s.primary},
        "active":s.panel.active_credential_only,"split":s.panel.split_bars,
        "total":s.panel.plans_total,"language":s.panel.language,
    });
    CString::new(model.to_string()).expect("JSON escapes NULs")
}

#[cfg(test)]
pub(super) fn check_recording(snap: &Snapshot) {
    let output = display(snap);
    // SAFETY: the decoder borrows the serialized model for this call only.
    assert!(unsafe { tg_can_decode(output.as_ptr()) });
    let model: serde_json::Value = serde_json::from_slice(output.as_bytes()).unwrap();
    let fixture = crate::recording::expected();
    for (row, want) in model["rows"]
        .as_array()
        .unwrap()
        .iter()
        .zip(fixture["rows"].as_array().unwrap())
    {
        assert_eq!(row["providerId"], want["id"]);
        crate::recording::assert_details(&row["panel"].to_string(), want);
    }
    if let Some(path) = std::env::var_os("TG_TEST_PANEL") {
        std::fs::write(path, output.as_bytes()).unwrap();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_a_visible_launch_consumes_the_first_open() {
        for hidden in [false, true] {
            let (mut app, rx) = Controller::new(hidden);
            // No cache is published between callbacks, as after a write failure.
            app.handle("tick", "");
            assert!(app.handle("open", ""));
            assert_eq!(matches!(rx.try_recv(), Ok(Action::PanelOpened)), hidden);
            assert!(app.handle("open", ""));
            assert!(matches!(rx.try_recv(), Ok(Action::PanelOpened)));
            assert!(rx.try_recv().is_err());
        }
    }

    #[test]
    fn native_actions_use_the_existing_save_queue() {
        let mut s = Snapshot::default();
        assert!(matches!(
            action(&mut s, "overview", "true"),
            Some(Action::SetPanel("overview", "true", Some(1)))
        ));
        assert_eq!(s.pending_overview, Some(true));
        assert!(matches!(
            action(&mut s, "enable", "codex"),
            Some(Action::SetProvider(_, true))
        ));
        assert_eq!(s.enabled, ["codex"]);
        assert!(action(&mut s, "pin", "codex").is_some());
        assert_eq!(s.primary, "codex");
        assert!(action(&mut s, "disable", "codex").is_some());
        assert!(s.enabled.is_empty());
        assert!(action(&mut s, "split_bars", "false").is_some());
        assert!(!s.panel.split_bars);
        assert!(action(&mut s, "language", "fr").is_some());
        assert_eq!(s.panel.language, LanguageSetting::Fr);
        assert!(action(&mut s, "plans_total", "invalid").is_none());
        assert!(action(&mut s, "enable", "unknown").is_none());
    }

    #[test]
    fn swift_decodes_the_tray_model() {
        let mut s = Snapshot::default();
        for row in [
            None,
            Some(Row {
                provider: "Codex".into(),
                percent: Some(37),
                plan: Some("Test\0plan".into()),
                ..Default::default()
            }),
        ] {
            s.rows.extend(row);
            let data = display(&s);
            // SAFETY: decoder copies data synchronously and never starts AppKit.
            assert!(unsafe { tg_can_decode(data.as_ptr()) });
        }
    }
}
