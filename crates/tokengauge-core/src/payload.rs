//! What a fetcher produces and what a cost read produces: the two shapes
//! everything downstream is written against.
//!
//! A `ProviderPayload` is deliberately the same JSON the CodexBar-shaped tools
//! this format came from wrote, which is why it carries fields no fetcher here
//! ever sets - `version` and `error` are read-side only, and `stale` belongs to
//! [`crate::fetch::apply_stale_fallback`], the only thing that knows a fetch
//! failed.
//!
//! Both shapes are serialised into the snapshot, so a field added here has to
//! be `#[serde(default)]` or an existing snapshot stops parsing and a user
//! loses their history.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use crate::*;

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UsageSnapshot {
    pub primary: Option<UsageWindow>,
    pub secondary: Option<UsageWindow>,
    #[serde(default)]
    pub tertiary: Option<UsageWindow>,
    #[serde(default)]
    pub updated_at: Option<String>,
    #[serde(default)]
    pub login_method: Option<String>,
    #[serde(default)]
    pub extra_rate_windows: Vec<ExtraRateWindow>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub banked_resets: Option<BankedResets>,
}

/// Limit resets the provider has granted and the account can spend now.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BankedResets {
    pub available: u32,
    /// The soonest grant's expiry, as the provider wrote it.
    pub expires_at: Option<String>,
    /// `available` split by what a reset clears, when the provider says.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub kinds: Vec<BankedKind>,
    /// The provider would not list them to a client as old as the one we
    /// said we were, so `available` says nothing.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub client_too_old: bool,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BankedKind {
    pub kind: ResetKind,
    pub count: u32,
    pub expires_at: Option<String>,
    /// The windows every one of these resets clears, as the provider keys
    /// them (`five_hour`, `seven_day_overage_included`): a Fable reset clears
    /// the 5-hour window too on an account that has one, and the provider
    /// picks which grant a spend uses.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub clears: Vec<String>,
    /// Every one of these resets would clear nothing now: each limit it
    /// resets is at 0%. claude.ai greys such a reset out.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub idle: bool,
    /// The grant a spend of this kind should name, absent when every one is
    /// idle or none has an id worth sending.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub grant_id: Option<String>,
}

/// Claude Code's own names for what a banked reset clears.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ResetKind {
    /// The 5-hour window only.
    Session,
    /// The weekly windows only.
    Weekly,
    /// Every window.
    Full,
    /// The Fable limit, handing this week's Fable use back to the weekly limit.
    Fable,
    /// A kind a newer build wrote: read rather than failing the snapshot.
    #[serde(other)]
    Other,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExtraRateWindow {
    pub id: Option<String>,
    pub title: Option<String>,
    pub window: Option<UsageWindow>,
    /// True when the provider exposes a slot for this window but reports
    /// nothing in it - a feature the account does not have, rather than one it
    /// has and has not used. Frontends with room for only real windows drop
    /// these; the waybar module keeps them so its shape does not shift.
    #[serde(default)]
    pub placeholder: bool,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UsageWindow {
    #[serde(default)]
    pub used_percent: Option<u8>,
    #[serde(default)]
    pub reset_description: Option<String>,
    #[serde(default)]
    pub resets_at: Option<String>,
    #[serde(default)]
    pub window_minutes: Option<u32>,
    /// How fast the window has been filling lately, from its recorded history.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub burn: Option<Burn>,
    /// When the instance opened, set only when a reset left its reset instant
    /// where it was: Claude's banked resets refill the week without moving it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub opened_at: Option<String>,
}

/// Percent of the window spent per hour over the last `over_minutes`.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Burn {
    pub per_hour: f64,
    pub over_minutes: u32,
}

