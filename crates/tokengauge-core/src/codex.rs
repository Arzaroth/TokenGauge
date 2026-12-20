//! Native Codex OAuth usage fetcher.
//!
//! Unlike Claude, Codex refreshes its own token and writes it back to
//! `$CODEX_HOME/auth.json`. The refresh token rotates, so two processes
//! refreshing at once would revoke one and log the user out - hence the
//! cross-process `try_lock` + double-check before refreshing.

mod rejection;
#[cfg(test)]
mod rejection_tests;

use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context, Result, anyhow};
use chrono::{DateTime, Duration as ChronoDuration, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::credentials::{LiveLogin, LoginTokens};
use crate::provider::{check_status, epoch_to_rfc3339, json_int, json_num, jwt_claims, trimmed};
use crate::{
    BankedResets, CredentialState, CreditUnit, Credits, ExtraRateWindow, ProviderPayload,
    UsageSnapshot, UsageWindow, http_client, pct_u8, slug,
};

const CLIENT_ID: &str = "app_EMoamEEZ73f0CkXaXp7hrann";

struct Endpoints<'a> {
    refresh: &'a str,
    usage: &'a str,
    whoami: &'a str,
}

const ENDPOINTS: Endpoints<'_> = Endpoints {
    refresh: "https://auth.openai.com/oauth/token",
    usage: "https://chatgpt.com/backend-api/wham/usage",
    whoami: "https://auth.openai.com/api/accounts/v1/user-auth-credential/whoami",
};
const REFRESH_AFTER: ChronoDuration = ChronoDuration::days(8);
/// How long a token has to stay valid for the current fetch to rely on it.
const EXPIRY_MARGIN: ChronoDuration = ChronoDuration::minutes(5);

// ---------------------------------------------------------------------------
// Credentials + refresh + write-back
// ---------------------------------------------------------------------------

#[derive(Deserialize)]
struct AuthFile {
    #[serde(rename = "OPENAI_API_KEY")]
    api_key: Option<String>,
    /// A personal access token, written by `codex login --with-pat` and by the
    /// managed-workspace flows. It never rotates, so none of the refresh
    /// machinery below applies to it.
    #[serde(default, alias = "personalAccessToken")]
    personal_access_token: Option<String>,
    tokens: Option<Tokens>,
    last_refresh: Option<String>,
}

/// What the fetch ended up authenticating with. `source` reaches the snapshot,
/// so a frontend can say which of the three shapes answered.
struct Credential {
    tokens: Tokens,
    source: &'static str,
    /// A PAT's plan, from whoami. `wham/usage`'s own `plan_type` wins when it
    /// reports one.
    plan_hint: Option<String>,
}

#[derive(Deserialize, Serialize, Clone, Debug)]
struct Tokens {
    #[serde(alias = "accessToken")]
    access_token: String,
    #[serde(
        alias = "refreshToken",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    refresh_token: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    id_token: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    account_id: Option<String>,
}

fn codex_home() -> PathBuf {
    match std::env::var("CODEX_HOME") {
        Ok(s) if !s.trim().is_empty() => PathBuf::from(s.trim()),
        _ => dirs::home_dir().unwrap_or_default().join(".codex"),
    }
}

pub(crate) fn auth_path() -> PathBuf {
    codex_home().join("auth.json")
}

fn read_auth(path: &Path) -> Result<AuthFile> {
    let data =
        std::fs::read_to_string(path).map_err(|_| anyhow!("Codex not logged in - run `codex`"))?;
    serde_json::from_str(&data).map_err(|_| anyhow!("auth.json was invalid"))
}

/// When a JWT access token says it dies. `None` for an opaque or malformed
/// token, which is the signal to fall back to the age rule rather than to
/// treat the credential as bad.
fn jwt_expiry(token: &str) -> Option<DateTime<Utc>> {
    DateTime::from_timestamp(
        inferfolio::credentials::expiry_seconds(&jwt_claims(token)?)?,
        0,
    )
}

/// Codex writes no expiry field of its own, so the access token is the only
/// thing that knows when it dies. Its `exp` claim decides, and `last_refresh`
/// age is the fallback for a token that carries no claim (the JWT lives 10
/// days, so the 8-day rule keeps a 2-day margin).
///
/// Reading the claim is what keeps a valid session valid. On age alone, a
/// token refreshed once and then left alone for nine days is refreshed alone -
/// and a refresh spends a rotating refresh token that the server can reject,
/// which turns a credential that still works into "run `codex`".
fn needs_refresh(last_refresh: Option<&str>, access_token: &str, now: DateTime<Utc>) -> bool {
    if let Some(expires_at) = jwt_expiry(access_token) {
        // A token that dies mid-request is as good as dead.
        return now + EXPIRY_MARGIN >= expires_at;
    }
    match last_refresh.and_then(|s| DateTime::parse_from_rfc3339(s).ok()) {
        Some(ts) => now.signed_duration_since(ts.with_timezone(&Utc)) > REFRESH_AFTER,
        None => true,
    }
}

fn refresh(
    url: &str,
    client: &reqwest::blocking::Client,
    tokens: &Tokens,
    refresh_token: &str,
) -> Result<Tokens> {
    let body = json!({
        "client_id": CLIENT_ID,
        "grant_type": "refresh_token",
        "refresh_token": refresh_token,
        "scope": "openid profile email",
    });
    let resp = client
        .post(url)
        .json(&body)
        .send()
        .context("Codex token refresh failed")?;
    let status = resp.status();
    if !status.is_success() {
        // Check status before decoding: an error body may be HTML/text, and the
        // specific code (invalid_grant / refresh_token_expired / reused /
        // invalidated) all mean the same thing to us anyway: re-auth.
        return Err(anyhow!("Codex token refresh failed - run `codex`"));
    }
    let val: Value = resp.json().context("Codex refresh response was invalid")?;
    map_refresh_response(&val, tokens)
}

/// Map a (successful) refresh response onto new tokens, carrying old values
/// forward when a field is missing or empty. Split out from `refresh` so the
/// token-validation rules are unit-testable without a live HTTP call.
fn map_refresh_response(val: &Value, old: &Tokens) -> Result<Tokens> {
    let pick = |key: &str, prev: &Option<String>| -> Option<String> {
        val.get(key)
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty()) // an empty rotated token would brick the next refresh
            .map(str::to_string)
            .or_else(|| prev.clone())
    };
    Ok(Tokens {
        // A 200 without a fresh access_token must not silently reuse the old one
        // and advance last_refresh (which would block refresh for 8 more days).
        access_token: val
            .get("access_token")
            .and_then(Value::as_str)
            .filter(|t| !t.is_empty())
            .map(str::to_string)
            .ok_or_else(|| anyhow!("Codex refresh response omitted access_token"))?,
        refresh_token: pick("refresh_token", &old.refresh_token),
        id_token: pick("id_token", &old.id_token),
        account_id: old.account_id.clone(),
    })
}

/// Write refreshed tokens back, preserving unknown fields, via an atomic
/// `create_new` + `rename` at mode 0600.
///
/// `root` is the JSON object read from `auth.json` **before** the network
/// refresh, so the only work left after the (irreversible) token rotation is a
/// serialize + write - there is no post-refresh reread that could fail and lose
/// the rotated token. If the final `rename` fails, the staged 0600 temp file is
/// deliberately kept: it holds the new token for recovery.
fn write_auth(path: &Path, mut root: Value, tokens: &Tokens, now: DateTime<Utc>) -> Result<()> {
    if !root.is_object() {
        return Err(anyhow!("auth.json is not a JSON object"));
    }
    // Merge the known token fields into any existing `tokens` object so opaque
    // keys codex may store there survive the rewrite.
    let new_tokens = serde_json::to_value(tokens)?;
    match root.get_mut("tokens").and_then(Value::as_object_mut) {
        Some(existing) => {
            if let Some(obj) = new_tokens.as_object() {
                for (k, v) in obj {
                    existing.insert(k.clone(), v.clone());
                }
            }
        }
        None => root["tokens"] = new_tokens,
    }
    root["last_refresh"] = json!(now.to_rfc3339());

    let buf = serde_json::to_string_pretty(&root)? + "\n";
    let tmp = path.with_file_name(format!("auth.json.tmp.{}", std::process::id()));

    let mut opts = OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    // Stage the full new file first. `create_new` means an existing temp is a
    // kept recovery copy from a prior rename failure - do not clobber it.
    let mut f = match opts.open(&tmp) {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
            return Err(anyhow!(
                "a recovery temp already exists at {}; move it aside before retrying",
                tmp.display()
            ));
        }
        Err(e) => return Err(anyhow::Error::from(e).context("failed to stage auth.json")),
    };
    // We own the temp now; clean it up only if writing it fails.
    if let Err(e) = f
        .write_all(buf.as_bytes())
        .and_then(|_| f.sync_all())
        .context("failed to write auth.json")
    {
        drop(f);
        let _ = std::fs::remove_file(&tmp);
        return Err(e);
    }
    drop(f);
    // Commit. If the rename fails, keep the staged copy (it holds the new token)
    // and point at it so the rotation isn't silently lost.
    std::fs::rename(&tmp, path).map_err(|e| {
        anyhow::Error::from(e).context(format!(
            "failed to replace auth.json; rotated token staged at {}",
            tmp.display()
        ))
    })?;
    // Best-effort: fsync the parent directory so the rename itself is durable
    // across a crash (the file's own fsync doesn't cover the directory entry).
    #[cfg(unix)]
    if let Some(parent) = path.parent()
        && let Ok(dir) = File::open(parent)
    {
        let _ = dir.sync_all();
    }
    Ok(())
}

