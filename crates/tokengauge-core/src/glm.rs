//! Native z.ai / GLM Coding Plan usage fetcher (zcode.z.ai).
//!
//! Unlike Claude/Codex, z.ai has no local CLI credential file: the GLM Coding
//! Plan is consumed through an Anthropic-compatible base URL, and usage lives at
//! a separate monitor endpoint. So TokenGauge reads the API key from the
//! `Z_AI_API_KEY` env var (legacy `ZAI_API_TOKEN`) and queries the quota
//! endpoint directly. Set `Z_AI_API_HOST` (or the full `Z_AI_QUOTA_URL`) to
//! target the China BigModel region (`open.bigmodel.cn`).

use std::time::Duration;

use anyhow::{Context, Result, anyhow};
use chrono::{DateTime, TimeDelta, Utc};
use serde::Deserialize;
use serde_json::Value;

use crate::credentials::{LiveLogin, key_login, stored_key};
use crate::provider::{check_status, epoch_to_rfc3339, json_num};
use crate::{ProviderPayload, UsageSnapshot, UsageWindow, http_client, pct_u8};

const DEFAULT_QUOTA_URL: &str = "https://api.z.ai/api/monitor/usage/quota/limit";
const API_KEY_ENVS: &[&str] = &["Z_AI_API_KEY", "ZAI_API_TOKEN"];

// ---------------------------------------------------------------------------
// Auth + endpoint (env only - no CLI file to read)
// ---------------------------------------------------------------------------

fn env_clean(name: &str) -> Option<String> {
    let value = std::env::var(name).ok()?;
    let trimmed = value.trim().to_string();
    (!trimmed.is_empty()).then_some(trimmed)
}

fn api_key() -> Result<String> {
    API_KEY_ENVS
        .iter()
        .find_map(|name| env_clean(name))
        .ok_or_else(|| anyhow!("z.ai key missing - set Z_AI_API_KEY"))
}

fn quota_url() -> String {
    if let Some(url) = env_clean("Z_AI_QUOTA_URL") {
        return url;
    }
    if let Some(host) = env_clean("Z_AI_API_HOST") {
        let host = host.trim_end_matches('/');
        let host = host.strip_prefix("https://").unwrap_or(host);
        return format!("https://{host}/api/monitor/usage/quota/limit");
    }
    DEFAULT_QUOTA_URL.to_string()
}

// ---------------------------------------------------------------------------
// Wire response
// ---------------------------------------------------------------------------

#[derive(Deserialize)]
struct QuotaResponse {
    #[serde(default)]
    code: Option<i64>,
    #[serde(default, alias = "msg")]
    message: Option<String>,
    #[serde(default)]
    data: Option<QuotaData>,
    /// Legacy shape put the limits at the top level.
    #[serde(default, deserialize_with = "crate::provider::lenient_opt_list")]
    limits: Option<Vec<Limit>>,
}

#[derive(Deserialize)]
struct QuotaData {
    #[serde(
        default,
        alias = "planName",
        alias = "plan",
        alias = "plan_type",
        alias = "packageName"
    )]
    plan_name: Option<String>,
    #[serde(default)]
    level: Option<Value>,
    #[serde(default, deserialize_with = "crate::provider::lenient_opt_list")]
    limits: Option<Vec<Limit>>,
}

/// An individual Coding Plan's tier and its weekly credits in thousands, the
/// unit z.ai sells every plan in: Lite 10,000, Pro 60,000, Max 140,000. A
/// team seat is sold in the same unit (66,000 and 155,000) but its `level`
/// has not been seen, so it reads as sent and has no weight.
fn tier(raw: &str) -> Option<(&'static str, f64)> {
    let (name, id) = match raw.trim().to_ascii_lowercase().as_str() {
        "lite" => ("Lite", "lite"),
        "pro" => ("Pro", "pro"),
        "max" => ("Max", "max"),
        _ => return None,
    };
    Some((name, inferfolio::catalog::weight("glm", id)?))
}

/// The plan's label and weight: `level` names the tier, and `planName` is
/// read the same way when it carries one, else shown as it is.
fn plan(data: &QuotaData) -> (Option<String>, Option<f64>) {
    let level = match &data.level {
        Some(Value::String(s)) if !s.trim().is_empty() => Some(s.trim().to_string()),
        Some(Value::Number(n)) => Some(n.to_string()),
        _ => None,
    };
    let name = data
        .plan_name
        .as_deref()
        .map(str::trim)
        .filter(|n| !n.is_empty());
    match level
        .as_deref()
        .and_then(tier)
        .or_else(|| name.and_then(tier))
    {
        Some((tier, weight)) => (Some(format!("GLM Coding {tier}")), Some(weight)),
        None => (name.map(str::to_string).or(level), None),
    }
}