/// What a provider selling credit reports.
///
/// Two figures rather than one, because a provider can legitimately have both
/// at once: an account balance every key draws on, and a named cap on the
/// particular thing being used. OpenRouter is exactly this - account credit
/// plus an optional per-key spend limit - and so is opencode, where a Go
/// subscription's caps sit in front of a Zen balance it falls back to.
///
/// The shape is CodexBar's `CreditsSnapshot`, which arrived at the same answer:
/// one primary balance, and the cap hung off it as its own named thing rather
/// than flattened into a second scalar nobody can label.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Credits {
    /// The account balance. `None` when the provider did not report one, which
    /// is not the same as a balance of zero and must not draw as one.
    pub remaining: Option<f64>,
    /// A cap drawing on the same money, when the provider has one. Absent for
    /// every provider that sells a plain balance.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<CreditLimit>,
    /// What the balance counts. Absent in every snapshot written before
    /// Codex's balance was known to be credits rather than dollars.
    #[serde(default, skip_serializing_if = "CreditUnit::is_usd")]
    pub unit: CreditUnit,
}

/// Codex sells credits, a unit of its own with no exchange rate in the
/// response, so its balance must not be drawn as money.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CreditUnit {
    #[default]
    Usd,
    Credits,
    Cny,
    #[serde(other)]
    Other,
}

impl CreditUnit {
    pub fn is_usd(&self) -> bool {
        *self == Self::Usd
    }
}

/// What kind of cap it is. A semantic tier, not a label: `panel.rs` turns it
/// into the words a user reads, because that is where every other string a
/// user reads is resolved.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CreditLimitKind {
    /// A spend cap on the credential being used, not on the account.
    Key,
    /// A cap that comes with a subscription tier.
    Subscription,
    /// A ceiling on spending *past* an included allowance, billed as it is
    /// used rather than drawn from a balance held in advance.
    OnDemand,
    /// A kind from a newer build. Degrades to a generic label rather than
    /// failing the whole snapshot read, exactly as an unknown provider does.
    #[serde(other)]
    Other,
}

/// A named cap on credit, sitting in front of the balance above it.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CreditLimit {
    pub kind: CreditLimitKind,
    pub used: f64,
    pub limit: f64,
    /// How the cap refills, in the provider's own words - `daily`, `monthly` -
    /// or `None` when it never does. Deliberately not an instant: OpenRouter
    /// reports a period name, and there is no date to turn it into.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resets: Option<String>,
}

impl CreditLimit {
    /// What is left under the cap. Floored at zero: a provider settling usage
    /// asynchronously can report more spent than the cap allows, and a
    /// negative remainder reads as a bug rather than as an overrun.
    pub fn remaining(&self) -> f64 {
        (self.limit - self.used).max(0.0)
    }