fn api_key_tokens(key: String) -> Tokens {
    Tokens {
        access_token: key,
        refresh_token: None,
        id_token: None,
        account_id: None,
    }
}

#[derive(Deserialize, Default)]
struct Whoami {
    #[serde(default, alias = "chatgptAccountId")]
    chatgpt_account_id: Option<String>,
    #[serde(default, alias = "chatgptPlanType")]
    chatgpt_plan_type: Option<String>,
}

/// Resolve which account a personal access token speaks for. Best-effort:
/// `wham/usage` answers without the account header as well, and it is the call
/// whose 401 tells the user their token is no good.
fn whoami(url: &str, client: &reqwest::blocking::Client, token: &str) -> Option<Whoami> {
    let resp = client
        .get(url)
        .header("authorization", format!("Bearer {token}"))
        .header("accept", "application/json")
        .send()
        .ok()?;
    resp.status().is_success().then(|| resp.json().ok())?
}

/// `auth.json` with no OAuth tokens: a personal access token, else the API key.
/// A PAT is preferred because it is what `wham/usage` accepts; `OPENAI_API_KEY`
/// is a platform key that usually cannot read subscription usage at all, and is
/// only kept as the last resort it always was.
fn non_oauth_credential(url: &str, auth: AuthFile, timeout: Duration) -> Result<Credential> {
    pat_or_api_key(auth, |token| {
        http_client(timeout)
            .ok()
            .and_then(|client| whoami(url, &client, token))
            .unwrap_or_default()
    })
}

/// The credential rules on their own, with identity resolution injected so they
/// are testable without a network call.
fn pat_or_api_key(auth: AuthFile, resolve: impl FnOnce(&str) -> Whoami) -> Result<Credential> {
    if let Some(pat) = trimmed(auth.personal_access_token) {
        let who = resolve(&pat);
        return Ok(Credential {
            tokens: Tokens {
                access_token: pat,
                refresh_token: None,
                id_token: None,
                account_id: trimmed(who.chatgpt_account_id),
            },
            source: "pat",
            plan_hint: trimmed(who.chatgpt_plan_type),
        });
    }
    trimmed(auth.api_key)
        .map(|key| Credential {
            tokens: api_key_tokens(key),
            source: "api-key",
            plan_hint: None,
        })
        .ok_or_else(|| anyhow!("Codex not logged in - run `codex`"))
}

/// The token's own plan claim stands in when the usage answer names none.
fn oauth(tokens: Tokens) -> Credential {
    Credential {
        plan_hint: plan_of(&tokens),
        tokens,
        source: "oauth",
    }
}

/// Read the current token, refreshing (behind a cross-process lock) when the
/// 8-day age threshold is crossed.
fn ensure_access_token(
    path: &Path,
    timeout: Duration,
    endpoints: &Endpoints<'_>,
    clock: &dyn Fn() -> DateTime<Utc>,
) -> Result<Credential> {
    let mut auth = read_auth(path)?;

    // Prefer OAuth tokens: they carry account_id and the auth shape wham/usage
    // expects. Only fall back to a PAT or OPENAI_API_KEY when there are none.
    let Some(tokens) = auth.tokens.take() else {
        return non_oauth_credential(endpoints.whoami, auth, timeout);
    };
    if !needs_refresh(auth.last_refresh.as_deref(), &tokens.access_token, clock()) {
        return Ok(oauth(tokens));
    }

    // ponytail: try_lock, not lock. The loser of the race serves the token it
    // already holds rather than waiting on the winner. Now that the `exp`
    // claim decides rather than the 8-day age rule, the margin behind that is
    // minutes rather than days, so the loser can serve a token already past
    // it - which costs one failed fetch, where blocking would cost every
    // frontend the refresh's latency. std releases the lock on process death,
    // so no TTL is needed.
    let lock = File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(path.with_file_name("auth.json.lock"))
        .context("failed to open codex refresh lock")?;
    match lock.try_lock() {
        Ok(()) => {}
        // Contention only: someone else is refreshing; ours is still valid.
        Err(std::fs::TryLockError::WouldBlock) => return Ok(oauth(tokens)),
        // A real lock I/O error must surface, not silently serve the old token.
        Err(std::fs::TryLockError::Error(e)) => {
            return Err(anyhow::Error::from(e).context("failed to lock auth.json"));
        }
    }

    // Double-check against the file now that we hold the lock, capturing the raw
    // JSON so the write-back merge base is fixed *before* the network refresh.
    let raw =
        std::fs::read_to_string(path).map_err(|_| anyhow!("Codex not logged in - run `codex`"))?;
    let mut fresh: AuthFile =
        serde_json::from_str(&raw).map_err(|_| anyhow!("auth.json was invalid"))?;
    let Some(fresh_tokens) = fresh.tokens.take() else {
        return non_oauth_credential(endpoints.whoami, fresh, timeout);
    };
    if !needs_refresh(
        fresh.last_refresh.as_deref(),
        &fresh_tokens.access_token,
        clock(),
    ) {
        return Ok(oauth(fresh_tokens)); // the winner already refreshed
    }
    let Some(refresh_token) = fresh_tokens.refresh_token.clone().filter(|t| !t.is_empty()) else {
        return Ok(oauth(fresh_tokens)); // nothing to refresh with
    };
    let root: Value = serde_json::from_str(&raw).map_err(|_| anyhow!("auth.json was invalid"))?;

    let client = http_client(timeout)?;
    let new = match refresh(endpoints.refresh, &client, &fresh_tokens, &refresh_token) {
        Ok(new) => new,
        Err(_) if still_alive(&fresh_tokens.access_token, clock()) => {
            return Ok(oauth(fresh_tokens));
        }
        Err(e) => return Err(e),
    };
    write_auth(path, root, &new, clock())?;
    Ok(oauth(new))
}

/// A refresh runs inside a margin before the token dies, so one that fails
/// leaves a token still worth sending. Its `exp` says until when; an opaque
/// one is left for the server to judge.
fn still_alive(access_token: &str, now: DateTime<Utc>) -> bool {
    jwt_expiry(access_token).is_none_or(|exp| now < exp)
}

// ---------------------------------------------------------------------------
// The credential store
// ---------------------------------------------------------------------------

/// The JWT claim namespace OpenAI puts its account claims under.
const AUTH_CLAIMS: &str = "https://api.openai.com/auth";

/// One person in one ChatGPT workspace, the identity remuda files a Codex
/// credential under. `tokens.account_id` is not it: that names only the
/// workspace, which every seat of a Team plan shares.
fn seat_of(access_token: &str, id_token: Option<&str>) -> Option<String> {
    let claim = |claims: &Value, key: &str| {
        claims
            .get(AUTH_CLAIMS)?
            .get(key)?
            .as_str()
            .filter(|v| !v.is_empty())
            .map(str::to_string)
    };
    jwt_claims(access_token)
        .and_then(|c| claim(&c, "chatgpt_account_user_id"))
        .or_else(|| {
            let c = jwt_claims(id_token?)?;
            let user = claim(&c, "chatgpt_user_id").or_else(|| claim(&c, "user_id"))?;
            Some(format!("{user}__{}", claim(&c, "chatgpt_account_id")?))
        })
}

