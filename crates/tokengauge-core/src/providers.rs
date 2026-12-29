//! One table that says everything TokenGauge knows about a provider.
//!
//! Nine facts used to live in nine `match` statements scattered across the
//! crate - the display label, the CLI its credentials come from, how to probe
//! those credentials, the glyph, the brand colour, the bundled logo, the
//! dashboard and status URLs, the three window labels, which config field
//! toggles it, whether a transcript reader can produce per-call events for it,
//! and how to fetch it. Nothing kept them in step: adding a provider meant
//! finding all nine, and forgetting one produced a provider that fetched fine
//! and rendered under its own bare id, or had no dashboard to middle-click to.
//!
//! Adding a provider is one row here plus its fetcher module. What cannot be a
//! row is [`ProvidersConfig`], because serde needs named fields to read
//! `[providers]` - so the row carries an accessor for its field instead, and a
//! test asserts every id in the table has one that works.

use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Result, anyhow};
use chrono::Utc;

use crate::credentials::{LiveHold, StoreReader};
use crate::{
    ProviderPayload, ProvidersConfig, antigravity, claude, codex, copilot, cursor, deepseek, glm,
    grok, kimi, minimax, mistral, muse, opencode, openrouter,
};

/// Whether a provider's credentials are currently available, and where from.
pub struct AuthStatus {
    /// At least one accepted auth source is present.
    pub ok: bool,
    /// What was found (or what is missing).
    pub detail: String,
    /// How to satisfy it when missing (empty when `ok`).
    pub hint: &'static str,
}

#[derive(Debug, Clone, Copy)]
pub struct ProviderUrls {
    pub dashboard: Option<&'static str>,
    pub status: Option<&'static str>,
}

pub struct ProviderIcon {
    pub glyph: &'static str,
    pub color_hex: &'static str,
    /// What the mark is drawn in, or `None` for the frontend's foreground.
    pub mark_hex: Option<&'static str>,
}

type LiveFetch = fn(Duration, Option<&Path>) -> Result<Vec<ProviderPayload>>;

