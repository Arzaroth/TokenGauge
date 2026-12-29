//! Native Claude OAuth usage fetcher.
//!
//! Read-only: TokenGauge reads Claude Code's OAuth credential and calls the
//! Anthropic OAuth usage endpoint. It never refreshes or writes it - the
//! `claude` CLI owns refresh (it rotates the token on its own schedule and
//! would race any lock we invent).
//!
//! The credential comes from whichever of three sources first yields a usable
//! one: the `TOKENGAUGE_CLAUDE_OAUTH_TOKEN` override, `~/.claude/.credentials.json`,
//! and the OS credential store Claude Code uses on macOS (keychain) and Windows
//! (Credential Manager). "First usable, not first present" matters because
//! Claude Code 2.1.x moved the token into the keychain on macOS and leaves a
//! hollow file behind, and the Windows desktop app delegates auth over IPC and
//! writes a hollow file too - so the file existing says nothing about whether
//! it holds a token. On no usable credential we surface an error and let the
//! stale-cache fallback keep the last-good number visible.

use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context, Result, anyhow};
use chrono::{DateTime, Utc};
use inferfolio::plans::{MaxPlan, Seat, max_plan, team_seat, tier_multiplier};
use serde::Deserialize;
use serde_json::{Map, Value};

use crate::credentials::{LiveLogin, LoginTokens};
use crate::provider::{RateLimited, check_status};
use crate::{
    BankedKind, BankedResets, CredentialState, CreditLimit, CreditLimitKind, CreditUnit, Credits,
    ExtraRateWindow, ProviderPayload, ResetKind, UsageSnapshot, UsageWindow, http_client, pct_u8,
    slug,
};

const USAGE_URL: &str = "https://api.anthropic.com/api/oauth/usage?cedar_ember=1";
/// Claude Code's own, from 2.1.337: the endpoint withholds the `cedar_ember`
/// grants from any client it does not take for the CLI, and from a CLI older
/// than a floor it raises (`ineligible_reason: "cli_version"`).
const USER_AGENT: &str = "claude-cli/2.1.337 (external, cli)";

/// Routine alias keys, highest priority first. A populated alias beats a null
/// one; a null (present) alias still emits the window at 0% so the bar stays
/// visible; no alias at all omits it.
const ROUTINE_ALIASES: &[&str] = &[
    "seven_day_routines",
    "seven_day_claude_routines",
    "claude_routines",
    "routines",
    "routine",
    "seven_day_cowork",
    "cowork",
];

// ---------------------------------------------------------------------------
// Credentials (read-only)
// ---------------------------------------------------------------------------

#[derive(Deserialize)]
struct Credentials {
    #[serde(rename = "claudeAiOauth")]
    oauth: Option<Oauth>,
}

#[derive(Deserialize, Debug)]
struct Oauth {
    #[serde(rename = "accessToken")]
    access_token: String,
    /// Read only to tell one login from another; never sent and never used.
    #[serde(rename = "refreshToken", default)]
    refresh_token: Option<String>,
    /// Milliseconds since epoch. Absent => unknown, left for the server to
    /// reject; see `validate_oauth`.
    #[serde(rename = "expiresAt")]
    expires_at: Option<i64>,
    #[serde(default, deserialize_with = "crate::provider::null_as_default")]
    scopes: Vec<String>,
    #[serde(rename = "rateLimitTier")]
    rate_limit_tier: Option<String>,
    #[serde(rename = "subscriptionType")]
    subscription_type: Option<String>,
}

/// Explicit override for a machine where no credential we can read holds the
/// token - the Claude desktop app on Windows delegates auth over an IPC socket
/// and writes only a hollow `.credentials.json`, so a user there can point us
/// at a token from `claude setup-token` instead.
const ENV_TOKEN: &str = "TOKENGAUGE_CLAUDE_OAUTH_TOKEN";
/// What a stored credential's 401 says. Logging the CLI in again changes the
/// live login, not the stored one.
const STORED_HINT: &str = "remuda refreshes stored credentials (`remuda refresh`)";
/// The rate-limit tier of an account with no Claude plan.
const FREE_TIER: &str = "default_claude_ai";
/// The 403 the usage endpoint answers an account with no plan.
const NO_PLAN_CODE: &str = "oauth_not_allowed_for_organization";
const ENV_SCOPES: &str = "TOKENGAUGE_CLAUDE_OAUTH_SCOPES";

/// The OS credential store Claude Code writes to on macOS (a keychain item) and
/// on Windows (a Credential Manager entry). Claude Code 2.1.x moved the token
/// off disk into this on macOS, so the file path alone finds only a stub there.
#[cfg(any(windows, target_os = "macos", test))]
const KEYRING_SERVICE: &str = "Claude Code-credentials";

/// The keychain item a macOS login lives in. With a config directory set,
/// Claude Code files it under the first eight hex digits of the SHA-256 of
/// that directory's NFC form, taken literally (never expanded or resolved),
/// and never reads the bare item; `CLAUDE_SECURESTORAGE_CONFIG_DIR` wins over
/// `CLAUDE_CONFIG_DIR`, and set empty it selects the bare item.
#[cfg(any(windows, target_os = "macos", test))]
fn macos_keyring_service(secure_storage_dir: Option<&str>, config_dir: Option<&str>) -> String {
    use sha2::{Digest, Sha256};
    use unicode_normalization::UnicodeNormalization;
    match secure_storage_dir.or(config_dir) {
        Some(dir) if !dir.is_empty() => {
            let digest = Sha256::digest(dir.nfc().collect::<String>().as_bytes());
            let hex: String = digest[..4].iter().map(|b| format!("{b:02x}")).collect();
            format!("{KEYRING_SERVICE}-{hex}")
        }
        _ => KEYRING_SERVICE.to_string(),
    }
}

#[cfg(any(windows, target_os = "macos"))]
fn keyring_service() -> String {
    if cfg!(target_os = "macos") {
        let var = |key| std::env::var(key).ok();
        macos_keyring_service(
            var("CLAUDE_SECURESTORAGE_CONFIG_DIR").as_deref(),
            var("CLAUDE_CONFIG_DIR").as_deref(),
        )
    } else {
        KEYRING_SERVICE.to_string()
    }
}

/// The `.claude` directory: `CLAUDE_CONFIG_DIR` when set, so the credential
/// reader and the transcript reader (which already honours it) agree on where
/// Claude Code keeps its state.
fn claude_config_dir() -> PathBuf {
    if let Ok(dir) = std::env::var("CLAUDE_CONFIG_DIR")
        && !dir.trim().is_empty()
    {
        return PathBuf::from(dir.trim());
    }
    dirs::home_dir().unwrap_or_default().join(".claude")
}

pub(crate) fn credentials_path() -> PathBuf {
    claude_config_dir().join(".credentials.json")
}

/// Accept both shapes the token arrives in: the file wraps it in
/// `claudeAiOauth`, the OS credential store on some builds holds the bare OAuth
/// object.
fn parse_credentials(data: &str) -> Result<Oauth> {
    if let Ok(creds) = serde_json::from_str::<Credentials>(data)
        && let Some(oauth) = creds.oauth
    {
        return Ok(oauth);
    }
    // Never serde's message: it quotes the value it rejected, and a file that
    // is a bare token string would put the token in the error.
    serde_json::from_str::<Oauth>(data).map_err(|_| anyhow!("credentials JSON was invalid"))
}

/// Whether a parsed credential can actually be sent.
///
/// The empty-token check is first and its own message: a hollow
/// `.credentials.json` - all keys present, every token value emptied - is what
/// Claude Code leaves behind when the desktop app owns auth or a login lapses,
/// and "expired" there sends the user to re-run a login that will not help.
/// Absent expiry is treated as unknown rather than dead, so an explicit env
/// token (which carries no metadata) is usable and the server's 401 is what
/// says otherwise.
fn validate_oauth(oauth: Oauth, now: DateTime<Utc>) -> Result<Oauth> {
    if oauth.access_token.trim().is_empty() {
        return Err(anyhow!("Claude not signed in - run `claude setup-token`"));
    }
    if on_free_plan(
        oauth.subscription_type.as_deref(),
        oauth.rate_limit_tier.as_deref(),
    ) {
        return Err(crate::provider::no_plan("Claude"));
    }
    if oauth
        .expires_at
        .is_some_and(|ms| now.timestamp_millis() >= ms)
    {
        return Err(anyhow!("Claude token expired - run `claude` to log in"));
    }
    if !oauth.scopes.iter().any(|s| s == "user:profile") {
        return Err(anyhow!("Claude OAuth missing user:profile scope"));
    }
    Ok(oauth)
}

/// `None` = this source has nothing (skip it); `Some(Err)` = it has something
/// broken (worth reporting if nothing better turns up).
type Source = Option<Result<Oauth>>;

/// A credential source: a label for `--doctor` and the loader behind it.
type Loader = (&'static str, fn() -> Source);

fn load_from_env() -> Source {
    let token = std::env::var(ENV_TOKEN).ok()?;
    if token.trim().is_empty() {
        return None;
    }
    let scopes = std::env::var(ENV_SCOPES)
        .ok()
        .filter(|s| !s.trim().is_empty())
        .map(|s| s.split_whitespace().map(str::to_string).collect())
        .unwrap_or_else(|| vec!["user:profile".to_string()]);
    Some(Ok(Oauth {
        access_token: token,
        refresh_token: None,
        expires_at: None,
        scopes,
        rate_limit_tier: None,
        subscription_type: None,
    }))
}

fn load_from_file(path: &Path) -> Source {
    match std::fs::read_to_string(path) {
        Ok(data) => Some(parse_credentials(&data)),
        // A missing file is this source being absent, not a fault - the next
        // source gets a turn. Anything else (a permission wall, a file that is
        // not UTF-8) is a real problem with the configured path and must be
        // reported, not silently skipped past.
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => Some(Err(anyhow!("cannot read {}: {e}", path.display()))),
    }
}

#[cfg(any(windows, target_os = "macos"))]
fn keyring_accounts() -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut add = |value: &str| {
        let value = value.trim();
        if !value.is_empty() && !out.iter().any(|existing| existing == value) {
            out.push(value.to_string());
        }
    };
    for key in ["USER", "USERNAME"] {
        if let Ok(value) = std::env::var(key) {
            add(&value);
            // A `DOMAIN\user` login also has to be tried as the bare user.
            if let Some((_, bare)) = value.rsplit_once('\\') {
                add(bare);
            }
        }
    }
    out
}

