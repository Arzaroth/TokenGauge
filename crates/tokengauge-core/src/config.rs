//! The config file: its shape, its defaults, and the few edits TokenGauge
//! makes to it on a user's behalf.
//!
//! Every section captures its unrecognised keys with `#[serde(flatten)]` rather
//! than letting serde drop them, so `--doctor` can name a line that no longer
//! does anything - a removed provider, a renamed knob - instead of the user
//! believing a setting is in force.
//!
//! Edits go through [`edit_config_file`], which parses with `toml_edit` and
//! writes back through `write_atomic`: a user's comments and key order survive
//! a `--set-provider`, and two writers cannot leave a half-written file behind.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

use crate::*;
use anyhow::anyhow;
use std::process::Command;

/// Provider configuration section.
#[derive(Debug, Clone, Deserialize, Serialize, Default)]
#[serde(default)]
pub struct ProvidersConfig {
    pub codex: Option<bool>,
    pub claude: Option<bool>,
    pub kimi: Option<bool>,
    pub grok: Option<bool>,
    pub glm: Option<bool>,
    pub openrouter: Option<bool>,
    pub opencode: Option<bool>,
    pub cursor: Option<bool>,
    pub copilot: Option<bool>,
    pub deepseek: Option<bool>,
    pub minimax: Option<bool>,
    pub mistral: Option<bool>,
    pub antigravity: Option<bool>,
    pub muse: Option<bool>,
    pub local: Option<bool>,
    /// Removed-provider keys (e.g. `[providers.zai]`) left over from older
    /// configs. Captured so `--doctor` can warn instead of silently ignoring.
    #[serde(flatten)]
    pub unknown: HashMap<String, toml::Value>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(default)]
pub struct WaybarConfig {
    pub window: WaybarWindow,
    /// Which side of the bar the module is installed on. No Rust code reads
    /// this - `scripts/install.sh` does, to decide where in waybar's own
    /// `modules-left`/`modules-right` to insert us, and it reads the value back
    /// out of here so a re-install keeps the side you chose. It is declared
    /// here so the field is not reported as an unknown key.
    pub placement: WaybarPlacement,
    pub primary: Option<String>,
    pub scroll_throttle_ms: u64,
    /// What happens on left-click on the waybar module. Only the TUI is left;
    /// `"popover"` still parses so an existing config keeps loading, and
    /// resolves to the TUI.
    pub click_action: ClickAction,
    /// Shell command used when `click_action = "tui"`. Empty = auto-detect
    /// (omarchy-launch-or-focus-tui if available, else the first terminal found:
    /// $TERMINAL, then the list in `launch::TERMINALS`).
    pub tui_command: String,
    /// Keys serde would otherwise drop in silence. The popover options lived
    /// here until 0.20.0 removed it, so a config carrying them still loads and
    /// the doctor can say which lines are dead.
    #[serde(flatten)]
    pub unknown: HashMap<String, toml::Value>,
}

impl WaybarConfig {
    fn pin_by_id(&mut self) {
        if let Some(primary) = self.primary.as_mut()
            && let Some(id) = crate::providers::provider_id(primary)
        {
            *primary = id.to_string();
        }
    }
}