/// Everything the rest of the crate needs to know about one provider.
pub struct ProviderMeta {
    /// The key in `[providers]`, in the snapshot, and on the wire.
    pub id: &'static str,
    /// How it is spelled to a user. Acronyms keep their case, which is the
    /// whole reason this is not `id.to_uppercase()`.
    pub label: &'static str,
    /// The CLI its credentials come from. `None` means an API key in the
    /// environment, and `--doctor` says so rather than naming a missing CLI.
    pub cli: Option<&'static str>,
    pub glyph: &'static str,
    pub urls: ProviderUrls,
    /// Labels for the session, weekly and tertiary windows. Every provider
    /// slices its limits differently and calls the slices different things.
    pub windows: (&'static str, &'static str, &'static str),
    /// True when a transcript reader produces per-call events for it. That is
    /// what fleet sync needs to bucket, and what `cost_source = "auto"` checks
    /// before falling back to ccusage.
    pub natively_read: bool,
    fetch: LiveFetch,
    /// How its credentials are read from a switcher's credential store, for
    /// the providers remuda keeps. `None` for everything else.
    store: Option<StoreReader>,
    auth: fn() -> AuthStatus,
    /// `[providers]` is a serde struct with named fields, so the toggle cannot
    /// be a table lookup. This is the accessor for this provider's field.
    enabled_in: fn(&ProvidersConfig) -> Option<bool>,
}

pub const PROVIDER_META: &[ProviderMeta] = &[
    ProviderMeta {
        id: "codex",
        label: "Codex",
        cli: Some("codex"),
        glyph: "\u{f0b2b}",
        urls: ProviderUrls {
            dashboard: Some("https://platform.openai.com/usage"),
            status: Some("https://status.openai.com"),
        },
        windows: ("Session", "Weekly", "Tertiary"),
        natively_read: true,
        fetch: codex::fetch,
        store: Some(StoreReader {
            live: codex::live_login,
            live_is_cheap: true,
            tokens: codex::stored_tokens,
            fetch: codex::fetch_stored,
            check: codex::check_stored,
            weigh: None,
            hold: None,
        }),
        auth: codex_auth,
        enabled_in: |c| c.codex,
    },
    ProviderMeta {
        id: "claude",
        label: "Claude",
        cli: Some("claude"),
        glyph: "\u{f0721}",
        urls: ProviderUrls {
            dashboard: Some("https://claude.ai/settings/usage"),
            status: Some("https://status.anthropic.com"),
        },
        windows: ("Session", "Weekly (all)", "Weekly (Sonnet)"),
        natively_read: true,
        fetch: |timeout, _| claude::fetch(timeout),
        store: Some(StoreReader {
            live: claude::live_login,
            live_is_cheap: false,
            tokens: claude::stored_tokens,
            fetch: claude::fetch_stored,
            check: claude::check_stored,
            weigh: Some(claude::stored_weight),
            hold: Some(LiveHold {
                account: claude::live_account_id,
                check: |now| claude::credential_status(now).map(drop),
            }),
        }),
        auth: claude_auth,
        enabled_in: |c| c.claude,
    },
    ProviderMeta {
        id: "kimi",
        label: "Kimi",
        cli: Some("kimi"),
        glyph: "\u{f06a9}",
        urls: ProviderUrls {
            dashboard: Some("https://www.kimi.com/code/console"),
            status: None,
        },
        windows: ("Weekly", "Rate Limit", "Tertiary"),
        natively_read: true,
        fetch: |timeout, _| kimi::fetch(timeout),
        store: Some(StoreReader {
            live: kimi::live_login,
            live_is_cheap: true,
            tokens: kimi::stored_tokens,
            fetch: kimi::fetch_stored,
            check: kimi::check_stored,
            weigh: None,
            hold: None,
        }),
        auth: kimi_auth,
        enabled_in: |c| c.kimi,
    },
    ProviderMeta {
        id: "grok",
        label: "Grok",
        cli: Some("grok"),
        glyph: "\u{f06a9}",
        urls: ProviderUrls {
            dashboard: Some("https://grok.com/?_s=usage"),
            status: Some("https://status.x.ai"),
        },
        windows: ("Weekly", "On-demand", "Tertiary"),
        natively_read: true,
        fetch: |timeout, _| grok::fetch(timeout),
        store: Some(StoreReader {
            live: grok::live_login,
            live_is_cheap: true,
            tokens: grok::stored_tokens,
            fetch: grok::fetch_stored,
            check: grok::check_stored,
            weigh: None,
            hold: None,
        }),
        auth: grok_auth,
        enabled_in: |c| c.grok,
    },
    ProviderMeta {
        id: "glm",
        label: "GLM",
        // An API key in the environment, so there is no CLI to name.
        cli: None,
        glyph: "\u{f06a9}",
        urls: ProviderUrls {
            dashboard: Some("https://zcode.z.ai/en"),
            status: None,
        },
        windows: ("Weekly", "30-day", "5-hour"),
        natively_read: false,
        fetch: |timeout, _| glm::fetch(timeout),
        store: Some(StoreReader {
            live: glm::live_login,
            live_is_cheap: true,
            tokens: crate::credentials::stored_key_tokens,
            fetch: glm::fetch_stored,
            check: crate::credentials::check_stored_key,
            weigh: None,
            hold: None,
        }),
        auth: glm_auth,
        enabled_in: |c| c.glm,
    },
    ProviderMeta {
        id: "copilot",
        label: "Copilot",
        cli: None,
        glyph: "\u{f4b8}",
        urls: ProviderUrls {
            dashboard: Some("https://github.com/settings/copilot"),
            status: Some("https://www.githubstatus.com"),
        },
        windows: ("Monthly", "Weekly", "Tertiary"),
        natively_read: false,
        fetch: |timeout, _| copilot::fetch(timeout),
        store: Some(StoreReader {
            live: copilot::live_login,
            live_is_cheap: false,
            tokens: crate::credentials::stored_key_tokens,
            fetch: copilot::fetch_stored,
            check: crate::credentials::check_stored_key,
            weigh: None,
            hold: None,
        }),
        auth: copilot_auth,
        enabled_in: |c| c.copilot,
    },
    ProviderMeta {
        id: "antigravity",
        label: "Antigravity",
        cli: Some("agy"),
        glyph: "\u{f02ad}",
        urls: ProviderUrls {
            dashboard: Some("https://antigravity.google"),
            status: None,
        },
        windows: ("Session", "Weekly", "Tertiary"),
        natively_read: true,
        fetch: |timeout, _| antigravity::fetch(timeout),
        store: Some(StoreReader {
            live: antigravity::live_login,
            live_is_cheap: false,
            tokens: antigravity::stored_tokens,
            fetch: antigravity::fetch_stored,
            check: antigravity::check_stored,
            weigh: None,
            hold: None,
        }),
        auth: antigravity_auth,
        enabled_in: |c| c.antigravity,
    },
    ProviderMeta {
        id: "deepseek",
        label: "DeepSeek",
        cli: None,
        glyph: "\u{f06a9}",
        urls: ProviderUrls {
            dashboard: Some("https://platform.deepseek.com/usage"),
            status: Some("https://status.deepseek.com"),
        },
        windows: ("Balance", "Weekly", "Tertiary"),
        natively_read: false,
        fetch: |timeout, _| deepseek::fetch(timeout),
        store: Some(StoreReader {
            live: deepseek::live_login,
            live_is_cheap: true,
            tokens: crate::credentials::stored_key_tokens,
            fetch: deepseek::fetch_stored,
            check: crate::credentials::check_stored_key,
            weigh: None,
            hold: None,
        }),
        auth: deepseek_auth,
        enabled_in: |c| c.deepseek,
    },
    ProviderMeta {
        id: "minimax",
        label: "MiniMax",
        cli: None,
        glyph: "\u{f06a9}",
        urls: ProviderUrls {
            dashboard: Some("https://platform.minimax.io/user-center/payment/token-plan"),
            status: None,
        },
        windows: ("Session", "Weekly", "Tertiary"),
        natively_read: false,
        fetch: |timeout, _| minimax::fetch(timeout),
        store: Some(StoreReader {
            live: minimax::live_login,
            live_is_cheap: true,
            tokens: crate::credentials::stored_key_tokens,
            fetch: minimax::fetch_stored,
            check: crate::credentials::check_stored_key,
            weigh: None,
            hold: None,
        }),
        auth: minimax_auth,
        enabled_in: |c| c.minimax,
    },
    ProviderMeta {
        id: "mistral",
        label: "Mistral",
        cli: None,
        glyph: "\u{f06a9}",
        urls: ProviderUrls {
            dashboard: Some("https://admin.mistral.ai/subscription"),
            status: Some("https://status.mistral.ai"),
        },
        windows: ("5-hour", "Weekly", "Monthly"),
        natively_read: true,
        fetch: |timeout, _| mistral::fetch(timeout),
        store: None,
        auth: mistral_auth,
        enabled_in: |c| c.mistral,
    },
    ProviderMeta {
        id: "muse",
        label: "Muse",
        cli: Some("muse"),
        glyph: "\u{f06a9}",
        urls: ProviderUrls {
            dashboard: Some("https://www.meta.ai"),
            status: None,
        },
        windows: ("Session", "Weekly", "Tertiary"),
        natively_read: false,
        fetch: |timeout, _| muse::fetch(timeout),
        store: None,
        auth: muse_auth,
        enabled_in: |c| c.muse,
    },
    ProviderMeta {
        id: "openrouter",
        label: "OpenRouter",
        // An API key in the environment: the key is pasted into whichever
        // agent routes through it, so no file on disk reliably holds one.
        cli: None,
        glyph: "\u{f0ac}",
        urls: ProviderUrls {
            dashboard: Some("https://openrouter.ai/activity"),
            status: Some("https://status.openrouter.ai"),
        },
        // Not three windows of a plan: the first is how much of the purchased
        // credit is gone, the second the cap on this key when it has one, and
        // there is no third. See `openrouter.rs` for why the daily/weekly/
        // monthly figures are cost rather than windows.
        windows: ("Credit", "Key limit", "Tertiary"),
        natively_read: false,
        fetch: |timeout, _| openrouter::fetch(timeout),
        store: Some(StoreReader {
            live: openrouter::live_login,
            live_is_cheap: true,
            tokens: crate::credentials::stored_key_tokens,
            fetch: openrouter::fetch_stored,
            check: crate::credentials::check_stored_key,
            weigh: None,
            hold: None,
        }),
        auth: openrouter_auth,
        enabled_in: |c| c.openrouter,
    },
    ProviderMeta {
        id: "opencode",
        // Go specifically, not Zen: the two are separate products on one
        // account and only Go has limits to draw. If Zen's balance ever
        // becomes readable it is its own row, not a second meaning for this
        // one.
        label: "opencode Go",
        // The key is minted on the web and pasted into the TUI with
        // `/connect`, which files it in opencode's auth.json beside every
        // other provider's login: a key, not a CLI login to name.
        cli: None,
        glyph: "\u{f121}",
        urls: ProviderUrls {
            dashboard: Some("https://opencode.ai/auth"),
            status: None,
        },
        // opencode's caps are per-model dollar amounts, and the API aggregates
        // them into these three periods before we see them: the 5-hour window
        // is 20% of the monthly cap, the weekly 50%.
        windows: ("5-hour", "Weekly", "Monthly"),
        natively_read: false,
        fetch: |timeout, _| opencode::fetch(timeout),
        store: Some(StoreReader {
            live: opencode::live_login,
            live_is_cheap: true,
            tokens: crate::credentials::stored_key_tokens,
            fetch: opencode::fetch_stored,
            check: crate::credentials::check_stored_key,
            weigh: None,
            hold: None,
        }),
        auth: opencode_auth,
        enabled_in: |c| c.opencode,
    },
    ProviderMeta {
        id: "cursor",
        label: "Cursor",
        // The token comes from the CLI's own auth file rather than from a key
        // the user mints, so the CLI is worth naming: `--doctor` says to run
        // it rather than to go looking for a key that does not exist.
        cli: Some("cursor-agent"),
        glyph: "\u{f1c9}",
        urls: ProviderUrls {
            dashboard: Some("https://cursor.com/dashboard"),
            status: Some("https://status.cursor.com"),
        },
        // One billing cycle, three pools inside it: the headline allowance and
        // the two it is made of.
        windows: ("Included", "Cursor models", "Other models"),
        natively_read: false,
        fetch: |timeout, _| cursor::fetch(timeout),
        store: Some(StoreReader {
            live: cursor::live_login,
            live_is_cheap: false,
            tokens: cursor::stored_tokens,
            fetch: cursor::fetch_stored,
            check: cursor::check_stored,
            weigh: None,
            hold: None,
        }),
        auth: cursor_auth,
        enabled_in: |c| c.cursor,
    },
    ProviderMeta {
        id: "local",
        label: "Local",
        cli: None,
        glyph: "",
        urls: ProviderUrls {
            dashboard: None,
            status: None,
        },
        windows: ("Session", "Weekly", "Tertiary"),
        natively_read: true,
        fetch: |_, _| {
            Ok(vec![ProviderPayload::live(
                "local",
                "Pi, Codex, OpenCode",
                crate::UsageSnapshot::at(chrono::Utc::now()),
            )])
        },
        store: None,
        auth: || AuthStatus {
            ok: true,
            detail: "local transcripts".into(),
            hint: "",
        },
        enabled_in: |c| c.local,
    },
];

/// The row for a provider named by its id or its display label, or `None` for
/// a name from a config or a snapshot that this build does not know.
pub fn provider_meta(name: &str) -> Option<&'static ProviderMeta> {
    let name = name.to_lowercase();
    PROVIDER_META
        .iter()
        .find(|meta| meta.id == name || meta.label.to_lowercase() == name)
}

