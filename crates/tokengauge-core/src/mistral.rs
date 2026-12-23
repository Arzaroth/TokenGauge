//! Mistral's included allowances (`GET /v1/billing/budget`, beta): one for Vibe,
//! with shorter windows inside its month, and one for the API.
//!
//! It takes an API key or the ID token of Vibe's browser sign-in. A key
//! wins, as it does in Vibe: `MISTRAL_API_KEY`, then the one Vibe saved.
pub(crate) mod vibe;

use std::time::Duration;

use anyhow::{Context, Result, anyhow};
use chrono::Utc;
use serde::Deserialize;

use crate::provider::{check_status, lenient_list, no_plan, saved_api_key};
use crate::{ExtraRateWindow, ProviderPayload, UsageSnapshot, UsageWindow, http_client, pct_u8};

const BUDGET_URL: &str = "https://api.mistral.ai/v1/billing/budget";
const SAVED_AS: &[&str] = &["mistral"];
const SESSION_MINUTES: u32 = 300;
const WEEK_MINUTES: u32 = 10_080;

pub(crate) enum Credential {
    Key(String),
    Login(vibe::Login),
}

pub(crate) fn credential() -> Result<Option<Credential>> {
    let from_env = std::env::var(vibe::KEY_VAR)
        .ok()
        .map(|key| key.trim().to_string())
        .filter(|key| !key.is_empty());
    if let Some(key) = from_env.or_else(vibe::api_key) {
        return Ok(Some(Credential::Key(key)));
    }
    let login = vibe::login();
    choose(login, Utc::now().timestamp() as f64, || {
        Ok(saved_api_key(SAVED_AS)?.map(|(key, _)| key))
    })
}

fn choose(
    login: Option<vibe::Login>,
    now: f64,
    saved: impl FnOnce() -> Result<Option<String>>,
) -> Result<Option<Credential>> {
    let lapsed = login.as_ref().is_some_and(|login| !login.live(now));
    if let Some(login) = login.filter(|_| !lapsed) {
        return Ok(Some(Credential::Login(login)));
    }
    match saved()? {
        Some(key) => Ok(Some(Credential::Key(key))),
        None if lapsed => Err(anyhow!("Mistral sign-in expired - run `vibe`")),
        None => Ok(None),
    }
}

#[derive(Deserialize)]
struct BudgetResponse {
    api_budget: Option<serde_json::Value>,
    vibe_budget: Option<serde_json::Value>,
}