/// The plan a token was issued for, from the same claims, so a stored
/// credential that is not asked still says what it is.
fn plan_of(tokens: &Tokens) -> Option<String> {
    let plan = |token: &str| {
        jwt_claims(token)?
            .get(AUTH_CLAIMS)?
            .get("chatgpt_plan_type")?
            .as_str()
            .filter(|v| !v.is_empty())
            .map(str::to_string)
    };
    plan(&tokens.access_token).or_else(|| plan(tokens.id_token.as_deref()?))
}

fn oauth_tokens(tokens: &Tokens) -> LoginTokens {
    let present = |t: &str| (!t.is_empty()).then(|| t.to_string());
    LoginTokens {
        access: present(&tokens.access_token),
        refresh: tokens.refresh_token.as_deref().and_then(present),
    }
}

/// The login Codex is signed into, for finding it in the credential store.
///
/// Only an OAuth sign-in has an identity. A personal access token resolves
/// through `whoami` to the workspace, not the seat, and matching that against
/// seats would mark every seat in the workspace active.
pub(crate) fn live_login() -> LiveLogin {
    let Ok(auth) = read_auth(&auth_path()) else {
        return LiveLogin::default();
    };
    match auth.tokens {
        Some(tokens) => LiveLogin {
            account: seat_of(&tokens.access_token, tokens.id_token.as_deref()),
            tokens: oauth_tokens(&tokens),
        },
        None => LiveLogin {
            tokens: LoginTokens {
                access: trimmed(auth.personal_access_token).or_else(|| trimmed(auth.api_key)),
                refresh: None,
            },
            account: None,
        },
    }
}

pub(crate) fn stored_tokens(text: &str) -> LoginTokens {
    serde_json::from_str::<AuthFile>(text)
        .ok()
        .and_then(|auth| auth.tokens)
        .map(|tokens| oauth_tokens(&tokens))
        .unwrap_or_default()
}

/// Why a stored credential is not worth a request, if it is not.
///
/// Expiry is the access token's own `exp` claim. The stored copy is never
/// refreshed here: its refresh token rotates on use, and it is the switcher's.
fn stored_state(tokens: &Tokens, now: DateTime<Utc>) -> Result<Option<CredentialState>> {
    if tokens.access_token.trim().is_empty() {
        return Err(anyhow!("the stored credential holds no token"));
    }
    if jwt_expiry(&tokens.access_token).is_some_and(|expires_at| expires_at <= now) {
        return Ok(Some(CredentialState::Expired));
    }
    Ok(None)
}

fn stored_oauth(text: &str) -> Result<Tokens> {
    // Never serde's message: it quotes the value it rejected.
    serde_json::from_str::<AuthFile>(text)
        .map_err(|_| anyhow!("the stored auth.json was invalid"))?
        .tokens
        .ok_or_else(|| anyhow!("the stored credential holds no OAuth tokens"))
}

pub(crate) fn check_stored(text: &str, now: DateTime<Utc>) -> Result<Option<CredentialState>> {
    stored_state(&stored_oauth(text)?, now)
}

/// Ask about a stored credential, or say why it was not asked.
pub(crate) fn fetch_stored(
    text: &str,
    timeout: Duration,
    now: DateTime<Utc>,
) -> Result<ProviderPayload> {
    fetch_stored_at(text, timeout, now, ENDPOINTS.usage)
}

fn fetch_stored_at(
    text: &str,
    timeout: Duration,
    now: DateTime<Utc>,
    usage_url: &str,
) -> Result<ProviderPayload> {
    let tokens = stored_oauth(text)?;
    match stored_state(&tokens, now)? {
        None => usage_for(
            usage_url,
            oauth(tokens),
            timeout,
            now,
            "remuda refreshes stored credentials (`remuda refresh`)",
            |_, _| {},
        ),
        Some(state) => {
            let plan = plan_of(&tokens);
            let mut payload = ProviderPayload::live(
                "codex",
                "store",
                UsageSnapshot {
                    login_method: plan.as_deref().map(plan_label),
                    ..UsageSnapshot::at(now)
                },
            );
            payload.credential.state = Some(state);
            payload.credential.plan_weight = plan_weight(plan.as_deref());
            Ok(payload)
        }
    }
}

// ---------------------------------------------------------------------------
// Wire response
// ---------------------------------------------------------------------------

#[derive(Deserialize)]
struct UsageResponse {
    plan_type: Option<String>,
    rate_limit: Option<RateLimit>,
    #[serde(default)]
    additional_rate_limits: Value,
    credits: Option<CreditsWire>,
    #[serde(default, deserialize_with = "reset_credits_or_none")]
    rate_limit_reset_credits: Option<ResetCreditsWire>,
    individual_limit: Option<IndividualLimit>,
    /// Team, enterprise and EDU workspaces report the administrator-defined
    /// monthly credit pool here instead of at the root.
    #[serde(default, alias = "spendControl")]
    spend_control: Option<SpendControl>,
}

#[derive(Deserialize)]
struct ResetCreditsWire {
    available_count: u32,
}

/// An extra on the response: a shape this does not know costs the marker,
/// never the limits beside it.
fn reset_credits_or_none<'de, D>(deserializer: D) -> Result<Option<ResetCreditsWire>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    Ok(serde_json::from_value(Value::deserialize(deserializer)?).ok())
}

#[derive(Deserialize)]
struct SpendControl {
    #[serde(default, alias = "individualLimit")]
    individual_limit: Option<IndividualLimit>,
}

#[derive(Deserialize)]
struct RateLimit {
    #[serde(default, deserialize_with = "lenient_win")]
    primary_window: Option<Win>,
    #[serde(default, deserialize_with = "lenient_win")]
    secondary_window: Option<Win>,
    individual_limit: Option<IndividualLimit>,
}

/// All three fields are required for a window to count; a window that is present
/// but has a malformed field is treated as absent (matches upstream) rather than
/// failing the whole response - see `lenient_win`.
#[derive(Deserialize, Clone, Copy, Debug, PartialEq)]
struct Win {
    used_percent: i64,
    reset_at: i64,
    limit_window_seconds: i64,
}

/// Deserialize an optional window, swallowing a malformed object into `None` so
/// one bad field doesn't fail the entire usage response.
fn lenient_win<'de, D>(d: D) -> std::result::Result<Option<Win>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let v = Option::<Value>::deserialize(d)?;
    Ok(v.filter(|v| !v.is_null())
        .and_then(|v| serde_json::from_value(v).ok()))
}

#[derive(Deserialize)]
struct CreditsWire {
    balance: Option<Value>,
}

#[derive(Deserialize)]
struct IndividualLimit {
    limit: Option<Value>,
    used: Option<Value>,
    #[serde(alias = "remainingPercent")]
    remaining_percent: Option<Value>,
    #[serde(alias = "resetsAt")]
    resets_at: Option<Value>,
}

#[derive(Deserialize)]
struct AddLimit {
    limit_name: Option<String>,
    metered_feature: Option<String>,
    rate_limit: Option<AddRateLimit>,
}

#[derive(Deserialize)]
struct AddRateLimit {
    #[serde(default, deserialize_with = "lenient_win")]
    primary_window: Option<Win>,
    #[serde(default, deserialize_with = "lenient_win")]
    secondary_window: Option<Win>,
}

// ---------------------------------------------------------------------------
// Pure mapping
// ---------------------------------------------------------------------------

#[derive(PartialEq)]
enum Role {
    Session,
    Weekly,
    Monthly,
    Unknown,
}

/// Classify a window by its duration. Anything from four weeks up is monthly:
/// a 30-day window in the primary slot is not the 5-hour session gauge, and
/// labelling it "Session" made a month of headroom read as an exhausted day.
const MONTHLY_MIN_MINUTES: i64 = 40320;

fn role(w: &Win) -> Role {
    match w.limit_window_seconds / 60 {
        300 => Role::Session,
        10080 => Role::Weekly,
        m if m >= MONTHLY_MIN_MINUTES => Role::Monthly,
        _ => Role::Unknown,
    }
}