#[cfg(any(windows, target_os = "macos"))]
fn load_from_keyring() -> Source {
    let service = keyring_service();
    let mut failure = None;
    for account in keyring_accounts() {
        #[cfg(target_os = "macos")]
        let secret = crate::credentials::keychain_password(&service, &account);
        #[cfg(windows)]
        let secret: Result<_> = Ok(keyring::Entry::new(&service, &account)
            .and_then(|entry| entry.get_password())
            .ok());
        match secret {
            Ok(Some(secret)) if !secret.trim().is_empty() => {
                return Some(parse_credentials(secret.trim()));
            }
            Err(error) => failure = Some(Err(error)),
            _ => continue,
        }
    }
    failure
}

#[cfg(not(any(windows, target_os = "macos")))]
fn load_from_keyring() -> Source {
    None
}

fn loaders() -> [Loader; 3] {
    [
        (ENV_TOKEN, load_from_env),
        (".credentials.json", || load_from_file(&credentials_path())),
        ("OS credential store", load_from_keyring),
    ]
}

/// The first credential that is present *and* usable, from - in order - the
/// env override, the file, and the OS credential store.
///
/// First *usable*, not first *present*: a hollow file must not shadow a good
/// keyring entry, which is exactly the macOS case where the file is a stub and
/// the token lives in the keychain. The error reported when none work is the
/// first concrete one, because a present-but-broken source (an expired file)
/// is more actionable than a merely-absent one, unless a later one says the
/// account has no plan, which no other source's fix would change.
fn load_oauth(now: DateTime<Utc>) -> Result<(Oauth, &'static str)> {
    first_usable(
        loaders()
            .into_iter()
            .map(|(source, loader)| (source, loader())),
        now,
    )
}

fn first_usable(
    sources: impl IntoIterator<Item = (&'static str, Source)>,
    now: DateTime<Utc>,
) -> Result<(Oauth, &'static str)> {
    let mut first_err: Option<anyhow::Error> = None;
    for (source, parsed) in sources {
        let Some(parsed) = parsed else {
            continue;
        };
        match parsed.and_then(|oauth| validate_oauth(oauth, now)) {
            Ok(oauth) => return Ok((oauth, source)),
            Err(e) if e.to_string().contains(" has no plan - ") => first_err = Some(e),
            Err(e) => {
                first_err.get_or_insert(e);
            }
        }
    }
    Err(first_err.unwrap_or_else(|| anyhow!("Claude not signed in - run `claude setup-token`")))
}

/// For `--doctor`: which source holds a usable credential, without a network
/// fetch. `Err` carries the same message the fetch would surface.
pub(crate) fn credential_status(now: DateTime<Utc>) -> Result<&'static str> {
    load_oauth(now).map(|(_, source)| source)
}

/// `.claude.json`, where Claude Code records whose login it holds. Beside
/// `~/.claude` rather than inside it, unless `CLAUDE_CONFIG_DIR` is set.
fn claude_json_path() -> PathBuf {
    if let Ok(dir) = std::env::var("CLAUDE_CONFIG_DIR")
        && !dir.trim().is_empty()
    {
        return PathBuf::from(dir.trim()).join(".claude.json");
    }
    dirs::home_dir().unwrap_or_default().join(".claude.json")
}

/// The live login's id as remuda files it: its account in its organization.
fn account_id(path: &Path) -> Option<String> {
    let account = oauth_account(path)?;
    Some(inferfolio::accounts::claude(
        &field(&account, "accountUuid")?,
        field(&account, "organizationUuid").as_deref(),
    ))
}

fn oauth_account_field(path: &Path, key: &str) -> Option<String> {
    field(&oauth_account(path)?, key)
}

fn oauth_account(path: &Path) -> Option<Value> {
    let text = std::fs::read_to_string(path).ok()?;
    let mut config: Value = serde_json::from_str(&text).ok()?;
    Some(config.get_mut("oauthAccount")?.take())
}

fn field(account: &Value, key: &str) -> Option<String> {
    account[key]
        .as_str()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
}

fn login_tokens(oauth: &Oauth) -> LoginTokens {
    let present = |t: &str| (!t.trim().is_empty()).then(|| t.to_string());
    LoginTokens {
        access: present(&oauth.access_token),
        refresh: oauth.refresh_token.as_deref().and_then(present),
    }
}

/// The login Claude Code is signed into, for finding it in the credential
/// store.
///
/// The token the fetch would send when one is usable, else the first one
/// present: an expired live login is still the live login, and its stored copy
/// must not be asked about as though it were another. The identity comes from
/// `.claude.json` only when the token came from Claude Code's own stores, since
/// that file describes their login and not the override's.
pub(crate) fn live_login() -> LiveLogin {
    let found = load_oauth(Utc::now()).ok().or_else(|| {
        loaders().into_iter().find_map(|(source, loader)| {
            let oauth = loader()?.ok()?;
            // A hollow file is present and says nothing: it must not
            // shadow a store that holds the real, if expired, token.
            (!oauth.access_token.trim().is_empty()).then_some((oauth, source))
        })
    });
    let Some((oauth, source)) = found else {
        return LiveLogin::default();
    };
    LiveLogin {
        tokens: login_tokens(&oauth),
        account: live_account(source, &claude_json_path()),
    }
}

/// Identify the live account without opening the credential store.
pub(crate) fn live_account_id() -> Option<String> {
    let source = match load_from_env() {
        Some(_) => ENV_TOKEN,
        None => "",
    };
    live_account(source, &claude_json_path())
}

/// `.claude.json` describes Claude Code's own login, so it names the account
/// of a token read from Claude Code's own stores and of nothing else.
fn live_account(source: &str, claude_json: &Path) -> Option<String> {
    (source != ENV_TOKEN)
        .then(|| account_id(claude_json))
        .flatten()
}

/// A field of the live login's profile (`seatTier`, `userRateLimitTier`), on
/// the same terms as its identity.
fn live_profile_field(source: &str, claude_json: &Path, key: &str) -> Option<String> {
    (source != ENV_TOKEN)
        .then(|| oauth_account_field(claude_json, key))
        .flatten()
}

/// The live login's weight: the Team seat its profile names while the token
/// is still on a Team plan, else what the token said.
fn live_weight(
    token_weight: Option<f64>,
    subscription_type: Option<&str>,
    token_tier: Option<&str>,
    source: &str,
    claude_json: &Path,
) -> Option<f64> {
    let seat_tier = live_profile_field(source, claude_json, "seatTier");
    let user_tier = live_profile_field(source, claude_json, "userRateLimitTier");
    seat_weight(
        subscription_type,
        token_tier,
        seat_tier.as_deref(),
        user_tier.as_deref(),
    )
    .or(token_weight)
}

pub(crate) fn stored_tokens(text: &str) -> LoginTokens {
    parse_credentials(text)
        .map(|oauth| login_tokens(&oauth))
        .unwrap_or_default()
}

/// What the switcher files for an account with no plan: no subscription
/// type, and the free tier. Claude Code itself never lowers a plan it
/// recorded, so a live login can still say Max on an account that lapsed.
fn on_free_plan(subscription_type: Option<&str>, tier: Option<&str>) -> bool {
    subscription_type.map(str::trim).is_none_or(str::is_empty) && tier == Some(FREE_TIER)
}

/// Why a stored credential is not worth a request, if it is not. Worded for a
/// credential the switcher keeps: the fix is never the CLI's login.
fn stored_state(oauth: &Oauth, now: DateTime<Utc>) -> Result<Option<CredentialState>> {
    if oauth.access_token.trim().is_empty() {
        return Err(anyhow!("the stored credential holds no token"));
    }
    if on_free_plan(
        oauth.subscription_type.as_deref(),
        oauth.rate_limit_tier.as_deref(),
    ) {
        return Ok(Some(CredentialState::NoPlan));
    }
    if oauth
        .expires_at
        .is_some_and(|ms| now.timestamp_millis() >= ms)
    {
        return Ok(Some(CredentialState::Expired));
    }
    if !oauth.scopes.iter().any(|s| s == "user:profile") {
        return Err(anyhow!(
            "the stored credential lacks the user:profile scope"
        ));
    }
    Ok(None)
}

pub(crate) fn check_stored(text: &str, now: DateTime<Utc>) -> Result<Option<CredentialState>> {
    stored_state(&parse_credentials(text)?, now)
}

/// Ask about a stored credential, or say why it was not asked.
pub(crate) fn fetch_stored(
    text: &str,
    timeout: Duration,
    now: DateTime<Utc>,
) -> Result<ProviderPayload> {
    let oauth = parse_credentials(text)?;
    match stored_state(&oauth, now)? {
        None => usage_for(&oauth, timeout, now, STORED_HINT),
        Some(state) => {
            let mut payload = ProviderPayload::live(
                "claude",
                "store",
                UsageSnapshot {
                    login_method: plan_label(
                        oauth.subscription_type.as_deref(),
                        oauth.rate_limit_tier.as_deref(),
                    ),
                    ..UsageSnapshot::at(now)
                },
            );
            payload.credential.state = Some(state);
            payload.credential.plan_weight = plan_weight(
                oauth.subscription_type.as_deref(),
                oauth.rate_limit_tier.as_deref(),
            );
            Ok(payload)
        }
    }
}

#[cfg(test)]
fn read_credentials(path: &Path, now: DateTime<Utc>) -> Result<Oauth> {
    match load_from_file(path) {
        Some(parsed) => parsed.and_then(|oauth| validate_oauth(oauth, now)),
        None => Err(anyhow!("Claude not signed in - run `claude setup-token`")),
    }
}

// ---------------------------------------------------------------------------
// Wire response
// ---------------------------------------------------------------------------

#[derive(Deserialize)]
struct UsageResponse {
    five_hour: Option<Win>,
    seven_day: Option<Win>,
    seven_day_oauth_apps: Option<Win>,
    seven_day_opus: Option<Win>,
    seven_day_sonnet: Option<Win>,
    #[serde(default, deserialize_with = "crate::provider::lenient_list")]
    limits: Vec<Limit>,
    /// Read loosely, so a billing block that changed shape costs only itself.
    #[serde(default)]
    extra_usage: Option<Value>,
    /// Routine aliases + unknown `seven_day_*` keys land here.
    #[serde(flatten)]
    rest: Map<String, Value>,
}

#[derive(Deserialize, Clone)]
struct Win {
    utilization: Option<f64>,
    resets_at: Option<String>,
}

#[derive(Deserialize)]
struct Limit {
    group: Option<String>,
    kind: Option<String>,
    percent: Option<f64>,
    resets_at: Option<String>,
    scope: Option<Scope>,
}

#[derive(Deserialize)]
struct Scope {
    model: Option<Model>,
}

#[derive(Deserialize)]
struct Model {
    id: Option<String>,
    display_name: Option<String>,
}

