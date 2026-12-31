//! The binary, end to end, against providers that are not signed in.
//!
//! Everything else in this repository tests a function. This runs the shipped
//! executable the way a frontend runs it - read the config, decide whether the
//! snapshot on disk can answer, resolve the panel, print JSON - on a machine
//! with no credentials, no daemon and no network.
//!
//! That is not a limitation, it is the point. `cache_is_stale()` is the single
//! fetch-or-serve decision, and a snapshot seeded fresh means every one of
//! these runs serves rather than fetches: the panel that comes out is the one
//! `panel.rs` resolved, carried through the config, the cache reader, the
//! provider filter and the JSON writer. The one test that *does* want a fetch
//! backdates the file, and lands in the credential walk rather than on the
//! network, because a provider with no token says so before it asks anyone.
//!
//! The four QML and TypeScript frontends read the other side of this boundary;
//! `tests/qml` and `tests/gnome` drive them against a recording of what comes
//! out of here.

use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::Value;

#[path = "../../../tests/panel_recording.rs"]
mod recording;

/// A machine with a config, a snapshot, and nothing else of ours.
struct Machine {
    root: PathBuf,
}

impl Machine {
    /// `providers` is written into `[providers]` verbatim, so a test can enable
    /// a provider the seeded snapshot does not hold and vice versa.
    fn with(providers: &[(&str, bool)], primary: Option<&str>, window: &str) -> Machine {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let root = std::env::temp_dir().join(format!("tg-e2e-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("state")).expect("a state dir");

        let mut config = format!(
            "refresh_secs = 3600\n\
             cache_file = {:?}\n\
             ccusage_enabled = false\n\n\
             [credentials]\n\
             store = \"\"\n\n\
             [providers]\n",
            root.join("state/tokengauge-usage.json"),
        );
        for (name, enabled) in providers {
            config.push_str(&format!("{name} = {enabled}\n"));
        }
        config.push_str(&format!(
            "\n[waybar]\nscroll_throttle_ms = 0\nwindow = \"{window}\"\n"
        ));
        if let Some(primary) = primary {
            config.push_str(&format!("primary = \"{primary}\"\n"));
        }
        std::fs::write(root.join("config.toml"), config).expect("the config");

        Machine { root }
    }

    fn cache(&self) -> PathBuf {
        self.root.join("state/tokengauge-usage.json")
    }

    /// Write the recorded snapshot, with the instants it has to carry filled in.
    ///
    /// Three of its fields cannot be recorded: a window whose reset has passed
    /// makes the snapshot stale by the rollover rule however young it is, and a
    /// checked-in `resetsAt` is in the past the day after it is written. So the
    /// fixture pins the *format* - the one users have on disk, which this reads
    /// exactly as a released binary would - and the clock is substituted in.
    fn seed(&self) {
        std::fs::write(self.cache(), recording::seed()).expect("the seeded snapshot");
    }

    /// Run the shipped binary the way a frontend runs it.
    fn run(&self, args: &[&str]) -> (i32, String, String) {
        self.run_in(Command::new(env!("CARGO_BIN_EXE_tokengauge")), args)
    }

    fn run_in(&self, mut command: Command, args: &[&str]) -> (i32, String, String) {
        let config = self.root.join("config.toml");
        let out = command
            .arg("--config")
            .arg(&config)
            .args(args)
            // An isolated home, or the machine running these tests answers with
            // its own credentials, its own snapshot and its own daemon socket.
            .env("HOME", &self.root)
            .env("LC_ALL", "C")
            .env("XDG_STATE_HOME", self.root.join("state"))
            .env("XDG_CONFIG_HOME", &self.root)
            .env("XDG_DATA_HOME", self.root.join("data"))
            .env("XDG_CACHE_HOME", self.root.join("cache"))
            .env("CLAUDE_CONFIG_DIR", self.root.join("claude"))
            .env("XDG_RUNTIME_DIR", self.root.join("run"))
            // `secret-tool` reaches the real keyring over the session bus.
            .env("DBUS_SESSION_BUS_ADDRESS", "unix:path=/nonexistent")
            // HOME does not isolate a Mac's login Keychain. Give the
            // Claude reader no account to look up in the OS store.
            .env_remove("USER")
            .env_remove("USERNAME")
            .env_remove("TOKENGAUGE_CLAUDE_OAUTH_TOKEN")
            .output()
            .expect("the binary runs");
        (
            out.status.code().unwrap_or(-1),
            String::from_utf8_lossy(&out.stdout).into_owned(),
            String::from_utf8_lossy(&out.stderr).into_owned(),
        )
    }

    fn json(&self) -> Value {
        let (code, stdout, stderr) = self.run(&["--json"]);
        assert_eq!(code, 0, "--json failed: {stderr}");
        serde_json::from_str(&stdout).unwrap_or_else(|e| panic!("not JSON: {e}\n{stdout}"))
    }
}

impl Drop for Machine {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

/// A row by provider, matched without regard to case: the id in the config is
/// `claude` and the id on the row is `Claude`, because the row carries the
/// provider's own spelling of its name.
fn row<'a>(snapshot: &'a Value, provider: &str) -> &'a Value {
    snapshot["rows"]
        .as_array()
        .expect("rows")
        .iter()
        .find(|r| {
            r["provider"]
                .as_str()
                .is_some_and(|p| p.eq_ignore_ascii_case(provider))
        })
        .unwrap_or_else(|| panic!("no {provider} row in {}", providers_in(snapshot).join(", ")))
}

fn providers_in(snapshot: &Value) -> Vec<String> {
    snapshot["rows"]
        .as_array()
        .expect("rows")
        .iter()
        .map(|r| r["provider"].as_str().unwrap_or("").to_lowercase())
        .collect()
}

fn section<'a>(row: &'a Value, id: &str) -> &'a Value {
    row["panel"]
        .as_array()
        .expect("panel")
        .iter()
        .find(|s| s["id"] == id)
        .unwrap_or_else(|| panic!("no section {id}"))
}

fn labels(section: &Value) -> Vec<String> {
    section["rows"]
        .as_array()
        .expect("rows")
        .iter()
        .map(|r| r["label"].as_str().unwrap_or("").to_string())
        .collect()
}

