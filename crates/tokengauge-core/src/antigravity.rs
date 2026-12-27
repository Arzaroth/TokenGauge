//! Google Antigravity's plan and limits, from the Cloud Code API
//! (`v1internal:loadCodeAssist`, then `v1internal:retrieveUserQuotaSummary`).
//!
//! The sign-in is `agy`'s: in the Secret Service keyring where there is one,
//! otherwise its `antigravity-oauth-token-unified` file, each also under its
//! older name without `unified`. It is only read. `agy` owns renewing it, so a
//! lapsed access token is renewed by running `agy usage`. The logins remuda
//! stores are read too, and are remuda's to renew.
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow};
use chrono::{DateTime, Utc};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use crate::credentials::{LiveLogin, LoginTokens};
use crate::provider::check_status;
use crate::{
    CredentialState, ExtraRateWindow, ProviderPayload, UsageSnapshot, UsageWindow, http_client,
    pct_u8, slug,
};

const API_BASE: &str = "https://daily-cloudcode-pa.googleapis.com";
const SESSION_MINUTES: u32 = 300;
const WEEK_MINUTES: u32 = 10_080;
const RENEWAL_TIMEOUT: Duration = Duration::from_secs(20);
const RENEWAL_RETRY: Duration = Duration::from_secs(15 * 60);

const KEYRING_USERS: [&str; 2] = ["antigravity-unified", "antigravity"];
const SIGN_IN_FILES: [&str; 2] = ["antigravity-oauth-token-unified", "antigravity-oauth-token"];

pub(crate) fn sign_in_dir() -> Option<PathBuf> {
    std::env::var_os("AGY_DIR")
        .filter(|dir| !dir.is_empty())
        .map(PathBuf::from)
        .or_else(|| Some(dirs::home_dir()?.join(".gemini").join("antigravity-cli")))
}

#[cfg(target_os = "linux")]
fn keyring_sign_in(user: &str) -> Option<String> {
    let mut lookup = Command::new("secret-tool");
    lookup.args(["lookup", "service", "gemini", "username", user]);
    let output = crate::fetch::run_with_timeout(lookup, Duration::from_secs(3)).ok()?;
    output
        .status
        .success()
        .then(|| String::from_utf8(output.stdout).ok())
        .flatten()
}

#[cfg(not(target_os = "linux"))]
fn keyring_sign_in(_user: &str) -> Option<String> {
    None
}

#[derive(Deserialize)]
struct SignIn {
    token: Option<TokenBlock>,
    #[serde(flatten)]
    flat: TokenBlock,
    id_token_email: Option<String>,
    auth_method: Option<String>,
    tier_display_name: Option<String>,
}

#[derive(Default, Deserialize)]
struct TokenBlock {
    access_token: Option<String>,
    refresh_token: Option<String>,
    expiry: Option<String>,
}

#[derive(Debug, PartialEq)]
pub(crate) enum Login {
    Fresh {
        token: String,
        account: Option<String>,
        consumer: bool,
    },
    Lapsed,
    Absent,
}

impl SignIn {
    /// `None` when it holds no access token.
    fn parse(raw: &str) -> Option<Self> {
        let sign_in: SignIn = serde_json::from_str(raw).ok()?;
        sign_in.access().is_some().then_some(sign_in)
    }

    fn field(&self, of: impl Fn(&TokenBlock) -> &Option<String>) -> Option<&str> {
        let nested = self.token.as_ref().and_then(|block| of(block).as_deref());
        nested
            .or(of(&self.flat).as_deref())
            .filter(|v| !v.is_empty())
    }

    fn access(&self) -> Option<&str> {
        self.field(|block| &block.access_token)
    }

    fn lapsed(&self, now: DateTime<Utc>) -> bool {
        self.field(|block| &block.expiry)
            .and_then(|iso| DateTime::parse_from_rfc3339(iso).ok())
            .is_some_and(|expiry| expiry <= now)
    }

    /// The Google address in lower case, which is what remuda files it under.
    fn account(&self) -> Option<String> {
        let email = self.id_token_email.as_deref()?.trim();
        (!email.is_empty()).then(|| email.to_lowercase())
    }

    fn tokens(&self) -> LoginTokens {
        LoginTokens {
            access: self.access().map(str::to_string),
            refresh: self.field(|block| &block.refresh_token).map(str::to_string),
        }
    }

    fn tier(&self) -> Tier {
        Tier {
            name: None,
            id: self.tier_display_name.clone(),
        }
    }

    fn state(&self, now: DateTime<Utc>) -> Login {
        match self.access() {
            Some(_) if self.lapsed(now) => Login::Lapsed,
            Some(token) => Login::Fresh {
                token: token.to_string(),
                account: self.account(),
                consumer: self.auth_method.as_deref() == Some("consumer"),
            },
            None => Login::Absent,
        }
    }
}