/// `cedar_ember`, the banked limit resets an account was granted.
#[derive(Deserialize)]
struct CedarEmber {
    eligible: Option<bool>,
    ineligible_reason: Option<String>,
    at_limit: Option<bool>,
    #[serde(default)]
    next_grant_id: Value,
    #[serde(default, deserialize_with = "crate::provider::null_as_default")]
    grants: Vec<Value>,
}

#[derive(Deserialize)]
struct Grant {
    #[serde(default)]
    id: Value,
    resets_left: Option<f64>,
    paused: Option<bool>,
    usable_now: Option<bool>,
    use_requires_limit: Option<bool>,
    ends_at: Option<String>,
    #[serde(default, deserialize_with = "crate::provider::null_as_default")]
    clears: Vec<String>,
    #[serde(rename = "type")]
    kind: Option<String>,
    gives_back_weekly: Option<bool>,
    #[serde(default, deserialize_with = "crate::provider::null_as_default")]
    percent_used: Map<String, Value>,
}

impl Grant {
    /// Claude Code's rule, in its order: a grant giving Fable's use back is a
    /// Fable reset whatever its `type` says (the launch one says `full`).
    fn kind(&self) -> ResetKind {
        if self.gives_back_weekly == Some(true) {
            return ResetKind::Fable;
        }
        match self.kind.as_deref() {
            Some("session") => return ResetKind::Session,
            Some("weekly") => return ResetKind::Weekly,
            Some("full") => return ResetKind::Full,
            _ => {}
        }
        let session = self.clears.iter().any(|c| c == "five_hour");
        let other = self.clears.iter().any(|c| c != "five_hour");
        match (session, other) {
            (true, false) => ResetKind::Session,
            (false, true) => ResetKind::Weekly,
            _ => ResetKind::Full,
        }
    }

    /// Every limit the grant resets is at 0%, so spending it clears nothing.
    fn idle(&self) -> bool {
        !self.percent_used.is_empty() && self.percent_used.values().all(|p| p.as_f64() == Some(0.0))
    }

    /// Its id, in the only shape Claude Code sends back.
    fn id(&self) -> Option<&str> {
        self.id.as_str().filter(|id| {
            (1..=40).contains(&id.len())
                && id
                    .bytes()
                    .all(|b| matches!(b, b'a'..=b'z' | b'0'..=b'9' | b'_' | b'-'))
        })
    }

    fn left(&self) -> u32 {
        self.resets_left.unwrap_or(0.0) as u32
    }
}

fn soonest<'a>(ends: impl Iterator<Item = Option<&'a str>>) -> Option<String> {
    ends.filter_map(|at| Some((DateTime::parse_from_rfc3339(at?).ok()?, at?)))
        .min_by_key(|(t, _)| *t)
        .map(|(_, at)| at.to_string())
}

// ---------------------------------------------------------------------------
// Pure mapping
// ---------------------------------------------------------------------------

fn banked_resets(rest: &Map<String, Value>) -> Option<BankedResets> {
    let block: CedarEmber = serde_json::from_value(rest.get("cedar_ember")?.clone()).ok()?;
    if block.eligible != Some(true) {
        return (block.ineligible_reason.as_deref() == Some("cli_version")).then(|| BankedResets {
            available: 0,
            expires_at: None,
            kinds: Vec::new(),
            client_too_old: true,
        });
    }
    let at_limit = block.at_limit == Some(true);
    let grants: Vec<Grant> = block
        .grants
        .iter()
        .filter_map(|g| serde_json::from_value(g.clone()).ok())
        .collect();
    let usable: Vec<&Grant> = grants
        .iter()
        .filter(|g| {
            g.resets_left.is_some_and(|n| n >= 1.0)
                && g.paused != Some(true)
                && g.usable_now == Some(true)
                && (at_limit || g.use_requires_limit != Some(true))
        })
        .collect();
    if usable.is_empty() {
        return None;
    }
    let mut kinds: Vec<BankedKind> = Vec::new();
    for g in &usable {
        let kind = g.kind();
        if kinds.iter().any(|k| k.kind == kind) {
            continue;
        }
        let same: Vec<&&Grant> = usable.iter().filter(|o| o.kind() == kind).collect();
        kinds.push(BankedKind {
            kind,
            count: same
                .iter()
                .map(|g| g.left())
                .fold(0u32, u32::saturating_add),
            expires_at: soonest(same.iter().map(|g| g.ends_at.as_deref())),
            clears: same[0]
                .clears
                .iter()
                .filter(|c| same.iter().all(|g| g.clears.contains(c)))
                .fold(Vec::new(), |mut all, c| {
                    if !all.contains(c) {
                        all.push(c.clone());
                    }
                    all
                }),
            idle: same.iter().all(|g| g.idle()),
            grant_id: same
                .iter()
                .filter(|g| !g.idle())
                .filter_map(|g| g.id())
                .min_by_key(|id| Some(*id) != block.next_grant_id.as_str())
                .map(str::to_owned),
        });
    }
    Some(BankedResets {
        available: usable
            .iter()
            .map(|g| g.left())
            .fold(0u32, u32::saturating_add),
        expires_at: soonest(usable.iter().map(|g| g.ends_at.as_deref())),
        kinds,
        client_too_old: false,
    })
}

/// A window counts only when it carries a non-nil `utilization`.
fn to_window(win: Option<&Win>, minutes: u32) -> Option<UsageWindow> {
    let w = win?;
    let util = w.utilization?;
    Some(UsageWindow {
        used_percent: Some(pct_u8(util)),
        reset_description: None,
        resets_at: w.resets_at.clone(),
        window_minutes: Some(minutes),
        burn: None,
        opened_at: None,
    })
}

/// Brand a plan label from the credential's subscription type and rate-limit
/// tier. Which Max plan it is (Max, Ultra) always comes from the tier.
fn plan_label(subscription_type: Option<&str>, tier: Option<&str>) -> Option<String> {
    #[derive(PartialEq)]
    enum Kind {
        Max,
        Pro,
        Team,
        Enterprise,
    }
    fn classify(s: &str) -> Option<Kind> {
        let s = s.to_lowercase();
        if s.contains("enterprise") {
            Some(Kind::Enterprise)
        } else if s.contains("team") {
            Some(Kind::Team)
        } else if s.contains("max") || s.contains("ultra") {
            Some(Kind::Max)
        } else if s.contains("pro") {
            Some(Kind::Pro)
        } else {
            None
        }
    }
    /// Word right after "max" in the tier, when it is a valid "<int>x" multiplier.
    fn max_multiplier(tier: &str) -> Option<String> {
        let words: Vec<&str> = tier
            .split(|c: char| !c.is_ascii_alphanumeric())
            .filter(|w| !w.is_empty())
            .collect();
        let idx = words.iter().position(|w| w.eq_ignore_ascii_case("max"))?;
        let word = words.get(idx + 1)?;
        let digits = word.strip_suffix(['x', 'X'])?;
        (!digits.is_empty() && digits.chars().all(|c| c.is_ascii_digit())).then(|| word.to_string())
    }

    if on_free_plan(subscription_type, tier) {
        return Some("Claude Free".to_string());
    }
    let kind = subscription_type
        .and_then(classify)
        .or_else(|| tier.and_then(classify))?;
    let label = match kind {
        Kind::Max => match (tier.and_then(max_plan), tier.and_then(max_multiplier)) {
            (Some(plan), _) => format!("Claude {}", plan.name()),
            (None, Some(m)) => format!("Claude Max {m}"),
            (None, None) => "Claude Max".to_string(),
        },
        Kind::Pro => "Claude Pro".to_string(),
        Kind::Team => "Claude Team".to_string(),
        Kind::Enterprise => "Claude Enterprise".to_string(),
    };
    Some(label)
}

/// A plan's nominal multiplier against Pro: a Max plan's weekly allowance
/// ([`max_plan`]: Max 5, Ultra 10, though Ultra's tier still says `_20x`),
/// else the `Nx` in a rate-limit tier, else 1 for Pro. A Team seat is sold against
/// Pro's per-session allowance, not as a Max: a standard seat is 1.25x and a
/// premium one 6.25x (support.claude.com, "What is the Team plan?"). Premium
/// is named in the subscription type, or read off the tier by
/// [`team_seat`]; a standard seat's tier (`default_raven`) names neither.
///
/// `None` for anything else - Enterprise, or a tier not seen before. Guessing
/// 1x would understate a large plan without saying so.
fn plan_weight(subscription_type: Option<&str>, tier: Option<&str>) -> Option<f64> {
    let sub = subscription_type.unwrap_or_default().to_lowercase();
    let tier_text = tier.unwrap_or_default().to_lowercase();
    // The tier alone names a Team plan when the subscription type is missing,
    // as `plan_label` reads it.
    if sub.contains("team") || (sub.is_empty() && tier_text.contains("team")) {
        let seat = if sub.contains("premium") {
            Seat::Premium
        } else {
            team_seat(None, &[tier]).unwrap_or(Seat::Standard)
        };
        return Some(seat.weight());
    }
    tier.and_then(max_plan)
        .map(MaxPlan::weight)
        .or_else(|| tier.and_then(tier_multiplier).map(f64::from))
        .or_else(|| {
            (sub.contains("pro") && !["max", "enterprise"].iter().any(|k| sub.contains(k)))
                .then(|| inferfolio::catalog::weight("claude", "pro"))
                .flatten()
        })
}

/// A stored credential's weight, from its own text and what its sidecar's
/// `oauthAccount` says alone, so a payload carried from an earlier fetch is
/// weighed as the store reads now.
///
/// While the token is still on a Team plan, the profile names the seat where
/// the token only hints at it: a premium seat's token carries the
/// organization's `default_raven`, and its profile `team_tier_1` beside a
/// user tier of `default_claude_max_5x`. [`team_seat`] reads them, and the
/// token's own reading is the fallback.
pub(crate) fn stored_weight(
    text: &str,
    seat_tier: Option<&str>,
    user_tier: Option<&str>,
) -> Option<f64> {
    let oauth = parse_credentials(text).ok();
    let subscription = oauth.as_ref().and_then(|o| o.subscription_type.as_deref());
    let token_tier = oauth.as_ref().and_then(|o| o.rate_limit_tier.as_deref());
    seat_weight(subscription, token_tier, seat_tier, user_tier)
        .or_else(|| plan_weight(subscription, token_tier))
}

/// A Team seat's weight, read as remuda reads it: every rate-limit tier the
/// login carries, then its seat tier. The token's own tier counts only on a
/// token that says `team`, since one that says nothing may be a Max.
fn seat_weight(
    subscription: Option<&str>,
    token_tier: Option<&str>,
    seat_tier: Option<&str>,
    user_tier: Option<&str>,
) -> Option<f64> {
    if !may_hold_seat(subscription) {
        return None;
    }
    let on_team = subscription.is_some_and(|sub| sub.to_ascii_lowercase().contains("team"));
    team_seat(seat_tier, &[user_tier, token_tier.filter(|_| on_team)]).map(Seat::weight)
}