/// A snapshot young enough to answer is answered with, not refetched.
///
/// Nothing on this machine is signed in, so a fetch would put a "not signed in"
/// error where the row is - which is exactly what the stale test below gets.
/// An empty `errors` with a full row is the proof that no provider was asked.
#[test]
fn a_fresh_snapshot_is_served_without_asking_a_provider() {
    let machine = Machine::with(&[("claude", true)], Some("claude"), "weekly");
    machine.seed();
    let before = std::fs::read_to_string(machine.cache()).expect("the seed");

    let snapshot = machine.json();

    assert_eq!(snapshot["errors"].as_array().expect("errors").len(), 0);
    assert_eq!(snapshot["rows"].as_array().expect("rows").len(), 1);
    assert_eq!(row(&snapshot, "claude")["stale"], false);
    assert_eq!(
        std::fs::read_to_string(machine.cache()).expect("the cache"),
        before,
        "serving a snapshot must not rewrite it"
    );
}

/// The `--json` chained behind the flag fetches a stale snapshot itself, and with
/// a worker as well every provider is asked twice.
#[test]
fn opening_a_panel_over_a_stale_snapshot_leaves_the_fetch_to_the_read() {
    let machine = Machine::with(&[("claude", true)], Some("claude"), "weekly");
    machine.seed();
    let day_ago = std::time::SystemTime::now() - std::time::Duration::from_secs(86_400);
    filetime_set(&machine.cache(), day_ago);

    let (code, _, _) = machine.run(&["--panel-opened"]);

    assert_eq!(code, 0);
    assert!(!machine.root.join("state/tokengauge-refreshing").exists());
}

#[test]
fn waybar_overview_keeps_the_pin_and_compares_both_providers() {
    let machine = Machine::with(
        &[("claude", true), ("codex", true)],
        Some("claude"),
        "weekly",
    );
    machine.seed();
    let bar = || {
        let (code, out, err) = machine.run(&["--waybar"]);
        assert_eq!(code, 0, "{err}");
        serde_json::from_str::<Value>(&out).unwrap()
    };
    let before = bar();
    let detail = before["tooltip"].as_str().unwrap();
    assert!(
        !detail.contains("Codex") && detail.contains("$12.5"),
        "{detail}"
    );
    assert_eq!(machine.run(&["--set-panel", "overview=true"]).0, 0);
    let after = bar();
    assert_eq!(before["text"], after["text"]);
    let tip = after["tooltip"].as_str().unwrap();
    let recording = recording::expected();
    for row in recording["rows"].as_array().unwrap() {
        for field in ["label", "glyph", "plan_label"] {
            assert!(
                tip.contains(row[field].as_str().unwrap()),
                "{} in {tip}",
                row[field]
            );
        }
        for line in row["overview"].as_array().unwrap() {
            assert!(tip.contains(line["value"].as_str().unwrap()), "{tip}");
        }
    }
    assert_eq!(machine.run(&["--set-panel", "overview=false"]).0, 0);
    assert_eq!(machine.run(&["--rotate=next"]).0, 0);
    let codex = bar();
    assert_eq!(before["text"], codex["text"]);
    let details = codex["tooltip"].as_str().unwrap();
    recording::assert_details(details, &recording["rows"][1]);
    assert_eq!(machine.run(&["--rotate=prev"]).0, 0);
    let claude = bar();
    assert_eq!(before["text"], claude["text"]);
    recording::assert_details(claude["tooltip"].as_str().unwrap(), &recording["rows"][0]);
    assert!(
        !tip.contains("83%") && !tip.contains('$') && !tip.to_lowercase().contains("tokens"),
        "{tip}"
    );
}

#[test]
fn the_panel_and_its_table_follow_the_language_setting() {
    let machine = Machine::with(&[("claude", true)], Some("claude"), "weekly");
    machine.seed();
    let english = machine.json();
    assert_eq!(english["strings"], serde_json::json!({}));
    assert_eq!(
        section(row(&english, "claude"), "limits")["title"],
        "LIMITS"
    );

    let (code, _, stderr) = machine.run(&["--set-panel", "language=fr"]);
    assert_eq!(code, 0, "{stderr}");
    let french = machine.json();
    assert_eq!(french["panel_options"]["language"], "fr");
    assert_eq!(french["strings"]["Settings"], "Réglages");
    assert_eq!(
        section(row(&french, "claude"), "limits")["title"],
        "LIMITES"
    );
}

#[test]
fn opening_a_panel_over_a_young_snapshot_asks_nobody() {
    let machine = Machine::with(&[("claude", true)], Some("claude"), "weekly");
    machine.seed();
    let before = std::fs::read_to_string(machine.cache()).expect("the seed");

    let (code, _, _) = machine.run(&["--panel-opened"]);

    assert_eq!(code, 0);
    assert!(
        !machine.root.join("state/tokengauge-refreshing").exists(),
        "a young snapshot must not raise the refresh sentinel"
    );
    assert_eq!(
        std::fs::read_to_string(machine.cache()).expect("the cache"),
        before
    );
}

/// The panel a frontend draws, resolved by the binary rather than by the
/// frontend. Section order, kinds and every string come from `panel.rs`; this
/// is the only test that sees them the way a frontend does.
#[test]
fn the_panel_a_frontend_draws_comes_out_of_the_binary() {
    let machine = Machine::with(&[("claude", true)], Some("claude"), "weekly");
    machine.seed();
    let snapshot = machine.json();
    let claude = row(&snapshot, "claude");

    let sections: Vec<(&str, &str)> = claude["panel"]
        .as_array()
        .expect("panel")
        .iter()
        .map(|s| {
            (
                s["id"].as_str().unwrap_or(""),
                s["kind"].as_str().unwrap_or(""),
            )
        })
        .collect();
    assert_eq!(
        sections,
        [("limits", "meters"), ("cost", "rows")],
        "the seeded snapshot has limits and cost and no store behind it, so \
         those are the sections the spec keeps"
    );

    let limits = section(claude, "limits");
    assert_eq!(labels(limits), ["Session", "Weekly (all)"]);
    assert_eq!(limits["rows"][0]["value"], "31%");
    assert_eq!(limits["rows"][0]["tone"], "good");
    assert_eq!(limits["rows"][0]["fraction"], 0.31);
    assert_eq!(limits["rows"][1]["value"], "68%");
    assert_eq!(limits["rows"][1]["tone"], "warn");
    // The countdown is measured at render time, not at the fetch, so the only
    // thing that can be asserted about it is that it counts down.
    assert!(
        limits["rows"][0]["footnote"]
            .as_str()
            .unwrap_or("")
            .starts_with("Resets in "),
        "{:?}",
        limits["rows"][0]["footnote"]
    );

    let cost = section(claude, "cost");
    assert_eq!(labels(cost), ["Today", "This month"]);
    assert_eq!(cost["rows"][0]["value"], "$12.50");
    assert_eq!(cost["rows"][0]["suffix"], "384.0K tokens");
}