pub fn provider_id(name: &str) -> Option<&'static str> {
    provider_meta(name).map(|meta| meta.id)
}

/// Every provider id, in the order the table lists them - which is the order
/// they appear in the bar and in the settings pane.
pub const PROVIDERS: &[&str] = &[
    "codex",
    "claude",
    "kimi",
    "grok",
    "glm",
    "copilot",
    "antigravity",
    "deepseek",
    "minimax",
    "mistral",
    "muse",
    "openrouter",
    "opencode",
    "cursor",
    "local",
];

/// The providers a transcript reader can produce events for on its own.
///
/// Only these can take part in fleet sync, and only these are excluded from the
/// `auto` cost fallback: everything else legitimately reaches a cost row
/// through ccusage, so its absence from a native read says nothing.
pub fn natively_read() -> Vec<&'static str> {
    PROVIDER_META
        .iter()
        .filter(|meta| meta.natively_read)
        .map(|meta| meta.id)
        .collect()
}

/// The display label, or the input unchanged for a name this build does not
/// know - a snapshot written by a newer build still renders.
pub fn provider_label(name: &str) -> &str {
    match provider_meta(name) {
        Some(meta) => meta.label,
        None => name,
    }
}

/// Whether a row's provider name, which is the display label, names the
/// provider with this config id.
pub fn same_provider(name: &str, id: &str) -> bool {
    match (provider_id(name), provider_id(id)) {
        (Some(a), Some(b)) => a == b,
        _ => name.eq_ignore_ascii_case(id),
    }
}

