//! A fetcher's payload turned into the row every frontend renders.
//!
//! This is where the provider's own vocabulary stops. A payload speaks in
//! primary/secondary/tertiary windows and RFC3339 instants; a row speaks in the
//! labels that provider uses for its windows, percentages already clamped, and
//! reset times already relative. Past here, nothing needs to know which
//! provider it is looking at - which is what lets [`crate::panel`] build one
//! panel spec for all of them.

use std::collections::HashMap;

use chrono::{DateTime, Utc};
use serde::Serialize;

use crate::planned::Forecast;
use crate::promotions::Meter;
use crate::*;

#[derive(Debug, Clone, Copy)]
pub struct ResetInstant {
    pub at: DateTime<Utc>,
    pub(crate) forecast: Forecast,
}

impl ResetInstant {
    fn from_window(window: Option<&UsageWindow>, forecast: Forecast) -> Option<Self> {
        Some(Self {
            at: window?.resets_at.as_deref()?.parse().ok()?,
            forecast,
        })
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct ProviderRow {
    pub provider: String,
    pub session_used: Option<u8>,
    pub session_window_minutes: Option<u32>,
    pub session_reset: String,
    /// Burn pace for the session window, when it has a duration + reset time.
    pub session_pace: Option<UsagePace>,
    pub weekly_used: Option<u8>,
    pub weekly_window_minutes: Option<u32>,
    pub weekly_reset: String,
    /// Burn pace for the weekly window.
    pub weekly_pace: Option<UsagePace>,
    pub tertiary_used: Option<u8>,
    pub tertiary_reset: String,
    /// A prepaid balance in `credit_unit`, for the providers that sell one
    /// instead of a window. [`crate::panel`] formats it; a row does not.
    pub credits: Option<f64>,
    /// A named cap drawing on that same balance, for the providers that have
    /// both. Kept beside `credits` rather than replacing it, so the shape of
    /// `credits` in the snapshot every frontend parses does not move.
    pub credit_limit: Option<CreditLimit>,
    #[serde(skip_serializing_if = "CreditUnit::is_usd")]
    pub credit_unit: CreditUnit,
    pub source: String,
    pub updated: String,
    pub updated_iso: Option<String>,
    pub plan_label: Option<String>,
    pub extra_windows: Vec<ExtraWindowRow>,
    pub cost: Option<CostInfo>,
    /// True when this row came from a cached last-good payload after a failed
    /// live fetch.
    pub stale: bool,
    /// What that failed fetch said. [`crate::panel`] turns it into the status
    /// section; a frontend never formats it itself.
    pub stale_reason: Option<String>,
    /// Which credential this row's figures belong to, for a provider whose
    /// credentials a switcher stores. `None` for every other provider.
    #[serde(skip)]
    pub credential: Option<CredentialInfo>,
    /// One row per credential when the provider has more than one, the active
    /// one first. Empty otherwise. The row itself is then the active
    /// credential's, so the bar text follows the plan in use.
    #[serde(skip)]
    pub credentials: Vec<ProviderRow>,
    /// The instants the three windows reset at, for the combined header's
    /// earliest reset. The formatted countdowns above are for reading.
    #[serde(skip)]
    pub session_resets_at: Option<ResetInstant>,
    #[serde(skip)]
    pub weekly_resets_at: Option<ResetInstant>,
    #[serde(skip)]
    pub tertiary_resets_at: Option<ResetInstant>,
    #[serde(skip)]
    pub banked_resets: Option<BankedResets>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ExtraWindowRow {
    pub title: String,
    pub used: Option<u8>,
    pub reset: String,
    /// Burn pace for this window, on the same terms as the session/weekly ones.
    pub pace: Option<UsagePace>,
    /// See [`ExtraRateWindow::placeholder`].
    pub placeholder: bool,
    /// See [`ProviderRow::session_resets_at`].
    #[serde(skip)]
    pub resets_at: Option<ResetInstant>,
}

/// One row per provider, whatever its credentials.
///
/// A provider whose payloads name their credentials is one row: the selected
/// tab stays a provider, and the credentials live inside its panel. That row
/// is the active credential's, with every credential's own row under
/// [`ProviderRow::credentials`] and the provider's cost attached once, to the
/// top. Payloads that name no credential stay a row each, as they always were.
pub fn payload_to_rows_with_costs(
    payloads: Vec<ProviderPayload>,
    costs: &HashMap<String, CostInfo>,
) -> Vec<ProviderRow> {
    let mut groups: Vec<(Option<String>, Vec<ProviderRow>)> = Vec::new();
    for payload in payloads.into_iter().filter(|p| !p.has_error()) {
        let key = payload
            .credential
            .active
            .is_some()
            .then(|| payload.provider.to_lowercase());
        let cost = lookup_cost(&payload.provider, costs);
        let mut row = provider_to_row(payload);
        row.cost = cost;
        match groups.iter_mut().find(|(k, _)| key.is_some() && *k == key) {
            Some((_, rows)) => rows.push(row),
            None => groups.push((key, vec![row])),
        }
    }
    groups
        .into_iter()
        .map(|(key, mut rows)| {
            let active =
                |r: &ProviderRow| r.credential.as_ref().and_then(|c| c.active) == Some(true);
            let plain = |r: &ProviderRow| {
                key.is_none()
                    || (active(r) && r.credential.as_ref().is_some_and(|c| c.state.is_none()))
            };
            if rows.len() == 1 && plain(&rows[0]) {
                return rows.remove(0);
            }
            // Active first, then store order: a payload restored after a failed
            // fetch arrives last, and the groups must not reorder when one does.
            rows.sort_by_key(|r| {
                (
                    !active(r),
                    r.credential.as_ref().and_then(|c| c.name.clone()),
                )
            });
            // With no active credential the top level is nobody's: another
            // plan's figures in the bar would read as the plan in use.
            let mut head = if active(&rows[0]) {
                rows[0].clone()
            } else {
                vacant(&rows[0])
            };
            head.cost = rows[0].cost.clone();
            for row in &mut rows {
                row.cost = None;
            }
            head.credentials = rows;
            head
        })
        .collect()
}

/// A provider row with no figures of its own, for a provider whose credentials
/// answered but whose live login did not.
fn vacant(row: &ProviderRow) -> ProviderRow {
    ProviderRow {
        session_used: None,
        session_window_minutes: None,
        session_reset: "—".into(),
        session_pace: None,
        weekly_used: None,
        weekly_window_minutes: None,
        weekly_reset: "—".into(),
        weekly_pace: None,
        tertiary_used: None,
        tertiary_reset: "—".into(),
        credits: None,
        credit_limit: None,
        credit_unit: CreditUnit::Usd,
        plan_label: None,
        extra_windows: Vec::new(),
        stale: false,
        stale_reason: None,
        credential: None,
        credentials: Vec::new(),
        session_resets_at: None,
        weekly_resets_at: None,
        tertiary_resets_at: None,
        banked_resets: None,
        ..row.clone()
    }
}

fn lookup_cost(provider: &str, costs: &HashMap<String, CostInfo>) -> Option<CostInfo> {
    let key = provider.to_lowercase();
    if let Some(cost) = costs.get(&key) {
        return Some(cost.clone());
    }
    // A row's provider can be a longer spelling of the cost key ("claude-code"
    // against "claude") or the other way round. Only at a separator, and the
    // longest wins: a bare `starts_with` would let a future "claude-max"
    // answer for "claude", and since this walks a HashMap the money would land
    // on a different row from one run to the next.
    let extends = |long: &str, short: &str| {
        long.len() > short.len()
            && long.starts_with(short)
            && !long.as_bytes()[short.len()].is_ascii_alphanumeric()
    };
    costs
        .iter()
        .filter(|(k, _)| extends(&key, k) || extends(k, &key))
        .max_by_key(|(k, _)| k.len())
        .map(|(_, v)| v.clone())
}

/// Burn pace for a usage window, if it has the percent, duration and reset
/// time pace needs - measured as of `anchor`, dropped once the window has
/// rolled over.
///
/// The two clocks are different on purpose: the projection is measured from
/// the instant the figures were true, and thrown away against the real one,
/// because a projection to a window that has already reset describes nothing
/// that is still the case however good the numbers behind it were.
fn window_pace(
    window: &UsageWindow,
    forecast: &Forecast,
    anchor: DateTime<Utc>,
    now: DateTime<Utc>,
    meter: &Meter,
) -> Option<UsagePace> {
    let reset = DateTime::parse_from_rfc3339(window.resets_at.as_deref()?)
        .ok()?
        .with_timezone(&Utc);
    if reset <= now || (forecast.planned && window.opened_at.is_none()) {
        return None;
    }
    UsagePace::metered(
        window.used_percent?,
        window.window_minutes,
        window.resets_at.as_deref(),
        window.opened_at.as_deref(),
        anchor,
        window.burn.as_ref(),
        meter,
    )
}

pub fn format_window(window: Option<UsageWindow>) -> (Option<u8>, Option<u32>, String) {
    if let Some(window) = window {
        let used = window.used_percent.map(|used| used.min(100));
        let minutes = window.window_minutes;
        let reset = format_reset_time(window.resets_at.as_deref(), window.reset_description);
        (used, minutes, reset)
    } else {
        (None, None, "—".into())
    }
}

/// Format reset time as relative duration (e.g., "in 2h 30m") if possible,
/// otherwise fall back to the description (e.g., "Jan 22 at 5:59PM").
///
/// Counted against the clock at render time, never against the fetch: the
/// instant is absolute, so a countdown drawn from a snapshot minutes old is
/// still the right countdown. A window that rolled over since the fetch never
/// gets here: [`expire_elapsed`] has already read it as empty.
///
/// A reset instant already past by the time the provider reported it is a
/// different thing from a window that never had a reset time - and says "now"
/// rather than counting up, because the panel calls the latter "not started".
fn format_reset_time(resets_at: Option<&str>, description: Option<String>) -> String {
    if let Some(resets_at) = resets_at
        && let Ok(reset_time) = DateTime::parse_from_rfc3339(resets_at)
    {
        let now = Utc::now();
        let reset_utc = reset_time.with_timezone(&Utc);
        let duration = reset_utc.signed_duration_since(now);

        // Under a minute left rounds to "in 0m", which reads as broken on a
        // countdown that now ticks.
        return if duration.num_seconds() >= 60 {
            crate::i18n::tf!(
                "in {duration}",
                duration = fmt::format_duration(duration.num_minutes(), 3)
            )
        } else {
            crate::i18n::tr("now").to_string()
        };
    }
    // Fall back to description if we can't compute relative time
    description.unwrap_or_else(|| "—".to_string())
}

/// Every window that reset after its figures were taken, read as the empty
/// window that replaced it.
///
/// The fetch that would say so is usually seconds away, since a reset is what
/// makes the snapshot stale. Not always: a stored credential that is expired
/// is never asked again, a failed fetch keeps the old payload, and their dead
/// percentages went on feeding the combined plans header as if they were
/// spent. The comparison is the one `snapshot::rolled_over` makes, against the
/// write, so a provider that reports an instant already past keeps its figure.
fn expire_elapsed(mut usage: UsageSnapshot, now: DateTime<Utc>) -> UsageSnapshot {
    let Some(written) = usage
        .updated_at
        .as_deref()
        .and_then(|iso| DateTime::parse_from_rfc3339(iso).ok())
        .map(|at| at.with_timezone(&Utc))
    else {
        return usage;
    };
    let expire = |window: &mut UsageWindow| {
        let reset = window
            .resets_at
            .as_deref()
            .and_then(|iso| DateTime::parse_from_rfc3339(iso).ok())
            .map(|at| at.with_timezone(&Utc));
        if reset.is_some_and(|reset| reset <= now && reset > written) {
            window.used_percent = Some(0);
            window.resets_at = None;
            window.reset_description = None;
            window.opened_at = None;
            window.burn = None;
        }
    };
    for window in [
        &mut usage.primary,
        &mut usage.secondary,
        &mut usage.tertiary,
    ]
    .into_iter()
    .flatten()
    {
        expire(window);
    }
    for extra in &mut usage.extra_rate_windows {
        if let Some(window) = extra.window.as_mut() {
            expire(window);
        }
    }
    usage
}

fn provider_to_row(payload: ProviderPayload) -> ProviderRow {
    let mut session_used = None;
    let mut session_window = None;
    let mut session_reset = "—".to_string();
    let mut weekly_used = None;
    let mut weekly_window = None;
    let mut weekly_reset = "—".to_string();
    let mut tertiary_used = None;
    let mut tertiary_reset = "—".to_string();
    let mut updated = "—".to_string();
    let mut updated_iso = None;
    let mut plan_label = None;
    let mut extra_windows = Vec::new();

    let mut session_pace = None;
    let mut weekly_pace = None;
    let mut session_resets_at = None;
    let mut weekly_resets_at = None;
    let mut tertiary_resets_at = None;
    let mut banked_resets = None;

    let meter = Meter::of(&payload);
    if let Some(usage) = payload.usage {
        banked_resets = usage.banked_resets.clone();
        let now = Utc::now();
        let mut usage = expire_elapsed(usage, now);
        let forecast = |w: &mut Option<UsageWindow>| {
            Forecast::apply(w, &payload.credential.planned_resets, now)
        };
        let session = forecast(&mut usage.primary);
        let weekly = forecast(&mut usage.secondary);
        let tertiary = forecast(&mut usage.tertiary);
        // `used` stopped moving when the fetch did, so a pace measured against
        // a clock that kept going decays on its own: the longer the outage
        // lasts, the more it reads as a slowdown that never happened. The
        // payload's own instant is what the rest of the panel is already
        // showing, so the projection is measured from there.
        // A stale payload with no `updated_at` gets none at all: last known
        // values with no instant to attach them to leave nothing honest to
        // measure against.
        let anchor = usage
            .updated_at
            .as_deref()
            .and_then(|iso| DateTime::parse_from_rfc3339(iso).ok())
            .map(|at| at.with_timezone(&Utc))
            .or_else(|| (!payload.stale).then_some(now));

        if let Some(anchor) = anchor {
            session_pace = usage
                .primary
                .as_ref()
                .and_then(|w| window_pace(w, &session, anchor, now, &meter));
            weekly_pace = usage
                .secondary
                .as_ref()
                .and_then(|w| window_pace(w, &weekly, anchor, now, &meter));
        }

        session_resets_at = ResetInstant::from_window(usage.primary.as_ref(), session);
        weekly_resets_at = ResetInstant::from_window(usage.secondary.as_ref(), weekly);
        tertiary_resets_at = ResetInstant::from_window(usage.tertiary.as_ref(), tertiary);

        let (s_used, s_win, s_reset) = format_window(usage.primary);
        session_used = s_used;
        session_window = s_win;
        session_reset = session.label(s_reset);

        let (w_used, w_win, w_reset) = format_window(usage.secondary);
        weekly_used = w_used;
        weekly_window = w_win;
        weekly_reset = weekly.label(w_reset);

        let (t_used, _, t_reset) = format_window(usage.tertiary);
        tertiary_used = t_used;
        tertiary_reset = tertiary.label(t_reset);

        updated_iso = usage.updated_at.clone();
        updated = format_updated(usage.updated_at);
        plan_label = usage.login_method;

        extra_windows = usage
            .extra_rate_windows
            .into_iter()
            .filter_map(|mut w| {
                let title = w.title?;
                let status = forecast(&mut w.window);
                let placeholder = w.placeholder;
                let pace = anchor.and_then(|anchor| {
                    w.window
                        .as_ref()
                        .and_then(|window| window_pace(window, &status, anchor, now, &meter))
                });
                let resets_at = ResetInstant::from_window(w.window.as_ref(), status);
                let (used, _, reset) = format_window(w.window);
                let reset = status.label(reset);
                Some(ExtraWindowRow {
                    title,
                    used,
                    reset,
                    pace,
                    placeholder,
                    resets_at,
                })
            })
            .collect();
    }

    let (credits, credit_limit, credit_unit) = match payload.credits {
        Some(credits) => (credits.remaining, credits.limit, credits.unit),
        None => (None, None, CreditUnit::Usd),
    };

    let source = match (payload.version, payload.source) {
        (Some(version), Some(source)) => format!("{version} ({source})"),
        (Some(version), None) => version,
        (None, Some(source)) => source,
        (None, None) => "—".to_string(),
    };

    ProviderRow {
        provider: provider_label(&payload.provider).to_string(),
        session_used,
        session_window_minutes: session_window,
        session_reset,
        session_pace,
        weekly_used,
        weekly_window_minutes: weekly_window,
        weekly_reset,
        weekly_pace,
        tertiary_used,
        tertiary_reset,
        credits,
        credit_limit,
        credit_unit,
        source,
        updated,
        updated_iso,
        plan_label,
        extra_windows,
        cost: None,
        stale: payload.stale,
        stale_reason: payload.stale_reason,
        credential: payload
            .credential
            .active
            .is_some()
            .then_some(payload.credential),
        credentials: Vec::new(),
        session_resets_at,
        weekly_resets_at,
        tertiary_resets_at,
        banked_resets,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // ------------------------------------------------------------------------
    // format_window tests
    // ------------------------------------------------------------------------

    fn window_resetting_at(at: DateTime<Utc>, used: u8) -> UsageWindow {
        UsageWindow {
            used_percent: Some(used),
            reset_description: None,
            resets_at: Some(at.to_rfc3339()),
            window_minutes: Some(300),
            burn: None,
            opened_at: None,
        }
    }

    /// Omarchy d21e5810: a window that reset after the write is the empty
    /// window that replaced it, not the spent one it was.
    #[test]
    fn a_window_that_reset_since_the_write_reads_empty() {
        let now = Utc::now();
        let written = now - chrono::Duration::hours(2);
        let mut expired = window_resetting_at(now - chrono::Duration::hours(1), 93);
        expired.opened_at = Some((now - chrono::Duration::hours(6)).to_rfc3339());
        expired.burn = Some(Burn {
            per_hour: 15.,
            over_minutes: 60,
        });
        let usage = UsageSnapshot {
            primary: Some(expired),
            secondary: Some(window_resetting_at(now + chrono::Duration::hours(1), 40)),
            // Already past when the provider reported it: kept as reported.
            tertiary: Some(window_resetting_at(now - chrono::Duration::hours(3), 12)),
            extra_rate_windows: vec![ExtraRateWindow {
                id: None,
                title: Some("Weekly".into()),
                window: Some(window_resetting_at(now - chrono::Duration::minutes(5), 70)),
                placeholder: false,
            }],
            ..UsageSnapshot::at(written)
        };
        let usage = expire_elapsed(usage, now);
        let primary = usage.primary.unwrap();
        assert_eq!(primary.used_percent, Some(0));
        assert!(primary.resets_at.is_none());
        assert!(primary.opened_at.is_none());
        assert!(primary.burn.is_none());
        assert_eq!(primary.window_minutes, Some(300));
        assert_eq!(usage.secondary.unwrap().used_percent, Some(40));
        assert_eq!(usage.tertiary.unwrap().used_percent, Some(12));
        let extra = usage.extra_rate_windows[0].window.as_ref().unwrap();
        assert_eq!(extra.used_percent, Some(0));
    }

    #[test]
    fn a_window_with_no_write_instant_is_left_as_it_was() {
        let now = Utc::now();
        let usage = UsageSnapshot {
            primary: Some(window_resetting_at(now - chrono::Duration::hours(1), 93)),
            updated_at: None,
            ..UsageSnapshot::at(now)
        };
        assert_eq!(
            expire_elapsed(usage, now).primary.unwrap().used_percent,
            Some(93)
        );
    }

    #[test]
    fn format_window_with_resets_at() {
        // Use a time 2 hours and 30 minutes in the future
        let future = Utc::now() + chrono::Duration::hours(2) + chrono::Duration::minutes(30);
        let window = UsageWindow {
            used_percent: Some(42),
            reset_description: Some("Jan 20 at 12:59PM".to_string()),
            resets_at: Some(future.to_rfc3339()),
            window_minutes: Some(300),
            burn: None,
            opened_at: None,
        };
        let (used, minutes, reset) = format_window(Some(window));
        assert_eq!(used, Some(42));
        assert_eq!(minutes, Some(300));
        // Allow for slight timing variations (29-30m)
        assert!(
            reset.starts_with("in 2h 2") || reset.starts_with("in 2h 30"),
            "unexpected reset: {}",
            reset
        );
    }

    #[test]
    fn format_window_with_days() {
        let future = Utc::now()
            + chrono::Duration::days(3)
            + chrono::Duration::hours(16)
            + chrono::Duration::minutes(41);
        let window = UsageWindow {
            used_percent: Some(5),
            reset_description: Some("ignored".to_string()),
            resets_at: Some(future.to_rfc3339()),
            window_minutes: Some(10080),
            burn: None,
            opened_at: None,
        };
        let (_, _, reset) = format_window(Some(window));
        assert!(
            reset.starts_with("in 3d 16h 4"),
            "unexpected reset: {reset}"
        );
    }

    #[test]
    fn format_window_falls_back_to_description() {
        // When resets_at is missing, fall back to description
        let window = UsageWindow {
            used_percent: Some(42),
            reset_description: Some("Jan 20 at 12:59PM".to_string()),
            resets_at: None,
            window_minutes: Some(300),
            burn: None,
            opened_at: None,
        };
        let (used, minutes, reset) = format_window(Some(window));
        assert_eq!(used, Some(42));
        assert_eq!(minutes, Some(300));
        assert_eq!(reset, "Jan 20 at 12:59PM");
    }

    #[test]
    fn format_window_clamps_over_100() {
        let window = UsageWindow {
            used_percent: Some(150),
            reset_description: None,
            resets_at: None,
            window_minutes: None,
            burn: None,
            opened_at: None,
        };
        let (used, _, _) = format_window(Some(window));
        assert_eq!(used, Some(100)); // clamped to 100
    }

    #[test]
    fn format_window_none() {
        let (used, minutes, reset) = format_window(None);
        assert_eq!(used, None);
        assert_eq!(minutes, None);
        assert_eq!(reset, "—");
    }

    #[test]
    fn format_window_missing_both_resets_at_and_description() {
        let window = UsageWindow {
            used_percent: Some(50),
            reset_description: None,
            resets_at: None,
            window_minutes: Some(60),
            burn: None,
            opened_at: None,
        };
        let (_, _, reset) = format_window(Some(window));
        assert_eq!(reset, "—");
    }

    #[test]
    fn format_window_minutes_only() {
        // Use a time 45 minutes in the future
        let future = Utc::now() + chrono::Duration::minutes(45);
        let window = UsageWindow {
            used_percent: Some(10),
            reset_description: None,
            resets_at: Some(future.to_rfc3339()),
            window_minutes: Some(60),
            burn: None,
            opened_at: None,
        };
        let (_, _, reset) = format_window(Some(window));
        // Allow for slight timing variations (44-45m)
        assert!(
            reset == "in 44m" || reset == "in 45m",
            "unexpected reset: {}",
            reset
        );
    }

    #[test]
    fn format_window_reset_already_passed_says_now() {
        // The window rolled over since the fetch, so its description is as old
        // as its instant and neither of them is the answer.
        let past = Utc::now() - chrono::Duration::minutes(3);
        let window = UsageWindow {
            used_percent: Some(69),
            reset_description: Some("Jan 20 at 12:59PM".to_string()),
            resets_at: Some(past.to_rfc3339()),
            window_minutes: Some(10080),
            burn: None,
            opened_at: None,
        };
        let (_, _, reset) = format_window(Some(window));
        assert_eq!(reset, "now");
    }

    #[test]
    fn format_window_under_a_minute_says_now() {
        let soon = Utc::now() + chrono::Duration::seconds(20);
        let window = UsageWindow {
            used_percent: Some(90),
            reset_description: None,
            resets_at: Some(soon.to_rfc3339()),
            window_minutes: Some(300),
            burn: None,
            opened_at: None,
        };
        let (_, _, reset) = format_window(Some(window));
        assert_eq!(reset, "now");
    }

    // ------------------------------------------------------------------------
    // payload_to_rows_with_costs tests
    // ------------------------------------------------------------------------

    fn rows_of(payloads: Vec<ProviderPayload>) -> Vec<ProviderRow> {
        payload_to_rows_with_costs(payloads, &HashMap::new())
    }

    /// A weekly window, `used` per cent of the way through, resetting in two
    /// hours, last fetched `fetched_minutes_ago` ago.
    fn paced(
        used: u8,
        fetched_minutes_ago: i64,
        reset_in_minutes: i64,
        stale: bool,
    ) -> ProviderPayload {
        let now = Utc::now();
        let window = |used: u8| UsageWindow {
            used_percent: Some(used),
            reset_description: None,
            resets_at: Some((now + chrono::Duration::minutes(reset_in_minutes)).to_rfc3339()),
            window_minutes: Some(10080),
            burn: None,
            opened_at: None,
        };
        ProviderPayload {
            stale_reason: None,
            reported_cost: None,
            provider: "claude".to_string(),
            version: None,
            source: None,
            usage: Some(UsageSnapshot {
                primary: None,
                secondary: Some(window(used)),
                tertiary: None,
                updated_at: Some(
                    (now - chrono::Duration::minutes(fetched_minutes_ago)).to_rfc3339(),
                ),
                login_method: None,
                extra_rate_windows: Vec::new(),
                banked_resets: None,
            }),
            credits: None,
            error: None,
            stale,
            credential: Default::default(),
        }
    }

    /// Every other figure on a stale panel is the last known one. The pace used
    /// to be the exception, and dropping it is what left a window with a
    /// percentage, a reset time and no projection between them.
    #[test]
    fn a_stale_payload_keeps_the_pace_it_was_fetched_with() {
        let rows = rows_of(vec![paced(60, 90, 120, true)]);
        let pace = rows[0].weekly_pace.as_ref().expect("a stale pace");

        // Measured from the payload's own instant, not from now: an outage
        // must not walk the projection down on its own.
        let fresh = rows_of(vec![paced(60, 90, 120, false)]);
        let live = fresh[0].weekly_pace.as_ref().expect("a live pace");
        assert!(
            (pace.projected_percent - live.projected_percent).abs() < 0.001,
            "{} vs {}",
            pace.projected_percent,
            live.projected_percent
        );

        // And the anchor is what moves it: the same figures fetched ten hours
        // ago describe a window less far through, so they project higher. If
        // both were measured against `now` these would be equal.
        let older = rows_of(vec![paced(60, 600, 120, true)]);
        let older = older[0].weekly_pace.as_ref().expect("a stale pace");
        assert!(
            older.projected_percent > pace.projected_percent,
            "{} vs {}",
            older.projected_percent,
            pace.projected_percent
        );
    }

    /// However good the numbers behind it were, a projection to a window that
    /// has already rolled over describes nothing that is still the case.
    #[test]
    fn a_window_that_has_since_reset_carries_no_pace() {
        let rows = rows_of(vec![paced(60, 90, -30, true)]);
        assert!(rows[0].weekly_pace.is_none());
    }

    /// The one case that still withholds the pace: last known values with no
    /// instant to attach them to. Falling back to `now` here would quietly
    /// revive the decay this change removed, for exactly the payloads that
    /// cannot say how old they are.
    #[test]
    fn a_stale_payload_with_no_instant_carries_no_pace() {
        let mut payload = paced(60, 90, 120, true);
        payload.usage.as_mut().expect("usage").updated_at = None;
        let rows = rows_of(vec![payload]);
        assert!(rows[0].weekly_pace.is_none());
    }

    #[test]
    fn payload_to_rows_filters_errors() {
        let good = ProviderPayload {
            stale_reason: None,
            reported_cost: None,
            provider: "claude".to_string(),
            version: None,
            source: None,
            usage: None,
            credits: None,
            error: None,
            stale: false,
            credential: Default::default(),
        };
        let bad = ProviderPayload {
            stale_reason: None,
            reported_cost: None,
            provider: "codex".to_string(),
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
        let rows = rows_of(vec![good, bad]);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].provider, "Claude");
    }

    #[test]
    fn payload_to_rows_carries_the_banked_resets_to_the_panel() {
        let banked = crate::BankedResets {
            available: 1,
            expires_at: Some((chrono::Utc::now() + chrono::Duration::hours(3)).to_rfc3339()),
            kinds: Vec::new(),
            client_too_old: false,
        };
        let payload = ProviderPayload {
            stale_reason: None,
            reported_cost: None,
            provider: "claude".to_string(),
            version: None,
            source: None,
            usage: Some(UsageSnapshot {
                primary: Some(UsageWindow {
                    used_percent: Some(10),
                    reset_description: None,
                    resets_at: None,
                    window_minutes: Some(300),
                    burn: None,
                    opened_at: None,
                }),
                banked_resets: Some(banked.clone()),
                ..UsageSnapshot::at(chrono::Utc::now())
            }),
            credits: None,
            error: None,
            stale: false,
            credential: Default::default(),
        };
        let rows = rows_of(vec![payload]);
        assert_eq!(rows[0].banked_resets, Some(banked));
        let spec = crate::panel::panel_spec(&rows[0], &Default::default());
        assert!(
            spec.iter().any(|s| s
                .note
                .as_deref()
                .is_some_and(|n| n.contains("1 reset banked"))),
            "no section says so"
        );
    }

    #[test]
    fn payload_to_rows_carries_the_credit_balance() {
        let payload = ProviderPayload {
            stale_reason: None,
            reported_cost: None,
            provider: "zai".to_string(),
            version: None,
            source: None,
            usage: None,
            credits: Some(Credits {
                remaining: Some(42.567),
                limit: None,
                unit: CreditUnit::Usd,
            }),
            error: None,
            stale: false,
            credential: Default::default(),
        };
        let rows = rows_of(vec![payload]);
        assert_eq!(rows[0].credits, Some(42.567));
    }

    #[test]
    fn payload_to_rows_formats_source() {
        // Both version and source
        let payload1 = ProviderPayload {
            stale_reason: None,
            reported_cost: None,
            provider: "claude".to_string(),
            version: Some("2.1.12".to_string()),
            source: Some("oauth".to_string()),
            usage: None,
            credits: None,
            error: None,
            stale: false,
            credential: Default::default(),
        };
        let rows = rows_of(vec![payload1]);
        assert_eq!(rows[0].source, "2.1.12 (oauth)");

        // Only version
        let payload2 = ProviderPayload {
            stale_reason: None,
            reported_cost: None,
            provider: "claude".to_string(),
            version: Some("2.1.12".to_string()),
            source: None,
            usage: None,
            credits: None,
            error: None,
            stale: false,
            credential: Default::default(),
        };
        let rows = rows_of(vec![payload2]);
        assert_eq!(rows[0].source, "2.1.12");

        // Only source
        let payload3 = ProviderPayload {
            stale_reason: None,
            reported_cost: None,
            provider: "claude".to_string(),
            version: None,
            source: Some("oauth".to_string()),
            usage: None,
            credits: None,
            error: None,
            stale: false,
            credential: Default::default(),
        };
        let rows = rows_of(vec![payload3]);
        assert_eq!(rows[0].source, "oauth");

        // Neither
        let payload4 = ProviderPayload {
            stale_reason: None,
            reported_cost: None,
            provider: "claude".to_string(),
            version: None,
            source: None,
            usage: None,
            credits: None,
            error: None,
            stale: false,
            credential: Default::default(),
        };
        let rows = rows_of(vec![payload4]);
        assert_eq!(rows[0].source, "—");
    }

    #[test]
    fn lookup_cost_exact_lowercase() {
        let mut costs = HashMap::new();
        costs.insert(
            "claude".to_string(),
            CostInfo {
                today_usd: 1.0,
                today_tokens: 100,
                monthly_usd: 10.0,
                monthly_tokens: 1000,
                today_models: Vec::new(),
                monthly_models: Vec::new(),
                burn_rate: None,
                session_usd: 0.0,
                weekly_usd: 0.0,
                weekly_cost_history: Vec::new(),
                weekly_history: Vec::new(),
                by_device: Vec::new(),
                has_unpriced: false,
                monthly_applications: Vec::new(),
                sync_note: None,
            },
        );
        assert!(lookup_cost("Claude", &costs).is_some());
        assert!(lookup_cost("claude-code", &costs).is_some());
        assert!(lookup_cost("CLAUDE", &costs).is_some());
        assert!(lookup_cost("zai", &costs).is_none());
    }

    /// Two providers sharing a prefix used to answer for each other, and which
    /// one won depended on HashMap order - so the same snapshot could put the
    /// money on a different row from one run to the next.
    #[test]
    fn a_provider_never_answers_for_one_whose_name_merely_starts_the_same() {
        let cost = |usd: f64| CostInfo {
            today_usd: usd,
            ..CostInfo::default()
        };
        let mut costs = HashMap::new();
        costs.insert("claude".to_string(), cost(1.0));
        costs.insert("claudex".to_string(), cost(2.0));

        // Exact wins outright, either way round.
        assert_eq!(lookup_cost("claude", &costs).unwrap().today_usd, 1.0);
        assert_eq!(lookup_cost("claudex", &costs).unwrap().today_usd, 2.0);
        // And a longer spelling only matches across a separator.
        assert_eq!(lookup_cost("claude-code", &costs).unwrap().today_usd, 1.0);
        assert!(lookup_cost("claudexyz", &costs).is_none());
    }

    /// The selected tab stays a provider: a provider's credentials are one
    /// row, whose top level is the active credential's and which carries the
    /// provider's cost once.
    #[test]
    fn a_providers_credentials_are_one_row_led_by_the_active_one() {
        let tagged = |provider: &str, name: &str, active: bool, used: u8| {
            let mut p = paced(used, 1, 120, false);
            p.provider = provider.into();
            p.credential.name = Some(name.into());
            p.credential.active = Some(active);
            p
        };
        let mut untagged = paced(5, 1, 120, false);
        untagged.provider = "glm".into();
        let mut costs = HashMap::new();
        costs.insert("claude".to_string(), CostInfo::default());

        let rows = payload_to_rows_with_costs(
            vec![
                tagged("claude", "perso", false, 70),
                tagged("claude", "work", true, 20),
                untagged,
                tagged("codex", "only", true, 10),
            ],
            &costs,
        );
        assert_eq!(rows.len(), 3);
        let claude = &rows[0];
        assert_eq!(
            claude.weekly_used,
            Some(20),
            "the bar follows the plan in use"
        );
        let names: Vec<_> = claude
            .credentials
            .iter()
            .map(|r| r.credential.as_ref().unwrap().name.clone().unwrap())
            .collect();
        assert_eq!(names, ["work", "perso"]);
        assert!(claude.cost.is_some());
        assert!(claude.credentials.iter().all(|r| r.cost.is_none()));
        // One credential draws as it always did.
        assert!(rows[2].credentials.is_empty());
        assert!(rows[1].credential.is_none());
    }

    /// The live login failed and nothing was restored for it: the stored
    /// credentials still draw, but none of them stands in for the plan in use,
    /// and a lone expired one still says it is expired.
    #[test]
    fn with_no_active_credential_the_bar_is_nobodys() {
        let stored = |name: &str, used: u8| {
            let mut p = paced(used, 1, 120, false);
            p.credential.name = Some(name.into());
            p.credential.active = Some(false);
            p
        };
        let rows = rows_of(vec![stored("work", 20), stored("perso", 70)]);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].weekly_used, None);
        let names: Vec<_> = rows[0]
            .credentials
            .iter()
            .map(|r| r.credential.as_ref().unwrap().name.clone().unwrap())
            .collect();
        assert_eq!(
            names,
            ["perso", "work"],
            "store order, whatever order they arrived in"
        );

        let mut expired = stored("old", 0);
        expired.credential.state = Some(CredentialState::Expired);
        let rows = rows_of(vec![expired]);
        assert_eq!(
            rows[0].credentials.len(),
            1,
            "the state has a group to be drawn in"
        );
    }
}