impl Default for WaybarConfig {
    fn default() -> Self {
        Self {
            window: WaybarWindow::Daily,
            placement: WaybarPlacement::default(),
            primary: None,
            scroll_throttle_ms: 250,
            click_action: ClickAction::default(),
            tui_command: String::new(),
            unknown: HashMap::new(),
        }
    }
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum WaybarWindow {
    #[default]
    Daily,
    Weekly,
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum WaybarPlacement {
    Left,
    #[default]
    Right,
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum ClickAction {
    #[default]
    Tui,
    /// Removed in 0.20.0 - the waybar tooltip is the panel now. Kept so a
    /// config still carrying `click_action = "popover"` loads instead of
    /// failing to parse; it resolves to the TUI.
    Popover,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(default)]
pub struct TokenGaugeConfig {
    pub refresh_secs: u64,
    pub cache_file: PathBuf,
    /// Timeout in seconds for each provider request
    pub timeout_secs: u64,
    /// Delay in milliseconds between consecutive provider fetch starts. Spreads
    /// out fetches to avoid rate-limit (429) bursts. 0 disables staggering (all
    /// providers fetched at once).
    pub stagger_ms: u64,
    /// Master switch for cost figures. Off means no cost rows at all, whatever
    /// `cost_source` says. Named for the days when ccusage was the only way to
    /// get them.
    pub ccusage_enabled: bool,
    /// Timeout in seconds for each ccusage call, and for the price-table fetch.
    pub ccusage_timeout_secs: u64,
    /// Which mechanism produces cost figures: the native transcript readers,
    /// the ccusage subprocess, or native with ccusage as the fallback.
    pub cost_source: CostSource,
    pub providers: ProvidersConfig,
    pub waybar: WaybarConfig,
    pub notifications: NotificationsConfig,
    pub theme: ThemeConfig,
    pub update: UpdateConfig,
    pub sync: SyncConfig,
    pub credentials: CredentialsConfig,
    pub panel: PanelConfig,
    pub launch: crate::launch::LaunchConfig,
    /// Unknown top-level keys (e.g. the removed `codexbar_bin`) left over from
    /// older configs. Captured so `--doctor` can warn instead of ignoring.
    #[serde(flatten)]
    pub unknown: HashMap<String, toml::Value>,
}

impl TokenGaugeConfig {
    /// Config keys that are no longer recognized (own top-level keys plus any
    /// `providers.<name>` left from a removed provider), sorted for stable output.
    pub fn unknown_config_keys(&self) -> Vec<String> {
        let mut keys: Vec<String> = self.unknown.keys().cloned().collect();
        keys.extend(
            self.providers
                .unknown
                .keys()
                .map(|k| format!("providers.{k}")),
        );
        keys.extend(self.waybar.unknown.keys().map(|k| format!("waybar.{k}")));
        keys.extend(self.sync.unknown.keys().map(|k| format!("sync.{k}")));
        keys.extend(
            self.sync
                .providers
                .unknown
                .keys()
                .map(|k| format!("sync.providers.{k}")),
        );
        keys.extend(
            self.sync
                .dir
                .unknown
                .keys()
                .map(|k| format!("sync.dir.{k}")),
        );
        keys.extend(self.sync.s3.unknown.keys().map(|k| format!("sync.s3.{k}")));
        keys.extend(
            self.credentials
                .unknown
                .keys()
                .map(|k| format!("credentials.{k}")),
        );
        keys.extend(self.panel.unknown.keys().map(|k| format!("panel.{k}")));
        keys.sort();
        keys
    }
}

/// `[credentials]`: where the credential store a switcher writes lives, and
/// how often a credential the CLI is not signed into is asked about.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(default)]
pub struct CredentialsConfig {
    /// The store root. An empty path turns the store off.
    pub store: PathBuf,
    /// Seconds an inactive credential's last payload is carried before it is
    /// asked again. The live login is asked on every refresh regardless.
    pub inactive_refresh_secs: u64,
    #[serde(flatten)]
    pub unknown: HashMap<String, toml::Value>,
}

impl Default for CredentialsConfig {
    fn default() -> Self {
        Self {
            // Off in this crate's own tests, which build configs by default
            // all over: the default is the developer's store, and a test
            // reading it would ask about their logins.
            store: if cfg!(test) {
                PathBuf::new()
            } else {
                crate::credentials::default_store()
            },
            inactive_refresh_secs: crate::credentials::DEFAULT_INACTIVE_REFRESH_SECS,
            unknown: HashMap::new(),
        }
    }
}

impl CredentialsConfig {
    /// The store turned off. What a test's config wants: the default is the
    /// developer's own store, and a test reading it depends on their logins.
    pub fn off() -> Self {
        Self {
            store: PathBuf::new(),
            ..Self::default()
        }
    }

    /// The store root, or `None` when the store is turned off. A leading `~`
    /// is the home directory: a relative path would resolve against whichever
    /// directory the reading process happened to start in.
    pub fn store_root(&self) -> Option<PathBuf> {
        if self.store.as_os_str().is_empty() {
            return None;
        }
        let text = self.store.to_string_lossy();
        let rest = match text.strip_prefix("~/") {
            Some(rest) => rest,
            None if text == "~" => "",
            None => return Some(self.store.clone()),
        };
        Some(dirs::home_dir()?.join(rest))
    }
}

/// `[panel]`: how a provider with several credentials is drawn. Read by
/// [`crate::panel_spec`] rather than by a frontend, so every surface agrees.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(default)]
pub struct PanelConfig {
    #[serde(deserialize_with = "or_default")]
    pub overview: bool,
    /// Draw the active credential's limits and none of the others'. The
    /// `plans` header still adds them all up, and says how many there are.
    #[serde(deserialize_with = "or_default")]
    pub active_credential_only: bool,
    #[serde(deserialize_with = "or_default")]
    pub plans_total: PlansTotal,
    /// One bar segment per credential under each `plans` meter, in place of
    /// a single pooled bar.
    #[serde(deserialize_with = "or_true")]
    pub split_bars: bool,
    /// The language the panel reads in. `auto` follows the locale.
    #[serde(deserialize_with = "or_default")]
    pub language: crate::i18n::LanguageSetting,
    /// Allow for a provider's dated offers ([`crate::promotions`]) in the pace.
    #[serde(deserialize_with = "or_true")]
    pub usage_promotions: bool,
    #[serde(flatten)]
    pub unknown: HashMap<String, toml::Value>,
}

/// A `[panel]` value that does not parse reads as the default rather than
/// failing the whole config: these are hand-edited, and a config that does not
/// load takes every frontend down, `--set-panel` that would repair it included.
fn or_default<'de, D, T>(deserializer: D) -> std::result::Result<T, D::Error>
where
    D: serde::Deserializer<'de>,
    T: serde::de::DeserializeOwned + Default,
{
    Ok(toml::Value::deserialize(deserializer)?
        .try_into()
        .unwrap_or_default())
}

fn or_true<'de, D>(deserializer: D) -> std::result::Result<bool, D::Error>
where
    D: serde::Deserializer<'de>,
{
    Ok(toml::Value::deserialize(deserializer)?
        .as_bool()
        .unwrap_or(true))
}

impl Default for PanelConfig {
    fn default() -> Self {
        Self {
            overview: false,
            active_credential_only: false,
            plans_total: PlansTotal::default(),
            split_bars: true,
            language: crate::i18n::LanguageSetting::default(),
            usage_promotions: true,
            unknown: HashMap::new(),
        }
    }
}

/// How the `plans` header adds credentials up.
#[derive(Debug, Clone, Copy, Deserialize, Serialize, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum PlansTotal {
    /// By each plan's nominal multiplier, in units of the largest plan. A plan
    /// with no known weight is left out.
    #[default]
    Weighted,
    /// Every credential counts 100%, whatever its plan.
    Absolute,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(default)]
pub struct NotificationsConfig {
    /// Enable desktop notifications (via `notify-send`) when usage crosses thresholds.
    pub enabled: bool,
    /// Percentage thresholds at which to notify. Applied per (provider, window).
    pub thresholds: Vec<u8>,
}

impl Default for NotificationsConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            thresholds: vec![50, 80, 95],
        }
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(default)]
pub struct UpdateConfig {
    /// Have the daemon periodically check GitHub releases and notify (via
    /// `notify-send`) when a newer version is available. Applying is never
    /// automatic - the user triggers `tokengauge --update`.
    pub check: bool,
    /// Seconds between daemon update checks. Default 6h.
    pub check_interval_secs: u64,
}