/// Pull monthly windows out of the two rate-limit slots. They keep their own
/// labelled row instead of taking the Session or Weekly one.
fn split_monthly(
    primary: Option<Win>,
    secondary: Option<Win>,
) -> (Vec<Win>, Option<Win>, Option<Win>) {
    let mut monthly = Vec::new();
    let mut keep = |w: Option<Win>| -> Option<Win> {
        match w {
            Some(w) if role(&w) == Role::Monthly => {
                monthly.push(w);
                None
            }
            other => other,
        }
    };
    let primary = keep(primary);
    let secondary = keep(secondary);
    (monthly, primary, secondary)
}

/// Assign windows to (primary, secondary) slots by their duration. A weekly
/// window in the primary slot is swapped down; a lone weekly window moves to
/// secondary.
fn normalize(primary: Option<Win>, secondary: Option<Win>) -> (Option<Win>, Option<Win>) {
    match (primary, secondary) {
        (Some(p), Some(s)) => {
            if role(&p) == Role::Weekly && matches!(role(&s), Role::Session | Role::Unknown) {
                (Some(s), Some(p))
            } else {
                (Some(p), Some(s))
            }
        }
        (Some(w), None) | (None, Some(w)) => {
            if role(&w) == Role::Weekly {
                (None, Some(w))
            } else {
                (Some(w), None)
            }
        }
        (None, None) => (None, None),
    }
}

/// Full-precision window, `resets_at` unconditional (matches upstream).
fn win_to_usage(w: Win) -> UsageWindow {
    UsageWindow {
        used_percent: Some(pct_u8(w.used_percent as f64)),
        reset_description: None,
        resets_at: epoch_to_rfc3339(w.reset_at as f64),
        window_minutes: Some((w.limit_window_seconds / 60).max(0) as u32),
        burn: None,
        opened_at: None,
    }
}

/// Named extra window, with `resets_at`/`window_minutes` guarded to positive.
fn add_usage(w: Win) -> UsageWindow {
    UsageWindow {
        used_percent: Some(pct_u8(w.used_percent as f64)),
        reset_description: None,
        resets_at: (w.reset_at > 0)
            .then(|| epoch_to_rfc3339(w.reset_at as f64))
            .flatten(),
        window_minutes: (w.limit_window_seconds > 0)
            .then_some((w.limit_window_seconds / 60) as u32),
        burn: None,
        opened_at: None,
    }
}

fn individual_to_window(il: &IndividualLimit) -> Option<UsageWindow> {
    let limit = il.limit.as_ref().and_then(json_num).filter(|&l| l > 0.0)?;
    // Require an actual measurement (remaining_percent or used); don't fabricate
    // a live 0% from a limit alone, which would suppress the stale fallback. An
    // out-of-range remaining_percent is garbage - fall back to used/limit.
    let used_pct = match il
        .remaining_percent
        .as_ref()
        .and_then(json_num)
        .filter(|rp| (0.0..=100.0).contains(rp))
    {
        Some(rp) => 100.0 - rp,
        None => il
            .used
            .as_ref()
            .and_then(json_num)
            .map(|u| u / limit * 100.0)?,
    };
    let resets_at = il
        .resets_at
        .as_ref()
        .and_then(json_int)
        .filter(|&s| s > 0)
        .and_then(|s| epoch_to_rfc3339(s as f64));
    Some(UsageWindow {
        used_percent: Some(pct_u8(used_pct)),
        reset_description: None,
        resets_at,
        window_minutes: None,
        burn: None,
        opened_at: None,
    })
}

/// (id, title) for a Spark window: prefer the window's own duration, else fall
/// back to its position (primary=5-hour, secondary=weekly).
fn spark_kind(minutes: i64, positional_weekly: bool) -> (&'static str, &'static str) {
    if minutes > 0 && minutes <= 360 {
        ("codex-spark", "Codex Spark 5-hour")
    } else if minutes >= 8640 || positional_weekly {
        ("codex-spark-weekly", "Codex Spark Weekly")
    } else {
        ("codex-spark", "Codex Spark 5-hour")
    }
}

fn push_unique(out: &mut Vec<ExtraRateWindow>, id: String, title: String, w: Win) {
    if out.iter().any(|e| e.id.as_deref() == Some(id.as_str())) {
        return;
    }
    out.push(ExtraRateWindow {
        id: Some(id),
        title: Some(title),
        window: Some(add_usage(w)),
        placeholder: false,
    });
}

fn extra_windows(adds: &Value) -> Vec<ExtraRateWindow> {
    let Some(arr) = adds.as_array() else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for el in arr {
        // Lossy: a malformed element is dropped, siblings survive.
        let Ok(a) = serde_json::from_value::<AddLimit>(el.clone()) else {
            continue;
        };
        let name = a.limit_name.as_deref().or(a.metered_feature.as_deref());
        let is_spark = name
            .map(|n| n.to_lowercase().contains("spark"))
            .unwrap_or(false);
        let Some(rl) = a.rate_limit else { continue };

        if is_spark {
            if let Some(w) = rl.primary_window {
                let (id, title) = spark_kind(w.limit_window_seconds / 60, false);
                push_unique(&mut out, id.to_string(), title.to_string(), w);
            }
            if let Some(w) = rl.secondary_window {
                let (id, title) = spark_kind(w.limit_window_seconds / 60, true);
                push_unique(&mut out, id.to_string(), title.to_string(), w);
            }
        } else {
            let Some(w) = rl.primary_window.or(rl.secondary_window) else {
                continue;
            };
            let slug_source = a.metered_feature.as_deref().or(a.limit_name.as_deref());
            let Some(slug_source) = slug_source else {
                continue;
            };
            let id = format!("codex-{}", slug(slug_source));
            let title = a
                .limit_name
                .or(a.metered_feature)
                .unwrap_or_else(|| "Codex extra limit".to_string());
            push_unique(&mut out, id, title, w);
        }
    }
    out
}

fn to_payload(
    resp: UsageResponse,
    now: DateTime<Utc>,
    source: &str,
    plan_hint: Option<String>,
) -> Result<ProviderPayload> {
    let p_raw = resp.rate_limit.as_ref().and_then(|r| r.primary_window);
    let s_raw = resp.rate_limit.as_ref().and_then(|r| r.secondary_window);
    let (monthly, p_raw, s_raw) = split_monthly(p_raw, s_raw);
    let (np, ns) = normalize(p_raw, s_raw);
    let mut primary = np.map(win_to_usage);
    let secondary = ns.map(win_to_usage);

    // The spend cap: the top-level limit is preferred, then the nested one,
    // then the workspace-wide pool a team, EDU or enterprise account reports
    // under spend_control. With no rate-limit primary (enterprise/credit
    // plans) it is the primary; beside rate windows, as a Business seat has
    // both, it is a row of its own rather than lost.
    let spend_limit = resp
        .individual_limit
        .as_ref()
        .and_then(individual_to_window)
        .or_else(|| {
            resp.rate_limit
                .as_ref()
                .and_then(|r| r.individual_limit.as_ref())
                .and_then(individual_to_window)
        })
        .or_else(|| {
            resp.spend_control
                .as_ref()
                .and_then(|s| s.individual_limit.as_ref())
                .and_then(individual_to_window)
        });
    let spend_row = match primary {
        None => {
            primary = spend_limit;
            None
        }
        Some(_) => spend_limit.map(|window| ExtraRateWindow {
            id: Some("codex-spend-limit".to_string()),
            title: Some("Spend limit".to_string()),
            window: Some(window),
            placeholder: false,
        }),
    };

    let credits = resp
        .credits
        .as_ref()
        .and_then(|c| c.balance.as_ref())
        .and_then(json_num)
        .map(|b| Credits {
            remaining: Some(b),
            // Codex sells a plain balance with no cap in front of it.
            limit: None,
            unit: CreditUnit::Credits,
        });

    let mut extra_rate_windows: Vec<ExtraRateWindow> = spend_row.into_iter().collect();
    for w in monthly {
        push_unique(
            &mut extra_rate_windows,
            "codex-monthly".to_string(),
            "Monthly".to_string(),
            w,
        );
    }
    for extra in extra_windows(&resp.additional_rate_limits) {
        if extra_rate_windows
            .iter()
            .any(|e: &ExtraRateWindow| e.id == extra.id)
        {
            continue;
        }
        extra_rate_windows.push(extra);
    }

    if primary.is_none()
        && secondary.is_none()
        && credits.is_none()
        && extra_rate_windows.is_empty()
    {
        return Err(anyhow!("Codex returned no usage windows"));
    }

    let banked_resets = resp
        .rate_limit_reset_credits
        .filter(|credits| credits.available_count > 0)
        .map(|credits| BankedResets {
            available: credits.available_count,
            expires_at: None,
            kinds: Vec::new(),
            client_too_old: false,
        });
    let plan = trimmed(resp.plan_type).or(plan_hint);
    let weight = plan_weight(plan.as_deref());
    let mut payload = ProviderPayload::live(
        "codex",
        source,
        UsageSnapshot {
            primary,
            secondary,
            login_method: plan.as_deref().map(plan_label),
            extra_rate_windows,
            banked_resets,
            ..UsageSnapshot::at(now)
        },
    );
    payload.credits = credits;
    payload.credential.plan_weight = weight;
    Ok(payload)
}