    /// How much of the cap is gone, 0-100. `None` when the cap is zero, which
    /// is a cap that cannot be a denominator rather than one that is full.
    pub fn used_percent(&self) -> Option<u8> {
        (self.limit > 0.0).then(|| crate::pct_u8(self.used / self.limit * 100.0))
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderError {
    pub message: Option<String>,
    pub code: Option<i32>,
    pub kind: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderPayload {
    pub provider: String,
    pub version: Option<String>,
    pub source: Option<String>,
    pub usage: Option<UsageSnapshot>,
    pub credits: Option<Credits>,
    pub error: Option<ProviderError>,
    /// True when this payload was served from a previous cache because the
    /// live fetch failed. Set by `fetch_all_providers`, not by the fetchers.
    #[serde(default)]
    pub stale: bool,
    /// The failure that made this payload stale, kept because the error it
    /// came from is dropped once a fallback covers it. Rewritten on every
    /// restore, so it always names the fetch that failed most recently.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stale_reason: Option<String>,
    /// Spend the provider reported about itself. See [`ReportedCost`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reported_cost: Option<ReportedCost>,
    /// Which credential this payload belongs to. Flattened, so its keys sit
    /// beside the others: remuda reads them by these names (decision 0003).
    #[serde(flatten)]
    pub credential: CredentialInfo,
}

/// A payload's place among its provider's credentials.
///
/// A whole weight is written as an integer, `20` and not `20.0`: remuda up to
/// 0.9.0 reads `planWeight` as an integer and would drop a `20.0`.
fn whole_as_integer<S: serde::Serializer>(w: &Option<f64>, s: S) -> Result<S::Ok, S::Error> {
    match w {
        Some(w) if w.fract() == 0.0 && (0.0..9.0e15).contains(w) => s.serialize_u64(*w as u64),
        Some(w) => s.serialize_f64(*w),
        None => s.serialize_none(),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Deserialize, Serialize)]
pub struct PlannedReset {
    pub at: i64,
    pub created: i64,
    pub minutes: Option<u32>,
}

/// Every key is optional on the wire. A provider without a credential store
/// writes none of them, and a snapshot from before they existed reads as
/// exactly that.
#[derive(Debug, Clone, Default, PartialEq, Deserialize, Serialize)]
pub struct CredentialInfo {
    #[serde(
        rename = "plannedResets",
        default,
        skip_serializing_if = "Vec::is_empty"
    )]
    pub planned_resets: Vec<PlannedReset>,
    #[serde(skip)]
    pub carried: bool,
    /// The store name, `<name>` in `<store>/<provider>/<name>.json`. `None`
    /// for a live login no stored credential matches.
    #[serde(
        rename = "credential",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub name: Option<String>,
    /// `Some(true)` for the payload fetched with the CLI's live login,
    /// `Some(false)` for one fetched with a stored credential, `None` for a
    /// provider that has no store.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active: Option<bool>,
    /// Why no usage was fetched for a stored credential. `None` when it was.
    #[serde(
        rename = "credentialState",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub state: Option<CredentialState>,
    /// The sidecar's `label`, when it has one and its digest matches.
    #[serde(
        rename = "credentialLabel",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub label: Option<String>,
    /// The plan's nominal multiplier against the provider's smallest plan,
    /// when one is known. What the combined header weighs a credential by.
    #[serde(
        rename = "planWeight",
        default,
        skip_serializing_if = "Option::is_none",
        serialize_with = "whole_as_integer"
    )]
    pub plan_weight: Option<f64>,
    /// A short digest of the credential's account, so a carried payload is
    /// never served under a name that now holds another account. TokenGauge's
    /// own: no reader needs it.
    #[serde(
        rename = "accountDigest",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub account_digest: Option<String>,
}

/// A stored credential that was not asked about, and why.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CredentialState {
    /// Its access token has expired. The switcher refreshes it, not a login.
    Expired,
    /// Its sidecar was written for other tokens, so whose they are is unknown
    /// until the switcher re-identifies them.
    Unverified,
    /// Its account has no plan, so there is no usage to ask about.
    NoPlan,
    /// A state from a newer build: one this build cannot draw, not a failure.
    #[serde(other)]
    Other,
}

/// Spend a provider reports about itself, in USD.
///
/// Costs are read, not asked for: `cost/` parses the transcripts the CLIs
/// write and rates them against LiteLLM's table, and ccusage is the fallback
/// for providers no reader covers. A third source needs a reason, and
/// OpenRouter is it - there is no transcript anywhere to parse, and the figures
/// come from the vendor doing the billing, so they are better than an estimate
/// rather than merely different from one.
///
/// **It fills a gap; it never overrides a read.** A provider a reader covers
/// keeps the reader's answer, because that is the one that produces the
/// per-call events fleet sync buckets and history is drawn from - a total with
/// no events behind it cannot do either. No provider currently reports both,
/// and the day one does is the day that precedence is worth arguing about
/// rather than guessing at now.
/// Each period is optional on its own, because a provider can report one and
/// not another. Collapsing an unreported period to zero would state a figure
/// the response withheld - and worse, would overwrite a good estimate with it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReportedCost {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub today_usd: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub weekly_usd: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub monthly_usd: Option<f64>,
}

impl ReportedCost {
    pub fn is_empty(&self) -> bool {
        self.today_usd.is_none() && self.weekly_usd.is_none() && self.monthly_usd.is_none()
    }