impl Default for UpdateConfig {
    fn default() -> Self {
        Self {
            check: true,
            check_interval_secs: 21600,
        }
    }
}

pub fn load_config(path: Option<PathBuf>) -> Result<TokenGaugeConfig> {
    let path = path.unwrap_or_else(default_config_path);

    let contents = fs::read_to_string(&path)
        .with_context(|| format!("failed to read config at {}", path.display()))?;
    let mut config: TokenGaugeConfig = toml::from_str(&contents)
        .with_context(|| format!("failed to parse config at {}", path.display()))?;

    crate::i18n::apply(config.panel.language);
    crate::promotions::apply(config.panel.usage_promotions);

    // Apply defaults for empty values
    if config.cache_file.as_os_str().is_empty() {
        config.cache_file = default_cache_file();
    }
    // Every config written before 0.21 carries the old temp-dir path
    // explicitly, so treating it as an opt-out would strand those users in
    // /tmp forever. Read it as "never chose one" and move them.
    if config.cache_file == legacy_cache_file() {
        config.cache_file = default_cache_file();
    }
    migrate_legacy_state(&config.cache_file);
    if config.refresh_secs == 0 {
        config.refresh_secs = 600;
    }
    config.waybar.pin_by_id();

    Ok(config)
}

pub fn write_default_config(path: &Path) -> Result<()> {
    ensure_config_dir(path)?;
    let contents = r#"# TokenGauge Configuration

# Refresh interval in seconds
refresh_secs = 600

# Snapshot location. Defaults to $XDG_STATE_HOME/tokengauge/tokengauge-usage.json
# (%LOCALAPPDATA%\TokenGauge on Windows); the state files beside it - selected
# provider, daemon socket, refresh sentinel - follow its directory.
# cache_file = ""

# Delay in milliseconds between provider fetch starts. Spreads out codexbar
# calls to avoid rate-limit (429) bursts when several providers are enabled.
# 0 = fetch all at once (fastest, default).
stagger_ms = 0

# Master switch for cost figures. false = no cost rows at all.
ccusage_enabled = true
# Where cost figures come from:
#   "auto"    - read the transcripts natively, and ask ccusage only about
#               enabled providers the readers found nothing for, such as a
#               Kimi or Grok plan driven from its own CLI (default)
#   "native"  - native readers only, no subprocess and no Node/Bun needed
#   "ccusage" - the ccusage subprocess only
# cost_source = "auto"
# Timeout in seconds for each ccusage call, and for the price-table refresh.
ccusage_timeout_secs = 15

[notifications]
# Fire desktop notifications (notify-send) when usage crosses thresholds.
enabled = true
# Percentages to alert on (one notification per threshold per window).
thresholds = [50, 80, 95]

[waybar]
# Which window to show in waybar: "daily" or "weekly"
window = "daily"
# Where to place the module: "left" or "right"
placement = "right"
# Provider pinned to the bar. Unset = highest usage in the chosen window.
# Scrolling browses Details without changing the pin.
# primary = "claude"
# Left-click action: "tui" opens the terminal TUI.
click_action = "tui"
# Optional explicit launcher for click_action = "tui". Empty = auto-detect
# (omarchy-launch-or-focus-tui if present, else $TERMINAL, ghostty, alacritty,
# kitty, wezterm, foot, ptyxis, kgx, gnome-terminal, konsole or xterm).
# tui_command = "ghostty -e tokengauge-tui"

[credentials]
# The credential store remuda (github.com/Arzaroth/remuda) keeps every captured
# Claude and Codex login in. Each one gets its own limits in the panel, and
# the panel adds them up by plan. Read, never written. Defaults to
# ~/.local/share/remuda/credentials (%LOCALAPPDATA%\remuda\credentials on
# Windows); set it if remuda's store is elsewhere, or to "" to turn it off.
# store = "/home/you/.local/share/remuda/credentials"
# Seconds before a credential the CLI is not signed into is asked again.
# One whose 5-hour window is past 10% is asked every refresh_secs instead.
# inactive_refresh_secs = 1800

[panel]
overview = true
# With several credentials for one provider: draw only the active one's
# limits. The ALL PLANS header still adds every credential up.
# active_credential_only = false
# How ALL PLANS adds credentials up: "weighted" by each plan's nominal
# multiplier, or "absolute", where every credential counts 100%.
# plans_total = "weighted"
# One bar segment per credential under ALL PLANS, instead of one pooled bar.
# split_bars = true
# The language the panel reads in: "auto" follows the locale, or "en" or "fr".
# language = "auto"
# Project the pace with known usage offers, such as Claude's half-rate
# holidays. Turn it off for an account the offer leaves out.
# usage_promotions = true

[providers]
# OAuth providers - set to true/false to enable/disable
codex = true
claude = true
# Kimi Code (kimi.com/code). Reads the kimi CLI token
# (~/.kimi-code/credentials/kimi-code.json) or the KIMI_CODE_API_KEY env var.
# Disabled by default; set to true after signing in with kimi.
# kimi = true
# Grok build (x.ai). Reads the grok CLI token (~/.grok/auth.json).
# Disabled by default; set to true after signing in with `grok login`.
# grok = true
# GLM Coding Plan (z.ai / zcode.z.ai). Reads the Z_AI_API_KEY env var
# (legacy ZAI_API_TOKEN). Set Z_AI_API_HOST for the China BigModel region.
# Disabled by default.
# glm = true
# local = true
"#;
    fs::write(path, contents)
        .with_context(|| format!("failed to write config {}", path.display()))?;
    Ok(())
}