#[derive(Deserialize)]
struct Budget {
    /// Takes over from `initial_budget`, which Mistral removes on 2027-01-15.
    included: Option<bool>,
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
    fn granted(&self) -> Option<bool> {
        self.included
            .or_else(|| self.initial_budget.map(|amount| amount > 0.0))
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

fn to_payload(resp: BudgetResponse, source: &str) -> Result<ProviderPayload> {
    let answered: Vec<Option<Budget>> = [&resp.vibe_budget, &resp.api_budget]
        .into_iter()
        .flatten()
        .map(|value| Budget::deserialize(value).ok())
        .collect();
    let refused =
        |budget: &Option<Budget>| budget.as_ref().and_then(Budget::granted) == Some(false);
    if !answered.is_empty() && answered.iter().all(refused) {
        return Err(no_plan("Mistral"));
    }
    let granted = |value: Option<serde_json::Value>| {
        serde_json::from_value::<Budget>(value?)
            .ok()
            .filter(|budget| budget.granted() == Some(true))
    };
    let vibe = granted(resp.vibe_budget);
    let api = granted(resp.api_budget).and_then(|budget| budget.month());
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
    Ok(ProviderPayload::live("mistral", source, usage))
}

pub(crate) fn fetch(timeout: Duration) -> Result<Vec<ProviderPayload>> {
    let credential = credential()?
        .ok_or_else(|| anyhow!("Mistral login missing - run `vibe` or set MISTRAL_API_KEY"))?;
    let request = http_client(timeout)?.get(BUDGET_URL);
    let (request, source, hint) = match credential {
        Credential::Key(key) => (
            request.header("x-api-key", key),
            "api",
            "check MISTRAL_API_KEY",
        ),
        Credential::Login(login) => (
            login.tenant_headers().into_iter().fold(
                request.bearer_auth(&login.id_token),
                |request, (name, id)| request.header(name, id),
            ),
            "oauth",
            "run `vibe`",
        ),
    };
    let response = request.send().context("Mistral budget request failed")?;
    check_status(response.status(), "Mistral", hint)?;
    let body = response
        .json()
        .context("Mistral returned an unreadable budget")?;
    Ok(vec![to_payload(body, source)?])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn usage(body: &str) -> UsageSnapshot {
        to_payload(serde_json::from_str(body).unwrap(), "api")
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
            assert!(to_payload(serde_json::from_str(body).unwrap(), "api").is_err());
        }
    }

    #[test]
    fn a_plan_without_either_allowance_is_told_from_an_unreadable_answer() {
        let error = |body: &str| {
            to_payload(serde_json::from_str(body).unwrap(), "api")
                .unwrap_err()
                .to_string()
        };
        for body in [
            r#"{"api_budget": {"included": false}, "vibe_budget": {"included": false}}"#,
            r#"{"vibe_budget": {"initial_budget": 0, "usage_percentage": 0}}"#,
        ] {
            assert!(error(body).contains("has no plan"), "{body}");
        }
        for body in [
            "{}",
            r#"{"api_budget": {"included": false}, "vibe_budget": "none"}"#,
            r#"{"api_budget": {"included": false}, "vibe_budget": {"usage_percentage": 0}}"#,
        ] {
            assert!(!error(body).contains("has no plan"), "{body}");
        }
    }

    #[test]
    fn included_decides_once_the_amount_is_gone() {
        let usage = usage(
            r#"{"api_budget": {"included": false, "initial_budget": 5, "usage_percentage": 0},
                "vibe_budget": {"included": true, "usage_percentage": 12}}"#,
        );
        assert_eq!(usage.tertiary.unwrap().used_percent, Some(12));
        assert!(usage.extra_rate_windows.is_empty());
    }

    #[test]
    fn a_free_plan_draws_its_month_alone() {
        let usage = usage(
            r#"{"vibe_budget": {"usage_percentage": 0.0, "initial_budget": 8.5, "included": true,
                    "currency": "EUR", "reset_at": "2027-01-06T00:00:00Z", "payg_enabled": false,
                    "windows": [{"name": "month", "counts_for": "customer", "amount": 8.5,
                        "used": 0.0, "usage_percentage": 0.0, "included": true,
                        "resets_at": "2027-01-06T00:00:00Z"}]},
                "api_budget": {"usage_percentage": 0.0, "initial_budget": 0.0, "included": false,
                    "currency": "EUR", "reset_at": "2027-01-06T00:00:00Z", "payg_enabled": false,
                    "windows": [{"name": "month", "counts_for": "customer", "amount": 0.0,
                        "used": 0.0, "usage_percentage": 0.0, "included": false,
                        "resets_at": "2027-01-06T00:00:00Z"}]},
                "merged": false, "usage_percentage": 0.0, "initial_budget": 0.0,
                "currency": "EUR", "reset_at": "2027-01-06T00:00:00Z"}"#,
        );
        let month = usage.tertiary.unwrap();
        assert_eq!(month.used_percent, Some(0));
        assert_eq!(month.resets_at.as_deref(), Some("2027-01-06T00:00:00Z"));
        assert!(usage.primary.is_none() && usage.secondary.is_none());
        assert!(usage.extra_rate_windows.is_empty());
    }

    #[test]
    fn a_lapsed_sign_in_yields_to_a_saved_key() {
        let login = || {
            serde_json::from_str(
                r#"{"audience": "https://api.mistral.ai", "id_token": "t", "id_token_expires_at": 100}"#,
            )
            .ok()
        };
        let key = || Ok(Some("k".to_string()));
        assert!(matches!(
            choose(login(), 99.0, key),
            Ok(Some(Credential::Login(login))) if login.id_token == "t"
        ));
        assert!(matches!(
            choose(login(), 100.0, key),
            Ok(Some(Credential::Key(key))) if key == "k"
        ));
        let err = choose(login(), 100.0, || Ok(None)).err().unwrap();
        assert!(err.to_string().contains("expired"), "{err}");
        assert!(matches!(choose(None, 0.0, || Ok(None)), Ok(None)));
    }
}