/// The login `agy` uses, out of `stores` in the order it reads them. A later
/// store can hold a live token beside a lapsed one (a login over SSH gets the
/// file), and stands in for it unless it names another account.
fn chosen(stores: impl Iterator<Item = String>, now: DateTime<Utc>) -> Option<SignIn> {
    let mut logins = stores.filter_map(|raw| SignIn::parse(&raw));
    let first = logins.next()?;
    if !first.lapsed(now) {
        return Some(first);
    }
    let account = first.account();
    let other = |login: &SignIn| matches!((&account, login.account()), (Some(first), Some(this)) if *first != this);
    logins
        .find(|login| !login.lapsed(now) && !other(login))
        .or(Some(first))
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Store {
    Keyring(&'static str),
    File(&'static str),
}

/// Every place a login can be. `agy` ignores a unified store whose marker file
/// is missing, so those that have theirs come first and the others last.
fn stores(dir: Option<&Path>) -> Vec<Store> {
    let keyring = KEYRING_USERS.map(Store::Keyring);
    let files = SIGN_IN_FILES.map(Store::File);
    let mut all: Vec<Store> = keyring.into_iter().chain(files).collect();
    all.sort_by_key(|store| {
        let (dir, marker) = match store {
            Store::Keyring("antigravity-unified") => {
                (dir.and_then(Path::parent), "antigravity-unified-session")
            }
            Store::File("antigravity-oauth-token-unified") => {
                (dir, "antigravity-oauth-token-unified-session")
            }
            _ => return 1,
        };
        let marked = dir.is_some_and(|dir| dir.join(marker).exists());
        if marked { 0 } else { 2 }
    });
    all
}

fn sign_in() -> Option<SignIn> {
    let dir = sign_in_dir();
    let held = stores(dir.as_deref())
        .into_iter()
        .filter_map(|store| match store {
            Store::Keyring(user) => keyring_sign_in(user),
            Store::File(name) => std::fs::read_to_string(dir.as_ref()?.join(name)).ok(),
        });
    chosen(held, Utc::now())
}

pub(crate) fn login() -> Login {
    sign_in().map_or(Login::Absent, |sign_in| sign_in.state(Utc::now()))
}

fn live_from(sign_in: &SignIn) -> LiveLogin {
    LiveLogin {
        tokens: sign_in.tokens(),
        account: sign_in.account(),
    }
}

pub(crate) fn live_login() -> LiveLogin {
    sign_in().as_ref().map(live_from).unwrap_or_default()
}

pub(crate) fn stored_tokens(text: &str) -> LoginTokens {
    SignIn::parse(text)
        .map(|sign_in| sign_in.tokens())
        .unwrap_or_default()
}

fn stored_sign_in(text: &str) -> Result<SignIn> {
    SignIn::parse(text).ok_or_else(|| anyhow!("the stored credential holds no token"))
}

pub(crate) fn check_stored(text: &str, now: DateTime<Utc>) -> Result<Option<CredentialState>> {
    let lapsed = stored_sign_in(text)?.lapsed(now);
    Ok(lapsed.then_some(CredentialState::Expired))
}

pub(crate) fn fetch_stored(
    text: &str,
    timeout: Duration,
    now: DateTime<Utc>,
) -> Result<ProviderPayload> {
    fetch_stored_at(API_BASE, text, timeout, now)
}

fn fetch_stored_at(
    base: &str,
    text: &str,
    timeout: Duration,
    now: DateTime<Utc>,
) -> Result<ProviderPayload> {
    let sign_in = stored_sign_in(text)?;
    if let Login::Fresh {
        token, consumer, ..
    } = sign_in.state(now)
    {
        return usage_for(
            base,
            &token,
            consumer,
            timeout,
            now,
            "remuda refreshes stored credentials (`remuda refresh`)",
        );
    }
    let tier = sign_in.tier();
    let mut payload = ProviderPayload::live(
        "antigravity",
        "store",
        UsageSnapshot {
            login_method: tier.label(),
            ..UsageSnapshot::at(now)
        },
    );
    payload.credential.state = Some(CredentialState::Expired);
    payload.credential.plan_weight = tier.weight();
    Ok(payload)
}

/// `agy usage` renews its own token on the way to printing the quota. Without a
/// usable login it exits 1 and never prompts or opens a browser. Its output is
/// discarded, since a server it leaves running would hold a pipe open.
fn run_agy_usage() {
    let Some(agy) = selvedge::proc::installed("agy") else {
        return;
    };
    let mut usage = Command::new(agy);
    usage
        .arg("usage")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        usage.creation_flags(CREATE_NO_WINDOW);
    }
    if let Ok(mut child) = usage.spawn() {
        let _ = crate::fetch::wait_with_timeout(&mut child, RENEWAL_TIMEOUT);
    }
}

/// The login, renewed first when it has lapsed. The lock is held across the
/// renewal so an overlapping fetch waits for it instead of starting another.
fn renewed_login(
    read: impl Fn() -> Login,
    renew: impl FnOnce(),
    failed_at: &Mutex<Option<Instant>>,
    clock: impl Fn() -> Instant,
) -> Login {
    let mut failed_at = failed_at.lock().unwrap_or_else(|e| e.into_inner());
    let found = read();
    if found != Login::Lapsed
        || failed_at.is_some_and(|at| clock().saturating_duration_since(at) < RENEWAL_RETRY)
    {
        return found;
    }
    renew();
    let found = read();
    *failed_at = (found == Login::Lapsed).then(clock);
    found
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct AssistResponse {
    paid_tier: Option<Tier>,
    current_tier: Option<Tier>,
    #[serde(default)]
    cloudaicompanion_project: Value,
}

#[derive(Deserialize)]
struct Tier {
    name: Option<String>,
    id: Option<String>,
}

impl AssistResponse {
    fn tier(&self) -> Option<&Tier> {
        [&self.paid_tier, &self.current_tier]
            .into_iter()
            .flatten()
            .find(|tier| tier.label().is_some())
    }

    fn plan(&self) -> Option<String> {
        self.tier()?.label()
    }

    fn plan_weight(&self) -> Option<f64> {
        self.tier()?.weight()
    }

    /// The id arrives as a string or as `{id}`.
    fn project_body(&self) -> Value {
        let project = &self.cloudaicompanion_project;
        match project
            .as_str()
            .or_else(|| project.get("id").and_then(Value::as_str))
            .map(str::trim)
            .filter(|id| !id.is_empty())
        {
            Some(id) => json!({ "project": id }),
            None => json!({}),
        }
    }
}

impl Tier {
    fn weight(&self) -> Option<f64> {
        inferfolio::catalog::weight("antigravity", self.id.as_deref()?.trim())
    }

    fn label(&self) -> Option<String> {
        let name = self.name.as_deref().unwrap_or("").trim();
        let id = self.id.as_deref().unwrap_or("").trim();
        if name.is_empty() && id.is_empty() {
            return None;
        }
        let known = match id {
            "g1-pro-tier" => Some("Pro"),
            "g1-ultra-lite-tier" => Some("Ultra 5x"),
            "g1-ultra-tier" => Some("Ultra 20x"),
            _ => None,
        };
        if let Some(label) = known {
            return Some(label.to_string());
        }
        let haystack = format!("{name} {id}").to_lowercase();
        for (word, label) in [("ultra", "Ultra"), ("pro", "Pro"), ("free", "Free")] {
            if haystack.contains(word) {
                return Some(label.to_string());
            }
        }
        Some(if name.is_empty() { id } else { name }.to_string())
    }
}

#[derive(Deserialize)]
struct QuotaSummary {
    #[serde(default)]
    groups: Vec<Group>,
    #[serde(default)]
    buckets: Vec<Bucket>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Group {
    display_name: Option<String>,
    #[serde(default)]
    buckets: Vec<Bucket>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Bucket {
    window: Option<String>,
    bucket_id: Option<String>,
    display_name: Option<String>,
    #[serde(default)]
    disabled: bool,
    #[serde(alias = "remaining_fraction")]
    remaining_fraction: Option<f64>,
    #[serde(default, alias = "remaining_amount")]
    remaining_amount: Value,
    #[serde(alias = "reset_time")]
    reset_time: Option<String>,
}

impl Bucket {
    /// The reset, unless it is the epoch, which is how a bucket that has not
    /// started says it has none.
    fn reset(&self) -> Option<&str> {
        self.reset_time
            .as_deref()
            .filter(|raw| DateTime::parse_from_rfc3339(raw).map_or(true, |at| at.timestamp() > 0))
    }

    /// How much is spent. Proto3 JSON drops zero values, so a bucket with a reset
    /// time and no remainder has none left. An amount gives no share of the whole
    /// unless it is zero.
    fn used_percent(&self) -> Option<u8> {
        if self.disabled {
            return None;
        }
        if let Some(fraction) = self.remaining_fraction.filter(|f| f.is_finite()) {
            return Some(pct_u8((1.0 - fraction.clamp(0.0, 1.0)) * 100.0));
        }
        let amount_is_zero = self.remaining_amount.as_f64() == Some(0.0)
            || self.remaining_amount.as_str() == Some("0");
        if self.remaining_amount.is_null() {
            return self.reset().is_some().then_some(100);
        }
        amount_is_zero.then_some(100)
    }

    fn names(&self, needles: &[&str]) -> bool {
        let names = [&self.window, &self.bucket_id, &self.display_name];
        names.into_iter().flatten().any(|name| {
            let name = name.to_lowercase();
            needles.iter().any(|needle| name.contains(needle))
        })
    }

    fn to_window(&self, minutes: Option<u32>) -> Option<UsageWindow> {
        Some(UsageWindow {
            used_percent: Some(self.used_percent()?),
            reset_description: None,
            resets_at: self.reset().map(str::to_string),
            window_minutes: minutes,
            burn: None,
            opened_at: None,
        })
    }

    fn is_session(&self) -> bool {
        self.names(&["5h", "five"])
    }

    fn is_week(&self) -> bool {
        self.names(&["week"])
    }
}

/// An account without a plan gets one group listing every model, each bucket
/// standing for whichever cap of its pool is closest and naming no window.
fn extra_title(group: &str, bucket: &Bucket) -> (String, Option<u32>) {
    let family = if group.to_lowercase().contains("claude") {
        "Claude/GPT"
    } else {
        group
    };
    if bucket.is_week() {
        (format!("{family} Weekly"), Some(WEEK_MINUTES))
    } else if bucket.is_session() {
        (format!("{family} Session"), Some(SESSION_MINUTES))
    } else if bucket.names(&["claude", "gpt"]) {
        ("Claude/GPT".into(), None)
    } else if bucket.names(&["gemini"]) {
        ("Gemini".into(), None)
    } else {
        (family.into(), None)
    }
}

/// Orders buckets of a row by usage, then by reset, where none comes first.
fn spent(window: &UsageWindow) -> (Option<u8>, Option<DateTime<Utc>>) {
    let reset = window.resets_at.as_deref();
    let reset = reset.and_then(|raw| DateTime::parse_from_rfc3339(raw).ok());
    (window.used_percent, reset.map(|at| at.to_utc()))
}

fn is_gemini(group: &Group) -> bool {
    group
        .display_name
        .as_deref()
        .is_some_and(|name| name.to_lowercase().contains("gemini"))
}

fn to_payload(
    assist: &AssistResponse,
    summary: QuotaSummary,
    now: DateTime<Utc>,
) -> ProviderPayload {
    let mut groups = summary.groups;
    if groups.is_empty() && !summary.buckets.is_empty() {
        groups.push(Group {
            display_name: Some("Gemini".into()),
            buckets: summary.buckets,
        });
    }
    // Ultra's answer has no Gemini group, and the others never stand in for it.
    let main = groups.iter().position(is_gemini);
    let (primary, secondary) = main
        .and_then(|i| groups.get(i))
        .map_or((None, None), |group| {
            (
                group
                    .buckets
                    .iter()
                    .filter(|b| b.is_session())
                    .find_map(|b| b.to_window(Some(SESSION_MINUTES))),
                group
                    .buckets
                    .iter()
                    .filter(|b| b.is_week())
                    .find_map(|b| b.to_window(Some(WEEK_MINUTES))),
            )
        });

    let mut extras: Vec<(String, UsageWindow)> = Vec::new();
    for (index, group) in groups.iter().enumerate() {
        if Some(index) == main {
            continue;
        }
        let name = group.display_name.as_deref().unwrap_or("Other").trim();
        for bucket in &group.buckets {
            let (title, minutes) = extra_title(name, bucket);
            let Some(window) = bucket.to_window(minutes) else {
                continue;
            };
            match extras.iter_mut().find(|(seen, _)| *seen == title) {
                Some((_, kept)) if spent(&window) > spent(kept) => *kept = window,
                Some(_) => {}
                None => extras.push((title, window)),
            }
        }
    }
    let extra_rate_windows = extras
        .into_iter()
        .map(|(title, window)| ExtraRateWindow {
            id: Some(format!("antigravity-{}", slug(&title))),
            title: Some(title),
            window: Some(window),
            placeholder: false,
        })
        .collect();

    let mut payload = ProviderPayload::live(
        "antigravity",
        "api",
        UsageSnapshot {
            primary,
            secondary,
            login_method: assist.plan(),
            extra_rate_windows,
            ..UsageSnapshot::at(now)
        },
    );
    payload.credential.plan_weight = assist.plan_weight();
    payload
}

/// The Hub's own: Cloud Code leaves some quota groups out for another client.
fn user_agent() -> String {
    let platform = match std::env::consts::OS {
        "macos" => "darwin",
        os => os,
    };
    let arch = match std::env::consts::ARCH {
        "aarch64" => "arm64",
        "x86_64" => "amd64",
        arch => arch,
    };
    format!("antigravity/hub/2.38.0 {platform}/{arch}")
}

fn post<T: DeserializeOwned>(
    client: &reqwest::blocking::Client,
    base: &str,
    token: &str,
    consumer: bool,
    method: &str,
    body: &Value,
    unauthorized_hint: &str,
) -> Result<T> {
    let mut request = client
        .post(format!("{base}/v1internal:{method}"))
        .bearer_auth(token)
        .header("user-agent", user_agent())
        .json(body);
    if consumer {
        request = request.header("X-Aicode-Account-Track", "consumer");
    }
    let response = request
        .send()
        .with_context(|| format!("Antigravity {method} request failed"))?;
    check_status(response.status(), "Antigravity", unauthorized_hint)?;
    response
        .json()
        .with_context(|| format!("Antigravity returned an unreadable {method}"))
}

pub(crate) fn fetch(timeout: Duration) -> Result<Vec<ProviderPayload>> {
    static FAILED_AT: Mutex<Option<Instant>> = Mutex::new(None);
    let (token, account, consumer) =
        match renewed_login(login, run_agy_usage, &FAILED_AT, Instant::now) {
            Login::Fresh {
                token,
                account,
                consumer,
            } => (token, account, consumer),
            Login::Lapsed => return Err(anyhow!("Antigravity sign-in expired - run `agy`")),
            Login::Absent => return Err(anyhow!("Antigravity not signed in - run `agy`")),
        };
    let hint = "run `agy` to sign in again";
    let mut payload = usage_for(API_BASE, &token, consumer, timeout, Utc::now(), hint)?;
    payload.credential.account_digest = account.as_deref().map(inferfolio::usage::account_digest);
    Ok(vec![payload])
}

fn usage_for(
    base: &str,
    token: &str,
    consumer: bool,
    timeout: Duration,
    now: DateTime<Utc>,
    hint: &str,
) -> Result<ProviderPayload> {
    let client = http_client(timeout)?;
    let assist: AssistResponse = post(
        &client,
        base,
        token,
        consumer,
        "loadCodeAssist",
        &json!({}),
        hint,
    )?;
    let summary: QuotaSummary = post(
        &client,
        base,
        token,
        consumer,
        "retrieveUserQuotaSummary",
        &assist.project_body(),
        hint,
    )?;
    Ok(to_payload(&assist, summary, now))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fresh(token: &str) -> Login {
        Login::Fresh {
            token: token.into(),
            account: None,
            consumer: false,
        }
    }

    fn found(stores: impl Iterator<Item = String>, now: DateTime<Utc>) -> Login {
        chosen(stores, now).map_or(Login::Absent, |sign_in| sign_in.state(now))
    }

    const ASSIST: &str = r#"{"currentTier":{"id":"free-tier"},"paidTier":{"name":"Google AI Ultra"},
            "cloudaicompanionProject":{"id":"p-1"}}"#;

    fn usage(summary: &str) -> UsageSnapshot {
        let assist: AssistResponse = serde_json::from_str(ASSIST).unwrap();
        to_payload(&assist, serde_json::from_str(summary).unwrap(), Utc::now())
            .usage
            .unwrap()
    }

    #[test]
    fn the_plan_is_the_paid_tier_and_the_project_is_asked_by_id() {
        let assist: AssistResponse = serde_json::from_str(ASSIST).unwrap();
        assert_eq!(assist.plan().as_deref(), Some("Ultra"));
        assert_eq!(assist.project_body(), json!({"project": "p-1"}));
        let plain: AssistResponse =
            serde_json::from_str(r#"{"cloudaicompanionProject":"p-2"}"#).unwrap();
        assert_eq!(plain.project_body(), json!({"project": "p-2"}));
        let none: AssistResponse = serde_json::from_str("{}").unwrap();
        assert_eq!(none.project_body(), json!({}));
    }

    #[test]
    fn the_two_ultra_plans_share_a_name_and_are_told_apart_by_id() {
        for (paid, plan) in [
            (r#"{"id":"g1-pro-tier","name":"Google AI Pro"}"#, "Pro"),
            (
                r#"{"id":"g1-ultra-lite-tier","name":"Google AI Ultra"}"#,
                "Ultra 5x",
            ),
            (
                r#"{"id":"g1-ultra-tier","name":"Google AI Ultra"}"#,
                "Ultra 20x",
            ),
        ] {
            let assist: AssistResponse = serde_json::from_str(&format!(
                r#"{{"currentTier":{{"id":"free-tier","name":"Antigravity"}},"paidTier":{paid}}}"#
            ))
            .unwrap();
            assert_eq!(assist.plan().as_deref(), Some(plan), "{paid}");
        }
    }

    #[test]
    fn a_plan_weighs_its_multiple_of_pro_and_free_weighs_nothing() {
        for (assist, weight) in [
            (r#"{"paidTier":{"id":"g1-pro-tier"}}"#, Some(1.0)),
            (r#"{"paidTier":{"id":"g1-ultra-lite-tier"}}"#, Some(5.0)),
            (
                r#"{"currentTier":{"id":"free-tier"},"paidTier":{"id":"g1-ultra-tier","name":"Google AI Ultra"}}"#,
                Some(20.0),
            ),
            (r#"{"currentTier":{"id":"free-tier"}}"#, None),
            (r#"{"paidTier":{"name":"Google AI Ultra"}}"#, None),
        ] {
            let parsed: AssistResponse = serde_json::from_str(assist).unwrap();
            assert_eq!(parsed.plan_weight(), weight, "{assist}");
            let payload = to_payload(&parsed, serde_json::from_str("{}").unwrap(), Utc::now());
            assert_eq!(payload.credential.plan_weight, weight, "{assist}");
        }
    }

    #[test]
    fn gemini_fills_the_gauges_and_other_groups_become_extra_windows() {
        let usage = usage(
            r#"{"groups":[
                {"displayName":"Claude and GPT","buckets":[
                    {"window":"weekly","remainingFraction":0.5,"resetTime":"2026-12-01T00:00:00Z"}]},
                {"displayName":"Gemini","buckets":[
                    {"window":"5h","remainingFraction":0.75,"resetTime":"2026-12-01T00:00:00Z"},
                    {"bucketId":"gemini-weekly","remainingFraction":0.1}]}]}"#,
        );
        assert_eq!(usage.primary.unwrap().used_percent, Some(25));
        assert_eq!(usage.secondary.unwrap().used_percent, Some(90));
        let extra = &usage.extra_rate_windows[0];
        assert_eq!(extra.title.as_deref(), Some("Claude/GPT Weekly"));
        assert_eq!(extra.window.as_ref().unwrap().used_percent, Some(50));
    }

    /// Ultra's answer lists only the Claude and GPT group (omarchy
    /// `16738704`): the plan has no windows of its own then.
    #[test]
    fn without_a_gemini_group_the_plan_has_no_gauges() {
        let usage = usage(
            r#"{"groups":[{"displayName":"Claude and GPT models","buckets":[
                {"window":"weekly","remainingFraction":0.5,"resetTime":"2026-12-01T00:00:00Z"},
                {"window":"5h","remainingFraction":1}]}]}"#,
        );
        assert!(usage.primary.is_none() && usage.secondary.is_none());
        let titles: Vec<_> = usage
            .extra_rate_windows
            .iter()
            .filter_map(|w| w.title.as_deref())
            .collect();
        assert_eq!(titles, ["Claude/GPT Weekly", "Claude/GPT Session"]);
    }

    #[test]
    fn models_listed_without_a_window_make_one_row_per_family() {
        let usage = usage(
            r#"{"groups":[{"displayName":"All Models","buckets":[
                {"bucketId":"gemini-3.1-pro-high","displayName":"Gemini 3.1 Pro (High)","remainingFraction":1},
                {"bucketId":"gemini-3.8-flash-low","displayName":"Gemini 3.8 Flash (Low)","remainingFraction":0.4,"resetTime":"2026-12-27T00:00:00Z"},
                {"bucketId":"gemini-3.8-flash-high","displayName":"Gemini 3.8 Flash (High)","remainingFraction":0.9},
                {"bucketId":"claude-opus-5-5-max","displayName":"Claude Opus 5.5 (Max)","remainingFraction":1},
                {"bucketId":"claude-sonnet-5-5-low","displayName":"Claude Sonnet 5.5 (Low)","remainingFraction":1},
                {"bucketId":"tab-complete","remainingFraction":1}]}]}"#,
        );
        assert!(usage.primary.is_none() && usage.secondary.is_none());
        let rows: Vec<_> = usage
            .extra_rate_windows
            .iter()
            .map(|row| {
                let window = row.window.as_ref().unwrap();
                (
                    row.id.as_deref().unwrap(),
                    row.title.as_deref().unwrap(),
                    window.used_percent,
                    window.resets_at.as_deref(),
                    window.window_minutes,
                )
            })
            .collect();
        assert_eq!(
            rows,
            [
                (
                    "antigravity-gemini",
                    "Gemini",
                    Some(60),
                    Some("2026-12-27T00:00:00Z"),
                    None
                ),
                ("antigravity-claude-gpt", "Claude/GPT", Some(0), None, None),
                ("antigravity-all-models", "All Models", Some(0), None, None),
            ]
        );
    }

    #[test]
    fn equally_spent_models_keep_the_later_reset_in_any_order() {
        let pro = r#"{"bucketId":"gemini-3.1-pro-high","remainingFraction":0.4}"#;
        let flash = r#"{"bucketId":"gemini-3.8-flash-low","remainingFraction":0.4,"resetTime":"2026-12-27T00:00:00Z"}"#;
        let later = r#"{"bucketId":"gemini-4-neon-low","remainingFraction":0.4,"resetTime":"2026-12-30T00:00:00Z"}"#;
        for (buckets, reset) in [
            ([pro, flash], "2026-12-27T00:00:00Z"),
            ([flash, pro], "2026-12-27T00:00:00Z"),
            ([flash, later], "2026-12-30T00:00:00Z"),
            ([later, flash], "2026-12-30T00:00:00Z"),
        ] {
            let usage = usage(&format!(
                r#"{{"groups":[{{"displayName":"All Models","buckets":[{}]}}]}}"#,
                buckets.join(",")
            ));
            assert_eq!(usage.extra_rate_windows.len(), 1);
            let window = usage.extra_rate_windows[0].window.as_ref().unwrap();
            assert_eq!(window.used_percent, Some(60));
            assert_eq!(window.resets_at.as_deref(), Some(reset), "{buckets:?}");
        }
    }

    /// A bucket that has not started reports its reset as the epoch.
    #[test]
    fn an_epoch_reset_is_no_reset() {
        let usage = usage(
            r#"{"groups":[{"displayName":"Gemini","buckets":[
                {"window":"5h","remainingFraction":1,"resetTime":"1970-01-01T00:00:00Z"},
                {"window":"weekly","resetTime":"1970-01-01T00:00:00Z"}]}]}"#,
        );
        let session = usage.primary.unwrap();
        assert_eq!(session.used_percent, Some(0));
        assert_eq!(session.resets_at, None);
        assert!(
            usage.secondary.is_none(),
            "no remainder and no reset is unread"
        );
    }

    #[test]
    fn the_agent_is_the_hubs() {
        let agent = user_agent();
        assert!(agent.starts_with("antigravity/hub/2.38.0 "), "{agent}");
        assert!(
            !agent.contains("macos") && !agent.contains("x86_64"),
            "{agent}"
        );
    }

    #[test]
    fn a_dropped_zero_is_a_spent_bucket_and_a_disabled_one_counts_for_nothing() {
        let usage = usage(
            r#"{"buckets":[
                {"window":"5h","resetTime":"2026-12-01T00:00:00Z"},
                {"window":"weekly","disabled":true,"remainingFraction":0.2}]}"#,
        );
        assert_eq!(usage.primary.unwrap().used_percent, Some(100));
        assert!(usage.secondary.is_none());
    }

    #[test]
    fn a_disabled_bucket_does_not_hide_the_one_behind_it() {
        let usage = usage(
            r#"{"buckets":[
                {"window":"5h","disabled":true,"remainingFraction":0.9},
                {"window":"5h","remainingFraction":0.5}]}"#,
        );
        assert_eq!(usage.primary.unwrap().used_percent, Some(50));
    }

    #[test]
    fn a_lapsed_sign_in_is_never_sent() {
        let now = DateTime::parse_from_rfc3339("2026-11-06T12:00:00Z")
            .unwrap()
            .with_timezone(&Utc);
        let raw =
            |expiry: &str| format!(r#"{{"token":{{"access_token":"a","expiry":"{expiry}"}}}}"#);
        let state = |raw: &str| SignIn::parse(raw).map(|sign_in| sign_in.state(now));
        assert_eq!(state(&raw("2026-11-06T13:00:00Z")), Some(fresh("a")));
        assert_eq!(state(&raw("2026-11-06T11:00:00Z")), Some(Login::Lapsed));
        assert_eq!(state(r#"{"access_token":"b"}"#), Some(fresh("b")));
        assert_eq!(state(r#"{"token":{}}"#), None);
    }

    #[test]
    fn a_live_token_is_found_behind_a_lapsed_or_unreadable_store() {
        let now = Utc::now();
        let raw = |token: &str, minutes: i64| {
            let expiry = (now + chrono::Duration::minutes(minutes)).to_rfc3339();
            format!(
                r#"{{"token":{{"access_token":"{token}","expiry":"{expiry}"}},"unified":true}}"#
            )
        };
        let read = |stores: Vec<String>| found(stores.into_iter(), now);
        assert_eq!(
            read(vec![raw("old", -60), "{}".into(), raw("new", 30)]),
            fresh("new")
        );
        assert_eq!(read(vec![raw("old", -60), "{}".into()]), Login::Lapsed);
        assert_eq!(read(vec!["{}".into()]), Login::Absent);
    }

    /// As `agy` 1.6.2 saves one and remuda stores it.
    fn saved(name: &str, minutes: i64) -> String {
        let expiry = (Utc::now() + chrono::Duration::minutes(minutes)).to_rfc3339();
        json!({
            "token": {
                "access_token": format!("ya29.{name}"),
                "token_type": "Bearer",
                "refresh_token": format!("1//{name}"),
                "expiry": expiry,
            },
            "auth_method": "consumer",
            "unified": true,
            "id_token_email": format!("{name}@Example.com"),
            "tier_display_name": "g1-ultra-lite-tier",
        })
        .to_string()
    }

    #[test]
    fn another_accounts_live_token_never_stands_in_for_a_lapsed_login() {
        let pick = |stores: Vec<String>| chosen(stores.into_iter(), Utc::now()).unwrap();
        let login = pick(vec![saved("Work", -5), saved("perso", 30)]);
        assert_eq!(login.account().as_deref(), Some("work@example.com"));
        assert_eq!(login.state(Utc::now()), Login::Lapsed);
        let login = pick(vec![
            saved("Work", -5),
            saved("perso", 30),
            saved("work", 30),
        ]);
        assert_eq!(login.access(), Some("ya29.work"));
        let login = pick(vec![saved("work", 5), saved("perso", 30)]);
        assert_eq!(login.access(), Some("ya29.work"));
    }

    #[test]
    fn a_store_agy_trusts_is_read_before_one_it_ignores() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("antigravity-cli");
        std::fs::create_dir_all(&dir).unwrap();
        let [ring, old_ring] = KEYRING_USERS.map(Store::Keyring);
        let [file, old_file] = SIGN_IN_FILES.map(Store::File);
        assert_eq!(stores(Some(&dir)), [old_ring, old_file, ring, file]);
        std::fs::write(dir.join("antigravity-oauth-token-unified-session"), "").unwrap();
        assert_eq!(stores(Some(&dir)), [file, old_ring, old_file, ring]);
        std::fs::write(tmp.path().join("antigravity-unified-session"), "").unwrap();
        assert_eq!(stores(Some(&dir)), [ring, file, old_ring, old_file]);
        assert_eq!(stores(None), [old_ring, old_file, ring, file]);
    }

    #[test]
    fn the_live_login_is_found_in_the_store_after_its_token_was_renewed() {
        let store = crate::credentials::tests::temp_store("agy");
        for name in ["perso", "work"] {
            let account = format!("{name}@example.com");
            crate::credentials::tests::put(&store, "antigravity", name, &saved(name, 30), &account);
        }
        let entries = crate::credentials::read_provider(&store, "antigravity").entries;
        let mut live: Value = serde_json::from_str(&saved("work", 60)).unwrap();
        live["token"]["access_token"] = json!("ya29.newer");
        let matched = |live: &Value| {
            let live = live_from(&SignIn::parse(&live.to_string()).unwrap());
            crate::credentials::resolve(Some(&live), &entries, stored_tokens)
        };
        assert_eq!(matched(&live).live, Some(1));
        assert_eq!(matched(&live).others, [0]);
        live["token"]["refresh_token"] = json!("1//newer");
        assert_eq!(matched(&live).live, Some(1), "by its address");
        live["id_token_email"] = json!("else@example.com");
        assert_eq!(matched(&live).live, None);
        let _ = std::fs::remove_dir_all(store);
    }

    /// Answers `answers` in turn on the loopback, and returns what was asked.
    fn mock(answers: Vec<(u16, &'static str)>) -> (String, std::thread::JoinHandle<Vec<String>>) {
        use std::io::{BufRead, BufReader, Read, Write};
        let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let served = std::thread::spawn(move || {
            let mut asked = Vec::new();
            for (status, body) in answers {
                let (stream, _) = listener.accept().unwrap();
                let mut reader = BufReader::new(stream);
                let (mut head, mut length) = (String::new(), 0);
                loop {
                    let mut line = String::new();
                    reader.read_line(&mut line).unwrap();
                    if line.trim().is_empty() {
                        break;
                    }
                    let lower = line.to_lowercase();
                    if let Some(n) = lower.strip_prefix("content-length:") {
                        length = n.trim().parse().unwrap();
                    }
                    head.push_str(&line);
                }
                let mut sent = vec![0; length];
                reader.read_exact(&mut sent).unwrap();
                asked.push(head + &String::from_utf8(sent).unwrap());
                write!(
                    reader.get_mut(),
                    "HTTP/1.1 {status} X\r\ncontent-type: application/json\r\nconnection: close\r\ncontent-length: {}\r\n\r\n{body}",
                    body.len()
                )
                .unwrap();
            }
            asked
        });
        (base, served)
    }

    #[test]
    fn a_stored_login_is_asked_with_its_own_token() {
        let (base, served) = mock(vec![
            (
                200,
                r#"{"paidTier":{"id":"g1-pro-tier"},"cloudaicompanionProject":"p-7"}"#,
            ),
            (
                200,
                r#"{"buckets":[{"window":"5h","remainingFraction":0.75,"resetTime":"2030-01-01T00:00:00Z"}]}"#,
            ),
        ]);
        let text = saved("perso", 30);
        let payload = fetch_stored_at(&base, &text, Duration::from_secs(5), Utc::now()).unwrap();
        assert_eq!(payload.credential.state, None);
        assert_eq!(payload.credential.plan_weight, Some(1.0));
        let usage = payload.usage.unwrap();
        assert_eq!(usage.login_method.as_deref(), Some("Pro"));
        assert_eq!(usage.primary.unwrap().used_percent, Some(25));
        let asked = served.join().unwrap();
        assert!(asked[0].starts_with("POST /v1internal:loadCodeAssist "));
        assert!(asked[1].contains(r#"{"project":"p-7"}"#), "{}", asked[1]);
        for request in &asked {
            assert!(request.contains("Bearer ya29.perso"), "{request}");
            assert!(!request.contains("1//"), "the refresh token was sent");
        }
    }

    #[test]
    fn a_consumer_gets_the_exhausted_weekly_quota_on_its_own_project() {
        let (base, served) = mock(vec![
            (
                200,
                r#"{"paidTier":{"id":"free-tier"},"cloudaicompanionProject":"starter"}"#,
            ),
            (
                200,
                r#"{"groups":[{"displayName":"Gemini Models","buckets":[{
                "bucketId":"gemini-weekly","window":"weekly","remainingFraction":0,
                "resetTime":"2030-01-03T12:04:16Z"}]}]}"#,
            ),
        ]);
        let text = r#"{"auth_method":"consumer","token":{"access_token":"sample"}}"#;
        let sign_in = SignIn::parse(text).unwrap();
        assert!(matches!(
            sign_in.state(Utc::now()),
            Login::Fresh { consumer: true, .. }
        ));
        let usage = fetch_stored_at(&base, text, Duration::from_secs(5), Utc::now())
            .unwrap()
            .usage
            .unwrap();
        let asked = served.join().unwrap();
        for request in &asked {
            assert!(
                request
                    .to_lowercase()
                    .contains("x-aicode-account-track: consumer\r\n")
            );
        }
        assert!(asked[1].contains(r#"{"project":"starter"}"#));
        assert!(usage.primary.is_none() && usage.extra_rate_windows.is_empty());
        let week = usage.secondary.unwrap();
        assert_eq!(week.used_percent, Some(100));
        assert_eq!(week.resets_at.as_deref(), Some("2030-01-03T12:04:16Z"));
    }

    #[test]
    fn other_logins_do_not_claim_the_consumer_track() {
        for method in [None, Some("enterprise")] {
            let (base, served) = mock(vec![(200, "{}"), (200, "{}")]);
            let mut login = json!({"access_token":"sample"});
            if let Some(method) = method {
                login["auth_method"] = json!(method);
            }
            fetch_stored_at(
                &base,
                &login.to_string(),
                Duration::from_secs(5),
                Utc::now(),
            )
            .unwrap();
            for request in served.join().unwrap() {
                assert!(!request.to_lowercase().contains("x-aicode-account-track:"));
            }
        }
    }

    #[test]
    fn a_stored_login_google_refuses_is_remudas_to_refresh() {
        let (base, served) = mock(vec![(401, "{}")]);
        let text = saved("perso", 30);
        let err = fetch_stored_at(&base, &text, Duration::from_secs(5), Utc::now()).unwrap_err();
        served.join().unwrap();
        let err = format!("{err:#}");
        assert!(err.contains("remuda refresh"), "{err}");
        assert!(!err.contains("ya29"), "{err}");
    }

    #[test]
    fn a_lapsed_stored_login_is_not_asked_and_keeps_its_plan() {
        let now = Utc::now();
        let (lapsed, live) = (saved("perso", -5), saved("perso", 5));
        let payload = fetch_stored_at("http://127.0.0.1:9", &lapsed, Duration::ZERO, now).unwrap();
        assert_eq!(payload.credential.state, Some(CredentialState::Expired));
        assert_eq!(payload.credential.plan_weight, Some(5.0));
        assert_eq!(
            payload.usage.unwrap().login_method.as_deref(),
            Some("Ultra 5x")
        );
        assert_eq!(
            check_stored(&lapsed, now).unwrap(),
            Some(CredentialState::Expired)
        );
        assert_eq!(check_stored(&live, now).unwrap(), None);
        for broken in ["{}", "not json"] {
            let err = check_stored(broken, now).unwrap_err().to_string();
            assert_eq!(err, "the stored credential holds no token");
            assert_eq!(stored_tokens(broken), LoginTokens::default());
        }
    }

    #[test]
    fn a_lapsed_login_is_renewed_and_a_failed_renewal_waits() {
        let renewals = std::cell::Cell::new(0);
        let store = std::cell::RefCell::new(raw_login(-60));
        let failed_at = Mutex::new(None);
        let start = Instant::now();
        let took = Duration::from_secs(20);
        let ask = |after: Duration, renewed: Option<i64>| {
            let clock = std::cell::Cell::new(start + after);
            renewed_login(
                || found(std::iter::once(store.borrow().clone()), Utc::now()),
                || {
                    renewals.set(renewals.get() + 1);
                    clock.set(clock.get() + took);
                    if let Some(minutes) = renewed {
                        *store.borrow_mut() = raw_login(minutes);
                    }
                },
                &failed_at,
                || clock.get(),
            )
        };
        assert_eq!(ask(Duration::ZERO, None), Login::Lapsed);
        assert_eq!(ask(RENEWAL_RETRY, Some(60)), Login::Lapsed);
        assert_eq!(renewals.get(), 1, "the wait starts when the renewal fails");
        assert_eq!(ask(RENEWAL_RETRY + took, Some(60)), fresh("a"));
        assert_eq!(ask(RENEWAL_RETRY, Some(60)), fresh("a"));
        assert_eq!(renewals.get(), 2, "a live token is left alone");
        *store.borrow_mut() = raw_login(-1);
        assert_eq!(ask(RENEWAL_RETRY, Some(60)), fresh("a"));
        assert_eq!(renewals.get(), 3, "a success clears the wait");
        *store.borrow_mut() = "{}".into();
        assert_eq!(ask(RENEWAL_RETRY, Some(60)), Login::Absent);
        assert_eq!(renewals.get(), 3, "no login is nothing to renew");
    }

    fn raw_login(minutes: i64) -> String {
        let expiry = (Utc::now() + chrono::Duration::minutes(minutes)).to_rfc3339();
        format!(r#"{{"token":{{"access_token":"a","expiry":"{expiry}"}}}}"#)
    }
}
