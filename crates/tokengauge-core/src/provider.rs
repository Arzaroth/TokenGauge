//! The parts every provider fetcher does the same way.
//!
//! Five fetchers, five transports - a JSON API each for Claude, Codex, z.ai and
//! Kimi, and gRPC-web for Grok - but the same shape underneath: check the HTTP
//! outcome, pull numbers out of a loosely-typed body, turn an epoch into
//! RFC3339, and build a `ProviderPayload` whose write-side fields are all the
//! same constant. That last part is why this exists: each fetcher spelling out
//! `version: None, credits: None, error: None, stale: false` is four lines that
//! can only ever be wrong.
//!
//! Deliberately not a trait. Five one-implementor methods would force the gRPC
//! fetcher through a JSON-shaped interface it does not have, to save nothing.

use anyhow::{Result, anyhow};
use chrono::{DateTime, TimeZone, Utc};
use serde_json::Value;

use crate::{ProviderPayload, UsageSnapshot};

/// The HTTP outcome ladder. Only the auth hint differs per provider, so only
/// that is a parameter.
///
/// Three of the five reported a 429 as a bare `HTTP 429`, which reads like a
/// bug rather than "wait a moment" - the friendly wording Claude and Kimi
/// already had is now everyone's.
/// A literal key opencode or pi filed under one of `ids`, with the id it was
/// under. A pi `$VAR` or `!command` entry is pi's to resolve, and a key filed
/// under any other id belongs to a gateway and is never sent.
pub(crate) fn saved_api_key(ids: &[&str]) -> Result<Option<(String, String)>> {
    let pi_dir = std::env::var_os("PI_CODING_AGENT_DIR")
        .filter(|dir| !dir.is_empty())
        .map(std::path::PathBuf::from)
        .or_else(|| Some(dirs::home_dir()?.join(".pi").join("agent")));
    saved_api_key_in(
        &crate::opencode::database_path(),
        &crate::opencode::auth_path(),
        pi_dir.map(|dir| dir.join("auth.json")).as_deref(),
        ids,
        Utc::now().timestamp_millis(),
    )
}

/// opencode 2 reads its database once it has imported `auth.json`, so the
/// database answers for opencode then, and a stale `auth.json` beside it is
/// never asked. A database that cannot be read is an error, never a reason to
/// send the key opencode stopped using.
pub(crate) fn saved_api_key_in(
    database: &std::path::Path,
    opencode_auth: &std::path::Path,
    pi_auth: Option<&std::path::Path>,
    ids: &[&str],
    now_ms: i64,
) -> Result<Option<(String, String)>> {
    let from_file = |path: &std::path::Path| {
        let raw = std::fs::read_to_string(path).ok()?;
        saved_key_in(&raw, ids)
    };
    let opencode = match crate::opencode::database_login_for(database, ids, true, now_ms)? {
        Some(found) => found.and_then(|(login, id)| match login {
            crate::opencode::Login::Key(key) => Some((key, id)),
            crate::opencode::Login::Access(_) => None,
        }),
        None => from_file(opencode_auth),
    };
    Ok(opencode.or_else(|| pi_auth.and_then(from_file)))
}

fn saved_key_in(raw: &str, ids: &[&str]) -> Option<(String, String)> {
    let parsed: serde_json::Value = serde_json::from_str(raw).ok()?;
    ids.iter().find_map(|id| {
        let entry = parsed.get(id)?;
        // A sign-in's token is not the key this id's API takes, and a `wellknown`
        // entry's `key` names a variable.
        if matches!(
            entry.get("type").and_then(serde_json::Value::as_str),
            Some("oauth" | "wellknown")
        ) {
            return None;
        }
        let key = ["key", "apiKey", "token"]
            .iter()
            .find_map(|field| entry.get(field)?.as_str())?
            .trim();
        (!key.is_empty() && !key.starts_with(['!', '$']))
            .then(|| (key.to_string(), (*id).to_string()))
    })
}