/// What a `plan_type` is sold as, by the names Codex itself shows: the wire
/// keeps the identifiers it had before Pro was split in three, so `pro` is a
/// Pro 200 and `business` an Enterprise workspace. A plan not listed reads as
/// the wire sent it.
fn plan_label(plan_type: &str) -> String {
    let name = match plan_type.to_ascii_lowercase().as_str() {
        "free" => "Free",
        "go" => "Go",
        "plus" => "Plus",
        "prolite" => "Pro 100",
        "pro" => "Pro 200",
        "promax" => "Pro 500",
        "team" | "self_serve_business_usage_based" => "Business",
        "self_serve_business_prolite" => "Business Premium",
        "business"
        | "ent26"
        | "enterprise"
        | "enterprise_cbp_automation"
        | "enterprise_cbp_usage_based" => "Enterprise",
        "edu" | "education" => "Edu",
        "edu_plus" => "Edu Plus",
        "edu_pro" => "Edu Pro",
        _ => return plan_type.to_string(),
    };
    format!("ChatGPT {name}")
}

/// A plan's nominal multiplier against Plus, as `inferfolio::catalog` has it
/// for the `plan_type` the wire sends.
///
/// `None` for a plan the catalog does not weigh - free, Go, a usage-based
/// Business seat, Enterprise (which the wire calls `business`), EDU, a plan
/// not seen before. Guessing 1x would understate a large plan without saying
/// so.
fn plan_weight(plan_type: Option<&str>) -> Option<f64> {
    inferfolio::catalog::weight("codex", &plan_type?.to_ascii_lowercase())
}

// ---------------------------------------------------------------------------
// Network
// ---------------------------------------------------------------------------

pub(crate) fn fetch(timeout: Duration, cache_file: Option<&Path>) -> Result<Vec<ProviderPayload>> {
    fetch_live(&auth_path(), cache_file, timeout, &ENDPOINTS, &Utc::now)
}

fn fetch_live(
    path: &Path,
    cache_file: Option<&Path>,
    timeout: Duration,
    endpoints: &Endpoints<'_>,
    clock: &dyn Fn() -> DateTime<Utc>,
) -> Result<Vec<ProviderPayload>> {
    let now = clock();
    let observation = cache_file.and_then(|cache| rejection::Observation::begin(cache, path));
    let cred = ensure_access_token(path, timeout, endpoints, clock).inspect_err(|_| {
        if let Some(obs) = &observation {
            obs.clear();
        }
    })?;
    Ok(vec![usage_for(
        endpoints.usage,
        cred,
        timeout,
        now,
        "run `codex` to log in",
        |cred, status| {
            if let Some(obs) = observation {
                obs.finish(cred, status, clock().timestamp_millis());
            }
        },
    )?])
}

/// One usage request with one credential's token.
fn usage_for(
    url: &str,
    cred: Credential,
    timeout: Duration,
    now: DateTime<Utc>,
    unauthorized_hint: &str,
    observe: impl FnOnce(&Credential, Option<reqwest::StatusCode>),
) -> Result<ProviderPayload> {
    let response = request_usage(url, timeout, &cred.tokens);
    let status = response
        .as_ref()
        .ok()
        .filter(|resp| resp.url().as_str() == url)
        .map(reqwest::blocking::Response::status);
    observe(&cred, status);
    let resp = response?;
    check_status(resp.status(), "Codex", unauthorized_hint)?;

    let body: UsageResponse = resp.json().context("Codex usage JSON was invalid")?;
    to_payload(body, now, cred.source, cred.plan_hint)
}