    /// Write the periods this actually carries over `base`, leaving the rest
    /// as they were.
    ///
    /// Per period rather than wholesale: a provider that reported today's
    /// spend and not the month's would otherwise replace a month figure
    /// ccusage had estimated with a zero nobody reported. The token counts are
    /// never touched - the provider billed money and never said how many
    /// tokens it was for.
    pub fn apply_to(self, base: &mut CostInfo) {
        if let Some(today) = self.today_usd {
            base.today_usd = today;
        }
        if let Some(weekly) = self.weekly_usd {
            base.weekly_usd = weekly;
        }
        if let Some(monthly) = self.monthly_usd {
            base.monthly_usd = monthly;
        }
    }
}

impl ProviderPayload {
    /// Returns true if this payload represents an error (no usage data).
    pub fn has_error(&self) -> bool {
        self.error.is_some()
    }
}

impl Default for TokenGaugeConfig {
    fn default() -> Self {
        Self {
            refresh_secs: 600,
            cache_file: default_cache_file(),
            timeout_secs: 20,
            stagger_ms: 0,
            ccusage_enabled: true,
            ccusage_timeout_secs: 15,
            providers: ProvidersConfig {
                codex: Some(true),
                claude: Some(true),
                kimi: None,
                grok: None,
                glm: None,
                openrouter: None,
                opencode: None,
                cursor: None,
                copilot: None,
                deepseek: None,
                minimax: None,
                mistral: None,
                antigravity: None,
                muse: None,
                local: None,
                unknown: HashMap::new(),
            },
            cost_source: CostSource::default(),
            waybar: WaybarConfig::default(),
            notifications: NotificationsConfig::default(),
            theme: ThemeConfig::default(),
            update: UpdateConfig::default(),
            sync: SyncConfig::default(),
            credentials: CredentialsConfig::default(),
            panel: PanelConfig::default(),
            launch: Default::default(),
            unknown: HashMap::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ApplicationUsage {
    pub application: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub alias: Option<String>,
    pub model: String,
    pub tokens: u64,
    pub usd: Option<f64>,
}

/// Cost info for a provider.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct CostInfo {
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub has_unpriced: bool,
    pub today_usd: f64,
    pub today_tokens: u64,
    pub monthly_usd: f64,
    pub monthly_tokens: u64,
    #[serde(default)]
    pub today_models: Vec<ModelCost>,
    #[serde(default)]
    pub monthly_models: Vec<ModelCost>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub monthly_applications: Vec<ApplicationUsage>,
    #[serde(default)]
    pub burn_rate: Option<BurnRate>,
    /// Cost accrued in the current ccusage 5h session block (matches the
    /// Session usage row anchored to claude.ai's reset, approximately).
    #[serde(default)]
    pub session_usd: f64,
    /// Sum of the last 7 days of cost (rolling weekly cost).
    #[serde(default)]
    pub weekly_usd: f64,
    /// Last N days of total cost per day (oldest -> newest). N = up to 7.
    #[serde(default)]
    pub weekly_cost_history: Vec<f64>,
    /// Same window as `weekly_cost_history`, carrying the date and the token
    /// count each day's cost was rated from.
    #[serde(default)]
    pub weekly_history: Vec<DayCost>,
    /// Per-device share of the month, present only when this provider is
    /// fleet-merged. Its presence is what tells a reader the figures above
    /// cover more than this machine.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub by_device: Vec<sync::DeviceCost>,
    /// What the panel says about sync state. Error-first: see [`panel::SyncNote`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sync_note: Option<panel::SyncNote>,
}

impl CostInfo {
    /// Average daily cost over the previous days of history, excluding today
    /// (the newest entry) so a partial day doesn't dilute its own baseline.
    /// Returns None with fewer than two days of history, or a zero sum.
    pub fn avg_daily_cost(&self) -> Option<f64> {
        let prior = self.weekly_cost_history.split_last()?.1;
        if prior.is_empty() {
            return None;
        }
        let sum: f64 = prior.iter().sum();
        if sum <= 0.0 {
            return None;
        }
        Some(sum / prior.len() as f64)
    }

    /// Today's spend as a percentage change against `avg_daily_cost`.
    pub fn today_vs_avg_percent(&self) -> Option<f64> {
        let avg = self.avg_daily_cost().filter(|a| *a > 0.0)?;
        Some((self.today_usd - avg) / avg * 100.0)
    }
}

/// One day of spend, as ccusage rated it.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DayCost {
    /// ccusage `period`, `YYYY-MM-DD`.
    pub date: String,
    pub usd: f64,
    pub tokens: u64,
    /// Which machines this day came from. Filled only when the fleet has more
    /// than one, because on a single machine it restates the row it hangs off.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub by_device: Vec<sync::DeviceCost>,
    /// Which models spent the day, largest first, with the tail folded by
    /// [`DayModelCost::top`].
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub by_model: Vec<DayModelCost>,
}

/// One model's share of one day.
///
/// Slimmer than [`ModelCost`]: this hangs off a tooltip that renders a count and
/// a figure, and seven days of the four-way token split would ride in every
/// snapshot for nothing to read.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DayModelCost {
    pub model: String,
    pub usd: f64,
    pub tokens: u64,
}