/// Whether a token's subscription type leaves room for a Team seat: it says
/// `team`, or says nothing. A seat reported for a login that has since moved
/// to Max is not its weight any more.
fn may_hold_seat(subscription_type: Option<&str>) -> bool {
    subscription_type
        .map(str::trim)
        .filter(|sub| !sub.is_empty())
        .is_none_or(|sub| sub.to_ascii_lowercase().contains("team"))
}

/// The routines extra window, if any alias key is present.
///
/// A populated alias (one carrying a real `utilization`) wins. An *explicit*
/// `null` alias still emits a 0% placeholder so the bar stays visible. A present
/// but malformed value (no utilization, unparseable) is ignored rather than
/// manufactured into a live 0% - that would suppress the stale-cache fallback.
fn routines_window(rest: &Map<String, Value>) -> Option<ExtraRateWindow> {
    let mut explicit_null = false;
    let mut populated: Option<Win> = None;
    for key in ROUTINE_ALIASES {
        let Some(v) = rest.get(*key) else { continue };
        if v.is_null() {
            explicit_null = true;
        } else if let Ok(w) = serde_json::from_value::<Win>(v.clone())
            && w.utilization.is_some()
        {
            populated = Some(w);
            break;
        }
    }
    // An explicit null means the account has no routines allowance at all, as
    // opposed to one it holds and has not spent: the window is a placeholder,
    // and only a frontend that must keep a fixed shape should draw it.
    let (window, placeholder) = match (populated, explicit_null) {
        (Some(w), _) => (
            UsageWindow {
                used_percent: Some(pct_u8(w.utilization.unwrap_or(0.0))),
                reset_description: None,
                resets_at: w.resets_at,
                window_minutes: Some(10080),
                burn: None,
                opened_at: None,
            },
            false,
        ),
        (None, true) => (
            UsageWindow {
                used_percent: Some(0),
                reset_description: None,
                resets_at: None,
                window_minutes: Some(10080),
                burn: None,
                opened_at: None,
            },
            true,
        ),
        (None, false) => return None,
    };
    Some(ExtraRateWindow {
        id: Some("claude-routines".to_string()),
        title: Some("Daily Routines".to_string()),
        window: Some(window),
        placeholder,
    })
}

/// Scoped-weekly extra windows from `limits[]`, de-duplicated by id.
fn scoped_weekly_windows(limits: &[Limit]) -> Vec<ExtraRateWindow> {
    let mut out: Vec<ExtraRateWindow> = Vec::new();
    for limit in limits {
        if limit.group.as_deref() != Some("weekly")
            || limit.kind.as_deref() != Some("weekly_scoped")
        {
            continue;
        }
        let Some(percent) = limit.percent.filter(|p| p.is_finite()) else {
            continue;
        };
        let model = limit.scope.as_ref().and_then(|s| s.model.as_ref());
        let display = model
            .and_then(|m| m.display_name.as_deref())
            .filter(|d| !d.is_empty());
        let Some(display) = display else { continue };

        let id_source = model
            .and_then(|m| m.id.as_deref())
            .filter(|s| !s.is_empty())
            .unwrap_or(display);
        let id_slug = slug(id_source);
        if slug(display) == "all-models"
            || id_slug == "all-models"
            || id_slug.ends_with("-all-models")
        {
            continue;
        }
        let id = format!("claude-weekly-scoped-{id_slug}");
        if out.iter().any(|w| w.id.as_deref() == Some(id.as_str())) {
            continue; // first id wins
        }
        out.push(ExtraRateWindow {
            id: Some(id),
            title: Some(format!("{display} only")),
            window: Some(UsageWindow {
                used_percent: Some(pct_u8(percent)),
                reset_description: None,
                resets_at: limit.resets_at.clone(),
                window_minutes: Some(10080),
                burn: None,
                opened_at: None,
            }),
            placeholder: false,
        });
    }
    out
}

/// Whether extra usage is a limit the account spends against, capped or not.
fn extra_usage_on(block: &Value) -> bool {
    let flag = |key: &str| block.get(key).and_then(Value::as_bool).unwrap_or(false);
    let ran_out = flag("spend_limit_reached")
        || matches!(
            block.get("disabled_reason").and_then(Value::as_str),
            Some("out_of_credits" | "monthly_limit_reached" | "spend_limit_reached")
        );
    !flag("user_disabled") && (flag("is_enabled") || ran_out)
}

/// Extra usage in play with no cap to spend against.
fn extra_usage_uncapped(block: &Value) -> bool {
    extra_usage_on(block)
        && block
            .get("monthly_limit")
            .and_then(crate::provider::json_num)
            .is_none_or(|limit| limit <= 0.0)
}

/// Extra usage: spend past the plan, in the currency's minor units, against a
/// monthly cap. On an Enterprise seat sold by spend it is the only limit there
/// is.
///
/// Kept while the API reports it disabled because it ran out - that is when
/// it matters most (ai-usagebar #456) - and dropped when the user turned it
/// off. An uncapped balance is not a cap, and a currency other than dollars
/// would print under the wrong sign, so neither is drawn.
fn extra_usage_cap(block: &Value) -> Option<CreditLimit> {
    if !extra_usage_on(block) {
        return None;
    }
    if block
        .get("currency")
        .and_then(Value::as_str)
        .is_some_and(|c| !c.eq_ignore_ascii_case("USD"))
    {
        return None;
    }
    let places = match block.get("decimal_places") {
        None | Some(Value::Null) => 2,
        Some(v) => v.as_u64().filter(|p| *p <= 6)? as i32,
    };
    let minor = |key: &str| {
        crate::provider::json_num(block.get(key)?)
            .filter(|v| *v >= 0.0)
            .map(|v| v / 10f64.powi(places))
    };
    let limit = minor("monthly_limit").filter(|l| *l > 0.0)?;
    Some(CreditLimit {
        kind: CreditLimitKind::OnDemand,
        used: minor("used_credits")?,
        limit,
        resets: Some("monthly".to_string()),
    })
}

fn to_payload(
    resp: UsageResponse,
    plan: Option<String>,
    now: DateTime<Utc>,
) -> Result<ProviderPayload> {
    // Each window keeps its own slot, whatever else is missing: Ultra has no
    // 5-hour window, and a weekly one moved up would draw as "Session" and
    // pool with other plans' sessions.
    let primary = to_window(resp.five_hour.as_ref(), 300);
    let secondary = to_window(resp.seven_day.as_ref(), 10080)
        .or_else(|| to_window(resp.seven_day_oauth_apps.as_ref(), 10080));
    let tertiary = to_window(resp.seven_day_sonnet.as_ref(), 10080)
        .or_else(|| to_window(resp.seven_day_opus.as_ref(), 10080));

    let mut extra_rate_windows = Vec::new();
    extra_rate_windows.extend(routines_window(&resp.rest));
    extra_rate_windows.extend(scoped_weekly_windows(&resp.limits));

    let spend_cap = resp.extra_usage.as_ref().and_then(extra_usage_cap);

    // An all-empty snapshot must be an error so the stale-cache fallback keeps
    // the last-good number instead of rendering a blank row. A seat sold by
    // spend is not empty, capped or not: an uncapped one has no limit to draw,
    // and its spend is the transcripts' like any other.
    if primary.is_none()
        && secondary.is_none()
        && tertiary.is_none()
        && extra_rate_windows.is_empty()
        && spend_cap.is_none()
        && !resp.extra_usage.as_ref().is_some_and(extra_usage_uncapped)
    {
        return Err(anyhow!("Claude returned no usage windows"));
    }

    Ok(ProviderPayload {
        reported_cost: None,
        stale_reason: None,
        provider: "claude".to_string(),
        version: None,
        source: Some("oauth".to_string()),
        usage: Some(UsageSnapshot {
            primary,
            secondary,
            tertiary,
            updated_at: Some(now.to_rfc3339()),
            login_method: plan,
            extra_rate_windows,
            banked_resets: banked_resets(&resp.rest),
        }),
        credits: spend_cap.map(|limit| Credits {
            remaining: None,
            limit: Some(limit),
            unit: CreditUnit::Usd,
        }),
        error: None,
        stale: false,
        credential: Default::default(),
    })
}

// ---------------------------------------------------------------------------
// Network
// ---------------------------------------------------------------------------

pub(crate) fn fetch(timeout: Duration) -> Result<Vec<ProviderPayload>> {
    let now = Utc::now();
    let (oauth, source) = load_oauth(now)?;
    let mut payload = usage_for(&oauth, timeout, now, "run `claude` to log in")?;
    payload.credential.plan_weight = live_weight(
        payload.credential.plan_weight,
        oauth.subscription_type.as_deref(),
        oauth.rate_limit_tier.as_deref(),
        source,
        &claude_json_path(),
    );
    Ok(vec![payload])
}