/// The CLI a provider's credentials come from, if any. `None` means the
/// provider authenticates with an API key / env var and needs no CLI.
pub fn provider_cli_name(provider: &str) -> Option<&'static str> {
    provider_meta(provider)?.cli
}

pub fn provider_icon(label: &str) -> ProviderIcon {
    match provider_meta(label) {
        Some(meta) => {
            let brand = inferfolio::brands::brand(meta.id);
            ProviderIcon {
                glyph: meta.glyph,
                color_hex: brand.and_then(|b| b.color).unwrap_or(crate::NEUTRAL_HEX),
                mark_hex: brand.and_then(|b| b.mark_color()),
            }
        }
        None => ProviderIcon {
            glyph: "\u{f06a9}",
            color_hex: crate::NEUTRAL_HEX,
            mark_hex: None,
        },
    }
}

/// Basename slug of the bundled brand SVG for a provider label, if one ships.
pub fn provider_icon_slug(label: &str) -> Option<&'static str> {
    let id = provider_meta(label)?.id;
    if id == "local" {
        return Some(id);
    }
    inferfolio::brands::brand(id).map(|b| b.id)
}

pub fn provider_urls(provider: &str) -> ProviderUrls {
    match provider_meta(provider) {
        Some(meta) => meta.urls,
        None => ProviderUrls {
            dashboard: None,
            status: None,
        },
    }
}

/// Provider-specific labels for the three usage windows. Generic ones for a
/// provider this build does not know, so its gauges still have headings.
pub fn window_labels(provider: &str) -> (&'static str, &'static str, &'static str) {
    match provider_meta(provider) {
        Some(meta) => meta.windows,
        None => ("Session", "Weekly", "Tertiary"),
    }
}

/// How a provider's stored credentials are read, when a switcher stores them.
pub(crate) fn store_reader(provider: &str) -> Option<&'static StoreReader> {
    provider_meta(provider)?.store.as_ref()
}

/// Every provider whose credentials a switcher can store, in table order.
pub fn stored_providers() -> Vec<&'static str> {
    PROVIDER_META
        .iter()
        .filter(|meta| meta.store.is_some())
        .map(|meta| meta.id)
        .collect()
}

pub fn fetch_single_provider(provider: &str, timeout: Duration) -> Result<Vec<ProviderPayload>> {
    fetch_with_cache(provider, timeout, None)
}

pub(crate) fn fetch_with_cache(
    provider: &str,
    timeout: Duration,
    cache_file: Option<&Path>,
) -> Result<Vec<ProviderPayload>> {
    let meta = provider_meta(provider).ok_or_else(|| anyhow!("unknown provider {provider}"))?;
    (meta.fetch)(timeout, cache_file)
}

/// Report a provider's credential presence without doing a network fetch.
/// Each probe mirrors the auth sources its fetcher actually reads.
pub fn provider_auth_status(provider: &str) -> AuthStatus {
    match provider_meta(provider) {
        Some(meta) => (meta.auth)(),
        None => AuthStatus {
            ok: false,
            detail: format!("unknown provider {provider}"),
            hint: "",
        },
    }
}

impl ProvidersConfig {
    /// Every provider switched on, in table order.
    pub fn enabled_providers(&self) -> Vec<&'static str> {
        PROVIDER_META
            .iter()
            .filter(|meta| (meta.enabled_in)(self).unwrap_or(false))
            .map(|meta| meta.id)
            .collect()
    }

    /// Whether one provider is switched on. Unknown names are off: a config
    /// naming a provider this build does not have must not render a row.
    pub fn is_enabled(&self, provider: &str) -> bool {
        provider_meta(provider).is_some_and(|meta| (meta.enabled_in)(self).unwrap_or(false))
    }
}

// ---------------------------------------------------------------------------
// Credential probes
// ---------------------------------------------------------------------------

pub fn claude_credentials_path() -> PathBuf {
    claude::credentials_path()
}

pub fn codex_auth_path() -> PathBuf {
    codex::auth_path()
}

pub fn kimi_credentials_path() -> PathBuf {
    kimi::credentials_path()
}

pub fn grok_auth_path() -> PathBuf {
    grok::auth_path()
}

fn env_var_present(name: &str) -> bool {
    std::env::var(name)
        .ok()
        .is_some_and(|v| !v.trim().is_empty())
}

fn file_auth_status(path: PathBuf, hint: &'static str) -> AuthStatus {
    if path.exists() {
        AuthStatus {
            ok: true,
            detail: path.display().to_string(),
            hint: "",
        }
    } else {
        AuthStatus {
            ok: false,
            detail: format!("{} not found", path.display()),
            hint,
        }
    }
}

fn claude_auth() -> AuthStatus {
    // Validate, don't stat: a hollow `.credentials.json` - present but with an
    // emptied token, what Claude Code leaves when the desktop app owns auth -
    // exists on disk and a bare `path.exists()` would call it a green tick next
    // to a credential every fetch rejects. This checks the same sources the
    // fetcher does (env, file, keychain/Credential Manager) without a network
    // call, so `--doctor` says what the bar will actually see.
    claude_auth_status(claude::credential_status(Utc::now()))
}