/// A provider with several credentials is still one provider: one row, one
/// tab, and a group per credential in its panel, the active one first, under
/// the combined header its weighted plans add up to.
#[test]
fn several_credentials_are_one_provider_with_a_group_each() {
    let machine = Machine::with(
        &[("claude", true), ("codex", true)],
        Some("codex"),
        "weekly",
    );
    machine.seed();
    let snapshot = machine.json();
    assert_eq!(providers_in(&snapshot), ["claude", "codex"]);
    let codex = row(&snapshot, "codex");

    let groups: Vec<(&str, &str, &str)> = codex["panel"]
        .as_array()
        .expect("panel")
        .iter()
        .filter(|s| s["id"] == "limits")
        .map(|s| {
            (
                s["group"].as_str().unwrap_or(""),
                s["title"].as_str().unwrap_or(""),
                s["kind"].as_str().unwrap_or(""),
            )
        })
        .collect();
    assert_eq!(
        groups,
        [
            ("work", "work · Acme · ChatGPT Pro 200 · active", "meters"),
            ("old", "old", "rows"),
            ("perso", "perso · ChatGPT Plus", "meters"),
        ]
    );
    let plans = section(codex, "plans");
    assert_eq!(plans["title"], "ALL PLANS");
    // (12 × 10 + 83 × 1) ÷ 10 and (44 × 10 + 20 × 1) ÷ 10, of (10 + 1) ÷ 10.
    assert_eq!(plans["rows"][0]["value"], "20% of 110%");
    assert_eq!(plans["rows"][1]["value"], "46% of 110%");
    // The bar follows the plan in use, not the busiest one beside it.
    assert_eq!(codex["bar"]["percent"], 44);
    assert_eq!(codex["bar_tooltip"]["title"], "Codex · work");
    // Cost is the provider's, once.
    assert_eq!(section(codex, "cost")["rows"][0]["value"], "$3.25");
}

/// Claude's plans add up by their multiplier: the binary draws the ALL PLANS
/// header over the groups, in units of the largest plan. The frontends render
/// it as the meters section it is; this pins the figures at the far end of the
/// JSON.
#[test]
fn claude_credentials_draw_a_plan_weighted_header() {
    let machine = Machine::with(&[("claude", true)], Some("claude"), "weekly");
    machine.seed();
    let mut snapshot: Value =
        serde_json::from_str(&std::fs::read_to_string(machine.cache()).unwrap()).unwrap();
    let payloads = snapshot["payloads"].as_array_mut().unwrap();
    let mut work = payloads[0].clone();
    payloads[0]["credential"] = "perso".into();
    payloads[0]["active"] = true.into();
    payloads[0]["planWeight"] = 20.into();
    work["credential"] = "work".into();
    work["active"] = false.into();
    work["planWeight"] = 1.into();
    work["usage"]["primary"]["usedPercent"] = 100.into();
    work["usage"]["secondary"]["usedPercent"] = 40.into();
    payloads.insert(1, work);
    std::fs::write(machine.cache(), snapshot.to_string()).unwrap();

    let claude = row(&machine.json(), "claude").clone();
    let ids: Vec<&str> = claude["panel"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s["id"].as_str().unwrap_or(""))
        .collect();
    assert_eq!(ids, ["plans", "limits", "limits", "cost"]);
    let plans = section(&claude, "plans");
    assert_eq!(plans["title"], "ALL PLANS");
    assert_eq!(labels(plans), ["Session", "Weekly (all)"]);
    // (31 × 20 + 100 × 1) ÷ 20 and (68 × 20 + 40 × 1) ÷ 20, of (20 + 1) ÷ 20.
    assert_eq!(plans["rows"][0]["value"], "36% of 105%");
    assert_eq!(plans["rows"][1]["value"], "70% of 105%");
    assert_eq!(plans["rows"][0]["badge"], "estimate");
    let hover: Vec<&str> = claude["bar_tooltip"]["lines"]
        .as_array()
        .unwrap()
        .iter()
        .map(|l| l["label"].as_str().unwrap_or(""))
        .collect();
    assert!(hover.contains(&"Session · all plans"), "{hover:?}");
}

/// The bar icon's hover summary can never name a window the panel under it
/// does not draw. `bar_tooltip` is built off `panel_spec` for that reason;
/// this holds the two against each other at the far end of the JSON.
#[test]
fn the_bar_summary_names_only_windows_the_panel_draws() {
    let machine = Machine::with(&[("claude", true)], Some("claude"), "weekly");
    machine.seed();
    let snapshot = machine.json();
    let claude = row(&snapshot, "claude");

    let tip = &claude["bar_tooltip"];
    assert_eq!(tip["title"], "Claude");
    let lines: Vec<String> = tip["lines"]
        .as_array()
        .expect("lines")
        .iter()
        .map(|l| l["label"].as_str().unwrap_or("").to_string())
        .collect();

    let limits = labels(section(claude, "limits"));
    assert_eq!(lines[..limits.len()], limits[..]);
    assert_eq!(
        lines.len(),
        limits.len() + 1,
        "every limit, then one money line"
    );
    assert_eq!(tip["lines"][0]["value"], "31%");
    assert_eq!(tip["lines"][0]["tone"], "good");
    assert_eq!(
        tip["lines"].as_array().unwrap().last().unwrap()["tone"],
        "normal"
    );
}

/// The headline number follows the configured window, and the pin decides
/// which row reports it. Three frontends each used to pick the window
/// themselves and carry their own copy of the tier boundaries.
#[test]
fn the_bar_follows_the_window_and_the_pin() {
    let weekly = Machine::with(
        &[("claude", true), ("codex", true)],
        Some("claude"),
        "weekly",
    );
    weekly.seed();
    let snapshot = weekly.json();
    assert_eq!(snapshot["window"], "weekly");
    assert_eq!(snapshot["primary"], "claude");
    assert_eq!(row(&snapshot, "claude")["bar"]["percent"], 68);
    assert_eq!(row(&snapshot, "claude")["bar"]["tone"], "warn");
    assert_eq!(row(&snapshot, "codex")["bar"]["percent"], 44);

    let daily = Machine::with(&[("claude", true)], Some("claude"), "daily");
    daily.seed();
    assert_eq!(row(&daily.json(), "claude")["bar"]["percent"], 31);
}

