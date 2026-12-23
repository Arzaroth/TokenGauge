//! Mistral's included allowances (`GET /v1/billing/budget`, beta): one for Vibe,
//! with shorter windows inside its month, and one for the API.
//!
//! The key is `MISTRAL_API_KEY`, then the one Vibe saved, then opencode's or
//! pi's. Vibe's browser sign-in keeps no API key and is not read.
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context, Result, anyhow};
use chrono::Utc;
use serde::Deserialize;

use crate::provider::{check_status, lenient_list, saved_api_key};
use crate::{ExtraRateWindow, ProviderPayload, UsageSnapshot, UsageWindow, http_client, pct_u8};

const BUDGET_URL: &str = "https://api.mistral.ai/v1/billing/budget";
const KEY_VAR: &str = "MISTRAL_API_KEY";
const SAVED_AS: &[&str] = &["mistral"];
const SESSION_MINUTES: u32 = 300;
const WEEK_MINUTES: u32 = 10_080;

fn vibe_env_path() -> Option<PathBuf> {
    let home = std::env::var_os("VIBE_HOME")
        .filter(|dir| !dir.is_empty())
        .map(PathBuf::from)
        .or_else(|| Some(dirs::home_dir()?.join(".vibe")))?;
    Some(home.join(".env"))
}

fn key_in_env_file(text: &str) -> Option<String> {
    text.lines()
        .filter_map(|line| {
            let line = line.trim();
            let (name, value) = line
                .strip_prefix("export ")
                .unwrap_or(line)
                .split_once('=')?;
            (name.trim() == KEY_VAR).then(|| unquoted(value.trim()).to_string())
        })
        .rfind(|key| !key.is_empty())
}

fn unquoted(value: &str) -> &str {
    ['\'', '"']
        .into_iter()
        .find_map(|quote| value.strip_prefix(quote)?.strip_suffix(quote))
        .unwrap_or(value)
}

#[cfg(target_os = "linux")]
fn keyring_key() -> Option<String> {
    let mut lookup = std::process::Command::new("secret-tool");
    lookup.args(["lookup", "service", "ai.mistral.vibe", "username", KEY_VAR]);
    let output = crate::fetch::run_with_timeout(lookup, Duration::from_secs(3)).ok()?;
    let key = String::from_utf8(output.stdout).ok()?.trim().to_string();
    (output.status.success() && !key.is_empty()).then_some(key)
}

#[cfg(not(target_os = "linux"))]
fn keyring_key() -> Option<String> {
    None
}

fn vibe_key(env_file: Option<&Path>) -> Option<String> {
    env_file
        .and_then(|path| std::fs::read_to_string(path).ok())
        .and_then(|text| key_in_env_file(&text))
}

pub(crate) fn api_key() -> Result<Option<String>> {
    let from_env = std::env::var(KEY_VAR)
        .ok()
        .map(|key| key.trim().to_string())
        .filter(|key| !key.is_empty());
    if let Some(key) = from_env
        .or_else(|| vibe_key(vibe_env_path().as_deref()))
        .or_else(keyring_key)
    {
        return Ok(Some(key));
    }
    Ok(saved_api_key(SAVED_AS)?.map(|(key, _)| key))
}

#[derive(Deserialize)]
struct BudgetResponse {
    api_budget: Option<serde_json::Value>,
    vibe_budget: Option<serde_json::Value>,
}

#[derive(Deserialize)]
struct Budget {
    initial_budget: Option<f64>,
    usage_percentage: Option<f64>,
    reset_at: Option<String>,
    #[serde(default, deserialize_with = "lenient_list")]
    windows: Vec<BudgetWindow>,
}

#[derive(Deserialize)]
struct BudgetWindow {
    name: String,
    usage_percentage: Option<f64>,
    /// Null for a window that opens with the next request.
    resets_at: Option<String>,
}

fn window(
    percent: Option<f64>,
    resets_at: Option<String>,
    minutes: Option<u32>,
) -> Option<UsageWindow> {
    let percent = percent.filter(|p| p.is_finite())?;
    Some(UsageWindow {
        used_percent: Some(pct_u8(percent.clamp(0.0, 100.0))),
        reset_description: None,
        resets_at,
        window_minutes: minutes,
        burn: None,
        opened_at: None,
    })
}

impl Budget {
    /// A plan without the allowance reports a budget of nothing at 0%, which
    /// would draw as one with everything left.
    fn granted(value: Option<serde_json::Value>) -> Option<Self> {
        serde_json::from_value::<Self>(value?)
            .ok()
            .filter(|budget| budget.initial_budget.is_some_and(|amount| amount > 0.0))
    }

    fn month(&self) -> Option<UsageWindow> {
        window(self.usage_percentage, self.reset_at.clone(), None)
    }

    /// The fullest window of that name: one can count for the user and another
    /// for the seat, and the fullest is the one that stops the work.
    fn named(&self, name: &str, minutes: u32) -> Option<UsageWindow> {
        self.windows
            .iter()
            .filter(|w| w.name == name)
            .filter_map(|w| window(w.usage_percentage, w.resets_at.clone(), Some(minutes)))
            .max_by_key(|w| w.used_percent)
    }
}