/// Turn a credential probe into a doctor status.
///
/// Split out so the mapping is tested without a network call and without
/// depending on whether the test host happens to be signed in to Claude - the
/// gap that let the empty-hint regression pass locally and fail in CI.
///
/// The detail is the bare reason and the hint is the fix, kept apart on purpose:
/// the fetcher's own error message carries both (`... - run \`claude ...\``) for
/// the surfaces with no hint field, but the doctor prints "detail - hint" and
/// would stutter if the detail already ended in the fix.
fn claude_auth_status(result: Result<&'static str>) -> AuthStatus {
    match result {
        Ok(".credentials.json") => AuthStatus {
            ok: true,
            detail: claude_credentials_path().display().to_string(),
            hint: "",
        },
        Ok(source) => AuthStatus {
            ok: true,
            detail: source.to_string(),
            hint: "",
        },
        Err(e) => {
            let msg = e.to_string();
            let (detail, hint) = if msg.contains("not signed in") {
                ("Claude not signed in", "run `claude setup-token`")
            } else if msg.contains("expired") {
                ("Claude token expired", "run `claude` to log in")
            } else if msg.contains("user:profile") {
                ("Claude OAuth missing user:profile scope", "re-run `claude`")
            } else {
                return AuthStatus {
                    ok: false,
                    detail: msg,
                    hint: "run `claude` (or `claude setup-token`)",
                };
            };
            AuthStatus {
                ok: false,
                detail: detail.to_string(),
                hint,
            }
        }
    }
}

fn codex_auth() -> AuthStatus {
    file_auth_status(codex_auth_path(), "run `codex` to sign in")
}

fn grok_auth() -> AuthStatus {
    match grok::credentials_valid(Utc::now()) {
        Ok(()) => AuthStatus {
            ok: true,
            detail: grok_auth_path().display().to_string(),
            hint: "",
        },
        Err(err) => AuthStatus {
            ok: false,
            detail: err.to_string(),
            hint: "run `grok login` to sign in",
        },
    }
}

fn kimi_auth() -> AuthStatus {
    // Mirrors kimi::resolve_auth, which prefers KIMI_CODE_API_KEY over the CLI
    // file and validates the file (parse + freshness) when it uses it.
    if env_var_present("KIMI_CODE_API_KEY") {
        return AuthStatus {
            ok: true,
            detail: "KIMI_CODE_API_KEY set".to_string(),
            hint: "",
        };
    }
    let path = kimi_credentials_path();
    match kimi::credentials_valid() {
        Ok(()) => AuthStatus {
            ok: true,
            detail: format!("{} (kimi CLI)", path.display()),
            hint: "",
        },
        Err(err) => AuthStatus {
            ok: false,
            detail: err.to_string(),
            hint: "sign in with `kimi` or set KIMI_CODE_API_KEY",
        },
    }
}

/// Cursor's token is not a key the user mints: the `cursor-agent` CLI writes
/// it, so the check is whether that file holds one - a present file proving
/// nothing, which is the lesson `claude.rs` records twice.
fn cursor_auth() -> AuthStatus {
    if let Some(var) = ["CURSOR_ACCESS_TOKEN", "CURSOR_SESSION_TOKEN"]
        .into_iter()
        .find(|v| env_var_present(v))
    {
        return AuthStatus {
            ok: true,
            detail: format!("{var} set"),
            hint: "",
        };
    }
    match crate::cursor::access_token() {
        Ok((_, source)) => AuthStatus {
            ok: true,
            detail: source,
            hint: "",
        },
        Err(e) => AuthStatus {
            ok: false,
            detail: format!("{e}"),
            hint: "run `cursor-agent` and sign in, or set CURSOR_ACCESS_TOKEN",
        },
    }
}

fn opencode_auth() -> AuthStatus {
    match ["OPENCODE_API_KEY", "OPENCODE_GO_API_KEY"]
        .into_iter()
        .find(|v| env_var_present(v))
    {
        Some(var) => AuthStatus {
            ok: true,
            detail: format!("{var} set"),
            hint: "",
        },
        None => match opencode::login() {
            Ok((login, source)) => AuthStatus {
                ok: true,
                detail: match login {
                    opencode::Login::Key(_) => format!("key in {source}"),
                    opencode::Login::Access(_) => format!("OAuth login in {source}"),
                },
                hint: "",
            },
            Err(e) => AuthStatus {
                ok: false,
                detail: e.to_string(),
                hint: "subscribe to opencode Go and `/connect` it in opencode, or set OPENCODE_API_KEY from opencode.ai/auth",
            },
        },
    }
}

/// Two credentials, one required. `/key` answers to any key; the account
/// balance comes from `/credits`, which only a management key may ask. Say so
/// when the second is absent rather than reporting a clean pass over a panel
/// that will be missing its headline figure.
fn copilot_auth() -> AuthStatus {
    if crate::copilot::token().is_some() {
        AuthStatus {
            ok: true,
            detail: "token found".to_string(),
            hint: "",
        }
    } else {
        AuthStatus {
            ok: false,
            detail: "no token".to_string(),
            hint: "run `gh auth login`, or set COPILOT_QUOTA_TOKEN",
        }
    }
}

fn antigravity_auth() -> AuthStatus {
    match crate::antigravity::login() {
        crate::antigravity::Login::Fresh { .. } => AuthStatus {
            ok: true,
            detail: "agy sign-in".to_string(),
            hint: "",
        },
        crate::antigravity::Login::Lapsed => AuthStatus {
            ok: false,
            detail: "agy sign-in expired".to_string(),
            hint: "the next refresh renews it; run `agy` if it stays expired",
        },
        crate::antigravity::Login::Absent => AuthStatus {
            ok: false,
            detail: "no agy sign-in".to_string(),
            hint: "run `agy` and sign in",
        },
    }
}