/// Numeric fields arrive as JSON numbers or strings depending on API version.
#[derive(Deserialize)]
struct Limit {
    #[serde(default, rename = "type")]
    kind: Option<String>,
    #[serde(default)]
    usage: Option<Value>,
    #[serde(default)]
    used: Option<Value>,
    #[serde(default, alias = "currentValue")]
    current_value: Option<Value>,
    #[serde(default)]
    limit: Option<Value>,
    #[serde(default)]
    remaining: Option<Value>,
    #[serde(default)]
    percentage: Option<Value>,
    #[serde(default)]
    unit: Option<Value>,
    #[serde(default)]
    number: Option<Value>,
    #[serde(default, alias = "resetAt")]
    reset_at: Option<String>,
    #[serde(default, rename = "nextResetTime", alias = "next_reset_time")]
    next_reset_time: Option<Value>,
}

/// A consumption quota, as opposed to the time-based limit. Credit-based Coding
/// Plans (lite / standard / pro) spend `CREDIT_LIMIT` entries where token plans
/// spend `TOKENS_LIMIT`; both are the same kind of gauge and share the slots.
fn is_quota_limit(l: &Limit) -> bool {
    l.kind
        .as_deref()
        .map(|k| {
            let k = k.to_uppercase();
            k.contains("TOKEN") || k.contains("CREDIT")
        })
        .unwrap_or(false)
}

/// Window length in minutes from the `unit`/`number` pair (1=days, 3=hours,
/// 5=minutes, 6=weeks).
fn window_minutes(l: &Limit) -> Option<u32> {
    let unit = l.unit.as_ref().and_then(json_num)? as i64;
    let per = match unit {
        1 => 1440.0,
        3 => 60.0,
        5 => 1.0,
        6 => 10080.0,
        _ => return None,
    };
    let number = l
        .number
        .as_ref()
        .and_then(json_num)
        .filter(|n| *n > 0.0)
        .unwrap_or(1.0);
    let minutes = per * number;
    (minutes > 0.0).then_some(minutes.round() as u32)
}

/// Percent used: prefer an explicit `percentage`; else derive from limit and
/// used/remaining/currentValue. z.ai omits fields rather than sending zeros, so
/// a missing basis yields None (never a false 100%).
fn used_percent(l: &Limit) -> Option<u8> {
    if let Some(percent) = l.percentage.as_ref().and_then(json_num) {
        return Some(pct_u8(percent));
    }
    let total = l
        .limit
        .as_ref()
        .and_then(json_num)
        .or_else(|| l.usage.as_ref().and_then(json_num))
        .filter(|t| *t > 0.0)?;
    let used = match (
        l.used.as_ref().and_then(json_num),
        l.remaining.as_ref().and_then(json_num),
        l.current_value.as_ref().and_then(json_num),
    ) {
        (Some(used), _, _) => used,
        (None, Some(remaining), current) => (total - remaining).max(current.unwrap_or(0.0)),
        (None, None, Some(current)) => current,
        (None, None, None) => return None,
    };
    Some(pct_u8(used / total * 100.0))
}

/// A window of length N cannot reset more than N from now. z.ai reports a
/// five-hour Coding Plan quota resetting ten hours out, and the countdown is
/// measured against the instant rather than the label, so the row reads
/// "Resets in 9h 40m" under a heading that says 5-hour. Drop an instant the
/// window cannot reach rather than guess a timezone correction: the gauge is
/// still good, only its countdown was not.
fn plausible_reset(resets_at: &str, window_minutes: Option<u32>, now: DateTime<Utc>) -> bool {
    let (Some(minutes), Ok(at)) = (window_minutes, DateTime::parse_from_rfc3339(resets_at)) else {
        return true;
    };
    at.with_timezone(&Utc) <= now + TimeDelta::minutes(i64::from(minutes) + 1)
}