/// One usage request with one credential's token.
fn usage_for(
    oauth: &Oauth,
    timeout: Duration,
    now: DateTime<Utc>,
    unauthorized_hint: &str,
) -> Result<ProviderPayload> {
    let client = http_client(timeout)?;
    let resp = client
        .get(USAGE_URL)
        .header("authorization", format!("Bearer {}", oauth.access_token))
        .header("accept", "application/json")
        .header("content-type", "application/json")
        .header("anthropic-beta", "oauth-2025-04-20")
        .header("user-agent", USER_AGENT)
        .send()
        .context("Claude usage request failed")?;

    let status = resp.status();
    if status == reqwest::StatusCode::FORBIDDEN {
        let body = resp.text().unwrap_or_default();
        if body.contains(NO_PLAN_CODE) {
            return Err(crate::provider::no_plan("Claude"));
        }
        return check_status(status, "Claude", unauthorized_hint)
            .and_then(|()| Err(anyhow!("Claude HTTP 403")));
    }
    if status == reqwest::StatusCode::TOO_MANY_REQUESTS {
        return Err(RateLimited::answered("Claude", resp.headers(), Utc::now()).into());
    }
    check_status(status, "Claude", unauthorized_hint)?;

    let body: UsageResponse = resp.json().context("Claude usage JSON was invalid")?;
    let plan = plan_label(
        oauth.subscription_type.as_deref(),
        oauth.rate_limit_tier.as_deref(),
    );
    let mut payload = to_payload(body, plan, now)?;
    payload.credential.plan_weight = plan_weight(
        oauth.subscription_type.as_deref(),
        oauth.rate_limit_tier.as_deref(),
    );
    Ok(payload)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Claude Code's own vectors, as CodexBar pins them.
    #[test]
    fn a_config_dir_login_is_in_its_own_keychain_item() {
        let base = "Claude Code-credentials";
        let custom = Some("/synthetic/custom-claude");
        assert_eq!(macos_keyring_service(None, None), base);
        assert_eq!(macos_keyring_service(None, Some("")), base);
        assert_eq!(
            macos_keyring_service(None, custom),
            format!("{base}-bd20c6cd")
        );
        assert_eq!(macos_keyring_service(Some(""), custom), base);
        assert_eq!(
            macos_keyring_service(Some("/synthetic/secure-claude"), custom),
            format!("{base}-d49f32c7")
        );
        assert_eq!(
            macos_keyring_service(None, Some("/synthetic/cafe\u{301}")),
            format!("{base}-fdc632a8")
        );
    }

    fn resp(json: &str) -> UsageResponse {
        serde_json::from_str(json).expect("fixture parses")
    }

    /// `#[serde(default)]` fills in a field that is *absent*; a field that is
    /// present and `null` is a value, and a null where a sequence belongs
    /// fails the **whole** response rather than the one field. Anthropic sends
    /// `null` rather than `[]` for a list an account has none of, so this is
    /// the difference between a working panel and every Claude row reading
    /// "expected a sequence".
    #[test]
    fn an_explicitly_null_collection_is_empty_not_a_parse_failure() {
        let body = resp(
            r#"{
            "five_hour": {"utilization": 5.0, "resets_at": "2026-07-15T12:09:59Z"},
            "limits": null
        }"#,
        );
        assert!(body.limits.is_empty());
        let usage = to_payload(body, None, Utc::now()).unwrap().usage.unwrap();
        assert_eq!(usage.primary.unwrap().used_percent, Some(5));
    }

    /// CodexBar #4614: one entry of another shape failed the whole response,
    /// and the row went stale over a limit it could have skipped.
    #[test]
    fn a_malformed_limit_costs_only_itself() {
        let body = resp(
            r#"{
            "five_hour": {"utilization": 5.0, "resets_at": "2026-07-15T12:09:59Z"},
            "limits": [
              {"group":"weekly","kind":"weekly_scoped","percent":"82",
               "resets_at":1784195999},
              {"group":"weekly","kind":"weekly_scoped","percent":40.0,
               "resets_at":"2026-07-16T09:59:59Z",
               "scope":{"model":{"id":null,"display_name":"Fable"}}}
            ]
        }"#,
        );
        assert_eq!(body.limits.len(), 1);
        let usage = to_payload(body, None, Utc::now()).unwrap().usage.unwrap();
        assert_eq!(usage.primary.unwrap().used_percent, Some(5));
        assert_eq!(usage.extra_rate_windows.len(), 1);
    }

    /// CodexBar #4480: an Enterprise seat sold by spend has no window at all,
    /// and read as "no usage windows" on every fetch.
    #[test]
    fn a_seat_whose_only_limit_is_spend_reads_as_its_cap() {
        let body = resp(
            r#"{"five_hour": null, "seven_day": null,
                "extra_usage": {"is_enabled": true, "monthly_limit": 50000,
                                "used_credits": 12345.0, "currency": "USD"}}"#,
        );
        let payload = to_payload(body, None, Utc::now()).unwrap();
        let cap = payload.credits.unwrap().limit.unwrap();
        assert!(matches!(cap.kind, CreditLimitKind::OnDemand));
        assert_eq!(cap.limit, 500.0);
        assert_eq!(cap.used, 123.45);
        assert_eq!(cap.resets.as_deref(), Some("monthly"));
    }

    /// CodexBar #5266: with no cap either, the seat has no limit to draw, and
    /// that is an answer rather than a fault to keep stale.
    #[test]
    fn an_uncapped_spend_seat_is_an_answer() {
        let seat = |extra: &str| {
            to_payload(
                resp(&format!(
                    r#"{{"five_hour": null, "seven_day": null, "limits": [], "extra_usage": {extra}}}"#
                )),
                None,
                Utc::now(),
            )
        };
        let payload =
            seat(r#"{"is_enabled": true, "monthly_limit": null, "used_credits": 4250, "currency": "USD"}"#)
                .unwrap();
        assert!(payload.credits.is_none());
        assert!(
            seat(r#"{"is_enabled": false, "user_disabled": true, "monthly_limit": null}"#).is_err()
        );
        assert!(
            seat(r#"{"is_enabled": true, "monthly_limit": 50000, "currency": "USD"}"#).is_err()
        );
    }

    #[test]
    fn extra_usage_is_drawn_only_when_it_is_a_dollar_cap_in_play() {
        let cap = |json: &str| extra_usage_cap(&serde_json::from_str(json).unwrap());
        // Ran out: reported disabled, and exactly when it matters.
        assert!(
            cap(
                r#"{"is_enabled": false, "disabled_reason": "out_of_credits",
                    "monthly_limit": 5000, "used_credits": 5000}"#
            )
            .is_some()
        );
        // Switched off by the user, uncapped, or in another currency.
        for none in [
            r#"{"is_enabled": false, "user_disabled": true, "spend_limit_reached": true,
                "monthly_limit": 5000, "used_credits": 5000}"#,
            r#"{"is_enabled": false, "monthly_limit": 5000, "used_credits": 10}"#,
            r#"{"is_enabled": true, "monthly_limit": null, "used_credits": 10}"#,
            r#"{"is_enabled": true, "monthly_limit": 5000, "used_credits": 10, "currency": "BRL"}"#,
            r#"{"is_enabled": true, "monthly_limit": 5000}"#,
        ] {
            assert!(cap(none).is_none(), "{none}");
        }
        let yen = cap(
            r#"{"is_enabled": true, "monthly_limit": 5000, "used_credits": 10,
                "currency": "USD", "decimal_places": 0}"#,
        )
        .unwrap();
        assert_eq!(yen.limit, 5000.0);
    }

    #[test]
    fn a_limits_field_that_is_not_a_list_is_still_drift() {
        assert!(serde_json::from_str::<UsageResponse>(r#"{"limits": "none"}"#).is_err());
    }

    /// The same trap in the credentials file. A hollow `scopes` must not cost
    /// us the access token sitting beside it.
    #[test]
    fn a_null_scopes_list_does_not_lose_the_token() {
        let creds: Oauth =
            serde_json::from_str(r#"{"accessToken":"sk-live","expiresAt":null,"scopes":null}"#)
                .expect("credentials parse");
        assert_eq!(creds.access_token, "sk-live");
        assert!(creds.scopes.is_empty());
    }

    /// A wrong *type* is still drift. Reading a string as an empty list would
    /// hide a real format change behind a panel that looks fine.
    #[test]
    fn a_collection_of_the_wrong_type_is_still_refused() {
        assert!(serde_json::from_str::<UsageResponse>(r#"{"limits": "none"}"#).is_err());
    }

    #[test]
    fn maps_live_fixture() {
        // Derived from the real wire shape: five_hour + seven_day + one scoped
        // weekly limit + a routines window.
        let body = resp(
            r#"{
            "five_hour":  {"utilization": 5.0,  "resets_at": "2026-07-15T12:09:59Z"},
            "seven_day":  {"utilization": 89.0, "resets_at": "2026-07-16T09:59:59Z"},
            "seven_day_routines": null,
            "limits": [
              {"group":"weekly","kind":"weekly_scoped","percent":82.0,
               "resets_at":"2026-07-16T09:59:59Z",
               "scope":{"model":{"id":null,"display_name":"Fable"}}}
            ]
        }"#,
        );
        let plan = plan_label(Some("max"), Some("default_claude_max_5x"));
        let payload = to_payload(body, plan, Utc::now()).unwrap();
        let usage = payload.usage.unwrap();

        assert_eq!(usage.primary.as_ref().unwrap().used_percent, Some(5));
        assert_eq!(usage.primary.as_ref().unwrap().window_minutes, Some(300));
        assert_eq!(usage.secondary.as_ref().unwrap().used_percent, Some(89));
        assert!(usage.tertiary.is_none());
        assert_eq!(usage.login_method.as_deref(), Some("Claude Max"));

        let titles: Vec<&str> = usage
            .extra_rate_windows
            .iter()
            .map(|w| w.title.as_deref().unwrap())
            .collect();
        assert_eq!(titles, vec!["Daily Routines", "Fable only"]);
        // resets_at flows through as RFC3339; reset_description stays None.
        let fable = &usage.extra_rate_windows[1];
        assert_eq!(fable.window.as_ref().unwrap().used_percent, Some(82));
        assert!(fable.window.as_ref().unwrap().reset_description.is_none());
    }

    #[test]
    fn null_routine_alias_emits_placeholder() {
        let body = resp(r#"{"five_hour":{"utilization":1.0},"seven_day_routines":null}"#);
        let payload = to_payload(body, None, Utc::now()).unwrap();
        let w = &payload.usage.unwrap().extra_rate_windows[0];
        assert_eq!(w.id.as_deref(), Some("claude-routines"));
        assert_eq!(w.window.as_ref().unwrap().used_percent, Some(0));
        assert!(w.window.as_ref().unwrap().resets_at.is_none());
        // The slot exists but the account has no allowance behind it, so a
        // frontend with room only for real windows can drop it.
        assert!(w.placeholder);
    }

    #[test]
    fn populated_routine_alias_is_not_a_placeholder() {
        let body =
            resp(r#"{"five_hour":{"utilization":1.0},"seven_day_routines":{"utilization":12.0}}"#);
        let payload = to_payload(body, None, Utc::now()).unwrap();
        let w = &payload.usage.unwrap().extra_rate_windows[0];
        assert_eq!(w.window.as_ref().unwrap().used_percent, Some(12));
        assert!(!w.placeholder);
    }

    #[test]
    fn unspent_scoped_weekly_window_is_not_a_placeholder() {
        // A model-scoped week the account holds but has not spent reports 0%
        // with no reset, which looks identical to the null-alias placeholder
        // by value alone - only its provenance separates them.
        let body = resp(
            r#"{"five_hour":{"utilization":1.0},
                "limits":[{"group":"weekly","kind":"weekly_scoped","percent":0,
                           "resets_at":null,
                           "scope":{"model":{"display_name":"Fable"}}}]}"#,
        );
        let payload = to_payload(body, None, Utc::now()).unwrap();
        let windows = payload.usage.unwrap().extra_rate_windows;
        let fable = windows
            .iter()
            .find(|w| w.title.as_deref() == Some("Fable only"))
            .expect("scoped weekly window");
        assert_eq!(fable.window.as_ref().unwrap().used_percent, Some(0));
        assert!(fable.window.as_ref().unwrap().resets_at.is_none());
        assert!(!fable.placeholder);
    }

    #[test]
    fn utilization_free_routine_alias_is_ignored() {
        // Present, non-null, but no utilization -> not a real measurement, and
        // no explicit null alias either, so the routines window is omitted
        // rather than manufactured as a live 0%.
        let body = resp(r#"{"five_hour":{"utilization":1.0},"routines":{"resets_at":"x"}}"#);
        let payload = to_payload(body, None, Utc::now()).unwrap();
        assert!(payload.usage.unwrap().extra_rate_windows.is_empty());
    }

    #[test]
    fn absent_routine_alias_omits_window() {
        let body = resp(r#"{"five_hour":{"utilization":1.0}}"#);
        let payload = to_payload(body, None, Utc::now()).unwrap();
        assert!(payload.usage.unwrap().extra_rate_windows.is_empty());
    }

    #[test]
    fn populated_alias_beats_null_alias() {
        // routines (4th) null, cowork (7th) populated -> populated wins.
        let body = resp(
            r#"{"five_hour":{"utilization":1.0},"routines":null,
                "cowork":{"utilization":30.0}}"#,
        );
        let payload = to_payload(body, None, Utc::now()).unwrap();
        let w = &payload.usage.unwrap().extra_rate_windows[0];
        assert_eq!(w.window.as_ref().unwrap().used_percent, Some(30));
    }

    /// Ultra reports no 5-hour window. Its week stays the week, or the
    /// combined header pools it with other plans' sessions.
    #[test]
    fn a_lone_weekly_window_stays_weekly() {
        let body = resp(r#"{"five_hour":null,"seven_day":{"utilization":42.0}}"#);
        let payload = to_payload(body, None, Utc::now()).unwrap();
        let usage = payload.usage.unwrap();
        assert!(usage.primary.is_none());
        assert_eq!(usage.secondary.as_ref().unwrap().used_percent, Some(42));
        assert_eq!(
            usage.secondary.as_ref().unwrap().window_minutes,
            Some(10080)
        );
    }

    #[test]
    fn an_oauth_apps_week_stands_in_for_the_week() {
        let body = resp(r#"{"seven_day_oauth_apps":{"utilization":17.0}}"#);
        let usage = to_payload(body, None, Utc::now()).unwrap().usage.unwrap();
        assert!(usage.primary.is_none());
        assert_eq!(usage.secondary.as_ref().unwrap().used_percent, Some(17));
    }

    #[test]
    fn empty_snapshot_is_error() {
        // No windows, no extras -> error so the stale fallback keeps last-good.
        let body = resp(r#"{"seven_day":null}"#);
        assert!(to_payload(body, None, Utc::now()).is_err());
    }

    fn grant(changes: Value) -> Value {
        let mut g = serde_json::json!({
            "id": "opus55-launch-team-20260921", "resets_total": 1, "resets_left": 1,
            "starts_at": "2026-09-22T16:00:00+00:00", "ends_at": "2026-10-22T16:00:00+00:00",
            "paused": false, "usable_now": true, "use_requires_limit": false,
            "type": "full", "unavailable_reason": null
        });
        g.as_object_mut()
            .unwrap()
            .extend(changes.as_object().unwrap().clone());
        g
    }

    fn banked(block: Value) -> Option<BankedResets> {
        let body = serde_json::json!({"five_hour": {"utilization": 3.0}, "cedar_ember": block});
        let payload = to_payload(resp(&body.to_string()), None, Utc::now()).unwrap();
        payload.usage.unwrap().banked_resets
    }

    fn block(at_limit: bool, grants: Vec<Value>) -> Value {
        serde_json::json!({"eligible": true, "ineligible_reason": null, "at_limit": at_limit,
                           "exhausted": [], "grants": grants, "cooldown_until": null})
    }

    #[test]
    fn a_usable_grant_is_a_banked_reset() {
        assert_eq!(
            banked(block(false, vec![grant(serde_json::json!({}))])),
            Some(BankedResets {
                available: 1,
                expires_at: Some("2026-10-22T16:00:00+00:00".into()),
                kinds: vec![BankedKind {
                    kind: ResetKind::Full,
                    count: 1,
                    expires_at: Some("2026-10-22T16:00:00+00:00".into()),
                    clears: Vec::new(),
                    idle: false,
                    grant_id: Some("opus55-launch-team-20260921".into()),
                }],
                client_too_old: false,
            })
        );
    }

    #[test]
    fn a_grant_giving_fable_use_back_is_a_fable_reset_whatever_its_type() {
        let launch = grant(serde_json::json!({
            "id": "launch-2610-fable", "ends_at": "2027-03-09T07:59:00+00:00",
            "clears": ["seven_day_overage_included"],
            "percent_used": {"seven_day_overage_included": 0}, "blocking": [],
            "arm": null, "type": "full", "gives_back_weekly": true
        }));
        assert_eq!(
            banked(block(false, vec![launch])).unwrap().kinds,
            vec![BankedKind {
                kind: ResetKind::Fable,
                count: 1,
                expires_at: Some("2027-03-09T07:59:00+00:00".into()),
                clears: vec!["seven_day_overage_included".into()],
                idle: true,
                grant_id: None,
            }]
        );
    }

    #[test]
    fn a_kind_is_idle_only_when_every_one_of_its_grants_would_clear_nothing() {
        let weekly = |id: &str, used: Value| {
            grant(serde_json::json!({"id": id, "type": "weekly", "percent_used": used}))
        };
        let idle = |grants: Vec<Value>| banked(block(false, grants)).unwrap().kinds[0].idle;
        assert!(idle(vec![weekly("a", serde_json::json!({"seven_day": 0}))]));
        assert!(!idle(vec![weekly(
            "a",
            serde_json::json!({"seven_day": 44})
        )]));
        assert!(!idle(vec![
            weekly("a", serde_json::json!({"seven_day": 0})),
            weekly("b", serde_json::json!({"seven_day": 0, "five_hour": 8})),
        ]));
        assert!(!idle(vec![weekly("a", serde_json::json!({}))]));
        assert!(!idle(vec![weekly("a", Value::Null)]));
    }

    #[test]
    fn a_kind_names_the_grant_a_spend_should_send() {
        let weekly = |id: Value, used: u32| {
            grant(serde_json::json!({"id": id, "type": "weekly",
                                     "percent_used": {"seven_day": used}}))
        };
        let named = |next: Value, grants: Vec<Value>| {
            let mut block = block(false, grants);
            block["next_grant_id"] = next;
            banked(block).unwrap().kinds[0].grant_id.clone()
        };
        let both = || vec![weekly("a".into(), 5), weekly("b".into(), 5)];
        assert_eq!(named("b".into(), both()).as_deref(), Some("b"));
        for next in [Value::Null, "elsewhere".into(), 7.into()] {
            assert_eq!(named(next, both()).as_deref(), Some("a"));
        }
        let idle_next = vec![weekly("a".into(), 5), weekly("b".into(), 0)];
        assert_eq!(named("b".into(), idle_next).as_deref(), Some("a"));
        assert_eq!(named("a".into(), vec![weekly("a".into(), 0)]), None);
        for id in [
            Value::Null,
            7.into(),
            "".into(),
            "a/../b".into(),
            "x".repeat(41).into(),
        ] {
            assert_eq!(named(id.clone(), vec![weekly(id, 5)]), None);
        }
    }

    #[test]
    fn a_kind_carries_only_the_windows_every_one_of_its_grants_clears() {
        let fable = |id: &str, clears: Value| {
            grant(
                serde_json::json!({"id": id, "type": "full", "gives_back_weekly": true,
                                     "clears": clears}),
            )
        };
        let resets = banked(block(
            false,
            vec![
                fable(
                    "launch-2610-fable",
                    serde_json::json!(["five_hour", "seven_day_overage_included"]),
                ),
                fable(
                    "launch-2610-fable-12mo",
                    serde_json::json!(["seven_day_overage_included"]),
                ),
                fable(
                    "launch-2610-fable-6mo",
                    serde_json::json!(["five_hour", "seven_day_overage_included"]),
                ),
            ],
        ))
        .unwrap();
        assert_eq!(resets.kinds.len(), 1);
        assert_eq!(resets.kinds[0].count, 3);
        assert_eq!(
            resets.kinds[0].clears,
            vec!["seven_day_overage_included".to_string()]
        );
        let idc = banked(block(
            false,
            vec![
                fable(
                    "a",
                    serde_json::json!(["five_hour", "seven_day_overage_included"]),
                ),
                fable(
                    "b",
                    serde_json::json!(["seven_day_overage_included", "five_hour"]),
                ),
            ],
        ))
        .unwrap();
        assert_eq!(
            idc.kinds[0].clears,
            vec!["five_hour".to_string(), "seven_day_overage_included".into()]
        );
    }

    #[test]
    fn a_grant_with_no_type_is_named_by_what_it_clears() {
        let kind = |clears: Value| {
            let g = grant(serde_json::json!({"type": null, "clears": clears}));
            banked(block(false, vec![g])).unwrap().kinds[0].kind
        };
        assert_eq!(kind(serde_json::json!(["five_hour"])), ResetKind::Session);
        assert_eq!(
            kind(serde_json::json!(["seven_day", "seven_day_opus"])),
            ResetKind::Weekly
        );
        assert_eq!(
            kind(serde_json::json!(["five_hour", "seven_day"])),
            ResetKind::Full
        );
        assert_eq!(kind(Value::Null), ResetKind::Full);
        let unknown = grant(serde_json::json!({"type": "lunar", "clears": ["five_hour"]}));
        assert_eq!(
            banked(block(false, vec![unknown])).unwrap().kinds[0].kind,
            ResetKind::Session
        );
    }

    #[test]
    fn each_kind_counts_and_expires_on_its_own() {
        let resets = banked(block(
            false,
            vec![
                grant(serde_json::json!({"id": "a", "resets_left": 2, "type": "weekly"})),
                grant(serde_json::json!({"id": "f", "gives_back_weekly": true,
                                         "ends_at": "2027-03-09T07:59:00+00:00"})),
                grant(serde_json::json!({"id": "b", "type": "weekly",
                                         "ends_at": "2026-10-22T17:00:00+02:00"})),
            ],
        ))
        .unwrap();
        assert_eq!(resets.available, 4);
        assert_eq!(
            resets.kinds,
            vec![
                BankedKind {
                    kind: ResetKind::Weekly,
                    count: 3,
                    expires_at: Some("2026-10-22T17:00:00+02:00".into()),
                    clears: Vec::new(),
                    idle: false,
                    grant_id: Some("a".into()),
                },
                BankedKind {
                    kind: ResetKind::Fable,
                    count: 1,
                    expires_at: Some("2027-03-09T07:59:00+00:00".into()),
                    clears: Vec::new(),
                    idle: false,
                    grant_id: Some("f".into()),
                },
            ]
        );
    }

    #[test]
    fn no_block_or_an_ineligible_one_banks_nothing() {
        let body = resp(r#"{"five_hour":{"utilization":3.0}}"#);
        assert!(
            to_payload(body, None, Utc::now())
                .unwrap()
                .usage
                .unwrap()
                .banked_resets
                .is_none()
        );
        assert_eq!(banked(Value::Null), None);
        assert_eq!(
            banked(
                serde_json::json!({"eligible": false, "ineligible_reason": "surface",
                                       "grants": [grant(serde_json::json!({}))]})
            ),
            None
        );
        assert_eq!(
            banked(serde_json::json!({"eligible": true, "grants": null})),
            None
        );
        assert_eq!(banked(serde_json::json!("garbled")), None);
    }

    /// The endpoint answers a client older than its floor with `cli_version`
    /// (CodexBar #5260), which is a bank we cannot see, not an empty one.
    #[test]
    fn a_bank_withheld_from_an_old_client_is_marked() {
        let withheld = banked(serde_json::json!({"eligible": false,
            "ineligible_reason": "cli_version", "grants": []}))
        .unwrap();
        assert!(withheld.client_too_old);
        assert_eq!(withheld.available, 0);
    }

    #[test]
    fn a_paused_spent_or_unusable_grant_banks_nothing() {
        for changes in [
            serde_json::json!({"paused": true}),
            serde_json::json!({"resets_left": 0, "usable_now": false, "unavailable_reason": "unavailable"}),
            serde_json::json!({"usable_now": false}),
        ] {
            assert_eq!(
                banked(block(false, vec![grant(changes.clone())])),
                None,
                "{changes}"
            );
        }
    }

    #[test]
    fn a_grant_needs_a_whole_reset_left() {
        for left in [serde_json::json!(0), serde_json::json!(0.5), Value::Null] {
            let g = grant(serde_json::json!({"resets_left": left.clone()}));
            assert_eq!(banked(block(false, vec![g])), None, "{left}");
        }
        let one = grant(serde_json::json!({"resets_left": 1.0}));
        assert_eq!(banked(block(false, vec![one])).unwrap().available, 1);
    }

    #[test]
    fn a_malformed_grant_leaves_the_others_counted() {
        let resets = banked(block(
            false,
            vec![
                grant(serde_json::json!({"id": "odd", "ends_at": 1792000000})),
                grant(serde_json::json!({"id": "good"})),
            ],
        ))
        .unwrap();
        assert_eq!(resets.available, 1);
        assert_eq!(
            resets.expires_at.as_deref(),
            Some("2026-10-22T16:00:00+00:00")
        );
    }

    #[test]
    fn an_absurd_count_saturates() {
        let huge = || grant(serde_json::json!({"resets_left": 3e9}));
        assert_eq!(
            banked(block(false, vec![huge(), huge()]))
                .unwrap()
                .available,
            u32::MAX
        );
    }

    #[test]
    fn a_grant_held_for_the_limit_counts_only_at_it() {
        let held = grant(serde_json::json!({"use_requires_limit": true}));
        assert_eq!(banked(block(false, vec![held.clone()])), None);
        assert_eq!(banked(block(true, vec![held])).unwrap().available, 1);
    }

    #[test]
    fn grants_add_up_and_expire_with_the_soonest() {
        let resets = banked(block(
            false,
            vec![
                grant(serde_json::json!({"id": "a", "resets_left": 2})),
                grant(serde_json::json!({"id": "b", "resets_left": 3, "ends_at": "2026-10-22T17:00:00+02:00"})),
                grant(serde_json::json!({"id": "c", "paused": true, "ends_at": "2026-10-01T00:00:00Z"})),
            ],
        ))
        .unwrap();
        assert_eq!(resets.available, 5);
        assert_eq!(
            resets.expires_at.as_deref(),
            Some("2026-10-22T17:00:00+02:00")
        );
    }

    #[test]
    fn the_usage_request_asks_for_grants_as_the_cli() {
        assert!(USAGE_URL.ends_with("?cedar_ember=1"));
        assert!(USER_AGENT.starts_with("claude-cli/"));
        assert!(USER_AGENT.ends_with(" (external, cli)"));
    }

    #[test]
    fn scoped_weekly_filters_and_dedupes() {
        let body = resp(
            r#"{"five_hour":{"utilization":1.0},"limits":[
              {"group":"weekly","kind":"weekly_scoped","percent":10.0,
               "scope":{"model":{"display_name":"All models"}}},
              {"group":"weekly","kind":"weekly_scoped","percent":20.0,
               "scope":{"model":{"id":"claude/all_models","display_name":"X"}}},
              {"group":"weekly","kind":"weekly_scoped","percent":30.0,
               "scope":{"model":{"display_name":"Fable"}}},
              {"group":"weekly","kind":"weekly_scoped","percent":40.0,
               "scope":{"model":{"display_name":"Fable"}}},
              {"group":"weekly","kind":"weekly_scoped","percent":50.0,
               "scope":{"model":{"display_name":""}}}
            ]}"#,
        );
        let payload = to_payload(body, None, Utc::now()).unwrap();
        let windows = payload.usage.unwrap().extra_rate_windows;
        // "All models" and "claude/all_models" skipped; empty display skipped;
        // duplicate "Fable" collapses to the first (30%).
        let fable: Vec<_> = windows
            .iter()
            .filter(|w| w.title.as_deref() == Some("Fable only"))
            .collect();
        assert_eq!(fable.len(), 1);
        assert_eq!(fable[0].window.as_ref().unwrap().used_percent, Some(30));
        assert_eq!(windows.len(), 1);
    }

    #[test]
    fn plan_label_table() {
        assert_eq!(
            plan_label(None, Some("default_claude_max_5x")).as_deref(),
            Some("Claude Max")
        );
        assert_eq!(
            plan_label(Some("max"), Some("v2_default_claude_max_20x")).as_deref(),
            Some("Claude Ultra")
        );
        assert_eq!(
            plan_label(None, Some("default_claude_ultra")).as_deref(),
            Some("Claude Ultra")
        );
        assert_eq!(
            plan_label(Some("max"), Some("default_claude_max_8x")).as_deref(),
            Some("Claude Max 8x")
        );
        assert_eq!(
            plan_label(None, Some("claude_max")).as_deref(),
            Some("Claude Max")
        );
        assert_eq!(
            plan_label(None, Some("default_claude_team_5x")).as_deref(),
            Some("Claude Team")
        );
        assert_eq!(
            plan_label(Some("team"), Some("default_claude_max_5x")).as_deref(),
            Some("Claude Team")
        );
        assert_eq!(plan_label(None, None), None);
    }

    #[test]
    fn expired_or_missing_credentials_error() {
        let dir = std::env::temp_dir().join(format!("tg-claude-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("creds.json");

        // Expired (expiresAt in the past).
        std::fs::write(
            &path,
            r#"{"claudeAiOauth":{"accessToken":"x","expiresAt":1000,"scopes":["user:profile"]}}"#,
        )
        .unwrap();
        let err = read_credentials(&path, Utc::now()).unwrap_err().to_string();
        assert!(err.contains("expired"), "{err}");
        assert!(
            err.len() <= 60,
            "message too long for clean_error_message: {err}"
        );

        // Missing scope.
        std::fs::write(
            &path,
            r#"{"claudeAiOauth":{"accessToken":"x","expiresAt":32503680000000,"scopes":[]}}"#,
        )
        .unwrap();
        let err = read_credentials(&path, Utc::now()).unwrap_err().to_string();
        assert!(err.contains("user:profile"), "{err}");

        std::fs::remove_dir_all(&dir).ok();
    }

    /// The real Windows file: every key present, every token value emptied,
    /// `expiresAt` zero. It must read as "not signed in" and point at
    /// `setup-token`, not as "expired" - re-running a login the desktop app
    /// owns does not repopulate this file.
    #[test]
    fn a_hollow_credential_file_says_not_signed_in_not_expired() {
        let oauth: Oauth = serde_json::from_str(
            r#"{"accessToken":"","expiresAt":0,"refreshToken":"","scopes":["user:profile"],"subscriptionType":"max"}"#,
        )
        .unwrap();
        let err = validate_oauth(oauth, Utc::now()).unwrap_err().to_string();
        assert!(err.contains("not signed in"), "{err}");
        assert!(err.contains("setup-token"), "{err}");
        assert!(err.len() <= 60, "message too long: {err}");
    }

    /// A whitespace-only token is as empty as an empty one.
    #[test]
    fn a_blank_token_is_not_signed_in() {
        let oauth: Oauth =
            serde_json::from_str(r#"{"accessToken":"   ","scopes":["user:profile"]}"#).unwrap();
        assert!(
            validate_oauth(oauth, Utc::now())
                .unwrap_err()
                .to_string()
                .contains("not signed in")
        );
    }

    /// An explicit token has no expiry metadata; absent expiry must not read as
    /// dead, or the env override could never be used.
    #[test]
    fn absent_expiry_is_not_treated_as_expired() {
        let oauth: Oauth =
            serde_json::from_str(r#"{"accessToken":"real","scopes":["user:profile"]}"#).unwrap();
        assert!(validate_oauth(oauth, Utc::now()).is_ok());
    }

    /// The credential store holds the bare OAuth object; the file wraps it.
    /// Both have to parse.
    #[test]
    fn both_the_wrapped_and_bare_shapes_parse() {
        let wrapped =
            parse_credentials(r#"{"claudeAiOauth":{"accessToken":"a","scopes":["user:profile"]}}"#)
                .unwrap();
        assert_eq!(wrapped.access_token, "a");
        let bare = parse_credentials(r#"{"accessToken":"b","scopes":["user:profile"]}"#).unwrap();
        assert_eq!(bare.access_token, "b");
    }

    /// The combined header weighs an Ultra and a Pro as 10 to 1, not as two
    /// equal halves, and a Team seat as the 1.25x or 6.25x of a Pro it is sold
    /// as.
    #[test]
    fn a_plan_weighs_its_nominal_multiplier() {
        assert_eq!(
            plan_weight(Some("max"), Some("default_claude_max_20x")),
            Some(10.0)
        );
        assert_eq!(
            plan_weight(Some("max"), Some("default_claude_max_5x")),
            Some(5.0)
        );
        assert_eq!(
            plan_weight(Some("team"), Some("default_claude_team_5x")),
            Some(6.25)
        );
        assert_eq!(
            plan_weight(Some("pro"), Some("default_claude_ai")),
            Some(1.0)
        );
        // A Team seat: standard is 1.25x a Pro, premium 6.25x.
        assert_eq!(plan_weight(Some("team"), Some("default_raven")), Some(1.25));
        assert_eq!(
            plan_weight(Some("team"), Some("default_raven_premium")),
            Some(6.25)
        );
        assert_eq!(plan_weight(Some("team_premium"), None), Some(6.25));
        // The tier alone names the Team plan when the type is missing.
        assert_eq!(
            plan_weight(None, Some("default_claude_team_5x")),
            Some(6.25)
        );
        assert_eq!(plan_weight(None, Some("default_claude_team")), Some(1.25));
        // Nothing known: out of the total rather than guessed at 1x.
        assert_eq!(
            plan_weight(Some("enterprise"), Some("default_claude_ai")),
            None
        );
        assert_eq!(plan_weight(None, None), None);
    }

    #[test]
    fn a_credential_on_the_free_tier_is_not_asked() {
        let now = Utc::now();
        let free = format!(
            r#"{{"claudeAiOauth":{{"accessToken":"a-1","refreshToken":"r-1","expiresAt":{},"scopes":["user:profile"],"subscriptionType":null,"rateLimitTier":"default_claude_ai"}}}}"#,
            now.timestamp_millis() + 3_600_000
        );
        assert_eq!(
            check_stored(&free, now).unwrap(),
            Some(CredentialState::NoPlan)
        );
        let payload = fetch_stored(&free, Duration::from_millis(1), now).unwrap();
        assert_eq!(payload.credential.state, Some(CredentialState::NoPlan));
        assert_eq!(payload.credential.plan_weight, None);
        assert_eq!(
            payload.usage.unwrap().login_method.as_deref(),
            Some("Claude Free")
        );

        let expired = free.replace(&(now.timestamp_millis() + 3_600_000).to_string(), "1");
        let err = validate_oauth(parse_credentials(&expired).unwrap(), now).unwrap_err();
        assert!(err.to_string().contains(" has no plan - "), "{err}");
    }

    #[test]
    fn a_free_credential_behind_a_hollow_file_still_says_no_plan() {
        let now = Utc::now();
        let hollow = parse_credentials(r#"{"claudeAiOauth":{"accessToken":""}}"#);
        let free = parse_credentials(
            r#"{"claudeAiOauth":{"accessToken":"a-1","scopes":["user:profile"],"rateLimitTier":"default_claude_ai"}}"#,
        );
        let err = first_usable([("file", Some(hollow)), ("keyring", Some(free))], now).unwrap_err();
        assert!(err.to_string().contains(" has no plan - "), "{err}");
    }

    #[test]
    fn only_the_free_tier_with_no_subscription_is_no_plan() {
        assert!(on_free_plan(None, Some("default_claude_ai")));
        assert!(on_free_plan(Some(" "), Some("default_claude_ai")));
        assert!(!on_free_plan(Some("max"), Some("default_claude_ai")));
        assert!(!on_free_plan(None, None));
        assert!(!on_free_plan(None, Some("default_claude_max_5x")));
    }

    #[test]
    fn a_stored_credential_is_checked_without_sending_it_to_a_login() {
        let now = Utc::now();
        let stored = |expires: i64, scopes: &str| {
            format!(
                r#"{{"claudeAiOauth":{{"accessToken":"a-1","refreshToken":"r-1","expiresAt":{expires},"scopes":{scopes},"subscriptionType":"pro"}}}}"#
            )
        };
        let expired = stored(now.timestamp_millis() - 1, r#"["user:profile"]"#);
        assert_eq!(
            check_stored(&expired, now).unwrap(),
            Some(CredentialState::Expired)
        );
        let payload = fetch_stored(&expired, Duration::from_secs(1), now).unwrap();
        assert_eq!(payload.credential.state, Some(CredentialState::Expired));
        assert_eq!(payload.credential.plan_weight, Some(1.0));
        assert_eq!(
            payload.usage.unwrap().login_method.as_deref(),
            Some("Claude Pro")
        );

        let fine = stored(now.timestamp_millis() + 3_600_000, r#"["user:profile"]"#);
        assert_eq!(check_stored(&fine, now).unwrap(), None);
        let unscoped = stored(now.timestamp_millis() + 3_600_000, "[]");
        let err = check_stored(&unscoped, now).unwrap_err().to_string();
        assert!(!err.contains("run `claude`"), "{err}");
        assert_eq!(stored_tokens(&fine).refresh.as_deref(), Some("r-1"));
    }

    #[test]
    fn the_identity_is_the_account_claude_json_names() {
        let dir = std::env::temp_dir().join(format!("tg-claude-json-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(".claude.json");
        std::fs::write(
            &path,
            r#"{"numStartups":3,"oauthAccount":{"accountUuid":"u-1","emailAddress":"x@y"}}"#,
        )
        .unwrap();
        assert_eq!(account_id(&path).as_deref(), Some("u-1"));
        assert_eq!(
            live_account(".credentials.json", &path).as_deref(),
            Some("u-1")
        );
        assert_eq!(
            live_account(ENV_TOKEN, &path),
            None,
            "the override is not the file's login"
        );
        std::fs::write(
            &path,
            r#"{"oauthAccount":{"accountUuid":"u-1","organizationUuid":"o-team"}}"#,
        )
        .unwrap();
        assert_eq!(
            live_account(".credentials.json", &path).as_deref(),
            Some("u-1__o-team"),
            "one account on two organizations is two logins"
        );
        std::fs::write(&path, r#"{"numStartups":3}"#).unwrap();
        assert_eq!(account_id(&path), None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A premium seat's token carries the organization's `default_raven`, and
    /// its profile `team_tier_1` beside a user tier of `default_claude_max_5x`;
    /// a standard seat's profile says `team_standard` with no user tier.
    #[test]
    fn a_stored_credential_weighs_by_its_profile_then_its_token() {
        let team = r#"{"claudeAiOauth":{"accessToken":"a","subscriptionType":"team","rateLimitTier":"default_raven"}}"#;
        assert_eq!(
            stored_weight(team, Some("team_tier_1"), Some("default_claude_max_5x")),
            Some(6.25),
            "a premium seat its seat tier does not name"
        );
        assert_eq!(stored_weight(team, Some("team_standard"), None), Some(1.25));
        assert_eq!(
            stored_weight(team, Some("team_standard"), Some("default_raven")),
            Some(1.25)
        );
        assert_eq!(stored_weight(team, Some("team_premium"), None), Some(6.25));
        let remuda_signed = r#"{"claudeAiOauth":{"accessToken":"a","subscriptionType":"team","rateLimitTier":"default_claude_max_5x"}}"#;
        assert_eq!(
            stored_weight(remuda_signed, Some("team_standard"), None),
            Some(6.25),
            "a tier naming a multiplier outranks the seat tier, as in remuda"
        );
        let unlabelled =
            r#"{"claudeAiOauth":{"accessToken":"a","rateLimitTier":"default_claude_max_20x"}}"#;
        assert_eq!(stored_weight(unlabelled, None, None), Some(10.0));
        assert_eq!(
            stored_weight(team, Some("team_tier_1"), None),
            Some(1.25),
            "a seat tier that names no weight leaves the token's"
        );
        assert_eq!(stored_weight(team, None, None), Some(1.25));
        assert_eq!(
            stored_weight(team, Some("enterprise_seat"), None),
            Some(1.25)
        );
        assert_eq!(
            stored_weight("not json", Some("team_premium"), None),
            Some(6.25)
        );
        assert_eq!(stored_weight("not json", None, None), None);

        let max = r#"{"claudeAiOauth":{"accessToken":"a","subscriptionType":"max","rateLimitTier":"default_claude_max_20x"}}"#;
        assert_eq!(
            stored_weight(max, Some("team_tier_1"), Some("default_claude_max_5x")),
            Some(10.0),
            "a seat for a login that has left its Team plan"
        );
        assert_eq!(stored_weight(max, Some("team_premium"), None), Some(10.0));
    }

    #[test]
    fn the_live_seat_is_the_one_claude_json_records_for_its_own_login() {
        let dir = std::env::temp_dir().join(format!("tg-claude-seat-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(".claude.json");
        std::fs::write(
            &path,
            r#"{"oauthAccount":{"accountUuid":"u-1","seatTier":"team_tier_1","organizationRateLimitTier":"default_raven","userRateLimitTier":"default_claude_max_5x"}}"#,
        )
        .unwrap();
        assert_eq!(
            live_profile_field(".credentials.json", &path, "userRateLimitTier").as_deref(),
            Some("default_claude_max_5x")
        );
        assert_eq!(
            live_profile_field(ENV_TOKEN, &path, "seatTier"),
            None,
            "the override is not the file's login"
        );
        assert_eq!(
            live_weight(Some(1.25), Some("team"), None, ".credentials.json", &path),
            Some(6.25),
            "a premium seat its seat tier does not name"
        );
        assert_eq!(
            live_weight(Some(1.25), None, None, ".credentials.json", &path),
            Some(6.25)
        );
        assert_eq!(
            live_weight(Some(1.25), Some("team"), None, ENV_TOKEN, &path),
            Some(1.25)
        );
        assert_eq!(
            live_weight(Some(20.0), Some("max"), None, ".credentials.json", &path),
            Some(20.0),
            "a seat .claude.json still names after the login left Team"
        );

        std::fs::write(
            &path,
            r#"{"oauthAccount":{"accountUuid":"u-2","seatTier":"team_premium"}}"#,
        )
        .unwrap();
        assert_eq!(
            live_weight(Some(1.25), Some("team"), None, ".credentials.json", &path),
            Some(6.25)
        );
        std::fs::write(
            &path,
            r#"{"oauthAccount":{"accountUuid":"u-3","seatTier":"team_standard"}}"#,
        )
        .unwrap();
        assert_eq!(
            live_weight(Some(1.25), Some("team"), None, ".credentials.json", &path),
            Some(1.25)
        );
        std::fs::write(&path, r#"{"oauthAccount":{"seatTier":null}}"#).unwrap();
        assert_eq!(
            live_profile_field(".credentials.json", &path, "seatTier"),
            None
        );
        assert_eq!(
            live_weight(Some(20.0), None, None, ".credentials.json", &path),
            Some(20.0)
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// serde quotes what it rejected, and a credential file holding a bare
    /// token string would carry the token into errors[], --json and --doctor.
    #[test]
    fn a_malformed_credential_never_quotes_itself() {
        let err = check_stored(r#""sk-ant-oat01-secret""#, Utc::now()).unwrap_err();
        assert!(!format!("{err:#}").contains("secret"), "{err:#}");
    }
}