fn deepseek_auth() -> AuthStatus {
    match crate::deepseek::api_key() {
        Ok(Some(_)) => AuthStatus {
            ok: true,
            detail: "key found".to_string(),
            hint: "",
        },
        Ok(None) => AuthStatus {
            ok: false,
            detail: "no key".to_string(),
            hint: "set DEEPSEEK_API_KEY, or sign in to DeepSeek in opencode or pi",
        },
        Err(e) => AuthStatus {
            ok: false,
            detail: e.to_string(),
            hint: "set DEEPSEEK_API_KEY, or sign in to DeepSeek in opencode or pi",
        },
    }
}

fn minimax_auth() -> AuthStatus {
    match crate::minimax::credential() {
        Ok(Some(_)) => AuthStatus {
            ok: true,
            detail: "key found".to_string(),
            hint: "",
        },
        Ok(None) => AuthStatus {
            ok: false,
            detail: "no key".to_string(),
            hint: "set MINIMAX_API_KEY, or sign in to MiniMax in opencode or pi",
        },
        Err(e) => AuthStatus {
            ok: false,
            detail: e.to_string(),
            hint: "set MINIMAX_API_KEY, or sign in to MiniMax in opencode or pi",
        },
    }
}

fn mistral_auth() -> AuthStatus {
    use crate::mistral::Credential;
    let hint = "sign in with `vibe`, or set MISTRAL_API_KEY";
    match crate::mistral::credential() {
        Ok(Some(found)) => AuthStatus {
            ok: true,
            detail: match found {
                Credential::Key(_) => "key found".to_string(),
                Credential::Login(_) => "Vibe sign-in found".to_string(),
            },
            hint: "",
        },
        Ok(None) => AuthStatus {
            ok: false,
            detail: "no login".to_string(),
            hint,
        },
        Err(e) => AuthStatus {
            ok: false,
            detail: e.to_string(),
            hint,
        },
    }
}

fn muse_auth() -> AuthStatus {
    if crate::muse::access_token().is_some() {
        AuthStatus {
            ok: true,
            detail: "muse login".to_string(),
            hint: "",
        }
    } else {
        AuthStatus {
            ok: false,
            detail: "no sign-in".to_string(),
            hint: "run `muse login`",
        }
    }
}

fn openrouter_auth() -> AuthStatus {
    let Some(var) = ["OPENROUTER_API_KEY", "OPENROUTER_KEY"]
        .into_iter()
        .find(|v| env_var_present(v))
    else {
        return AuthStatus {
            ok: false,
            detail: "OPENROUTER_API_KEY unset".to_string(),
            hint: "set OPENROUTER_API_KEY from openrouter.ai/settings/keys",
        };
    };
    let management = crate::openrouter::MANAGEMENT_KEY_ENVS
        .iter()
        .find(|v| env_var_present(v));
    AuthStatus {
        ok: true,
        detail: match management {
            Some(m) => format!("{var} set, {m} set"),
            None => format!("{var} set, no management key (no account balance)"),
        },
        hint: "",
    }
}

fn glm_auth() -> AuthStatus {
    match ["Z_AI_API_KEY", "ZAI_API_TOKEN"]
        .into_iter()
        .find(|v| env_var_present(v))
    {
        Some(var) => AuthStatus {
            ok: true,
            detail: format!("{var} set"),
            hint: "",
        },
        None => AuthStatus {
            ok: false,
            detail: "Z_AI_API_KEY unset".to_string(),
            hint: "set Z_AI_API_KEY (legacy ZAI_API_TOKEN also works)",
        },
    }
}

/// Monochrome marks are drawn in `currentColor`, which an `Image` loading the
/// file by path resolves to black.
const PROVIDER_ICON_FG: &str = "#cdd6f4";

fn default_provider_icon_dir() -> PathBuf {
    let base = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|dir| dir.is_absolute())
        .unwrap_or_else(|| dirs::home_dir().unwrap_or_default().join(".local/share"));
    base.join("tokengauge").join("icons")
}

/// Directory the provider SVG logos are read from. Overridable with
/// `TOKENGAUGE_ICON_DIR`, a directory of `ProviderIcon-<id>.svg` the caller
/// keeps.
pub fn provider_icon_dir() -> PathBuf {
    icon_dir_override().unwrap_or_else(default_provider_icon_dir)
}

fn icon_dir_override() -> Option<PathBuf> {
    std::env::var_os("TOKENGAUGE_ICON_DIR")
        .filter(|dir| !dir.is_empty())
        .map(PathBuf::from)
}

/// Path to a provider's brand SVG, or None when there is none to point at
/// (the frontend then falls back to the glyph icon). The default directory is
/// the binary's: a logo missing there, or differing from the one this build
/// carries, is written; a `TOKENGAUGE_ICON_DIR` is the caller's and is only
/// read.
pub fn provider_icon_svg_path(label: &str) -> Option<PathBuf> {
    let slug = provider_icon_slug(label)?;
    match icon_dir_override() {
        Some(dir) => icon_svg_in(&dir, slug, false),
        None => icon_svg_in(&default_provider_icon_dir(), slug, true),
    }
}

/// The same bundled mark for in-process renderers, without writing a file.
/// Monochrome marks may be used as templates against the system background.
pub fn provider_icon_svg(label: &str) -> Option<String> {
    bundled_icon_svg(provider_icon_slug(label)?)
}

fn bundled_icon_svg(slug: &str) -> Option<String> {
    Some(if slug == "local" {
        format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="{PROVIDER_ICON_FG}" stroke-width="2"><rect x="4" y="4" width="16" height="13" rx="2"/><path d="M1 20h22M8 9l2 2-2 2m4 0h4"/></svg>"#
        )
    } else {
        let brand = inferfolio::brands::brand(slug)?;
        brand.svg.replace(
            "currentColor",
            brand.mark_color().unwrap_or(PROVIDER_ICON_FG),
        )
    })
}