#[test]
fn waybar_rotation_browses_details_without_replacing_the_favorite() {
    let machine = Machine::with(
        &[("claude", true), ("codex", true)],
        Some("codex"),
        "weekly",
    );
    machine.seed();
    let bar = || {
        let (code, out, err) = machine.run(&["--waybar"]);
        assert_eq!(code, 0, "{err}");
        serde_json::from_str::<Value>(&out).unwrap()
    };
    assert_eq!(machine.json()["highest_provider"], "Claude");
    let before = bar();
    assert!(before["text"].as_str().unwrap().contains("44%"));
    assert_eq!(machine.run(&["--rotate=next"]).0, 0);
    let after = bar();
    assert_eq!(after["text"], before["text"]);
    assert!(after["tooltip"].as_str().unwrap().contains("Claude"));
    assert_eq!(machine.run(&["--set-primary", "highest"]).0, 0);
    assert!(bar()["text"].as_str().unwrap().contains("68%"));
}

#[test]
fn the_snapshot_and_waybar_name_a_failed_provider_once() {
    let machine = Machine::with(&[("claude", true), ("antigravity", true)], None, "daily");
    machine.seed();
    let mut seed: Value = serde_json::from_slice(&std::fs::read(machine.cache()).unwrap()).unwrap();
    let message = "Antigravity not signed in - run `agy`";
    seed["errors"] =
        serde_json::json!([{"provider":"antigravity","message":message,"raw":message}]);
    std::fs::write(machine.cache(), serde_json::to_vec(&seed).unwrap()).unwrap();
    assert_eq!(machine.json()["errors"][0]["display"], message);
    let (code, out, err) = machine.run(&["--waybar"]);
    assert_eq!(code, 0, "{err}");
    let bar: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(
        bar["tooltip"]
            .as_str()
            .unwrap()
            .to_lowercase()
            .matches("antigravity")
            .count(),
        1
    );
}

/// A lapsed agy sign-in is renewed by agy itself, unattended. The stand-in
/// leaves the token lapsed, so the fetch stops there and asks no server. It also
/// leaves a process behind with its output open, which the fetch must not wait on.
#[cfg(unix)]
#[test]
fn a_lapsed_antigravity_login_runs_agy_usage_once() {
    use std::os::unix::fs::PermissionsExt;

    let machine = Machine::with(&[("antigravity", true)], None, "daily");
    let store = machine.root.join(".gemini/antigravity-cli");
    let bin = machine.root.join(".local/bin");
    std::fs::create_dir_all(&store).expect("agy's directory");
    std::fs::create_dir_all(&bin).expect("~/.local/bin");
    std::fs::write(
        store.join("antigravity-oauth-token-unified"),
        r#"{"token":{"access_token":"a","expiry":"2026-01-01T00:00:00Z"}}"#,
    )
    .expect("a lapsed sign-in");
    let agy = bin.join("agy");
    std::fs::write(
        &agy,
        "#!/bin/sh\necho \"$@\" >> \"$HOME/agy-args\"\n/bin/sleep 15 &\n",
    )
    .expect("the stand-in");
    std::fs::set_permissions(&agy, std::fs::Permissions::from_mode(0o755)).expect("executable");

    let mut command = Command::new(env!("CARGO_BIN_EXE_tokengauge"));
    command
        .env("PATH", machine.root.join("empty"))
        .env_remove("AGY_DIR");
    let started = std::time::Instant::now();
    let (code, stdout, stderr) = machine.run_in(command, &["--json"]);
    assert_eq!(code, 0, "{stderr}");
    assert!(started.elapsed() < std::time::Duration::from_secs(10));
    let snapshot: Value = serde_json::from_str(&stdout).expect("json");
    assert_eq!(
        snapshot["errors"][0]["display"],
        "Antigravity sign-in expired - run `agy`"
    );
    assert_eq!(
        std::fs::read_to_string(machine.root.join("agy-args")).expect("agy ran"),
        "usage\n"
    );
}

/// Two agy logins in remuda's store: the one `agy` is signed in to is matched
/// by its token and answers for the live login, the other for itself. Both have
/// lapsed, so nothing is asked of a server.
#[cfg(unix)]
#[test]
fn each_stored_antigravity_login_answers_under_its_own_name() {
    use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};

    let machine = Machine::with(&[("antigravity", true)], None, "daily");
    let store = machine.root.join("credentials");
    let config = machine.root.join("config.toml");
    let text = std::fs::read_to_string(&config).expect("the config");
    let text = text.replace("store = \"\"", &format!("store = {store:?}"));
    std::fs::write(&config, text).expect("the config");

    let agy = machine.root.join(".gemini/antigravity-cli");
    let dir = store.join("antigravity");
    for dir in [&agy, &dir] {
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(dir)
            .expect("a private directory");
    }
    let write = |path: PathBuf, text: &str| {
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(path)
            .expect("a private file");
        std::io::Write::write_all(&mut file, text.as_bytes()).expect("written");
    };
    for (name, tier) in [("perso", "g1-pro-tier"), ("work", "g1-ultra-tier")] {
        let login = format!(
            r#"{{"token":{{"access_token":"ya29.{name}","refresh_token":"1//{name}","expiry":"2026-01-01T00:00:00Z"}},"id_token_email":"{name}@example.com","tier_display_name":"{tier}"}}"#
        );
        write(dir.join(format!("{name}.json")), &login);
        write(
            dir.join(format!("{name}.meta.json")),
            &format!(r#"{{"accountId":"{name}@example.com"}}"#),
        );
        if name == "work" {
            write(agy.join("antigravity-oauth-token-unified"), &login);
        }
    }

    let mut command = Command::new(env!("CARGO_BIN_EXE_tokengauge"));
    command
        .env("PATH", machine.root.join("empty"))
        .env_remove("AGY_DIR");
    let (code, stdout, stderr) = machine.run_in(command, &["--json"]);
    assert_eq!(code, 0, "{stderr}");
    let cached = std::fs::read_to_string(machine.cache()).expect("the snapshot");
    for text in [&stdout, &cached] {
        for secret in ["ya29.", "1//", "@example.com"] {
            assert!(!text.contains(secret), "{secret} left the store");
        }
    }
    let cached: Value = serde_json::from_str(&cached).expect("json");
    assert_eq!(cached["errors"][0]["credential"], "work");
    assert_eq!(cached["errors"][0]["active"], true);
    let payloads = cached["payloads"].as_array().expect("payloads");
    assert_eq!(payloads.len(), 1);
    assert_eq!(payloads[0]["credential"], "perso");
    assert_eq!(payloads[0]["active"], false);
    assert_eq!(payloads[0]["credentialState"], "expired");
    assert_eq!(payloads[0]["planWeight"], 1);
}