fn to_window(l: &Limit, now: DateTime<Utc>) -> Option<UsageWindow> {
    let used_percent = used_percent(l)?;
    let window_minutes = window_minutes(l);
    let resets_at = l
        .reset_at
        .clone()
        .or_else(|| {
            l.next_reset_time
                .as_ref()
                .and_then(json_num)
                .and_then(epoch_to_rfc3339)
        })
        .filter(|at| plausible_reset(at, window_minutes, now));
    Some(UsageWindow {
        used_percent: Some(used_percent),
        reset_description: None,
        resets_at,
        window_minutes,
        burn: None,
        opened_at: None,
    })
}

fn to_payload(resp: QuotaResponse, now: DateTime<Utc>) -> Result<ProviderPayload> {
    if let Some(code) = resp.code
        && code != 0
        && code != 200
    {
        let message = resp
            .message
            .filter(|m| !m.trim().is_empty())
            .unwrap_or_else(|| format!("code {code}"));
        return Err(anyhow!("z.ai error: {message}"));
    }

    let (plan, weight) = resp.data.as_ref().map(plan).unwrap_or_default();
    let limits = resp
        .data
        .and_then(|d| d.limits)
        .or(resp.limits)
        .unwrap_or_default();

    // Fixed semantic slots matching window_labels("glm"): weekly quota primary,
    // time-based limit 30-day secondary, 5-hour quota tertiary. Quotas are
    // classified by window duration so each lands under the right label: a short
    // rolling quota fills the 5-hour slot and is never promoted into "Weekly". A
    // quota whose duration metadata is missing falls back to the weekly slot.
    // Only limits that map to a usable window count.
    const SHORT_WINDOW_MAX_MINUTES: u32 = 1440; // under a day = the 5-hour rolling quota
    let mut quotas: Vec<&Limit> = limits
        .iter()
        .filter(|l| is_quota_limit(l) && to_window(l, now).is_some())
        .collect();
    quotas.sort_by_key(|l| std::cmp::Reverse(window_minutes(l).unwrap_or(0)));
    let time_limit = limits
        .iter()
        .find(|l| !is_quota_limit(l) && to_window(l, now).is_some());

    let short_quota = quotas
        .iter()
        .copied()
        .find(|l| window_minutes(l).is_some_and(|m| m < SHORT_WINDOW_MAX_MINUTES));
    let weekly_quota = quotas
        .iter()
        .copied()
        .find(|l| window_minutes(l).is_none_or(|m| m >= SHORT_WINDOW_MAX_MINUTES));

    let primary = weekly_quota.and_then(|l| to_window(l, now));
    let secondary = time_limit.and_then(|l| to_window(l, now));
    let tertiary = short_quota.and_then(|l| to_window(l, now));

    if primary.is_none() && secondary.is_none() && tertiary.is_none() {
        return Err(anyhow!("z.ai returned no usage - check region/token"));
    }

    let mut payload = ProviderPayload::live(
        "glm",
        "z.ai",
        UsageSnapshot {
            primary,
            secondary,
            tertiary,
            login_method: plan,
            ..UsageSnapshot::at(now)
        },
    );
    payload.credential.plan_weight = weight;
    Ok(payload)
}

pub(crate) fn fetch(timeout: Duration) -> Result<Vec<ProviderPayload>> {
    let now = Utc::now();
    let key = api_key()?;
    Ok(vec![usage_for(
        &key,
        timeout,
        now,
        "check Z_AI_API_KEY (legacy ZAI_API_TOKEN)",
    )?])
}

pub(crate) fn live_login() -> LiveLogin {
    key_login(api_key().ok())
}

pub(crate) fn fetch_stored(
    text: &str,
    timeout: Duration,
    now: DateTime<Utc>,
) -> Result<ProviderPayload> {
    usage_for(
        &stored_key(text)?,
        timeout,
        now,
        "z.ai refused the stored key (`remuda login -p glm` replaces it)",
    )
}

fn usage_for(
    key: &str,
    timeout: Duration,
    now: DateTime<Utc>,
    unauthorized_hint: &str,
) -> Result<ProviderPayload> {
    let url = quota_url();
    if !url.starts_with("https://") {
        return Err(anyhow!("z.ai quota URL must use HTTPS"));
    }

    let client = http_client(timeout)?;
    let resp = client
        .get(&url)
        .header("authorization", format!("Bearer {key}"))
        .header("accept", "application/json")
        .send()
        .context("z.ai usage request failed")?;

    check_status(resp.status(), "z.ai", unauthorized_hint)?;

    // A wrong region often answers 200 with an empty body.
    let text = resp.text().context("z.ai usage read failed")?;
    if text.trim().is_empty() {
        return Err(anyhow!("z.ai empty response - check region/token"));
    }
    let body: QuotaResponse = serde_json::from_str(&text).context("z.ai usage JSON was invalid")?;
    to_payload(body, now).map_err(|err| without_key(err, key))
}