fn icon_svg_in(dir: &Path, slug: &str, fill: bool) -> Option<PathBuf> {
    let path = dir.join(format!("ProviderIcon-{slug}.svg"));
    if !fill {
        return path.exists().then_some(path);
    }
    let svg = bundled_icon_svg(slug)?;
    if std::fs::read_to_string(&path).is_ok_and(|on_disk| on_disk == svg) {
        return Some(path);
    }
    crate::statefiles::write_atomic(&path, svg.as_bytes())
        .ok()
        .map(|()| path)
}

#[cfg(test)]
mod tests {
    use super::*;

    // ------------------------------------------------------------------------
    // provider_label tests
    // ------------------------------------------------------------------------

    #[test]
    fn provider_label_known_providers() {
        assert_eq!(provider_label("claude"), "Claude");
        assert_eq!(provider_label("codex"), "Codex");
    }

    #[test]
    fn a_label_resolves_to_its_provider() {
        assert_eq!(provider_id("opencode Go"), Some("opencode"));
        assert_eq!(provider_id("OPENCODE"), Some("opencode"));
        assert_eq!(provider_id("Claude"), Some("claude"));
        assert_eq!(provider_id("newcomer"), None);
        assert!(provider_urls("opencode Go").dashboard.is_some());
        assert_eq!(
            provider_icon("opencode Go").glyph,
            provider_icon("opencode").glyph
        );
        assert!(same_provider("opencode Go", "opencode Go"));
        assert!(same_provider("opencode", "opencode Go"));
    }

    #[test]
    fn same_provider_matches_an_id_against_its_label() {
        assert!(same_provider("opencode Go", "opencode"));
        assert!(same_provider("Codex", "codex"));
        assert!(same_provider("codex", "Codex"));
        assert!(!same_provider("opencode Go", "codex"));
        assert!(!same_provider("Claude", "opencode"));
        assert!(same_provider("newcomer", "Newcomer"));
    }

    #[test]
    fn provider_label_unknown_returns_input() {
        assert_eq!(provider_label("unknown_provider"), "unknown_provider");
    }

    #[test]
    fn provider_icon_known_and_default() {
        assert_eq!(provider_icon("Claude").glyph, "\u{f0721}");
        assert_eq!(provider_icon("claude").color_hex, "#DE7356");
        assert_eq!(provider_icon("Codex").glyph, "\u{f0b2b}");
        assert_eq!(provider_icon("kimi").color_hex, "#1783FF");
        assert_eq!(provider_icon("grok").color_hex, crate::NEUTRAL_HEX);
        assert_eq!(provider_icon("Unknown").glyph, "\u{f06a9}");
    }

    #[test]
    fn provider_cli_names() {
        assert_eq!(provider_cli_name("kimi"), Some("kimi"));
        assert_eq!(provider_cli_name("grok"), Some("grok"));
        assert_eq!(provider_cli_name("claude"), Some("claude"));
        // GLM authenticates with an API key - no CLI.
        assert_eq!(provider_cli_name("glm"), None);
        assert_eq!(provider_cli_name("nope"), None);
    }

    #[test]
    fn every_key_provider_remuda_stores_has_a_store_reader() {
        for id in [
            "glm",
            "opencode",
            "deepseek",
            "minimax",
            "openrouter",
            "copilot",
        ] {
            assert!(
                provider_meta(id).is_some_and(|meta| meta.store.is_some()),
                "{id} has no StoreReader, so the logins remuda stores for it are never read"
            );
        }
    }

    #[test]
    fn provider_auth_status_covers_all_providers() {
        // Never panics and always yields a hint when not satisfied.
        for provider in PROVIDERS {
            let status = provider_auth_status(provider);
            if !status.ok {
                assert!(!status.hint.is_empty(), "{provider} missing hint");
            }
        }
    }

    /// The regression above: a not-ok Claude status must name its fix, on a CI
    /// host that is not signed in. Tested through the mapping directly so it
    /// does not depend on the machine's own `~/.claude`.
    #[test]
    fn a_failed_claude_credential_probe_still_names_its_fix() {
        for msg in [
            "Claude not signed in - run `claude setup-token`",
            "Claude token expired - run `claude` to log in",
            "Claude OAuth missing user:profile scope",
            "some other failure",
        ] {
            let status = claude_auth_status(Err(anyhow!("{msg}")));
            assert!(!status.ok);
            assert!(!status.hint.is_empty(), "no hint for: {msg}");
            // detail and hint must not repeat, or the doctor stutters.
            assert!(
                !status.detail.contains(status.hint),
                "detail repeats hint: {} / {}",
                status.detail,
                status.hint
            );
        }
    }

    /// A found credential names its source, and the file source resolves to the
    /// real path rather than the bare label.
    #[test]
    fn a_found_claude_credential_reports_its_source() {
        let env = claude_auth_status(Ok("TOKENGAUGE_CLAUDE_OAUTH_TOKEN"));
        assert!(env.ok);
        assert_eq!(env.detail, "TOKENGAUGE_CLAUDE_OAUTH_TOKEN");
        assert_eq!(
            claude_auth_status(Ok(".credentials.json")).detail,
            claude_credentials_path().display().to_string()
        );
    }

    /// `PROVIDERS` is a const the frontends iterate, and the table is what
    /// everything else reads. Two lists of the same thing is exactly the shape
    /// this file exists to remove, so if they cannot be one thing they at least
    /// have to agree.
    #[test]
    fn the_id_list_and_the_table_are_the_same_providers_in_the_same_order() {
        let from_table: Vec<&str> = PROVIDER_META.iter().map(|meta| meta.id).collect();
        assert_eq!(from_table, PROVIDERS);
    }