/// Apply an in-place edit to the config file, preserving comments/formatting
/// and writing atomically (temp file + rename) so a crash mid-write can't
/// truncate the user's config. Creates a default config first if none exists.
pub fn edit_config_file<F>(path: &Path, edit: F) -> Result<()>
where
    F: FnOnce(&mut toml_edit::DocumentMut),
{
    if !path.exists() {
        write_default_config(path)?;
    }
    let text = fs::read_to_string(path)
        .with_context(|| format!("failed to read config {}", path.display()))?;
    let mut doc = text
        .parse::<toml_edit::DocumentMut>()
        .with_context(|| format!("config at {} is not valid TOML", path.display()))?;

    edit(&mut doc);

    // Through write_atomic, which names its temp per call. A fixed `.toml.tmp`
    // had two writers - `--set-provider` from a frontend and the settings pane
    // of another - clobbering each other's half-written file and renaming the
    // result over the config.
    write_atomic(path, doc.to_string().as_bytes())
        .with_context(|| format!("failed to replace {}", path.display()))?;
    Ok(())
}

pub(crate) fn ensure_table<'a>(
    doc: &'a mut toml_edit::DocumentMut,
    key: &str,
) -> &'a mut toml_edit::Table {
    if doc.get(key).and_then(|i| i.as_table()).is_none() {
        // An existing inline table (`providers = { codex = true }`) reads as None
        // via as_table(); convert it in place so its keys survive instead of
        // silently overwriting the user's settings with an empty table.
        let replacement = doc
            .get(key)
            .and_then(|i| i.as_inline_table())
            .cloned()
            .map(|t| toml_edit::Item::Table(t.into_table()))
            .unwrap_or_else(|| toml_edit::Item::Table(toml_edit::Table::new()));
        doc.insert(key, replacement);
    }
    doc[key].as_table_mut().expect("just ensured table")
}