/// z.ai's `msg` can quote the key the request was sent with, and the error
/// lands in the snapshot as a `stale_reason`.
fn without_key(err: anyhow::Error, key: &str) -> anyhow::Error {
    let message = err.to_string();
    if key.is_empty() || !message.contains(key) {
        return err;
    }
    anyhow!(message.replace(key, "[key]"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn resp(json: &str) -> QuotaResponse {
        serde_json::from_str(json).expect("fixture parses")
    }

    #[test]
    fn maps_two_token_windows() {
        let body = resp(
            r#"{
                "code": 0,
                "data": {
                    "planName": "GLM Coding Plan",
                    "limits": [
                        {"type": "TOKENS_LIMIT", "percentage": 30,
                         "unit": 3, "number": 5, "nextResetTime": 1893456000000},
                        {"type": "TOKENS_LIMIT", "percentage": 80, "unit": 6, "number": 1},
                        {"type": "TIME_LIMIT", "limit": 100, "used": 10, "unit": 1, "number": 30}
                    ]
                }
            }"#,
        );
        let payload = to_payload(body, Utc::now()).unwrap();
        let usage = payload.usage.unwrap();
        // Slot contract: longest token (weekly, 10080m) primary, time limit
        // (30 days, 43200m) secondary, shorter token (5h, 300m) tertiary.
        let primary = usage.primary.unwrap();
        assert_eq!(primary.used_percent, Some(80));
        assert_eq!(primary.window_minutes, Some(10080));
        let secondary = usage.secondary.unwrap();
        assert_eq!(secondary.used_percent, Some(10));
        assert_eq!(secondary.window_minutes, Some(43200));
        let tertiary = usage.tertiary.unwrap();
        assert_eq!(tertiary.used_percent, Some(30));
        assert_eq!(tertiary.window_minutes, Some(300));
        assert_eq!(usage.login_method.as_deref(), Some("GLM Coding Plan"));
    }

    #[test]
    fn a_malformed_limit_costs_only_itself() {
        let body = resp(
            r#"{
                "code": 0,
                "data": {
                    "limits": [
                        {"type": 3, "percentage": 99, "resetAt": 1893456000},
                        {"type": "TOKENS_LIMIT", "percentage": 30, "unit": 3, "number": 5}
                    ]
                }
            }"#,
        );
        let usage = to_payload(body, Utc::now()).unwrap().usage.unwrap();
        assert_eq!(usage.tertiary.unwrap().used_percent, Some(30));
    }

    /// Plans weigh by their weekly credits, so a Max and a Lite are 14 to 1.
    #[test]
    fn a_plan_weighs_its_weekly_credits() {
        let plan_of = |data: &str| {
            let body = resp(&format!(
                r#"{{"code":0,"data":{{{data},"limits":[
                    {{"type":"TOKENS_LIMIT","percentage":30,"unit":6,"number":1}}]}}}}"#
            ));
            let payload = to_payload(body, Utc::now()).unwrap();
            (
                payload.usage.unwrap().login_method,
                payload.credential.plan_weight,
            )
        };
        let sold = |label: &str, weight| (Some(label.to_string()), weight);
        assert_eq!(
            plan_of(r#""level":"lite""#),
            sold("GLM Coding Lite", Some(10.0))
        );
        assert_eq!(
            plan_of(r#""level":"Pro""#),
            sold("GLM Coding Pro", Some(60.0))
        );
        assert_eq!(
            plan_of(r#""level":"max","planName":"GLM Coding Plan""#),
            sold("GLM Coding Max", Some(140.0))
        );
        assert_eq!(
            plan_of(r#""planName":"Pro""#),
            sold("GLM Coding Pro", Some(60.0))
        );
        assert_eq!(
            plan_of(r#""planName":"GLM Coding Plan""#),
            sold("GLM Coding Plan", None)
        );
        assert_eq!(
            plan_of(r#""level":"team_premium""#),
            sold("team_premium", None)
        );
        assert_eq!(plan_of(r#""level":3"#), sold("3", None));
        assert_eq!(plan_of(r#""level":"""#), (None, None));
    }

    /// z.ai's recurring wire bug: the five-hour quota carries a reset twice its
    /// own window away. The gauge survives, the countdown does not.
    #[test]
    fn drops_a_reset_the_window_cannot_reach() {
        let now = Utc::now();
        let ten_hours_out = (now + TimeDelta::hours(10)).timestamp_millis();
        let body = resp(&format!(
            r#"{{"data": {{"limits": [
                {{"type": "TOKENS_LIMIT", "percentage": 30, "unit": 3, "number": 5,
                 "nextResetTime": {ten_hours_out}}}
            ]}}}}"#
        ));
        let usage = to_payload(body, now).unwrap().usage.unwrap();
        // A 300-minute quota is the short slot.
        let window = usage.tertiary.unwrap();
        assert_eq!(window.used_percent, Some(30));
        assert_eq!(window.window_minutes, Some(300));
        assert_eq!(window.resets_at, None);
    }

    #[test]
    fn keeps_a_reset_inside_the_window() {
        let now = Utc::now();
        let four_hours_out = (now + TimeDelta::hours(4)).timestamp_millis();
        let body = resp(&format!(
            r#"{{"data": {{"limits": [
                {{"type": "TOKENS_LIMIT", "percentage": 30, "unit": 3, "number": 5,
                 "nextResetTime": {four_hours_out}}}
            ]}}}}"#
        ));
        let usage = to_payload(body, now).unwrap().usage.unwrap();
        assert!(usage.tertiary.unwrap().resets_at.is_some());
    }

    /// Nothing bounds a window whose duration the payload never stated, so the
    /// instant is taken as given rather than dropped on a guess.
    #[test]
    fn keeps_a_far_reset_when_the_window_length_is_unknown() {
        let now = Utc::now();
        let far_out = (now + TimeDelta::days(40)).timestamp_millis();
        let body = resp(&format!(
            r#"{{"data": {{"limits": [
                {{"type": "TOKENS_LIMIT", "percentage": 30, "nextResetTime": {far_out}}}
            ]}}}}"#
        ));
        let usage = to_payload(body, now).unwrap().usage.unwrap();
        let window = usage.primary.unwrap();
        assert_eq!(window.window_minutes, None);
        assert!(window.resets_at.is_some());
    }

    #[test]
    fn derives_percent_from_limit_and_remaining() {
        let body = resp(
            r#"{"data": {"limits": [{"type": "TOKENS_LIMIT", "limit": 1000, "remaining": 250}]}}"#,
        );
        let usage = to_payload(body, Utc::now()).unwrap().usage.unwrap();
        assert_eq!(usage.primary.unwrap().used_percent, Some(75));
    }

    #[test]
    fn error_code_surfaces_message() {
        let body = resp(r#"{"code": 401, "message": "invalid token"}"#);
        let err = to_payload(body, Utc::now()).unwrap_err().to_string();
        assert!(err.contains("invalid token"), "{err}");
    }

    #[test]
    fn error_code_surfaces_msg_alias() {
        let body = resp(r#"{"code": 401, "msg": "bad key"}"#);
        let err = to_payload(body, Utc::now()).unwrap_err().to_string();
        assert!(err.contains("bad key"), "{err}");
    }

    #[test]
    fn an_error_quoting_the_key_does_not_carry_it() {
        let body = resp(r#"{"code": 1001, "msg": "key sk-zai-123.abc is not valid"}"#);
        let err = to_payload(body, Utc::now()).unwrap_err();
        let err = without_key(err, "sk-zai-123.abc").to_string();
        assert_eq!(err, "z.ai error: key [key] is not valid");
    }

    #[test]
    fn maps_time_limit_into_secondary() {
        let body = resp(
            r#"{"code": 0, "data": {"limits": [
                {"type": "TOKENS_LIMIT", "percentage": 80, "unit": 6, "number": 1},
                {"type": "TOKENS_LIMIT", "percentage": 30, "unit": 3, "number": 5},
                {"type": "TIME_LIMIT", "percentage": 10, "unit": 1, "number": 30}
            ]}}"#,
        );
        let usage = to_payload(body, Utc::now()).unwrap().usage.unwrap();
        // Longest token primary, time limit secondary, shorter token tertiary.
        assert_eq!(usage.primary.unwrap().used_percent, Some(80));
        assert_eq!(usage.secondary.unwrap().used_percent, Some(10));
        assert_eq!(usage.tertiary.unwrap().used_percent, Some(30));
    }

    #[test]
    fn lone_short_token_fills_the_tertiary_slot() {
        // Unusable weekly token plus a valid 5-hour token and a time limit: the
        // 5-hour quota stays in the tertiary slot, never promoted to "Weekly".
        let body = resp(
            r#"{"code": 0, "data": {"limits": [
                {"type": "TOKENS_LIMIT", "unit": 6, "number": 1},
                {"type": "TOKENS_LIMIT", "percentage": 40, "unit": 3, "number": 5},
                {"type": "TIME_LIMIT", "percentage": 10, "unit": 1, "number": 30}
            ]}}"#,
        );
        let usage = to_payload(body, Utc::now()).unwrap().usage.unwrap();
        assert!(usage.primary.is_none());
        assert_eq!(usage.secondary.unwrap().used_percent, Some(10));
        assert_eq!(usage.tertiary.unwrap().used_percent, Some(40));
    }

    #[test]
    fn unknown_short_window_is_not_promoted_to_weekly() {
        // Two short token windows (300m and 60m) and no weekly quota: the 5-hour
        // (300m) limit fills the tertiary slot; the 60m limit is not promoted
        // into the "Weekly" primary slot.
        let body = resp(
            r#"{"code": 0, "data": {"limits": [
                {"type": "TOKENS_LIMIT", "percentage": 50, "unit": 3, "number": 5},
                {"type": "TOKENS_LIMIT", "percentage": 20, "unit": 3, "number": 1}
            ]}}"#,
        );
        let usage = to_payload(body, Utc::now()).unwrap().usage.unwrap();
        assert!(usage.primary.is_none());
        assert_eq!(usage.tertiary.unwrap().used_percent, Some(50));
    }

    #[test]
    fn skips_unusable_first_limit() {
        // Longest limit has no derivable percent; the valid 5-hour quota lands in
        // the tertiary slot (its semantic label), leaving the Weekly slot empty.
        let body = resp(
            r#"{"code": 0, "data": {"limits": [
                {"type": "TOKENS_LIMIT", "unit": 6, "number": 1},
                {"type": "TOKENS_LIMIT", "percentage": 55, "unit": 3, "number": 5}
            ]}}"#,
        );
        let usage = to_payload(body, Utc::now()).unwrap().usage.unwrap();
        assert!(usage.primary.is_none());
        assert!(usage.secondary.is_none());
        assert_eq!(usage.tertiary.unwrap().used_percent, Some(55));
    }

    #[test]
    fn time_only_fills_the_secondary_slot() {
        // A lone time limit belongs in the 30-day (secondary) slot, not primary,
        // so it is never shown under the "Weekly" label.
        let body = resp(
            r#"{"code": 0, "data": {"limits": [
                {"type": "TIME_LIMIT", "percentage": 42, "unit": 1, "number": 30}
            ]}}"#,
        );
        let usage = to_payload(body, Utc::now()).unwrap().usage.unwrap();
        assert!(usage.primary.is_none());
        assert_eq!(usage.secondary.unwrap().used_percent, Some(42));
        assert!(usage.tertiary.is_none());
    }

    #[test]
    fn credit_plans_fill_the_quota_slots() {
        // Credit-based Coding Plans report CREDIT_LIMIT where token plans report
        // TOKENS_LIMIT. Treated as a time limit, the 5-hour credit window used to
        // take the 30-day slot and the plan read 0% used forever.
        let body = resp(
            r#"{"code": 0, "data": {"limits": [
                {"type": "CREDIT_LIMIT", "percentage": 65, "unit": 6, "number": 1},
                {"type": "CREDIT_LIMIT", "percentage": 25, "unit": 3, "number": 5},
                {"type": "TIME_LIMIT", "percentage": 10, "unit": 1, "number": 30}
            ]}}"#,
        );
        let usage = to_payload(body, Utc::now()).unwrap().usage.unwrap();
        assert_eq!(usage.primary.unwrap().used_percent, Some(65));
        assert_eq!(usage.secondary.unwrap().used_percent, Some(10));
        assert_eq!(usage.tertiary.unwrap().used_percent, Some(25));
    }

    #[test]
    fn empty_limits_is_error() {
        let body = resp(r#"{"code": 0, "data": {"limits": []}}"#);
        assert!(to_payload(body, Utc::now()).is_err());
    }
}