    /// The failure this table replaces: a provider added to some of the nine
    /// matches and not the others fetched fine and then rendered under its bare
    /// id, or had no dashboard to middle-click to.
    #[test]
    fn every_provider_is_complete() {
        for meta in PROVIDER_META {
            assert!(!meta.id.is_empty(), "a row with no id");
            assert_ne!(
                meta.label, meta.id,
                "{}: the label is the id, so nothing set it",
                meta.id
            );
            assert!(
                meta.urls.dashboard.is_some() || meta.id == "local",
                "{}: no dashboard, so middle-click does nothing",
                meta.id
            );
            assert!(
                provider_icon_slug(meta.id).is_some(),
                "{}: no brand mark in Inferfolio, so every frontend falls back to the glyph",
                meta.id
            );
            assert!(
                !meta.glyph.is_empty() && provider_icon(meta.id).color_hex.starts_with('#'),
                "{}: incomplete icon",
                meta.id
            );
            let (session, weekly, tertiary) = meta.windows;
            assert!(
                !session.is_empty() && !weekly.is_empty() && !tertiary.is_empty(),
                "{}: a window with no label",
                meta.id
            );
        }
    }

    /// A row's `enabled_in` has to reach *its own* field. A copy-pasted row
    /// pointing at the one above it would silently tie two providers together.
    #[test]
    fn each_row_toggles_its_own_config_field() {
        for meta in PROVIDER_META {
            let mut config = ProvidersConfig::default();
            match meta.id {
                "codex" => config.codex = Some(true),
                "claude" => config.claude = Some(true),
                "kimi" => config.kimi = Some(true),
                "grok" => config.grok = Some(true),
                "glm" => config.glm = Some(true),
                "openrouter" => config.openrouter = Some(true),
                "opencode" => config.opencode = Some(true),
                "cursor" => config.cursor = Some(true),
                "copilot" => config.copilot = Some(true),
                "antigravity" => config.antigravity = Some(true),
                "deepseek" => config.deepseek = Some(true),
                "minimax" => config.minimax = Some(true),
                "mistral" => config.mistral = Some(true),
                "muse" => config.muse = Some(true),
                "local" => config.local = Some(true),
                other => panic!("{other} has no field in this test - add it with the row"),
            }
            assert_eq!(
                config.enabled_providers(),
                vec![meta.id],
                "{} switched on something else",
                meta.id
            );
            assert!(config.is_enabled(meta.id));
        }
    }

    #[test]
    fn a_missing_or_stale_logo_is_written_where_the_frontends_look() {
        let dir = std::env::temp_dir().join(format!("tg-icons-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);

        let path = icon_svg_in(&dir, "grok", true).expect("grok logo written");
        let svg = std::fs::read_to_string(&path).unwrap();
        assert!(svg.contains(PROVIDER_ICON_FG));
        assert!(!svg.contains("currentColor"));

        std::fs::write(&path, "<svg/>").unwrap();
        assert_eq!(icon_svg_in(&dir, "grok", true), Some(path.clone()));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), svg);

        std::fs::write(dir.join("ProviderIcon-kimi.svg"), "<svg/>").unwrap();
        assert_eq!(
            icon_svg_in(&dir, "kimi", false),
            Some(dir.join("ProviderIcon-kimi.svg"))
        );
        assert_eq!(
            std::fs::read_to_string(dir.join("ProviderIcon-kimi.svg")).unwrap(),
            "<svg/>"
        );

        assert_eq!(icon_svg_in(&dir, "codex", false), None);
        assert!(!dir.join("ProviderIcon-codex.svg").exists());

        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_logo_is_drawn_in_its_own_colour_and_a_black_and_white_one_in_the_foreground() {
        let dir = std::env::temp_dir().join(format!("tg-icon-ink-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);

        let claude = std::fs::read_to_string(icon_svg_in(&dir, "claude", true).unwrap()).unwrap();
        assert!(claude.contains("#DE7356"));
        assert!(!claude.contains(PROVIDER_ICON_FG));

        let codex = std::fs::read_to_string(icon_svg_in(&dir, "codex", true).unwrap()).unwrap();
        assert!(codex.contains(PROVIDER_ICON_FG));
        assert!(!codex.contains(provider_icon("codex").color_hex));

        assert_eq!(provider_icon("claude").mark_hex, Some("#DE7356"));
        assert_eq!(provider_icon("kimi").mark_hex, None);
        assert_eq!(provider_icon("grok").mark_hex, None);

        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn an_unknown_provider_degrades_rather_than_disappearing() {
        // A snapshot from a newer build still renders: its rows keep their own
        // name, get the generic window headings and the fallback glyph.
        assert_eq!(provider_label("quasar"), "quasar");
        assert_eq!(window_labels("quasar"), ("Session", "Weekly", "Tertiary"));
        assert!(provider_urls("quasar").dashboard.is_none());
        assert!(provider_icon_slug("quasar").is_none());
        // But it is never switched on, and never fetched.
        assert!(!ProvidersConfig::default().is_enabled("quasar"));
        assert!(fetch_single_provider("quasar", Duration::from_secs(1)).is_err());
        assert!(!provider_auth_status("quasar").ok);
    }

    #[test]
    fn ids_resolve_whatever_case_they_arrive_in() {
        assert_eq!(provider_label("CLAUDE"), "Claude");
        assert_eq!(provider_label("Glm"), "GLM");
        assert_eq!(provider_cli_name("Codex"), Some("codex"));
    }

    /// Fleet sync buckets per-call events, and only a transcript reader
    /// produces those. A provider marked native with no reader behind it would
    /// publish nothing and read as a machine that had gone quiet.
    #[test]
    fn only_the_transcript_backed_providers_claim_to_be_native() {
        assert_eq!(
            natively_read(),
            vec![
                "codex",
                "claude",
                "kimi",
                "grok",
                "antigravity",
                "mistral",
                "local"
            ]
        );
    }
}