/// Base64url, unpadded, which is how a JWT segment is encoded. Written out
/// because this is the only base64 in the crate and the alternative is a
/// dependency for twenty lines. `+` and `/` are accepted too, so a token
/// encoded with the standard alphabet still reads.
pub(crate) fn base64_decode(s: &str) -> Option<Vec<u8>> {
    fn sextet(b: u8) -> Option<u32> {
        Some(match b {
            b'A'..=b'Z' => u32::from(b - b'A'),
            b'a'..=b'z' => u32::from(b - b'a') + 26,
            b'0'..=b'9' => u32::from(b - b'0') + 52,
            b'-' | b'+' => 62,
            b'_' | b'/' => 63,
            _ => return None,
        })
    }
    let mut out = Vec::with_capacity(s.len() * 3 / 4);
    let (mut acc, mut bits) = (0u32, 0u32);
    for byte in s.bytes().filter(|b| *b != b'=') {
        acc = (acc << 6) | sextet(byte)?;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
        }
    }
    Some(out)
}

/// Base64url, unpadded: [`base64_decode`]'s other half.
pub(crate) fn base64_encode(bytes: &[u8]) -> String {
    const ALPHABET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let mut buf = [0u8; 3];
        buf[..chunk.len()].copy_from_slice(chunk);
        let n = u32::from_be_bytes([0, buf[0], buf[1], buf[2]]);
        for i in 0..chunk.len() + 1 {
            out.push(ALPHABET[((n >> (18 - 6 * i)) & 0x3f) as usize] as char);
        }
    }
    out
}

/// A JWT's payload claims. `None` for an opaque or malformed token, which is
/// never treated as a bad credential on its own - two providers now read a
/// claim off a token that may legitimately not be a JWT at all.
pub(crate) fn jwt_claims(token: &str) -> Option<serde_json::Value> {
    serde_json::from_slice(&base64_decode(token.split('.').nth(1)?)?).ok()
}

/// An unsigned JWT carrying `claims`, for tests.
#[cfg(test)]
pub(crate) fn fake_jwt(claims: &str) -> String {
    const ALPHABET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut payload = String::new();
    for chunk in claims.as_bytes().chunks(3) {
        let mut buf = [0u8; 3];
        buf[..chunk.len()].copy_from_slice(chunk);
        let n = u32::from_be_bytes([0, buf[0], buf[1], buf[2]]);
        for i in 0..chunk.len() + 1 {
            payload.push(ALPHABET[((n >> (18 - 6 * i)) & 0x3f) as usize] as char);
        }
    }
    format!("header.{payload}.signature")
}

/// The longest a `Retry-After` is taken at its word.
pub(crate) const LONGEST_HOLD: chrono::Duration = chrono::Duration::hours(1);

/// A 429, with when the provider said to ask again.
#[derive(Debug)]
pub(crate) struct RateLimited {
    provider: String,
    pub(crate) retry_at: Option<DateTime<Utc>>,
}

impl RateLimited {
    pub(crate) fn answered(
        provider: &str,
        headers: &reqwest::header::HeaderMap,
        now: DateTime<Utc>,
    ) -> Self {
        let after = headers
            .get(reqwest::header::RETRY_AFTER)
            .and_then(|v| v.to_str().ok())
            .map(str::trim);
        let retry_at = after.and_then(|after| {
            if !after.is_empty() && after.bytes().all(|b| b.is_ascii_digit()) {
                let secs = after.parse::<u32>().unwrap_or(u32::MAX);
                return Some(now + chrono::Duration::seconds(secs.into()));
            }
            Some(
                DateTime::parse_from_rfc2822(after)
                    .ok()?
                    .with_timezone(&Utc),
            )
        });
        Self {
            provider: provider.to_owned(),
            retry_at: retry_at
                .filter(|at| *at > now)
                .map(|at| at.min(now + LONGEST_HOLD)),
        }
    }

