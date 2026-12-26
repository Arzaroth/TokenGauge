use chrono::{DateTime, Utc};
use serde::Deserialize;

use crate::{PlannedReset, ProviderPayload, TokenGaugeConfig, UsageWindow};

const HOUR: i64 = 3_600_000;

#[derive(Deserialize)]
struct Entry {
    provider: String,
    login: Option<String>,
    #[serde(flatten)]
    reset: PlannedReset,
}

#[derive(Default, Deserialize)]
pub(crate) struct Plans(Vec<Entry>);

impl Plans {
    pub fn load(config: &TokenGaugeConfig) -> Self {
        config
            .credentials
            .store_root()
            .and_then(|store| crate::credentials::plan_file(&store))
            .and_then(|file| serde_json::from_slice(&file).ok())
            .unwrap_or_default()
    }

    pub fn for_login<'a>(
        &'a self,
        provider: &'a str,
        login: Option<&'a str>,
        now: i64,
    ) -> impl Iterator<Item = PlannedReset> + 'a {
        self.0
            .iter()
            .filter(move |e| {
                e.provider.eq_ignore_ascii_case(provider)
                    && e.login.as_deref().is_none_or(|name| Some(name) == login)
                    && e.reset.at > now.saturating_sub(HOUR)
                    && e.reset.created < e.reset.at
                    && DateTime::from_timestamp_millis(e.reset.at).is_some()
            })
            .map(|e| e.reset)
    }

    pub fn attach(&self, payloads: &mut [ProviderPayload], now: i64) {
        for p in payloads {
            p.credential.planned_resets = self
                .for_login(&p.provider, p.credential.name.as_deref(), now)
                .collect();
        }
    }

    pub fn changed(&self, payloads: &[ProviderPayload], since: i64, now: i64) -> bool {
        payloads.iter().any(|p| {
            self.for_login(&p.provider, p.credential.name.as_deref(), now)
                .ne(p.credential.planned_resets.iter().copied())
                || p.credential
                    .planned_resets
                    .iter()
                    .any(|r| r.at > since && r.at <= now)
        })
    }
}

fn opening(w: &UsageWindow) -> Option<DateTime<Utc>> {
    let parse = |s: &str| s.parse::<DateTime<Utc>>().ok();
    let estimated = w
        .resets_at
        .as_deref()
        .and_then(parse)
        .zip(w.window_minutes)
        .and_then(|(at, m)| at.checked_sub_signed(chrono::Duration::minutes(m.into())));
    w.opened_at.as_deref().and_then(parse).max(estimated)
}

impl PlannedReset {
    pub(crate) fn pending(&self, p: &ProviderPayload, now: DateTime<Utc>) -> bool {
        if self.at > now.timestamp_millis() {
            return false;
        }
        let Some(u) = &p.usage else { return false };
        let asked = u
            .updated_at
            .as_deref()
            .and_then(|s| s.parse::<DateTime<Utc>>().ok());
        if asked.is_none_or(|t| t.timestamp_millis() < self.at) {
            return true;
        }
        [&u.primary, &u.secondary, &u.tertiary]
            .into_iter()
            .chain(u.extra_rate_windows.iter().map(|e| &e.window))
            .flatten()
            .any(|w| {
                (self.minutes.is_none() || self.minutes == w.window_minutes)
                    && opening(w)
                        .is_none_or(|start| start > now || start.timestamp_millis() < self.at)
            })
    }
}

#[derive(Default)]
pub(crate) struct Forecast {
    pub planned: bool,
    pub awaiting: bool,
}

impl Forecast {
    pub fn apply(
        window: &mut Option<UsageWindow>,
        plans: &[PlannedReset],
        now: DateTime<Utc>,
    ) -> Self {
        let mut status = Self::default();
        let Some(w) = window else { return status };
        if plans.is_empty() {
            return status;
        }
        let end = w
            .resets_at
            .as_deref()
            .and_then(|s| s.parse::<DateTime<Utc>>().ok());
        let opened = opening(w);
        let mut next = None;
        for plan in plans {
            if plan.minutes.is_some() && plan.minutes != w.window_minutes {
                continue;
            }
            let Some(at) = DateTime::from_timestamp_millis(plan.at) else {
                continue;
            };
            if opened.is_some_and(|start| start <= now && start >= at) {
                continue;
            }
            if at <= now {
                status.awaiting |= plan.at > now.timestamp_millis() - HOUR;
            } else if end.is_none_or(|dt| at < dt) && next.is_none_or(|dt| at < dt) {
                next = Some(at);
            }
        }
        if let Some(at) = next {
            status.planned = true;
            w.opened_at = opened.map(|dt| dt.to_rfc3339());
            w.resets_at = Some(at.to_rfc3339());
        }
        status
    }

    pub fn label(&self, mut reset: String) -> String {
        if self.planned {
            reset = crate::i18n::tf!("{reset} (planned)", reset = reset);
        }
        if self.awaiting {
            reset = crate::i18n::tf!("{reset} (awaiting confirmation)", reset = reset);
        }
        reset
    }
}