fn to_payload(resp: BudgetResponse) -> Result<ProviderPayload> {
    let vibe = Budget::granted(resp.vibe_budget);
    let api = Budget::granted(resp.api_budget).and_then(|budget| budget.month());
    let mut usage = UsageSnapshot::at(Utc::now());
    if let Some(vibe) = &vibe {
        usage.primary = vibe.named("5h", SESSION_MINUTES);
        usage.secondary = vibe.named("week", WEEK_MINUTES);
        usage.tertiary = vibe.month();
    }
    usage.extra_rate_windows = api
        .map(|window| ExtraRateWindow {
            id: Some("mistral-api".to_string()),
            title: Some("API monthly".to_string()),
            window: Some(window),
            placeholder: false,
        })
        .into_iter()
        .collect();
    if usage.primary.is_none()
        && usage.secondary.is_none()
        && usage.tertiary.is_none()
        && usage.extra_rate_windows.is_empty()
    {
        return Err(anyhow!("Mistral returned no included allowance"));
    }
    Ok(ProviderPayload::live("mistral", "api", usage))
}

pub(crate) fn fetch(timeout: Duration) -> Result<Vec<ProviderPayload>> {
    let key = api_key()?.ok_or_else(|| anyhow!("Mistral key missing - set MISTRAL_API_KEY"))?;
    let response = http_client(timeout)?
        .get(BUDGET_URL)
        .header("x-api-key", key)
        .send()
        .context("Mistral budget request failed")?;
    check_status(response.status(), "Mistral", "check MISTRAL_API_KEY")?;
    let body = response
        .json()
        .context("Mistral returned an unreadable budget")?;
    Ok(vec![to_payload(body)?])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn usage(body: &str) -> UsageSnapshot {
        to_payload(serde_json::from_str(body).unwrap())
            .unwrap()
            .usage
            .unwrap()
    }

    #[test]
    fn vibe_fills_the_gauges_and_the_api_allowance_is_an_extra() {
        let usage = usage(
            r#"{"api_budget": {"initial_budget": 30, "usage_percentage": 20, "currency": "EUR",
                               "reset_at": "2026-12-01T00:00:00Z"},
                "vibe_budget": {"initial_budget": 300, "usage_percentage": 42.5, "currency": "EUR",
                                "reset_at": "2027-01-01T00:00:00Z", "windows": [
                    {"name": "month", "usage_percentage": 42.5, "resets_at": "2027-01-01T00:00:00Z"},
                    {"name": "week", "usage_percentage": 40, "resets_at": "2026-12-28T09:00:00Z"},
                    {"name": "5h", "usage_percentage": 0, "resets_at": null}]}}"#,
        );
        let session = usage.primary.unwrap();
        assert_eq!(session.used_percent, Some(0));
        assert_eq!(session.resets_at, None);
        assert_eq!(session.window_minutes, Some(300));
        let week = usage.secondary.unwrap();
        assert_eq!(week.used_percent, Some(40));
        assert_eq!(week.resets_at.as_deref(), Some("2026-12-28T09:00:00Z"));
        let month = usage.tertiary.unwrap();
        assert_eq!(month.used_percent, Some(43));
        assert_eq!(month.resets_at.as_deref(), Some("2027-01-01T00:00:00Z"));
        let api = &usage.extra_rate_windows[0];
        assert_eq!(api.id.as_deref(), Some("mistral-api"));
        assert_eq!(api.window.as_ref().unwrap().used_percent, Some(20));
    }

    #[test]
    fn the_fullest_of_two_windows_of_one_name_is_drawn() {
        let usage = usage(
            r#"{"vibe_budget": {"initial_budget": 300, "usage_percentage": 5, "windows": [
                {"name": "week", "counts_for": "user", "usage_percentage": 10},
                {"name": "week", "counts_for": "seat", "usage_percentage": 80},
                {"name": "week"}, "not a window"]}}"#,
        );
        assert_eq!(usage.secondary.unwrap().used_percent, Some(80));
    }

    #[test]
    fn a_broken_or_empty_allowance_costs_only_itself() {
        let usage = usage(
            r#"{"api_budget": {"initial_budget": 0, "usage_percentage": 0},
                "vibe_budget": {"initial_budget": 300, "usage_percentage": 7}}"#,
        );
        assert_eq!(usage.tertiary.unwrap().used_percent, Some(7));
        assert!(usage.extra_rate_windows.is_empty());
        for body in [
            "{}",
            r#"{"api_budget": null, "vibe_budget": "none"}"#,
            r#"{"vibe_budget": {"initial_budget": 0, "usage_percentage": 0}}"#,
        ] {
            assert!(to_payload(serde_json::from_str(body).unwrap()).is_err());
        }
    }

    #[test]
    fn vibes_env_file_gives_up_its_key() {
        for (text, key) in [
            ("MISTRAL_API_KEY=abc\n", Some("abc")),
            ("# c\nOTHER=1\nexport MISTRAL_API_KEY='a b'\n", Some("a b")),
            ("MISTRAL_API_KEY=old\nMISTRAL_API_KEY=\"new\"", Some("new")),
            ("MISTRAL_API_KEY=\nMISTRAL_API_KEY_2=x", None),
        ] {
            assert_eq!(key_in_env_file(text).as_deref(), key, "{text}");
        }
        assert_eq!(vibe_key(Some(Path::new("/nonexistent/.env"))), None);
    }
}