/// A panel option is config work too, and lands in the options the settings
/// panes read back; a value the key does not take is refused before any write.
#[test]
fn a_panel_option_is_written_and_read_back_without_asking_a_provider() {
    let machine = Machine::with(&[("claude", true), ("codex", true)], None, "weekly");
    machine.seed();
    let before = machine.json();
    let revision = PathBuf::from(before["revision_file"].as_str().expect("a revision file"));
    let written = std::fs::read_to_string(&revision).unwrap_or_default();
    let codex_plans = |snapshot: &serde_json::Value| {
        snapshot["rows"]
            .as_array()
            .expect("rows")
            .iter()
            .find(|r| r["provider"] == "Codex")
            .and_then(|r| r["panel"].as_array())
            .and_then(|p| p.iter().find(|s| s["id"] == "plans").cloned())
    };
    // The seeded Codex logins are a Pro 200 and a Plus, weighed 10 to 1.
    let weighted = codex_plans(&before).expect("a weighted ALL PLANS header");
    assert_eq!(weighted["rows"][0]["value"], "20% of 110%");
    assert_eq!(
        before["panel_options"],
        serde_json::json!({
            "active_credential_only": false,
            "plans_total": "weighted",
            "language": "auto",
            "overview": false,
            "split_bars": true,
        })
    );

    let (code, _, stderr) = machine.run(&["--set-panel", "plans_total=absolute"]);
    assert_eq!(code, 0, "--set-panel failed: {stderr}");
    let (code, _, _) = machine.run(&["--set-panel", "plans_total=sideways"]);
    assert_ne!(code, 0, "an unknown value was accepted");

    let after = machine.json();
    assert_eq!(after["panel_options"]["plans_total"], "absolute");
    assert_eq!(after["errors"].as_array().expect("errors").len(), 0);
    assert_ne!(
        std::fs::read_to_string(&revision).unwrap_or_default(),
        written,
        "a frontend watching the revision file would never have re-read"
    );

    // Absolute counts each login once, so the panel itself changed, split by
    // default.
    let plans = codex_plans(&after).expect("an ALL PLANS header once absolute");
    assert_ne!(
        plans["rows"][0]["value"], weighted["rows"][0]["value"],
        "{plans}"
    );
    let segments = plans["rows"][0]["segments"].as_array().expect("segments");
    assert!(segments.len() >= 2, "{plans}");
    for segment in segments {
        for key in ["width", "fraction", "tone"] {
            assert!(
                segment.get(key).is_some(),
                "segment lacks `{key}`: {segment}"
            );
        }
    }
    let before_toggle = std::fs::read_to_string(&revision).unwrap();
    let (code, _, _) = machine.run(&["--set-panel", "overview=true"]);
    assert_eq!(code, 0);
    let summary = machine.json();
    assert_eq!(summary["panel_options"]["overview"], true);
    assert_eq!(
        row(&summary, "codex")["overview"][0]["value"],
        row(&summary, "codex")["bar_tooltip"]["lines"][0]["value"]
    );
    assert_eq!(summary["panel_options"]["plans_total"], "absolute");
    assert_ne!(std::fs::read_to_string(&revision).unwrap(), before_toggle);
}

/// Repinning is config work, not a fetch, and every frontend has to hear about
/// it: it moves the revision file the watchers are parked on.
#[test]
fn repinning_moves_the_revision_file_without_asking_a_provider() {
    let machine = Machine::with(
        &[("claude", true), ("codex", true)],
        Some("claude"),
        "weekly",
    );
    machine.seed();
    let snapshot = machine.json();
    let revision = PathBuf::from(snapshot["revision_file"].as_str().expect("a revision file"));
    assert_eq!(
        revision.parent(),
        machine.cache().parent(),
        "every state file is derived from the snapshot's parent"
    );
    let before = std::fs::read_to_string(&revision).unwrap_or_default();

    let (code, _, stderr) = machine.run(&["--set-primary", "codex"]);
    assert_eq!(code, 0, "--set-primary failed: {stderr}");

    let after = machine.json();
    assert_eq!(after["primary"], "codex");
    assert_eq!(after["errors"].as_array().expect("errors").len(), 0);
    assert_ne!(
        std::fs::read_to_string(&revision).unwrap_or_default(),
        before,
        "a frontend watching the revision file would never have re-read"
    );

    let (code, _, stderr) = machine.run(&["--set-primary", "opencode Go"]);
    assert_eq!(code, 0, "--set-primary failed: {stderr}");
    assert_eq!(machine.json()["primary"], "opencode");
}

#[test]
fn a_pin_saved_as_a_label_reaches_every_frontend_as_its_id() {
    let machine = Machine::with(
        &[("claude", true), ("opencode", true)],
        Some("opencode go"),
        "daily",
    );
    machine.seed();
    assert_eq!(machine.json()["primary"], "opencode");
}

/// A provider switched off disappears from a snapshot that still holds it.
/// The cache is written by whichever set was enabled at fetch time, so a
/// toggle leaves it carrying rows the user just turned off; the filter runs on
/// every read rather than waiting for the next fetch to catch up.
#[test]
fn a_provider_switched_off_is_filtered_out_of_a_snapshot_that_still_holds_it() {
    let machine = Machine::with(
        &[("claude", true), ("codex", false)],
        Some("claude"),
        "weekly",
    );
    machine.seed();
    let snapshot = machine.json();

    assert_eq!(
        providers_in(&snapshot),
        ["claude"],
        "codex is in the file, not in the panel"
    );
    assert_eq!(snapshot["enabled"], serde_json::json!(["claude"]));
    assert_eq!(
        snapshot["errors"].as_array().expect("errors").len(),
        0,
        "filtering must not look like a refetch"
    );
}