/// Ask a running TokenGauge daemon (`tokengauge --daemon`) to reload its config
/// from disk without a restart. No-op when no daemon is running.
///
/// Matches the full command line: the old 17-char binary name exceeded procps'
/// 15-char comm cap, so a bare `pkill` on it matched nothing. The `--daemon`
/// fragment also keeps us from signalling the short-lived one-shot invocation
/// that triggered the edit (it has no SIGHUP handler).
///
/// Both names are matched: a daemon started before the rename, or from a
/// systemd unit still naming the old path, is the same process to reload.
pub fn signal_daemon_reload() {
    let _ = Command::new("pkill")
        .arg("-HUP")
        .arg("-f")
        .arg(r"tokengauge(-waybar)? --daemon")
        .status();
}

/// Enable/disable an OAuth provider (codex, claude) in the config file.
pub fn config_set_oauth_provider(path: &Path, name: &str, enabled: bool) -> Result<()> {
    if !PROVIDERS.contains(&name) {
        return Err(anyhow!(
            "unknown provider '{name}' (expected one of: {})",
            PROVIDERS.join(", ")
        ));
    }
    let name = name.to_string();
    edit_config_file(path, |doc| {
        let providers = ensure_table(doc, "providers");
        providers[&name] = toml_edit::value(enabled);
    })
}