/// The model id the folded tail of [`DayModelCost::top`] carries.
pub const OTHER_MODELS: &str = "other";

/// How many rows a day's split ever has: four models when nothing needs
/// folding, three and the fold when something does.
const DAY_MODEL_ROWS: usize = 4;

impl DayModelCost {
    /// Largest first, capped at [`DAY_MODEL_ROWS`] rows by folding the tail
    /// into one [`OTHER_MODELS`] row: this split rides in every snapshot and is
    /// read off a tooltip, and a day that touched a dozen models fits neither.
    pub fn top(mut models: Vec<DayModelCost>) -> Vec<DayModelCost> {
        models.retain(|m| m.tokens > 0);
        models.sort_by(|a, b| {
            (a.model == OTHER_MODELS)
                .cmp(&(b.model == OTHER_MODELS))
                .then_with(|| b.tokens.cmp(&a.tokens))
                .then_with(|| a.model.cmp(&b.model))
        });
        if models.len() <= DAY_MODEL_ROWS {
            return models;
        }
        let tail = models.split_off(DAY_MODEL_ROWS - 1);
        models.push(DayModelCost {
            model: OTHER_MODELS.to_string(),
            usd: tail.iter().map(|m| m.usd).sum(),
            tokens: tail.iter().map(|m| m.tokens).sum(),
        });
        models
    }
}

/// Per-model cost slice (ccusage modelBreakdowns).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModelCost {
    pub model: String,
    pub usd: f64,
    pub tokens: u64,
    #[serde(default)]
    pub input_tokens: u64,
    #[serde(default)]
    pub output_tokens: u64,
    #[serde(default)]
    pub cache_creation_tokens: u64,
    #[serde(default)]
    pub cache_read_tokens: u64,
    /// Which machines ran this model. See [`DayCost::by_device`].
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub by_device: Vec<sync::DeviceCost>,
}

/// Current burn rate + 5h-block projection from ccusage `blocks --active`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BurnRate {
    pub cost_per_hour: f64,
    pub tokens_per_minute: u64,
    pub remaining_minutes: u32,
    pub projected_cost: f64,
}

#[cfg(test)]
mod tests {
    use super::*;

    // ------------------------------------------------------------------------
    // DayModelCost tests
    // ------------------------------------------------------------------------

    fn day_model(model: &str, tokens: u64) -> DayModelCost {
        DayModelCost {
            model: model.to_string(),
            usd: tokens as f64 / 1000.0,
            tokens,
        }
    }

    #[test]
    fn a_days_models_are_ordered_and_the_tail_is_folded() {
        let models = DayModelCost::top(vec![
            day_model("a", 10),
            day_model("b", 50),
            day_model("c", 40),
            day_model("d", 30),
            day_model("e", 20),
            day_model("f", 0),
        ]);

        assert_eq!(
            models.iter().map(|m| m.model.as_str()).collect::<Vec<_>>(),
            vec!["b", "c", "d", OTHER_MODELS]
        );
        // The fold sums the tail rather than dropping it: the split still adds
        // up to the day it hangs off.
        assert_eq!(models.iter().map(|m| m.tokens).sum::<u64>(), 150);
        assert_eq!(models[3].tokens, 30);
    }