    /// When the 429 behind `error`, if one is, said to ask again.
    pub(crate) fn until(error: &anyhow::Error) -> Option<DateTime<Utc>> {
        error.downcast_ref::<Self>()?.retry_at
    }

    pub(crate) fn held(provider: &str, retry_at: DateTime<Utc>) -> Self {
        Self {
            provider: provider.to_owned(),
            retry_at: Some(retry_at),
        }
    }
}

impl std::fmt::Display for RateLimited {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} rate-limited - try again shortly", self.provider)
    }
}

impl std::error::Error for RateLimited {}

pub(crate) fn check_status(
    status: reqwest::StatusCode,
    provider: &str,
    unauthorized_hint: &str,
) -> Result<()> {
    use reqwest::StatusCode;
    if status == StatusCode::UNAUTHORIZED {
        return Err(anyhow!("{provider} unauthorized - {unauthorized_hint}"));
    }
    // 403 is a credential that works and an account that is not allowed here.
    // Sending the user back through a login they have already completed is the
    // one hint guaranteed not to help, so it is a state of its own.
    if status == StatusCode::FORBIDDEN {
        return Err(anyhow!(
            "{provider} access denied - check your plan or account access"
        ));
    }
    if status == StatusCode::TOO_MANY_REQUESTS {
        return Err(RateLimited {
            provider: provider.to_owned(),
            retry_at: None,
        }
        .into());
    }
    if !status.is_success() {
        return Err(anyhow!("{provider} HTTP {}", status.as_u16()));
    }
    Ok(())
}

/// The error of an account with no plan to report usage for.
pub(crate) fn no_plan(provider: &str) -> anyhow::Error {
    anyhow!("{provider} has no plan - no usage to report")
}

/// A collection that may arrive as an explicit `null`.
///
/// `#[serde(default)]` fills in a field that is **absent**. A field that is
/// present and `null` is a value, and deserializing that into a collection
/// fails the *whole* response rather than the one field. Both Anthropic and
/// OpenAI send `null` rather than `[]` for a list an account has none of, so
/// the field that exists to describe extra limits is the field that breaks the
/// panel for everyone who has none.
///
/// A wrong *type* is still drift: a string or a number where a collection
/// belongs is refused here as before, because reading it as empty would hide a
/// real format change behind a panel that looks fine.
pub(crate) fn null_as_default<'de, D, T>(deserializer: D) -> Result<T, D::Error>
where
    D: serde::Deserializer<'de>,
    T: serde::Deserialize<'de> + Default,
{
    use serde::Deserialize;
    Ok(Option::<T>::deserialize(deserializer)?.unwrap_or_default())
}

/// A list whose entries are read one at a time, so a sibling of another shape
/// costs only itself and not the response around it. `null` reads as empty;
/// a non-list is still refused, as in [`null_as_default`].
pub(crate) fn lenient_list<'de, D, T>(deserializer: D) -> Result<Vec<T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: serde::de::DeserializeOwned,
{
    Ok(lenient_opt_list(deserializer)?.unwrap_or_default())
}

/// [`lenient_list`] where an absent or `null` list stays distinct from an
/// empty one.
pub(crate) fn lenient_opt_list<'de, D, T>(deserializer: D) -> Result<Option<Vec<T>>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: serde::de::DeserializeOwned,
{
    use serde::Deserialize;
    Ok(
        Option::<Vec<Value>>::deserialize(deserializer)?.map(|entries| {
            entries
                .into_iter()
                .filter_map(|entry| serde_json::from_value(entry).ok())
                .collect()
        }),
    )
}

/// A number out of a loosely-typed body, whether it arrived as a number or as
/// a string.
///
/// NaN and infinity are rejected, including their string spellings: they parse
/// successfully, and a malformed value that masquerades as live data gets past
/// the stale-cache fallback that should have caught it.
pub(crate) fn json_num(value: &Value) -> Option<f64> {
    value
        .as_f64()
        .or_else(|| value.as_str().and_then(|s| s.trim().parse().ok()))
        .filter(|v: &f64| v.is_finite())
}