/// The keys `--set-panel` accepts, with the values each takes.
pub const PANEL_KEYS: &[(&str, &[&str])] = &[
    ("overview", &["true", "false"]),
    ("active_credential_only", &["true", "false"]),
    ("plans_total", &["weighted", "absolute"]),
    ("split_bars", &["true", "false"]),
    ("language", &["auto", "en", "fr"]),
    ("usage_promotions", &["true", "false"]),
];

/// Set one `[panel]` key. Validated against [`PANEL_KEYS`] before anything is
/// written, so a typo from a frontend cannot land a key the doctor then has
/// to call unknown.
pub fn config_set_panel(path: &Path, key: &str, value: &str) -> Result<()> {
    let (key, values) = PANEL_KEYS.iter().find(|(k, _)| *k == key).ok_or_else(|| {
        let known: Vec<&str> = PANEL_KEYS.iter().map(|(k, _)| *k).collect();
        anyhow!(
            "unknown panel key '{key}' (expected one of: {})",
            known.join(", ")
        )
    })?;
    if !values.contains(&value) {
        return Err(anyhow!(
            "invalid value '{value}' for {key} (expected one of: {})",
            values.join(", ")
        ));
    }
    edit_config_file(path, |doc| {
        let panel = ensure_table(doc, "panel");
        panel[*key] = match value.parse::<bool>() {
            Ok(b) => toml_edit::value(b),
            Err(_) => toml_edit::value(value),
        };
    })
}