    // ------------------------------------------------------------------------
    // ProviderPayload tests
    // ------------------------------------------------------------------------

    #[test]
    fn provider_payload_has_error_true() {
        let payload = ProviderPayload {
            stale_reason: None,
            reported_cost: None,
            provider: "test".to_string(),
            version: None,
            source: None,
            usage: None,
            credits: None,
            error: Some(ProviderError {
                message: Some("error".to_string()),
                code: None,
                kind: None,
            }),
            stale: false,
            credential: Default::default(),
        };
        assert!(payload.has_error());
    }

    #[test]
    fn provider_payload_has_error_false() {
        let payload = ProviderPayload {
            stale_reason: None,
            reported_cost: None,
            provider: "test".to_string(),
            version: None,
            source: None,
            usage: None,
            credits: None,
            error: None,
            stale: false,
            credential: Default::default(),
        };
        assert!(!payload.has_error());
    }

    // ------------------------------------------------------------------------
    // JSON parsing tests
    // ------------------------------------------------------------------------

    #[test]
    fn a_fetchers_payload_deserialises_every_window_field() {
        let json = r#"{
            "provider": "claude",
            "version": "2.1.12",
            "source": "oauth",
            "usage": {
                "primary": {
                    "usedPercent": 19,
                    "resetDescription": "Jan 20 at 12:59PM",
                    "resetsAt": "2026-01-20T12:59:00Z",
                    "windowMinutes": 300
                },
                "secondary": {
                    "usedPercent": 12,
                    "resetDescription": "Jan 26 at 8:59AM",
                    "resetsAt": "2026-01-26T08:59:00Z",
                    "windowMinutes": 10080
                },
                "updatedAt": "2026-01-20T07:37:16Z"
            },
            "credits": null,
            "error": null
        }"#;
        let payload: ProviderPayload = serde_json::from_slice(json.as_bytes()).unwrap();
        assert_eq!(payload.provider, "claude");
        assert!(!payload.has_error());