/// A window that has reset since the snapshot was written makes it stale
/// however young it is, because the percentages beside that window describe a
/// window that no longer exists.
///
/// The fetch that follows gets as far as the credential walk and stops: a
/// provider with no token says so without asking anyone, which is what makes
/// this assertable offline. What comes back is the whole stale path in one
/// go - the last good figures served rather than an empty panel, and the
/// reason carried on the payload as a `status` section rather than as a bare
/// `stale` chip, because that chip is the same word whether the network
/// blipped once or a credential expired weeks ago.
#[test]
fn a_window_that_has_reset_sends_the_binary_back_to_the_provider() {
    let machine = Machine::with(&[("claude", true)], Some("claude"), "weekly");
    machine.seed();

    // Backdate the write and put the reset between then and now. Both halves
    // matter: the rule compares the reset against the write, not against now
    // alone, or a provider reporting an instant already past would be refetched
    // on every single render.
    let text = std::fs::read_to_string(machine.cache()).expect("the seed");
    let passed = (chrono::Utc::now() - chrono::Duration::minutes(5)).to_rfc3339();
    let reset_at = regex_free_replace_reset(&text, &passed);
    std::fs::write(machine.cache(), reset_at).expect("the backdated snapshot");
    let hour_ago = std::time::SystemTime::now() - std::time::Duration::from_secs(3600);
    filetime_set(&machine.cache(), hour_ago);

    let snapshot = machine.json();
    let claude = row(&snapshot, "claude");

    assert_eq!(claude["stale"], true, "the fetch was not attempted");
    let reason = claude["stale_reason"].as_str().unwrap_or("");
    assert!(
        reason.contains("not signed in"),
        "a machine with no token must say so rather than report a network \
         failure: {reason:?}"
    );
    assert_eq!(
        claude["weekly_used"], 68,
        "the last good figures are still served"
    );

    // The error the fallback absorbed is a section, not a chip, and it leads.
    let status = section(claude, "status");
    assert_eq!(status["kind"], "rows");
    assert_eq!(claude["panel"][0]["id"], "status");
    assert_eq!(status["rows"][0]["label"], "Stale");
    assert_eq!(status["rows"][0]["badge"], reason);
    assert_eq!(
        snapshot["errors"].as_array().expect("errors").len(),
        0,
        "a covered failure is on the payload, not beside it"
    );
}

/// Nothing here waits on GitHub. `update` is written by `--check-update` and
/// by the daemon, never by a render, so a panel drawn before either has run
/// says there is no news rather than going to find out.
#[test]
fn the_panel_never_waits_on_github() {
    let machine = Machine::with(&[("claude", true)], Some("claude"), "weekly");
    machine.seed();
    let started = std::time::Instant::now();
    let snapshot = machine.json();
    assert!(
        snapshot["update"].is_null(),
        "a render resolved an update status: {}",
        snapshot["update"]
    );
    assert!(
        started.elapsed() < std::time::Duration::from_secs(10),
        "a render took {:?} - something went to the network",
        started.elapsed()
    );
}

/// The binary checks the pid in `serve.json` against `/proc`, so this test
/// process stands in for `remuda serve`: its own pid, its own start time, and a
/// port it holds open.
#[cfg(target_os = "linux")]
#[test]
fn a_remuda_page_is_offered_only_while_it_is_served() {
    let machine = Machine::with(&[("claude", true)], Some("claude"), "weekly");
    machine.seed();
    assert_eq!(
        machine.json()["remuda"],
        serde_json::json!({"serving": false, "version": null})
    );

    let started = selvedge::proc::start_time(std::process::id()).expect("a start time");
    let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).expect("a port");
    let port = listener.local_addr().expect("its address").port();
    let dir = machine.root.join("run/remuda");
    std::fs::create_dir_all(&dir).expect("remuda's runtime dir");
    let write = |pid: u32| {
        let status = serde_json::json!({
            "pid": pid,
            "started": started,
            "port": port,
            "version": "0.5.0",
        });
        std::fs::write(dir.join("serve.json"), status.to_string()).expect("serve.json");
    };
    write(std::process::id());
    assert_eq!(
        machine.json()["remuda"],
        serde_json::json!({"serving": true, "version": "0.5.0"})
    );

    write(u32::MAX);
    assert_eq!(machine.json()["remuda"]["serving"], false);
    drop(listener);
}

