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
            .and_then(|store| Self::read(&store).ok())
            .unwrap_or_default()
    }

    pub fn read(store: &std::path::Path) -> Result<Self, String> {
        let Some(file) = crate::credentials::plan_file(store)? else {
            return Ok(Self::default());
        };
        serde_json::from_slice(&file).map_err(|e| {
            format!(
                "invalid plan data at line {}, column {}",
                e.line(),
                e.column()
            )
        })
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

#[derive(Debug, Clone, Copy, Default)]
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        CredentialsConfig, UsageSnapshot,
        credentials::tests::{set_mode, temp_store},
        payload_to_rows_with_costs,
    };
    use serde_json::json;

    fn payload(now: DateTime<Utc>) -> ProviderPayload {
        let mut usage = UsageSnapshot::at(now);
        usage.secondary = Some(UsageWindow {
            used_percent: Some(40),
            reset_description: None,
            resets_at: Some((now + chrono::Duration::days(6)).to_rfc3339()),
            window_minutes: Some(10080),
            opened_at: None,
            burn: None,
        });
        let mut p = ProviderPayload::live("codex", "store", usage);
        p.credential.name = Some("work".into());
        p.credential.active = Some(true);
        p
    }

    #[test]
    fn planned_resets_change_the_forecast_only() {
        let now = Utc::now();
        let ms = now.timestamp_millis();
        let store = temp_store("planned");
        let file = store.join(".planned-resets.json");
        let config = TokenGaugeConfig {
            credentials: CredentialsConfig {
                store: store.clone(),
                ..Default::default()
            },
            ..Default::default()
        };
        let plan = |at| json!({"id":"abc","provider":"codex","login":"work","minutes":10080,"created":ms-HOUR,"at":at});
        let day = 24 * HOUR;
        std::fs::write(
            &file,
            json!([plan(ms + day * 2), plan(ms + day)]).to_string(),
        )
        .unwrap();
        set_mode(&file, 0o600);
        let plans = Plans::load(&config);
        assert_eq!(plans.for_login("codex", Some("other"), ms).count(), 0);
        assert_eq!(plans.for_login("claude", Some("work"), ms).count(), 0);
        let mut p = payload(now);
        let old = serde_json::to_value(&p.usage).unwrap();
        assert!(plans.changed(std::slice::from_ref(&p), ms, ms));
        plans.attach(std::slice::from_mut(&mut p), ms);
        assert_eq!(serde_json::to_value(&p.usage).unwrap(), old);
        assert!(!plans.changed(std::slice::from_ref(&p), ms, ms));
        assert!(plans.changed(std::slice::from_ref(&p), ms, ms + day));
        assert!(!plans.changed(std::slice::from_ref(&p), ms + day, ms + day));
        let copy: ProviderPayload =
            serde_json::from_value(serde_json::to_value(&p).unwrap()).unwrap();
        let rows = payload_to_rows_with_costs(vec![copy], &Default::default());
        let row = &rows[0];
        assert_eq!(row.weekly_used, Some(40));
        assert!(row.weekly_reset.contains("planned"), "{}", row.weekly_reset);
        let pace = row.weekly_pace.unwrap();
        assert!((pace.projected_percent - 80.).abs() < 0.01);
        assert!((pace.delta_percent + 10.).abs() < 0.01);
        assert!(pace.will_last_to_reset);
        assert!(
            crate::panel::overview(row)
                .iter()
                .any(|line| line.reset.contains("planned"))
        );
        std::fs::write(&file, "[]").unwrap();
        assert!(Plans::load(&config).changed(&[p], ms, ms));
        std::fs::remove_dir_all(store).unwrap();
    }

    #[test]
    fn a_future_plan_cannot_revive_pace_after_a_real_reset() {
        let now = Utc::now();
        let mut p = payload(now);
        let usage = p.usage.as_mut().unwrap();
        usage.updated_at = Some((now - chrono::Duration::minutes(61)).to_rfc3339());
        usage.primary = Some(UsageWindow {
            used_percent: Some(80),
            reset_description: None,
            resets_at: Some((now - chrono::Duration::minutes(1)).to_rfc3339()),
            window_minutes: Some(300),
            opened_at: Some((now - chrono::Duration::minutes(301)).to_rfc3339()),
            burn: Some(crate::Burn {
                per_hour: 20.,
                over_minutes: 60,
            }),
        });
        p.credential.planned_resets.push(PlannedReset {
            at: now.timestamp_millis() + HOUR,
            created: now.timestamp_millis() - 2 * HOUR,
            minutes: Some(300),
        });
        let rows = payload_to_rows_with_costs(vec![p], &Default::default());
        let row = &rows[0];
        assert_eq!(row.session_used, Some(0));
        assert!(row.session_reset.contains("planned"));
        assert!(row.session_pace.is_none());
        let lines = crate::panel::overview(row);
        assert!(lines[0].marker.is_none());
        assert!(!lines[1].reset.starts_with("in "));
    }

    #[test]
    fn overview_keeps_plan_labels_per_window_without_a_store_login() {
        let now = Utc::now();
        let mut p = payload(now);
        p.provider = "mistral".into();
        p.credential = Default::default();
        let usage = p.usage.as_mut().unwrap();
        usage.extra_rate_windows.push(crate::ExtraRateWindow {
            id: None,
            title: Some("Other".into()),
            placeholder: false,
            window: usage.secondary.clone(),
        });
        for (offset, label) in [(24 * HOUR, "planned"), (-1000, "awaiting confirmation")] {
            p.credential.planned_resets = vec![PlannedReset {
                at: now.timestamp_millis() + offset,
                created: now.timestamp_millis() - HOUR,
                minutes: Some(10080),
            }];
            let rows = payload_to_rows_with_costs(vec![p.clone()], &Default::default());
            assert!(rows[0].credential.is_none());
            let lines = crate::panel::overview(&rows[0]);
            assert_eq!(lines.len(), 2);
            for line in lines {
                assert!(line.reset.contains(label), "{}", line.reset);
                assert!(line.tooltip.contains(label), "{}", line.tooltip);
            }
        }
    }

    #[test]
    fn planned_countdown_without_an_opening_has_no_pace() {
        let now = Utc::now();
        let mut p = payload(now);
        p.usage
            .as_mut()
            .unwrap()
            .secondary
            .as_mut()
            .unwrap()
            .resets_at = None;
        p.credential.planned_resets.push(PlannedReset {
            at: now.timestamp_millis() + HOUR,
            created: now.timestamp_millis(),
            minutes: None,
        });
        let rows = crate::i18n::with_language(crate::i18n::Language::Fr, || {
            payload_to_rows_with_costs(vec![p], &Default::default())
        });
        assert!(rows[0].weekly_reset.contains("prévu"));
        assert!(rows[0].weekly_pace.is_none());
        assert_eq!(rows[0].weekly_used, Some(40));
    }

    #[test]
    fn planned_reset_expiry_never_clears_usage() {
        let now = Utc::now();
        let ms = now.timestamp_millis();
        let p = payload(now);
        let mut w = p.usage.clone().unwrap().secondary;
        let mut plan = PlannedReset {
            at: ms - 1000,
            created: ms - HOUR,
            minutes: Some(10080),
        };
        assert!(plan.pending(&p, now));
        let status = Forecast::apply(&mut w, &[plan], now);
        assert!(status.awaiting && !status.planned);
        assert!(status.label("later".into()).contains("awaiting"));
        assert_eq!(w.as_ref().unwrap().used_percent, Some(40));
        plan.at = ms - HOUR;
        assert!(!Forecast::apply(&mut w, &[plan], now).awaiting);
        plan.at = ms + 7 * 24 * HOUR;
        assert!(!Forecast::apply(&mut w, &[plan], now).planned);
        plan.at = ms + HOUR;
        plan.minutes = Some(300);
        assert!(!Forecast::apply(&mut w, &[plan], now).planned);
        plan.minutes = None;
        plan.at = ms - 1000;
        w.as_mut().unwrap().opened_at = Some(now.to_rfc3339());
        assert!(!Forecast::apply(&mut w, &[plan], now).awaiting);
        let mut fresh = p;
        fresh.usage.as_mut().unwrap().secondary = w;
        assert!(!plan.pending(&fresh, now));
    }
}