        let usage = payload.usage.as_ref().unwrap();
        let primary = usage.primary.as_ref().unwrap();
        assert_eq!(primary.used_percent, Some(19));
        assert_eq!(primary.window_minutes, Some(300));
    }

    #[test]
    fn the_banked_reset_keys_remuda_reads_are_spelled_as_decision_0003_says() {
        let usage = UsageSnapshot {
            banked_resets: Some(BankedResets {
                available: 1,
                expires_at: Some("2026-10-22T16:00:00+00:00".into()),
                kinds: vec![BankedKind {
                    kind: ResetKind::Fable,
                    count: 1,
                    expires_at: Some("2026-10-22T16:00:00+00:00".into()),
                    clears: vec!["five_hour".into(), "seven_day_overage_included".into()],
                    idle: false,
                    grant_id: Some("launch".into()),
                }],
                client_too_old: false,
            }),
            ..UsageSnapshot::at(chrono::Utc::now())
        };
        let json = serde_json::to_value(&usage).unwrap();
        assert_eq!(json["bankedResets"]["available"], 1);
        assert_eq!(
            json["bankedResets"]["expiresAt"],
            "2026-10-22T16:00:00+00:00"
        );
        assert_eq!(
            json["bankedResets"]["kinds"],
            serde_json::json!([{"kind": "fable", "count": 1,
                                "expiresAt": "2026-10-22T16:00:00+00:00",
                                "clears": ["five_hour", "seven_day_overage_included"],
                                "grantId": "launch"}])
        );
        for (kind, name) in [
            (ResetKind::Session, "session"),
            (ResetKind::Weekly, "weekly"),
            (ResetKind::Full, "full"),
            (ResetKind::Fable, "fable"),
        ] {
            assert_eq!(serde_json::to_value(kind).unwrap(), name);
        }
        let older: BankedResets =
            serde_json::from_value(serde_json::json!({"available": 2, "expiresAt": null})).unwrap();
        assert!(older.kinds.is_empty());
        let newer: BankedResets = serde_json::from_value(serde_json::json!({
            "available": 1, "expiresAt": null,
            "kinds": [{"kind": "lunar", "count": 1, "expiresAt": null}]
        }))
        .unwrap();
        assert_eq!(newer.kinds[0].kind, ResetKind::Other);
        let unsplit = BankedResets {
            kinds: Vec::new(),
            ..usage.banked_resets.clone().unwrap()
        };
        assert!(
            serde_json::to_value(unsplit)
                .unwrap()
                .get("kinds")
                .is_none()
        );
        let none = serde_json::to_value(UsageSnapshot::at(chrono::Utc::now())).unwrap();
        assert!(none.get("bankedResets").is_none());
    }

    /// remuda reads these keys by name (decision 0003's snapshot contract). A
    /// rename here is a break there, and nothing on this side would notice.
    #[test]
    fn the_credential_keys_remuda_reads_are_spelled_as_decision_0003_says() {
        let mut payload =
            ProviderPayload::live("claude", "store", UsageSnapshot::at(chrono::Utc::now()));
        payload.credential = CredentialInfo {
            planned_resets: vec![],
            carried: false,
            name: Some("work".into()),
            active: Some(false),
            state: Some(CredentialState::Expired),
            label: Some("Acme".into()),
            plan_weight: Some(20.0),
            account_digest: None,
        };
        let json = serde_json::to_value(&payload).unwrap();
        assert_eq!(json["credential"], "work");
        assert_eq!(json["active"], false);
        assert_eq!(json["credentialState"], "expired");
        assert_eq!(json["credentialLabel"], "Acme");
        assert_eq!(json["planWeight"], 20);
        let seat = CredentialInfo {
            plan_weight: Some(1.25),
            ..CredentialInfo::default()
        };
        assert_eq!(serde_json::to_value(&seat).unwrap()["planWeight"], 1.25);
        let back: ProviderPayload = serde_json::from_value(json).unwrap();
        assert_eq!(back.credential, payload.credential);

        let mut error = crate::ProviderFetchError::new("claude".into(), "boom");
        error.credential = Some("work".into());
        error.active = true;
        let json = serde_json::to_value(&error).unwrap();
        assert_eq!(json["credential"], "work");
        assert_eq!(json["active"], true);

        // A provider with no store writes none of them, and a state from a
        // newer build reads rather than failing the snapshot.
        let plain = serde_json::to_value(ProviderPayload::live(
            "glm",
            "z.ai",
            UsageSnapshot::at(chrono::Utc::now()),
        ))
        .unwrap();
        for key in [
            "credential",
            "active",
            "credentialState",
            "credentialLabel",
            "planWeight",
        ] {
            assert!(
                plain.get(key).is_none(),
                "{key} written for a provider with no store"
            );
        }
        let newer: ProviderPayload =
            serde_json::from_str(r#"{"provider":"claude","credentialState":"revoked"}"#).unwrap();
        assert_eq!(newer.credential.state, Some(CredentialState::Other));
        let plain_error =
            serde_json::to_value(crate::ProviderFetchError::new("glm".into(), "x")).unwrap();
        assert!(plain_error.get("credential").is_none() && plain_error.get("active").is_none());
    }

    #[test]
    fn today_vs_avg_excludes_today_from_the_baseline() {
        let cost = CostInfo {
            today_usd: 20.0,
            today_tokens: 0,
            monthly_usd: 0.0,
            monthly_tokens: 0,
            today_models: Vec::new(),
            monthly_models: Vec::new(),
            burn_rate: None,
            session_usd: 0.0,
            weekly_usd: 0.0,
            // Three prior days at $10 plus today's partial entry.
            weekly_cost_history: vec![10.0, 10.0, 10.0, 20.0],
            weekly_history: Vec::new(),
            by_device: Vec::new(),
            has_unpriced: false,
            monthly_applications: Vec::new(),
            sync_note: None,
        };
        assert_eq!(cost.avg_daily_cost(), Some(10.0));
        assert_eq!(cost.today_vs_avg_percent(), Some(100.0));

        let single_day = CostInfo {
            weekly_cost_history: vec![20.0],
            ..cost
        };
        assert_eq!(single_day.today_vs_avg_percent(), None);
    }
}