/// The `+` button asks remuda for its add-account sheet. An older remuda rejects
/// the flag with clap's exit status 2, and the plain page takes over without that
/// usage error reaching the frontend. Any other failure is remuda's and is passed on.
#[cfg(unix)]
#[test]
fn adding_an_account_asks_remuda_and_falls_back_on_an_older_one() {
    use std::os::unix::fs::PermissionsExt;

    let machine = Machine::with(&[("claude", true)], Some("claude"), "weekly");
    let open = || {
        let mut command = Command::new(env!("CARGO_BIN_EXE_tokengauge"));
        command.env("PATH", machine.root.join("empty"));
        machine.run_in(command, &["--open=remuda-add"])
    };

    let (code, _, stderr) = open();
    assert_ne!(code, 0);
    assert!(stderr.contains("remuda is not installed"), "{stderr}");

    let bin = machine.root.join(".local/bin");
    std::fs::create_dir_all(&bin).expect("~/.local/bin");
    let remuda = bin.join("remuda");
    let log = machine.root.join("remuda-args");
    let install = |script: &str| {
        std::fs::remove_file(&log).ok();
        std::fs::write(
            &remuda,
            format!("#!/bin/sh\necho \"$@\" >> \"$HOME/remuda-args\"\n{script}\n"),
        )
        .expect("the stand-in");
        std::fs::set_permissions(&remuda, std::fs::Permissions::from_mode(0o755))
            .expect("executable");
    };

    install("exit 0");
    let (code, stdout, stderr) = open();
    assert_eq!(code, 0, "{stderr}");
    assert_eq!(stdout, "");
    assert_eq!(
        std::fs::read_to_string(&log).expect("it ran"),
        "open --add\n"
    );

    install(r#"[ "$2" = --add ] && { echo 'unexpected argument' >&2; exit 2; }; exit 0"#);
    let (code, _, stderr) = open();
    assert_eq!(code, 0, "{stderr}");
    assert!(!stderr.contains("unexpected argument"), "{stderr}");
    assert_eq!(
        std::fs::read_to_string(&log).expect("it ran"),
        "open --add\nopen\n"
    );

    install("echo 'remuda is not serving' >&2; exit 1");
    let (code, _, stderr) = open();
    assert_ne!(code, 0);
    assert!(stderr.contains("remuda is not serving"), "{stderr}");
    assert_eq!(
        std::fs::read_to_string(&log).expect("it ran"),
        "open --add\n"
    );
}

/// `--open=remuda` is what every desktop button runs, chained `&& --json`, so
/// it has to wait for `remuda open` and fail with it. A script stands in for
/// remuda where its installer puts it, and PATH holds nothing, so no real
/// remuda is ever started.
#[cfg(unix)]
#[test]
fn opening_remuda_runs_remuda_open_and_fails_with_it() {
    use std::os::unix::fs::PermissionsExt;

    let machine = Machine::with(&[("claude", true)], Some("claude"), "weekly");
    let open = || {
        let mut command = Command::new(env!("CARGO_BIN_EXE_tokengauge"));
        command.env("PATH", machine.root.join("empty"));
        machine.run_in(command, &["--open=remuda"])
    };

    let (code, _, stderr) = open();
    assert_ne!(code, 0);
    assert!(stderr.contains("remuda is not installed"), "{stderr}");

    let bin = machine.root.join(".local/bin");
    std::fs::create_dir_all(&bin).expect("~/.local/bin");
    let remuda = bin.join("remuda");
    let install = |exit: i32| {
        std::fs::write(
            &remuda,
            format!(
                "#!/bin/sh\necho \"$@\" > \"$HOME/remuda-args\"\necho 'remuda is not serving' >&2\nexit {exit}\n"
            ),
        )
        .expect("the stand-in");
        std::fs::set_permissions(&remuda, std::fs::Permissions::from_mode(0o755))
            .expect("executable");
    };

    install(0);
    let (code, stdout, stderr) = open();
    assert_eq!(code, 0, "{stderr}");
    assert_eq!(stdout, "");
    let args = std::fs::read_to_string(machine.root.join("remuda-args")).expect("it ran");
    assert_eq!(args.trim(), "open");

    install(1);
    let (code, _, stderr) = open();
    assert_ne!(code, 0);
    assert!(stderr.contains("remuda is not serving"), "{stderr}");
    assert!(stderr.contains("`remuda open` failed"), "{stderr}");
}

/// Replace the first `resetsAt` with an instant that has passed, leaving the
/// rest of the recording alone. A dependency for one substitution is not worth
/// it, and the fixture's shape is fixed enough to index into.
fn regex_free_replace_reset(text: &str, passed: &str) -> String {
    let key = "\"resetsAt\": \"";
    let start = text.find(key).expect("a resetsAt") + key.len();
    let end = start + text[start..].find('"').expect("its closing quote");
    format!("{}{passed}{}", &text[..start], &text[end..])
}

fn filetime_set(path: &Path, when: std::time::SystemTime) {
    let file = std::fs::File::options()
        .write(true)
        .open(path)
        .expect("the cache file");
    file.set_times(std::fs::FileTimes::new().set_modified(when))
        .expect("backdating the write");
}

#[test]
#[cfg(target_os = "linux")]
fn launching_uses_the_selected_cli_and_literal_arguments() {
    let machine = Machine::with(
        &[("claude", true), ("codex", true)],
        Some("codex"),
        "weekly",
    );
    machine.seed();
    use std::os::unix::fs::PermissionsExt;
    let terminal = machine.root.join("fake-term");
    std::fs::write(
        &terminal,
        "#!/bin/sh\nprintf '%s\\n' \"$@\" > \"$HOME/args.tmp\"\n/bin/mv \"$HOME/args.tmp\" \"$HOME/args\"\n",
    )
    .unwrap();
    std::fs::set_permissions(&terminal, std::fs::Permissions::from_mode(0o755)).unwrap();
    let config = machine.root.join("config.toml");
    let mut contents = std::fs::read_to_string(&config).unwrap();
    contents.push_str(&format!(
        "\n[launch]\nwindow = 'terminal'\ndirectory = {:?}\ncodex = ['/bin/echo', 'one two', '$(false)']\nclaude = ''\n",
        machine.root
    ));
    let helper = machine.root.join("omarchy-launch-tui");
    std::fs::copy(&terminal, &helper).unwrap();
    let run = |arg: &str| {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_tokengauge"));
        cmd.env("TERMINAL", &terminal)
            .env("OMARCHY_PATH", &machine.root)
            .env("PATH", &machine.root);
        machine.run_in(cmd, &[arg])
    };
    let check_action = |arg: &str, expected: &str| {
        let (code, _, err) = run(arg);
        assert_eq!(code, 0, "{err}");
        let out = machine.root.join("args");
        for _ in 0..100 {
            if out.exists() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert_eq!(
            std::fs::read_to_string(&out).unwrap(),
            format!("{expected}\n")
        );
        std::fs::remove_file(out).unwrap();
    };
    let check =
        |flag: &str| check_action("--launch", &format!("{flag}\n/bin/echo\none two\n$(false)"));
    std::fs::write(&config, &contents).unwrap();
    assert_ne!(run("--launch=claude").0, 0);
    assert_ne!(run("--launch=/bin/echo").0, 0);
    check("-e");
    std::fs::write(&config, contents.replace("window = 'terminal'", "")).unwrap();
    check("--app-id=org.omarchy.agent");
    std::fs::write(&config, contents.replace("'terminal'", "'agent'")).unwrap();
    check("--app-id=org.omarchy.agent");
    std::fs::remove_file(helper).unwrap();
    check("-e");
    let mut seed: Value = serde_json::from_slice(&std::fs::read(machine.cache()).unwrap()).unwrap();
    seed["payloads"]
        .as_array_mut()
        .unwrap()
        .retain(|p| p["provider"] == "claude");
    seed["costs"].as_object_mut().unwrap().remove("codex");
    std::fs::write(machine.cache(), serde_json::to_vec(&seed).unwrap()).unwrap();
    check("-e");
    std::fs::copy(&terminal, machine.root.join("xdg-open")).unwrap();
    check_action(
        "--open=dashboard",
        tokengauge_core::provider_urls("codex").dashboard.unwrap(),
    );
    seed["errors"] = serde_json::json!([{"provider":"codex","message":"offline","raw":"offline"}]);
    std::fs::write(machine.cache(), serde_json::to_vec(&seed).unwrap()).unwrap();
    assert!(
        machine.json()["errors"]
            .as_array()
            .is_some_and(|errors| !errors.is_empty())
    );
    check("-e");
}

#[cfg(target_os = "linux")]
#[test]
fn local_launch_uses_omarchys_model_in_the_session_terminal() {
    let machine = Machine::with(&[("local", true)], None, "weekly");
    let agent = machine.root.join("omarchy-agent");
    let terminal = machine.root.join("omarchy-launch-tui");
    std::fs::copy("/bin/true", &agent).unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::write(
        &terminal,
        "#!/bin/sh\nprintf '%s\\n' \"$@\" > \"$HOME/args.tmp\"\n/bin/mv \"$HOME/args.tmp\" \"$HOME/args\"\n",
    )
    .unwrap();
    std::fs::set_permissions(&terminal, std::fs::Permissions::from_mode(0o755)).unwrap();
    let run = |arg: &str| {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_tokengauge"));
        cmd.env_clear()
            .env("OMARCHY_PATH", &machine.root)
            .env("PATH", &machine.root);
        machine.run_in(cmd, &[arg])
    };
    let can_launch = || {
        let (code, out, err) = run("--json");
        assert_eq!(code, 0, "{err}");
        let snapshot: Value = serde_json::from_str(&out).unwrap();
        row(&snapshot, "local")["can_launch"].as_bool().unwrap()
    };
    assert!(can_launch());
    assert_eq!(run("--launch=local").0, 0);
    let out = machine.root.join("args");
    for _ in 0..100 {
        if out.exists() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert_eq!(
        std::fs::read_to_string(out).unwrap(),
        format!(
            "--app-id=org.omarchy.agent\n{}\n--inline\n--agent\nlocal\n",
            agent.display()
        )
    );
    let config = machine.root.join("config.toml");
    let original = std::fs::read_to_string(&config).unwrap();
    std::fs::write(&config, format!("{original}\n[launch]\nlocal = ''\n")).unwrap();
    assert!(!can_launch());
    std::fs::write(&config, original).unwrap();
    std::fs::remove_file(agent).unwrap();
    assert!(!can_launch());
}

#[cfg(target_os = "linux")]
#[test]
fn local_transcripts_make_token_sections_without_a_bill_or_subscription() {
    let machine = Machine::with(&[("local", false)], None, "weekly");
    let config = machine.root.join("config.toml");
    let text = std::fs::read_to_string(&config).unwrap();
    std::fs::write(
        &config,
        text.replace("ccusage_enabled = false", "cost_source = \"native\""),
    )
    .unwrap();
    let sessions = machine.root.join(".pi/agent/sessions/test");
    std::fs::create_dir_all(&sessions).unwrap();
    let entry = serde_json::json!({
        "type": "message", "id": "test", "timestamp": chrono::Utc::now(),
        "message": {
            "role": "assistant", "provider": "omarchy-local", "model": "gpt-4o",
            "usage": {"input": 1000, "output": 100, "cacheRead": 100}
        }
    });
    std::fs::write(sessions.join("pi.jsonl"), entry.to_string()).unwrap();
    let run = |args: &[&str]| {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_tokengauge"));
        cmd.env_clear().env("PATH", "/usr/bin");
        let (code, out, err) = machine.run_in(cmd, args);
        assert_eq!(code, 0, "{err}");
        out
    };
    run(&["--set-provider", "local=true"]);
    let mut doctor = Command::new(env!("CARGO_BIN_EXE_tokengauge"));
    doctor.env_clear().env("PATH", "/usr/bin");
    let (_, output, _) = machine.run_in(doctor, &["--doctor"]);
    assert!(
        output.contains("1 events read") && output.contains(".pi/agent/sessions"),
        "{output}"
    );
    let snapshot: Value = serde_json::from_str(&run(&["--json"])).unwrap();
    assert_eq!(providers_in(&snapshot), ["local"]);
    let local = row(&snapshot, "local");
    assert_eq!(
        local["overview"][0]["label"],
        "Self-hosted tokens this month"
    );
    assert_eq!(local["overview"][0]["value"], "1.2K");
    let tabs = local["token_tabs"].as_array().unwrap();
    assert_eq!(tabs.len(), 3);
    assert_eq!(tabs[2]["value"], "tokens_by_app");
    assert_eq!(tabs[0]["value"], "tokens_by_day");
    assert_eq!(tabs[1]["value"], "tokens_by_model");
    assert!(section(local, "tokens_by_day")["rows"].is_array());
    assert_eq!(
        section(local, "tokens_by_model")["rows"][0]["value"],
        "1.2K"
    );
    assert!(
        local["panel"]
            .as_array()
            .unwrap()
            .iter()
            .all(|section| !matches!(section["id"].as_str(), Some("limits" | "cost")))
    );
}

#[test]
fn local_reports_disabled_tracking_instead_of_a_fresh_zero() {
    let machine = Machine::with(&[("local", true)], None, "weekly");
    let snapshot = machine.json();
    let local = row(&snapshot, "local");
    assert_eq!(local["stale"], true);
    assert!(
        section(local, "status")
            .to_string()
            .contains("Auto or Native")
    );
}

#[test]
fn a_broken_local_database_is_not_an_empty_history() {
    let machine = Machine::with(&[("local", true)], None, "weekly");
    let config = machine.root.join("config.toml");
    let text = std::fs::read_to_string(&config).unwrap();
    std::fs::write(
        &config,
        text.replace("ccusage_enabled = false", r#"cost_source = "native""#),
    )
    .unwrap();
    let db = machine.root.join("data/opencode/opencode.db");
    std::fs::create_dir_all(db.parent().unwrap()).unwrap();
    std::fs::write(db, "invalid db").unwrap();
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_tokengauge"));
    cmd.env_clear().env("PATH", "/usr/bin");
    let (code, out, err) = machine.run_in(cmd, &["--json"]);
    assert_eq!(code, 0, "{err}");
    let snapshot: Value = serde_json::from_str(&out).unwrap();
    let local = row(&snapshot, "local");
    assert_eq!(local["stale"], true);
    let status = section(local, "status");
    assert!(
        status["rows"][0]["badge"]
            .as_str()
            .unwrap()
            .contains("local transcripts")
    );
    assert!(
        !status
            .to_string()
            .contains("No self-hosted tokens recorded")
    );
}