/// [`json_num`] for whole numbers.
pub(crate) fn json_int(value: &Value) -> Option<i64> {
    value
        .as_i64()
        .or_else(|| value.as_str().and_then(|s| s.trim().parse().ok()))
}

/// A string that is actually there. Whitespace-only is absent.
pub(crate) fn trimmed(value: Option<String>) -> Option<String> {
    value
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

/// An epoch to RFC3339, in seconds or milliseconds.
///
/// Which unit a provider means is not always documented and z.ai has sent
/// both, so the magnitude decides: anything past the year 2286 in seconds is
/// milliseconds.
pub(crate) fn epoch_to_rfc3339(value: f64) -> Option<String> {
    if !value.is_finite() {
        return None;
    }
    let secs = if value > 10_000_000_000.0 {
        value / 1000.0
    } else {
        value
    };
    Utc.timestamp_opt(secs as i64, 0)
        .single()
        .map(|dt| dt.to_rfc3339())
}

impl UsageSnapshot {
    /// An empty snapshot stamped now. Fetchers fill in the windows they have
    /// and take the rest from here:
    ///
    /// ```ignore
    /// UsageSnapshot { primary, secondary, ..UsageSnapshot::at(now) }
    /// ```
    pub(crate) fn at(now: DateTime<Utc>) -> Self {
        Self {
            primary: None,
            secondary: None,
            tertiary: None,
            updated_at: Some(now.to_rfc3339()),
            login_method: None,
            extra_rate_windows: Vec::new(),
            banked_resets: None,
        }
    }
}

impl ProviderPayload {
    /// A payload from a live fetch.
    ///
    /// `version`, `credits`, `error` and `stale` are the write-side constants:
    /// `version` and `error` are read-side only, kept for snapshots and
    /// payloads written by the CodexBar-shaped tools this format came from, and
    /// `stale` belongs to `fetch_all_providers`, which is the only thing that
    /// knows a fetch failed. A fetcher with credits sets `credits` after.
    pub(crate) fn live(provider: &str, source: &str, usage: UsageSnapshot) -> Self {
        Self {
            stale_reason: None,
            // A fetcher that has spend to report sets it after; almost none do.
            reported_cost: None,
            provider: provider.to_string(),
            version: None,
            source: Some(source.to_string()),
            usage: Some(usage),
            credits: None,
            error: None,
            stale: false,
            credential: Default::default(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_429_is_waited_out_as_long_as_it_asks_and_an_hour_at_most() {
        let now = Utc.with_ymd_and_hms(2026, 12, 24, 1, 0, 0).unwrap();
        let retry = |after: Option<&str>| {
            let mut headers = reqwest::header::HeaderMap::new();
            if let Some(after) = after {
                headers.insert(reqwest::header::RETRY_AFTER, after.parse().unwrap());
            }
            let limited = RateLimited::answered("Claude", &headers, now);
            assert!(limited.to_string().starts_with("Claude rate-limited"));
            limited.retry_at.map(|at| (at - now).num_seconds())
        };
        assert_eq!(retry(Some("300")), Some(300));
        assert_eq!(retry(Some("Thu, 24 Dec 2026 01:02:00 GMT")), Some(120));
        for long in ["86400", "4294967296", "99999999999999999999999"] {
            assert_eq!(retry(Some(long)), Some(3600), "{long}");
        }
        for none in [
            None,
            Some("0"),
            Some("-5"),
            Some("soon"),
            Some("Thu, 24 Dec 2026 00:59:00 GMT"),
        ] {
            assert_eq!(retry(none), None, "{none:?}");
        }
    }

    #[test]
    fn a_number_is_read_whether_it_arrived_quoted_or_not() {
        assert_eq!(json_num(&Value::from(12.5)), Some(12.5));
        assert_eq!(json_num(&Value::from(" 12.5 ")), Some(12.5));
        assert_eq!(json_int(&Value::from("42")), Some(42));
        assert_eq!(json_num(&Value::Null), None);
    }

    /// "NaN" and "inf" parse. A percentage that is neither must not reach the
    /// panel as live data - the stale fallback exists for exactly that fetch.
    #[test]
    fn a_non_finite_number_is_absent_rather_than_present_and_wrong() {
        assert_eq!(json_num(&Value::from("NaN")), None);
        assert_eq!(json_num(&Value::from("inf")), None);
        assert_eq!(json_num(&Value::from("-inf")), None);
    }

    #[test]
    fn an_epoch_is_read_in_either_unit() {
        let secs = epoch_to_rfc3339(1_800_000_000.0).expect("seconds");
        let millis = epoch_to_rfc3339(1_800_000_000_000.0).expect("milliseconds");
        assert_eq!(secs, millis, "the same instant either way");
        assert!(secs.starts_with("2027-"), "{secs}");
        assert_eq!(epoch_to_rfc3339(f64::NAN), None);
    }

    #[test]
    fn whitespace_is_not_a_value() {
        assert_eq!(trimmed(Some("  x  ".into())), Some("x".into()));
        assert_eq!(trimmed(Some("   ".into())), None);
        assert_eq!(trimmed(None), None);
    }

    #[test]
    fn a_saved_key_is_a_literal_one_under_a_named_id() {
        let raw = r#"{"gateway":{"key":"no"},"deepseek":{"type":"api","key":" k "}}"#;
        assert_eq!(
            saved_key_in(raw, &["deepseek"]),
            Some(("k".into(), "deepseek".into()))
        );
        assert_eq!(saved_key_in(raw, &["minimax"]), None);
        let resolved_by_pi = r#"{"deepseek":{"key":"$DEEPSEEK"}}"#;
        assert_eq!(saved_key_in(resolved_by_pi, &["deepseek"]), None);
        let wellknown = r#"{"deepseek":{"type":"wellknown","key":"SOME_VAR","token":"no"}}"#;
        assert_eq!(saved_key_in(wellknown, &["deepseek"]), None);
        let oauth_first = r#"{"minimax":{"type":"oauth","token":"no"},"minimax-cn":{"key":"k"}}"#;
        assert_eq!(
            saved_key_in(oauth_first, &["minimax", "minimax-cn"]),
            Some(("k".into(), "minimax-cn".into()))
        );
    }

    /// Every fetcher used to spell these four out. A 429 reported as a bare
    /// HTTP code reads like a bug rather than a wait, and three of them did.
    #[test]
    fn the_status_ladder_names_every_outcome() {
        use reqwest::StatusCode;
        let ladder = |code| check_status(code, "Kimi", "run `kimi` to log in");

        assert!(ladder(StatusCode::OK).is_ok());
        assert_eq!(
            ladder(StatusCode::UNAUTHORIZED).unwrap_err().to_string(),
            "Kimi unauthorized - run `kimi` to log in"
        );
        // Not the login hint: re-authenticating cannot grant an access the
        // account does not have.
        assert_eq!(
            ladder(StatusCode::FORBIDDEN).unwrap_err().to_string(),
            "Kimi access denied - check your plan or account access"
        );
        assert_eq!(
            ladder(StatusCode::TOO_MANY_REQUESTS)
                .unwrap_err()
                .to_string(),
            "Kimi rate-limited - try again shortly"
        );
        assert_eq!(
            ladder(StatusCode::BAD_GATEWAY).unwrap_err().to_string(),
            "Kimi HTTP 502"
        );
    }

    #[test]
    fn a_live_payload_is_never_stale_and_never_carries_an_error() {
        let payload = ProviderPayload::live("glm", "z.ai", UsageSnapshot::at(Utc::now()));
        assert_eq!(payload.provider, "glm");
        assert_eq!(payload.source.as_deref(), Some("z.ai"));
        assert!(!payload.stale);
        assert!(!payload.has_error());
        assert!(payload.usage.as_ref().unwrap().updated_at.is_some());
    }
}