fn request_usage(
    url: &str,
    timeout: Duration,
    tokens: &Tokens,
) -> Result<reqwest::blocking::Response> {
    let client = http_client(timeout)?;
    let mut req = client
        .get(url)
        .header("authorization", format!("Bearer {}", tokens.access_token))
        .header("user-agent", "TokenGauge")
        .header("accept", "application/json");
    if let Some(account) = tokens.account_id.as_deref().filter(|a| !a.is_empty()) {
        req = req.header("chatgpt-account-id", account);
    }
    req.send().context("Codex usage request failed")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn win(pct: i64, secs: i64) -> Win {
        Win {
            used_percent: pct,
            reset_at: 1_800_000_000,
            limit_window_seconds: secs,
        }
    }

    #[test]
    fn normalize_truth_table() {
        let session = win(1, 300 * 60);
        let weekly = win(2, 10080 * 60);
        let unknown = win(3, 60 * 60); // a duration with no semantic slot

        // A lone window of unknown duration stays primary.
        assert_eq!(normalize(Some(unknown), None), (Some(unknown), None));
        // (weekly, session) swaps.
        assert_eq!(
            normalize(Some(weekly), Some(session)),
            (Some(session), Some(weekly))
        );
        // (weekly, unknown) swaps.
        assert_eq!(
            normalize(Some(weekly), Some(unknown)),
            (Some(unknown), Some(weekly))
        );
        // Lone weekly moves to secondary.
        assert_eq!(normalize(Some(weekly), None), (None, Some(weekly)));
        // Lone session stays primary.
        assert_eq!(normalize(Some(session), None), (Some(session), None));
        // Correctly ordered pair is untouched.
        assert_eq!(
            normalize(Some(session), Some(weekly)),
            (Some(session), Some(weekly))
        );
    }

    fn old_tokens() -> Tokens {
        Tokens {
            access_token: "old-access".into(),
            refresh_token: Some("old-refresh".into()),
            id_token: Some("old-id".into()),
            account_id: Some("acc".into()),
        }
    }

    #[test]
    fn map_refresh_response_validates_tokens() {
        let old = old_tokens();

        // Full rotation: new values win.
        let t = map_refresh_response(
            &json!({"access_token":"a2","refresh_token":"r2","id_token":"i2"}),
            &old,
        )
        .unwrap();
        assert_eq!(t.access_token, "a2");
        assert_eq!(t.refresh_token.as_deref(), Some("r2"));
        assert_eq!(t.id_token.as_deref(), Some("i2"));
        assert_eq!(t.account_id.as_deref(), Some("acc")); // always carried over

        // Missing access_token -> error (must not reuse the old one).
        assert!(map_refresh_response(&json!({"refresh_token":"r2"}), &old).is_err());
        // Empty access_token -> error.
        assert!(map_refresh_response(&json!({"access_token":""}), &old).is_err());

        // Missing/empty refresh_token -> keep the old rotating token.
        let t = map_refresh_response(&json!({"access_token":"a2"}), &old).unwrap();
        assert_eq!(t.refresh_token.as_deref(), Some("old-refresh"));
        let t =
            map_refresh_response(&json!({"access_token":"a2","refresh_token":""}), &old).unwrap();
        assert_eq!(t.refresh_token.as_deref(), Some("old-refresh"));
    }

    /// ai-usagebar #656: a refused refresh inside the margin keeps the token
    /// that still works rather than turning it into "run `codex`".
    #[test]
    fn a_failed_refresh_keeps_a_token_that_still_works() {
        let now = Utc::now();
        let token = |exp: i64| crate::provider::fake_jwt(&format!(r#"{{"exp":{exp}}}"#));
        assert!(still_alive(&token(now.timestamp() + 120), now));
        assert!(!still_alive(&token(now.timestamp() - 1), now));
        assert!(still_alive("opaque", now));
    }

    #[test]
    fn needs_refresh_by_age() {
        // An opaque token carries no claim, so the age rule decides.
        let now = Utc::now();
        let ago = |d: i64| (now - ChronoDuration::days(d)).to_rfc3339();
        assert!(!needs_refresh(Some(&ago(7)), "opaque", now));
        assert!(!needs_refresh(Some(&ago(8)), "opaque", now)); // exactly 8d, not yet over
        assert!(needs_refresh(Some(&ago(9)), "opaque", now));
        assert!(needs_refresh(None, "opaque", now));
        assert!(needs_refresh(Some("not-a-date"), "opaque", now));
    }

    /// A JWT carrying `exp`, the shape Codex writes into `auth.json`.
    fn jwt(exp: i64) -> String {
        jwt_with(&format!(r#"{{"exp":{exp}}}"#))
    }

    fn jwt_with(claims: &str) -> String {
        crate::provider::fake_jwt(claims)
    }

    #[test]
    fn a_live_access_token_outlives_the_age_rule() {
        let now = Utc::now();
        let ago = |d: i64| (now - ChronoDuration::days(d)).to_rfc3339();
        let live = jwt((now + ChronoDuration::days(2)).timestamp());

        // The bug: a session refreshed nine days ago whose token is still
        // good. Refreshing it spends a rotating refresh token for nothing, and
        // a rejected one reads as "not logged in".
        assert!(!needs_refresh(Some(&ago(9)), &live, now));
        assert!(!needs_refresh(None, &live, now));

        // An expired claim refreshes however recent the last refresh was, and
        // so does one that dies inside the margin.
        let dead = jwt((now - ChronoDuration::hours(1)).timestamp());
        let dying = jwt((now + ChronoDuration::minutes(1)).timestamp());
        assert!(needs_refresh(Some(&ago(1)), &dead, now));
        assert!(needs_refresh(Some(&ago(1)), &dying, now));

        // A malformed payload is not a claim: the age rule decides, rather
        // than the credential reading as bad.
        assert!(!needs_refresh(Some(&ago(1)), "header.!!!.sig", now));
        assert!(needs_refresh(Some(&ago(9)), "header.!!!.sig", now));
    }

    #[test]
    fn as_f64_rejects_non_finite() {
        assert_eq!(json_num(&json!("NaN")), None);
        assert_eq!(json_num(&json!("inf")), None);
        assert_eq!(json_num(&json!("-inf")), None);
        assert_eq!(json_num(&json!("7.5")), Some(7.5));
        assert_eq!(json_num(&json!(3)), Some(3.0));
    }

    #[test]
    fn malformed_window_is_treated_as_absent() {
        // primary_window has a bad field (string used_percent) -> dropped, not a
        // whole-response failure; the valid secondary still maps.
        let body: UsageResponse = serde_json::from_str(
            r#"{"plan_type":"pro","rate_limit":{
                "primary_window":{"used_percent":"oops","reset_at":1,"limit_window_seconds":18000},
                "secondary_window":{"used_percent":50,"reset_at":1,"limit_window_seconds":604800}}}"#,
        )
        .expect("malformed window must not fail the whole response");
        let usage = to_payload(body, Utc::now(), "oauth", None)
            .unwrap()
            .usage
            .unwrap();
        // The lone valid window is weekly-shaped, so it lands in secondary.
        assert!(usage.primary.is_none());
        assert_eq!(usage.secondary.as_ref().unwrap().used_percent, Some(50));
    }

    #[test]
    fn reset_credits_are_banked_while_any_are_left() {
        let banked = |credits: &str| {
            let body: UsageResponse = serde_json::from_str(&format!(
                r#"{{"rate_limit":{{"primary_window":{{"used_percent":5,"reset_at":1,
                    "limit_window_seconds":18000}}}},"rate_limit_reset_credits":{credits}}}"#
            ))
            .expect("the reset credits never fail the response");
            to_payload(body, Utc::now(), "oauth", None)
                .unwrap()
                .usage
                .unwrap()
                .banked_resets
        };

        let two = banked(r#"{"available_count":2,"applicable_available_count":2}"#).unwrap();
        assert_eq!(two.available, 2);
        assert!(two.expires_at.is_none());
        assert!(banked(r#"{"available_count":0,"applicable_available_count":0}"#).is_none());
        assert!(banked(r#"{"available_count":"many"}"#).is_none());
        assert!(banked("null").is_none());
    }

    #[test]
    fn maps_live_codex_sample() {
        // Live free-plan sample: the only window is 43200 minutes long. Held in
        // the primary slot it read as "Session 6%" resetting a month out; it now
        // gets its own Monthly row and leaves the session gauge empty.
        let body: UsageResponse = serde_json::from_str(
            r#"{"plan_type":"free","rate_limit":{
                "primary_window":{"used_percent":6,"reset_at":1786646643,"limit_window_seconds":2592000},
                "secondary_window":null}}"#,
        )
        .unwrap();
        let payload = to_payload(body, Utc::now(), "oauth", None).unwrap();
        let usage = payload.usage.unwrap();
        assert!(usage.primary.is_none());
        assert!(usage.secondary.is_none());
        let monthly = &usage.extra_rate_windows[0];
        assert_eq!(monthly.id.as_deref(), Some("codex-monthly"));
        assert_eq!(monthly.title.as_deref(), Some("Monthly"));
        let window = monthly.window.as_ref().unwrap();
        assert_eq!(window.used_percent, Some(6));
        assert_eq!(window.window_minutes, Some(43200));
        assert_eq!(usage.login_method.as_deref(), Some("ChatGPT Free"));
    }

    /// The combined header weighs a Pro 200 and a Plus as 10 to 1.
    #[test]
    fn a_plan_weighs_its_nominal_multiplier() {
        assert_eq!(plan_weight(Some("plus")), Some(1.0));
        assert_eq!(plan_weight(Some("prolite")), Some(10.0));
        assert_eq!(plan_weight(Some("pro")), Some(20.0));
        assert_eq!(plan_weight(Some("promax")), Some(50.0));
        assert_eq!(plan_weight(Some("team")), Some(1.0));
        assert_eq!(plan_weight(Some("self_serve_business_prolite")), Some(10.0));
        assert_eq!(plan_weight(Some("Pro")), Some(20.0));
        for unweighted in [
            "free",
            "go",
            "business",
            "enterprise",
            "edu",
            "self_serve_business_usage_based",
            "pro_ultra",
        ] {
            assert_eq!(plan_weight(Some(unweighted)), None, "{unweighted}");
        }
        assert_eq!(plan_weight(None), None);
    }

    #[test]
    fn a_plan_reads_as_it_is_sold() {
        assert_eq!(plan_label("plus"), "ChatGPT Plus");
        assert_eq!(plan_label("prolite"), "ChatGPT Pro 100");
        assert_eq!(plan_label("pro"), "ChatGPT Pro 200");
        assert_eq!(plan_label("promax"), "ChatGPT Pro 500");
        assert_eq!(plan_label("team"), "ChatGPT Business");
        assert_eq!(
            plan_label("self_serve_business_prolite"),
            "ChatGPT Business Premium"
        );
        assert_eq!(
            plan_label("self_serve_business_usage_based"),
            "ChatGPT Business"
        );
        for enterprise in [
            "business",
            "ent26",
            "enterprise",
            "enterprise_cbp_automation",
            "enterprise_cbp_usage_based",
        ] {
            assert_eq!(plan_label(enterprise), "ChatGPT Enterprise", "{enterprise}");
        }
        assert_eq!(plan_label("free"), "ChatGPT Free");
        assert_eq!(plan_label("go"), "ChatGPT Go");
        assert_eq!(plan_label("education"), "ChatGPT Edu");
        assert_eq!(plan_label("edu_plus"), "ChatGPT Edu Plus");
        assert_eq!(plan_label("edu_pro"), "ChatGPT Edu Pro");
        assert_eq!(plan_label("PROLITE"), "ChatGPT Pro 100");
        assert_eq!(plan_label("Pro_Ultra"), "Pro_Ultra");
    }

    #[test]
    fn the_plan_weight_rides_on_the_payload() {
        let body = |plan: &str| -> UsageResponse {
            serde_json::from_str(&format!(
                r#"{{"plan_type":{plan},"rate_limit":{{
                    "primary_window":{{"used_percent":12,"reset_at":1786646643,"limit_window_seconds":18000}}}}}}"#
            ))
            .unwrap()
        };
        let plan = |plan: &str, hint: Option<&str>| {
            let payload =
                to_payload(body(plan), Utc::now(), "oauth", hint.map(String::from)).unwrap();
            (
                payload.usage.unwrap().login_method,
                payload.credential.plan_weight,
            )
        };
        let sold = |label: &str, weight| (Some(label.to_string()), weight);
        assert_eq!(
            plan(r#""promax""#, None),
            sold("ChatGPT Pro 500", Some(50.0))
        );
        assert_eq!(
            plan("null", Some("prolite")),
            sold("ChatGPT Pro 100", Some(10.0))
        );
        assert_eq!(
            plan(r#""""#, Some("prolite")),
            sold("ChatGPT Pro 100", Some(10.0))
        );
        assert_eq!(
            plan(r#""pro""#, Some("plus")),
            sold("ChatGPT Pro 200", Some(20.0))
        );
        assert_eq!(plan(r#""free""#, None), sold("ChatGPT Free", None));
    }

    #[test]
    fn monthly_window_does_not_take_the_weekly_slot() {
        // Session plus a 30-day window: the session gauge keeps its slot, the
        // monthly one is labelled rather than shown as "Weekly".
        let body: UsageResponse = serde_json::from_str(
            r#"{"plan_type":"plus","rate_limit":{
                "primary_window":{"used_percent":12,"reset_at":1786646643,"limit_window_seconds":18000},
                "secondary_window":{"used_percent":40,"reset_at":1786646643,"limit_window_seconds":2592000}}}"#,
        )
        .unwrap();
        let usage = to_payload(body, Utc::now(), "oauth", None)
            .unwrap()
            .usage
            .unwrap();
        assert_eq!(usage.primary.unwrap().used_percent, Some(12));
        assert!(usage.secondary.is_none());
        assert_eq!(
            usage.extra_rate_windows[0].title.as_deref(),
            Some("Monthly")
        );
        assert_eq!(
            usage.extra_rate_windows[0]
                .window
                .as_ref()
                .unwrap()
                .used_percent,
            Some(40)
        );
    }

    #[test]
    fn spend_control_limit_is_the_last_primary_fallback() {
        // Team / EDU workspaces report the administrator-defined pool under
        // spend_control; without it those accounts had no gauge at all.
        let body: UsageResponse = serde_json::from_str(
            r#"{"plan_type":"business","rate_limit":{"primary_window":null,"secondary_window":null},
                "spend_control":{"individual_limit":{"limit":"100","used":"25","resets_at":1786646643}}}"#,
        )
        .unwrap();
        let usage = to_payload(body, Utc::now(), "oauth", None)
            .unwrap()
            .usage
            .unwrap();
        assert_eq!(usage.primary.unwrap().used_percent, Some(25));
    }

    /// Omarchy f41da937: a Business seat has rate windows and a spend cap,
    /// and the cap used to be read only when the windows were missing.
    #[test]
    fn a_spend_cap_beside_rate_windows_is_its_own_row() {
        let body: UsageResponse = serde_json::from_str(
            r#"{"plan_type":"business",
                "rate_limit":{"primary_window":{"used_percent":12,"reset_at":1786646643,"limit_window_seconds":18000},
                              "secondary_window":{"used_percent":30,"reset_at":1786999999,"limit_window_seconds":604800}},
                "spend_control":{"individual_limit":{"limit":"100","used":"40","resets_at":1789000000}}}"#,
        )
        .unwrap();
        let usage = to_payload(body, Utc::now(), "oauth", None)
            .unwrap()
            .usage
            .unwrap();
        assert_eq!(usage.primary.unwrap().used_percent, Some(12));
        assert_eq!(usage.secondary.unwrap().used_percent, Some(30));
        let spend = &usage.extra_rate_windows[0];
        assert_eq!(spend.id.as_deref(), Some("codex-spend-limit"));
        assert_eq!(spend.title.as_deref(), Some("Spend limit"));
        let window = spend.window.as_ref().unwrap();
        assert_eq!(window.used_percent, Some(40));
        assert!(window.resets_at.is_some());
    }

    #[test]
    fn root_individual_limit_still_wins_over_spend_control() {
        let body: UsageResponse = serde_json::from_str(
            r#"{"individual_limit":{"limit":"100","used":"10"},
                "spend_control":{"individual_limit":{"limit":"100","used":"90"}}}"#,
        )
        .unwrap();
        let usage = to_payload(body, Utc::now(), "oauth", None)
            .unwrap()
            .usage
            .unwrap();
        assert_eq!(usage.primary.unwrap().used_percent, Some(10));
    }

    #[test]
    fn pat_identity_comes_from_whoami() {
        let auth: AuthFile = serde_json::from_str(
            r#"{"personal_access_token":" pat-abc ","OPENAI_API_KEY":"sk-unused"}"#,
        )
        .unwrap();
        let cred = pat_or_api_key(auth, |token| {
            assert_eq!(token, "pat-abc"); // trimmed before it reaches the wire
            Whoami {
                chatgpt_account_id: Some("acct_1".into()),
                chatgpt_plan_type: Some("pro".into()),
            }
        })
        .unwrap();
        assert_eq!(cred.tokens.access_token, "pat-abc");
        assert_eq!(cred.tokens.account_id.as_deref(), Some("acct_1"));
        assert_eq!(cred.source, "pat");
        assert_eq!(cred.plan_hint.as_deref(), Some("pro"));
    }

    #[test]
    fn pat_survives_an_unanswered_whoami() {
        let auth: AuthFile = serde_json::from_str(r#"{"personalAccessToken":"pat-abc"}"#).unwrap();
        let cred = pat_or_api_key(auth, |_| Whoami::default()).unwrap();
        assert_eq!(cred.tokens.access_token, "pat-abc");
        assert!(cred.tokens.account_id.is_none());
        assert_eq!(cred.source, "pat");
    }

    #[test]
    fn api_key_is_the_last_resort() {
        let auth: AuthFile = serde_json::from_str(r#"{"OPENAI_API_KEY":"sk-1"}"#).unwrap();
        let cred = pat_or_api_key(auth, |_| unreachable!("no PAT to resolve")).unwrap();
        assert_eq!(cred.tokens.access_token, "sk-1");
        assert_eq!(cred.source, "api-key");

        let empty: AuthFile = serde_json::from_str(r#"{"OPENAI_API_KEY":"  "}"#).unwrap();
        assert!(pat_or_api_key(empty, |_| Whoami::default()).is_err());
    }

    #[test]
    fn individual_limit_string_used_synthesizes_primary() {
        // Enterprise: both windows null, only individual_limit; `used` is a string.
        let body: UsageResponse = serde_json::from_str(
            r#"{"plan_type":"enterprise","rate_limit":{
                "primary_window":null,"secondary_window":null,
                "individual_limit":{"limit":100000,"used":"7761",
                    "remaining_percent":92.239,"resets_at":1782864000}}}"#,
        )
        .unwrap();
        let payload = to_payload(body, Utc::now(), "oauth", None).unwrap();
        let primary = payload.usage.unwrap().primary.unwrap();
        // 100 - 92.239 = 7.761 -> rounds to 8.
        assert_eq!(primary.used_percent, Some(8));
        assert!(primary.resets_at.is_some());
    }

    #[test]
    fn individual_limit_falls_back_to_nested_when_top_level_unusable() {
        // Top-level individual_limit has no measurement (limit only); the nested
        // one does -> primary is synthesized from the nested limit.
        let body: UsageResponse = serde_json::from_str(
            r#"{"plan_type":"enterprise",
                "individual_limit":{"limit":100000},
                "rate_limit":{"primary_window":null,"secondary_window":null,
                    "individual_limit":{"limit":100000,"remaining_percent":40.0}}}"#,
        )
        .unwrap();
        let primary = to_payload(body, Utc::now(), "oauth", None)
            .unwrap()
            .usage
            .unwrap()
            .primary
            .unwrap();
        assert_eq!(primary.used_percent, Some(60)); // 100 - 40
    }

    #[test]
    fn individual_limit_out_of_range_percent_falls_back_to_used() {
        // remaining_percent=200 is garbage -> fall back to used/limit (25%).
        let body: UsageResponse = serde_json::from_str(
            r#"{"plan_type":"enterprise","rate_limit":{
                "primary_window":null,"secondary_window":null,
                "individual_limit":{"limit":1000,"used":250,"remaining_percent":200}}}"#,
        )
        .unwrap();
        let primary = to_payload(body, Utc::now(), "oauth", None)
            .unwrap()
            .usage
            .unwrap()
            .primary
            .unwrap();
        assert_eq!(primary.used_percent, Some(25));
    }

    #[test]
    fn individual_limit_without_measurement_yields_no_window() {
        // limit alone (no used / remaining_percent) must not become a live 0%;
        // with no windows and no credits the whole response is then an error.
        let body: UsageResponse = serde_json::from_str(
            r#"{"plan_type":"enterprise","rate_limit":{
                "primary_window":null,"secondary_window":null,
                "individual_limit":{"limit":100000}}}"#,
        )
        .unwrap();
        assert!(to_payload(body, Utc::now(), "oauth", None).is_err());
    }

    #[test]
    fn additional_rate_limits_lossy_and_spark() {
        let adds = json!([
            "garbage-not-an-object",
            {"limit_name":"GPT-5.3-Codex-Spark","metered_feature":"gpt_5_3_codex_spark",
             "rate_limit":{
                "primary_window":{"used_percent":30,"reset_at":1766948068,"limit_window_seconds":18000},
                "secondary_window":{"used_percent":100,"reset_at":1767407914,"limit_window_seconds":604800}}},
            {"limit_name":"Some Feature","metered_feature":"some_feature",
             "rate_limit":{"primary_window":{"used_percent":5,"reset_at":0,"limit_window_seconds":0}}}
        ]);
        let out = extra_windows(&adds);
        let ids: Vec<&str> = out.iter().map(|w| w.id.as_deref().unwrap()).collect();
        // garbage dropped; spark 5h + weekly by duration; non-spark by slug.
        assert_eq!(
            ids,
            vec!["codex-spark", "codex-spark-weekly", "codex-some-feature"]
        );
        // reset_at 0 / secs 0 on the non-spark window is guarded to None.
        let non_spark = out.last().unwrap().window.as_ref().unwrap();
        assert!(non_spark.resets_at.is_none());
        assert!(non_spark.window_minutes.is_none());
    }

    #[test]
    fn a_balance_is_counted_in_credits() {
        let body: UsageResponse = serde_json::from_str(
            r#"{"plan_type":"pro","rate_limit":{},"credits":{"balance":"62500"}}"#,
        )
        .unwrap();
        let credits = to_payload(body, Utc::now(), "oauth", None)
            .unwrap()
            .credits
            .expect("credits");
        assert_eq!(credits.remaining, Some(62500.0));
        assert_eq!(credits.unit, CreditUnit::Credits);
    }

    #[test]
    fn no_windows_no_credits_errors() {
        let body: UsageResponse =
            serde_json::from_str(r#"{"plan_type":"free","rate_limit":{}}"#).unwrap();
        assert!(to_payload(body, Utc::now(), "oauth", None).is_err());
    }

    #[test]
    fn write_auth_preserves_unknown_top_level() {
        let dir = std::env::temp_dir().join(format!("tg-codex-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("auth.json");
        std::fs::write(
            &path,
            r#"{"OPENAI_API_KEY":null,"custom_field":"keep-me",
                "tokens":{"access_token":"old","refresh_token":"oldr","opaque":"keep-me-too"},
                "last_refresh":"2026-01-01T00:00:00Z"}"#,
        )
        .unwrap();

        let new = Tokens {
            access_token: "new".to_string(),
            refresh_token: Some("newr".to_string()),
            id_token: None,
            account_id: Some("acc-1".to_string()),
        };
        // Merge base is read before write_auth (as ensure_access_token does).
        let root: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        write_auth(&path, root, &new, Utc::now()).unwrap();

        let root: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(root["custom_field"], "keep-me");
        assert_eq!(root["tokens"]["access_token"], "new");
        assert_eq!(root["tokens"]["account_id"], "acc-1");
        // Opaque keys inside `tokens` survive the rewrite.
        assert_eq!(root["tokens"]["opaque"], "keep-me-too");
        assert_ne!(root["last_refresh"], "2026-01-01T00:00:00Z");

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&path).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn write_auth_failure_does_not_destroy_original() {
        // Failure injection: target dir is missing, so staging the temp fails.
        // write_auth must return Err without leaving a stray temp behind, and
        // (the caller not having replaced anything) the original is untouched.
        let dir = std::env::temp_dir().join(format!("tg-codex-fail-{}", std::process::id()));
        std::fs::remove_dir_all(&dir).ok();
        let path = dir.join("auth.json"); // parent dir does not exist
        let new = Tokens {
            access_token: "new".to_string(),
            refresh_token: Some("newr".to_string()),
            id_token: None,
            account_id: None,
        };
        let err = write_auth(&path, json!({"tokens": {}}), &new, Utc::now());
        assert!(err.is_err());
        assert!(!path.exists());
        let tmp = path.with_file_name(format!("auth.json.tmp.{}", std::process::id()));
        assert!(!tmp.exists(), "staging temp must be cleaned up on failure");
    }

    /// The seat, not the workspace: every seat of a Team plan shares
    /// `tokens.account_id`, and matching on it would make them all active.
    #[test]
    fn the_seat_is_the_identity() {
        let access = jwt_with(
            r#"{"https://api.openai.com/auth":{"chatgpt_account_user_id":"user-1__ws","chatgpt_account_id":"ws"}}"#,
        );
        assert_eq!(seat_of(&access, None).as_deref(), Some("user-1__ws"));

        // An older access token without the seat claim: remuda builds it from
        // the id token, and so does this.
        let bare = jwt_with(r#"{"exp":1}"#);
        let id = jwt_with(
            r#"{"https://api.openai.com/auth":{"chatgpt_user_id":"user-2","chatgpt_account_id":"ws"}}"#,
        );
        assert_eq!(seat_of(&bare, Some(&id)).as_deref(), Some("user-2__ws"));
        assert_eq!(seat_of("opaque", None), None);
    }

    #[test]
    fn a_stored_credential_past_its_exp_is_expired_not_refreshed() {
        let now = Utc::now();
        let stored = |exp: i64| {
            format!(
                r#"{{"tokens":{{"access_token":"{}","refresh_token":"r-1"}}}}"#,
                jwt(exp)
            )
        };
        let past = stored(now.timestamp() - 60);
        assert_eq!(
            check_stored(&past, now).unwrap(),
            Some(CredentialState::Expired)
        );
        let payload = fetch_stored(&past, Duration::from_secs(1), now).unwrap();
        assert_eq!(payload.credential.state, Some(CredentialState::Expired));
        assert!(payload.usage.unwrap().primary.is_none());

        let with_plan = format!(
            r#"{{"tokens":{{"access_token":"{}","id_token":"{}"}}}}"#,
            jwt(now.timestamp() - 60),
            jwt_with(r#"{"https://api.openai.com/auth":{"chatgpt_plan_type":"prolite"}}"#),
        );
        let payload = fetch_stored(&with_plan, Duration::from_secs(1), now).unwrap();
        assert_eq!(payload.credential.plan_weight, Some(10.0));
        assert_eq!(
            payload.usage.unwrap().login_method.as_deref(),
            Some("ChatGPT Pro 100")
        );

        assert_eq!(
            check_stored(&stored(now.timestamp() + 3600), now).unwrap(),
            None
        );
        assert!(check_stored(r#"{"OPENAI_API_KEY":"sk"}"#, now).is_err());
        assert_eq!(
            stored_tokens(&past).refresh.as_deref(),
            Some("r-1"),
            "the refresh token is what finds the live login"
        );
    }

    /// An empty `plan_type` falls back to the plan the OAuth token claims.
    #[test]
    fn an_oauth_login_keeps_the_plan_its_token_claims() {
        let cred = oauth(Tokens {
            access_token: jwt_with(
                r#"{"https://api.openai.com/auth":{"chatgpt_plan_type":"prolite"}}"#,
            ),
            refresh_token: None,
            id_token: None,
            account_id: None,
        });
        assert_eq!(cred.plan_hint.as_deref(), Some("prolite"));
        let body: UsageResponse = serde_json::from_str(
            r#"{"plan_type":"","rate_limit":{"primary_window":
                {"used_percent":10,"reset_at":4102444800,"limit_window_seconds":18000}}}"#,
        )
        .unwrap();
        let payload = to_payload(body, Utc::now(), cred.source, cred.plan_hint).unwrap();
        assert_eq!(payload.credential.plan_weight, Some(10.0));
    }

    #[test]
    fn a_malformed_stored_auth_never_quotes_itself() {
        let err = check_stored(r#""sk-proj-secret""#, Utc::now()).unwrap_err();
        assert!(!format!("{err:#}").contains("secret"), "{err:#}");
    }
}