/// Set (or clear, when `None`) the pinned `[waybar].primary` provider.
pub fn config_set_primary(path: &Path, primary: Option<&str>) -> Result<()> {
    let primary = primary.map(|s| s.to_string());
    edit_config_file(path, |doc| {
        let waybar = ensure_table(doc, "waybar");
        match &primary {
            Some(p) => waybar["primary"] = toml_edit::value(p.as_str()),
            None => {
                waybar.remove("primary");
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_edits_preserve_comments_and_toggle_values() {
        let dir = std::env::temp_dir().join(format!("tg-cfgtest-{}", std::process::id()));
        let _ = fs::create_dir_all(&dir);
        let path = dir.join("config.toml");
        fs::write(
            &path,
            "# my config\n[providers]\n# oauth\ncodex = true\nclaude = true\n\n[waybar]\nwindow = \"daily\"\n",
        )
        .unwrap();

        config_set_oauth_provider(&path, "claude", false).unwrap();
        config_set_primary(&path, Some("codex")).unwrap();

        let out = fs::read_to_string(&path).unwrap();
        assert!(out.contains("# my config"), "top comment lost: {out}");
        assert!(out.contains("# oauth"), "section comment lost: {out}");
        assert!(out.contains("claude = false"), "toggle not applied: {out}");
        assert!(
            out.contains("codex = true"),
            "other provider changed: {out}"
        );
        assert!(
            out.contains("primary = \"codex\""),
            "primary not set: {out}"
        );

        // Clearing primary removes the key, keeps the rest.
        config_set_primary(&path, None).unwrap();
        let out = fs::read_to_string(&path).unwrap();
        assert!(!out.contains("primary ="), "primary not cleared: {out}");
        assert!(out.contains("window = \"daily\""));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn set_panel_writes_typed_values_and_refuses_what_it_does_not_know() {
        let dir = std::env::temp_dir().join(format!("tg-cfgpanel-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let _ = fs::create_dir_all(&dir);
        let path = dir.join("config.toml");
        fs::write(&path, "# mine\n[providers]\nclaude = true\n").unwrap();

        config_set_panel(&path, "active_credential_only", "true").unwrap();
        config_set_panel(&path, "plans_total", "absolute").unwrap();
        config_set_panel(&path, "split_bars", "false").unwrap();
        config_set_panel(&path, "usage_promotions", "false").unwrap();
        assert!(config_set_panel(&path, "plans_total", "true").is_err());
        assert!(config_set_panel(&path, "colour", "red").is_err());

        let out = fs::read_to_string(&path).unwrap();
        assert!(out.starts_with("# mine"), "{out}");
        let config: TokenGaugeConfig = toml::from_str(&out).unwrap();
        assert!(config.panel.active_credential_only);
        assert_eq!(config.panel.plans_total, PlansTotal::Absolute);
        assert!(!config.panel.split_bars);
        assert!(!config.panel.usage_promotions);
        assert!(config.unknown_config_keys().is_empty());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_panel_value_that_does_not_parse_reads_as_the_default() {
        let config: TokenGaugeConfig = toml::from_str(
            "[panel]\nactive_credential_only = \"yes\"\nplans_total = \"Absolute\"\nsplit_bars = \"no\"\n",
        )
        .unwrap();
        assert!(!config.panel.active_credential_only);
        assert_eq!(config.panel.plans_total, PlansTotal::Weighted);
        assert!(config.panel.split_bars);

        let config: TokenGaugeConfig =
            toml::from_str("[panel]\nplans_total = \"absolute\"\nsplit_bars = false\n").unwrap();
        assert_eq!(config.panel.plans_total, PlansTotal::Absolute);
        assert!(!config.panel.split_bars);
        assert!(config.panel.usage_promotions);
        let config: TokenGaugeConfig = toml::from_str("[panel]\nusage_promotions = false").unwrap();
        assert!(!config.panel.usage_promotions);
    }

    #[test]
    fn config_edit_preserves_inline_provider_table() {
        let dir = std::env::temp_dir().join(format!("tg-cfginline-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let _ = fs::create_dir_all(&dir);
        let path = dir.join("config.toml");
        fs::write(&path, "providers = { codex = true, claude = true }\n").unwrap();

        config_set_oauth_provider(&path, "claude", false).unwrap();

        let out = fs::read_to_string(&path).unwrap();
        assert!(out.contains("codex = true"), "codex wiped: {out}");
        assert!(out.contains("claude = false"), "claude not toggled: {out}");

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn config_edit_creates_default_when_missing() {
        let dir = std::env::temp_dir().join(format!("tg-cfgtest2-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let path = dir.join("config.toml");
        assert!(!path.exists());

        config_set_oauth_provider(&path, "codex", false).unwrap();
        assert!(path.exists());
        let out = fs::read_to_string(&path).unwrap();
        assert!(out.contains("codex = false"), "{out}");

        let _ = fs::remove_dir_all(&dir);
    }

    // ------------------------------------------------------------------------
    // ProvidersConfig tests
    // ------------------------------------------------------------------------

    #[test]
    fn providers_config_enabled_oauth_only() {
        let config = ProvidersConfig {
            codex: Some(true),
            claude: Some(true),
            ..Default::default()
        };
        let enabled = config.enabled_providers();
        assert_eq!(enabled.len(), 2);
        assert!(enabled.contains(&"codex"));
        assert!(enabled.contains(&"claude"));
    }

    #[test]
    fn providers_config_disabled_oauth() {
        let config = ProvidersConfig {
            codex: Some(false),
            claude: Some(true),
            ..Default::default()
        };
        let enabled = config.enabled_providers();
        assert_eq!(enabled, vec!["claude"]);
    }

    #[test]
    fn providers_config_none_means_disabled() {
        let config = ProvidersConfig::default();
        let enabled = config.enabled_providers();
        assert!(enabled.is_empty());
    }

    #[test]
    fn providers_config_is_enabled() {
        let config = ProvidersConfig {
            codex: Some(true),
            claude: Some(false),
            ..Default::default()
        };
        assert!(config.is_enabled("codex"));
        assert!(!config.is_enabled("claude"));
        assert!(!config.is_enabled("kimik2"));
        assert!(!config.is_enabled("unknown"));
    }

    // ------------------------------------------------------------------------
    // WaybarConfig tests
    // ------------------------------------------------------------------------

    #[test]
    fn waybar_config_default() {
        let config = WaybarConfig::default();
        assert_eq!(config.window, WaybarWindow::Daily);
        assert_eq!(config.placement, WaybarPlacement::Right);
    }

    #[test]
    fn tokengauge_config_default() {
        let config = TokenGaugeConfig::default();
        assert_eq!(config.refresh_secs, 600);
        assert!(config.providers.codex.unwrap_or(false));
        assert!(config.providers.claude.unwrap_or(false));
    }

    #[test]
    fn unknown_config_keys_flags_removed_providers_and_keys() {
        let config: TokenGaugeConfig = toml::from_str(
            "codexbar_bin = \"codexbar\"\n[providers]\nclaude = true\n\n[providers.zai]\napi_key = \"x\"\n\n[waybar]\npopover_command = \"tokengauge-popover --toggle\"\n",
        )
        .expect("legacy config still parses");
        // Including the options of the popover 0.20.0 removed: serde would drop
        // a stale `[waybar]` key in silence, leaving the line in the file with
        // nothing to say it does nothing.
        assert_eq!(
            config.unknown_config_keys(),
            vec![
                "codexbar_bin".to_string(),
                "providers.zai".to_string(),
                "waybar.popover_command".to_string()
            ]
        );
        // Parsing does not fail - the daemon keeps running on an old config.
        assert!(config.providers.claude.unwrap_or(false));
    }

    /// The transport sections were the gap: a typo in `[sync.s3]` means sync
    /// quietly does not work, which is the one failure the whole unknown-key
    /// mechanism exists to make loud. Both were dropped in silence.
    #[test]
    fn a_typo_in_a_transport_section_is_reported_too() {
        let config: TokenGaugeConfig = toml::from_str(
            "[sync.dir]\npath = \"/tmp/x\"\npth = \"typo\"\n\
             [sync.s3]\nbucket = \"b\"\nendpiont = \"typo\"\n",
        )
        .expect("parses");
        let keys = config.unknown_config_keys();
        assert!(keys.contains(&"sync.dir.pth".to_string()), "{keys:?}");
        assert!(keys.contains(&"sync.s3.endpiont".to_string()), "{keys:?}");
        // The real keys beside them are not mistaken for typos.
        assert_eq!(keys.len(), 2, "{keys:?}");
    }

    #[test]
    fn waybar_config_default_placement_is_right() {
        assert_eq!(WaybarPlacement::default(), WaybarPlacement::Right);
    }

    #[test]
    fn waybar_placement_deserializes_lowercase() {
        let left: WaybarConfig =
            toml::from_str(r#"placement = "left""#).expect("parse left placement");
        assert_eq!(left.placement, WaybarPlacement::Left);

        let right: WaybarConfig =
            toml::from_str(r#"placement = "right""#).expect("parse right placement");
        assert_eq!(right.placement, WaybarPlacement::Right);
    }

    #[test]
    fn waybar_config_missing_placement_field_defaults_to_right() {
        let config: WaybarConfig =
            toml::from_str(r#"window = "daily""#).expect("parse partial waybar config");
        assert_eq!(config.window, WaybarWindow::Daily);
        assert_eq!(config.placement, WaybarPlacement::Right);
        assert_eq!(config.primary, None);
    }

    #[test]
    fn a_pin_saved_as_a_label_loads_as_its_id() {
        for (saved, loaded) in [
            ("opencode go", "opencode"),
            ("Codex", "codex"),
            ("mystery", "mystery"),
        ] {
            let mut config: WaybarConfig =
                toml::from_str(&format!("primary = {saved:?}")).expect("parse primary");
            config.pin_by_id();
            assert_eq!(config.primary.as_deref(), Some(loaded));
        }
    }

    #[test]
    fn waybar_config_primary_round_trips() {
        let config: WaybarConfig = toml::from_str(r#"primary = "claude""#).expect("parse primary");
        assert_eq!(config.primary.as_deref(), Some("claude"));
    }

    #[test]
    fn cost_source_parses_every_spelling() {
        for (text, expected) in [
            ("auto", CostSource::Auto),
            ("native", CostSource::Native),
            ("ccusage", CostSource::Ccusage),
        ] {
            let cfg: TokenGaugeConfig =
                toml::from_str(&format!("cost_source = \"{text}\"\n")).expect("parses");
            assert_eq!(cfg.cost_source, expected, "{text}");
        }
        // Absent means auto, which is what an existing config has.
        let cfg: TokenGaugeConfig = toml::from_str("refresh_secs = 600\n").expect("parses");
        assert_eq!(cfg.cost_source, CostSource::Auto);
        assert!(toml::from_str::<TokenGaugeConfig>("cost_source = \"nope\"\n").is_err());
    }
}
