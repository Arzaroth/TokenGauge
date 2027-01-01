use std::collections::HashSet;
use std::io;
use std::path::Path;
use std::time::Duration;

use chrono::{DateTime, Local, NaiveDate, Utc};
use serde::Deserialize;

use crate::{CostInfo, DayModelCost, ModelCost};

use super::{
    Firsts, Source, TokenCounts, UsageEvent, dedup_key, first_seen, jsonl, pricing::ServiceTier,
};

const SESSION_PREFIX: &str = "openbot:";

impl super::TranscriptRead {
    pub(crate) fn openbot_month_tokens(&self, today: NaiveDate) -> u64 {
        let month = crate::month_start(today)..=today;
        self.events
            .iter()
            .filter(|event| event.openbot && month.contains(&event.date))
            .map(|event| event.tokens.total())
            .sum()
    }
}

impl super::NativeCostReport {
    pub(crate) fn include_fallback(&mut self, provider: String, mut cost: CostInfo) {
        if provider == "codex"
            && self.codex_background_only
            && let Some(mut background) = self.costs.remove(&provider)
        {
            background.today_usd += cost.today_usd;
            background.today_tokens += cost.today_tokens;
            background.monthly_usd += cost.monthly_usd;
            background.monthly_tokens += cost.monthly_tokens;
            if cost.monthly_applications.is_empty() {
                background
                    .monthly_applications
                    .extend(
                        cost.monthly_models
                            .iter()
                            .map(|model| crate::ApplicationUsage {
                                application: String::new(),
                                alias: None,
                                model: model.model.clone(),
                                tokens: model.tokens,
                                usd: (!cost.has_unpriced).then_some(model.usd),
                            }),
                    );
            } else {
                background
                    .monthly_applications
                    .append(&mut cost.monthly_applications);
            }
            add_models(&mut background.today_models, cost.today_models);
            add_models(&mut background.monthly_models, cost.monthly_models);
            for day in &mut background.weekly_history {
                day.by_device.clear();
                if day
                    .date
                    .parse::<NaiveDate>()
                    .is_ok_and(|date| self.codex_ordinary_days.contains(&date))
                {
                    continue;
                }
                if let Some(other) = cost.weekly_history.iter().find(|d| d.date == day.date) {
                    day.usd += other.usd;
                    day.tokens += other.tokens;
                    for model in &other.by_model {
                        if let Some(row) = day.by_model.iter_mut().find(|m| m.model == model.model)
                        {
                            row.usd += model.usd;
                            row.tokens += model.tokens;
                        } else {
                            day.by_model.push(model.clone());
                        }
                    }
                    day.by_model = DayModelCost::top(std::mem::take(&mut day.by_model));
                }
            }
            background.weekly_cost_history =
                background.weekly_history.iter().map(|d| d.usd).collect();
            background.weekly_usd = background.weekly_cost_history.iter().sum();
            background.by_device.clear();
            background.burn_rate = cost.burn_rate;
            background.session_usd = cost.session_usd;
            self.recent.remove(&provider);
            cost = background;
        }
        self.costs.insert(provider, cost);
    }
}

fn add_models(rows: &mut Vec<ModelCost>, models: Vec<ModelCost>) {
    for row in rows.iter_mut() {
        row.by_device.clear();
    }
    for model in models {
        if let Some(row) = rows.iter_mut().find(|m| m.model == model.model) {
            row.usd += model.usd;
            row.tokens += model.tokens;
            row.input_tokens += model.input_tokens;
            row.output_tokens += model.output_tokens;
            row.cache_read_tokens += model.cache_read_tokens;
            row.cache_creation_tokens += model.cache_creation_tokens;
        } else {
            rows.push(model);
        }
    }
    rows.sort_by(|a, b| b.usd.total_cmp(&a.usd).then_with(|| a.model.cmp(&b.model)));
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Record {
    session: String,
    id: String,
    at: DateTime<Utc>,
    model: String,
    input: u32,
    output: u32,
    read: u32,
    write: u32,
}

pub(super) fn read(
    path: &Path,
    since: NaiveDate,
    firsts: &mut Firsts,
    events: &mut Vec<UsageEvent>,
) -> io::Result<()> {
    let mut reader = jsonl::open(path)?;
    let modified = reader.get_ref().metadata()?.modified()?;
    let mut buffer = jsonl::LineBuffer::default();
    let mut pending = Vec::new();
    let mut starts = Firsts::new();
    let mut seen = HashSet::new();
    while let Some(line) = buffer.read(&mut reader)? {
        let row: Record = serde_json::from_str(line)?;
        if [&row.id, &row.session]
            .iter()
            .any(|id| id.len() != 64 || !id.bytes().all(|b| b.is_ascii_hexdigit()))
            || row.model.is_empty()
            || row.model.len() > 128
            || !row
                .model
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
        {
            return Err(io::ErrorKind::InvalidData.into());
        }
        let tokens = TokenCounts {
            input: row.input.into(),
            output: row.output.into(),
            cache_read: row.read.into(),
            cache_write_5m: row.write.into(),
            cache_write_1h: 0,
        };
        let key = dedup_key("openbot", &row.id);
        if tokens.total() == 0 || !seen.insert(key) {
            continue;
        }
        let session = format!("{SESSION_PREFIX}{}", row.session);
        first_seen(&mut starts, &session, row.at);
        let date = row.at.with_timezone(&Local).date_naive();
        if date >= since {
            pending.push(UsageEvent {
                provider: "codex",
                model: row.model,
                date,
                at: row.at,
                tokens,
                key: Some(key),
                attribution: crate::cost::remuda::Attribution::client("OpenBot"),
                openbot: true,
                one_request: false,
                service_tier: ServiceTier::Standard,
                session: Some(session),
                starts_session: false,
                login: None,
                source: Source::Cli,
            });
        }
    }
    jsonl::merge_firsts(firsts, starts);
    events.extend(pending);
    let incomplete = match modified.elapsed() {
        Ok(age) => age > Duration::from_secs(900),
        Err(skew) => skew.duration() > Duration::from_secs(60),
    };
    if incomplete {
        return Err(io::ErrorKind::TimedOut.into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::time::SystemTime;

    use super::*;
    use crate::cost::{Roots, read_checked};
    use crate::statefiles::tests::cache_test_dir;

    fn since() -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 12, 1).unwrap()
    }

    #[test]
    fn fallback_merges_folded_daily_models_once() {
        let cost = |counts: &[u64], prefix: &str| CostInfo {
            weekly_history: vec![crate::DayCost {
                date: "2026-12-10".into(),
                tokens: counts.iter().sum(),
                usd: counts.iter().sum::<u64>() as f64,
                by_device: vec![],
                by_model: DayModelCost::top(
                    counts
                        .iter()
                        .enumerate()
                        .map(|(i, &tokens)| DayModelCost {
                            model: format!("{prefix}{i}"),
                            tokens,
                            usd: tokens as f64,
                        })
                        .collect(),
                ),
            }],
            ..Default::default()
        };
        let mut report = crate::cost::NativeCostReport {
            codex_background_only: true,
            ..Default::default()
        };
        report
            .costs
            .insert("codex".into(), cost(&[100, 90, 80, 70, 60], "bg"));
        report.include_fallback("codex".into(), cost(&[100], "cli"));
        let day = &report.costs["codex"].weekly_history[0];
        let split = &day.by_model;
        assert_eq!(
            split
                .iter()
                .filter(|row| row.model == crate::OTHER_MODELS)
                .count(),
            1
        );
        assert_eq!(split.iter().map(|row| row.tokens).sum::<u64>(), 500);
        assert_eq!(split.iter().map(|row| row.usd).sum::<f64>(), day.usd);
        assert_eq!(split.last().unwrap().tokens, 210);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn only_ephemeral_codex_calls_supplement_rollouts() {
        use std::os::unix::fs::PermissionsExt;
        use std::process::Command;

        let dir = cache_test_dir("openbot-export");
        let output = dir.join("private");
        fs::create_dir(&output).unwrap();
        let db = rusqlite::Connection::open(dir.join("openbot.db")).unwrap();
        db.execute_batch(
            "CREATE TABLE agent_usage_records (
            agent_id TEXT, record_id TEXT, session_id TEXT, occurred_at TEXT,
            provider TEXT, model TEXT, tokens_json TEXT, prompt TEXT,
            PRIMARY KEY(agent_id, record_id))",
        )
        .unwrap();
        let id = "11111111-2222-4333-8444-555555555555";
        for (index, (prefix, provider)) in [
            ("finish-check:", "codex"),
            ("workflow:", "codex"),
            ("", "codex"),
            ("routine:", "codex"),
            ("new-kind:", "codex"),
            ("workflow:", "claude"),
            ("finish-check:invalid", "codex"),
        ]
        .into_iter()
        .enumerate()
        {
            db.execute(
                "INSERT INTO agent_usage_records VALUES ('private-agent', ?, ?,
                 '2026-12-10T12:00:00Z', ?, 'gpt-5.5', ?, 'private-prompt')",
                rusqlite::params![
                    format!("private-{index}"),
                    format!("{prefix}{id}"),
                    provider,
                    r#"{"uncachedInput":10,"output":2,"cachedInput":100,"cacheCreation":3}"#
                ],
            )
            .unwrap();
        }
        let mut export = Command::new("python3");
        export
            .arg(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../../scripts/export-openbot.py"
            ))
            .arg("--default-codex-only")
            .arg(&dir)
            .arg(&output);
        let path = output.join("openbot.jsonl");
        let registry = dir.join("openbot-provider-accounts-v1.json");
        fs::write(
            &registry,
            r#"{"version":1,"accounts":[{"provider":"claude"}]}"#,
        )
        .unwrap();
        assert!(export.status().unwrap().success());
        let data = fs::read_to_string(&path).unwrap();
        assert_eq!(data.lines().count(), 2);
        assert!(!data.contains("private") && !data.contains(id));
        assert_eq!(fs::metadata(&path).unwrap().permissions().mode() & 0o077, 0);
        let sessions = dir.join("sessions");
        fs::create_dir(&sessions).unwrap();
        fs::write(sessions.join("regular.jsonl"),
            r#"{"timestamp":"2026-12-10T12:00:00Z","model":"gpt-5.5","usage":{"input_tokens":10,"output_tokens":2}}"#).unwrap();
        let mut roots = Roots {
            codex: vec![sessions],
            ..Default::default()
        };
        assert_eq!(read_checked(&roots, since()).events.len(), 1);
        roots.openbot = Some(path.clone());
        fs::write(&path, data.repeat(2)).unwrap();
        let read = read_checked(&roots, since());
        assert!(read.gaps.is_empty());
        assert_eq!(read.openbot_complete, Some(true));
        assert_eq!(read.events.len(), 3);
        assert_eq!(read.openbot_month_tokens(since()), 0);
        assert_eq!(
            read.openbot_month_tokens(since() + chrono::Days::new(15)),
            230
        );
        assert_eq!(
            read.openbot_month_tokens(since() + chrono::Days::new(31)),
            0
        );
        assert_eq!(
            read.events.iter().map(|e| e.tokens.total()).sum::<u64>(),
            242
        );
        for event in &read.events[1..] {
            assert_eq!(event.provider, "codex");
            assert!(event.login.is_none() && event.starts_session);
            assert_eq!(event.tokens.cache_read, 100);
            assert_eq!(event.tokens.cache_creation(), 3);
        }
        assert!(export.status().unwrap().success());
        assert_eq!(fs::read_to_string(&path).unwrap(), data);
        let change_time = |at: &str| {
            db.execute(
                "UPDATE agent_usage_records SET occurred_at=? WHERE record_id='private-1'",
                [at],
            )
            .unwrap();
        };
        change_time("2026-12-10T13:30:00+01:30");
        assert!(export.status().unwrap().success());
        assert_eq!(fs::read_to_string(&path).unwrap(), data);
        change_time("20261210T120000Z");
        fs::remove_file(&path).unwrap();
        assert!(export.status().unwrap().success());
        assert_eq!(fs::read_to_string(&path).unwrap(), data);
        let normalized = read_checked(&roots, since());
        assert!(normalized.gaps.is_empty());
        assert_eq!(normalized.events.len(), 3);
        change_time("2026-12-10T12:00:00");
        assert!(!export.output().unwrap().status.success());
        assert_eq!(fs::read_to_string(&path).unwrap(), data);
        change_time("2026-12-10T12:00:00Z");
        fs::write(
            &registry,
            r#"{"version":1,"accounts":[{"provider":"codex"}]}"#,
        )
        .unwrap();
        assert!(!export.output().unwrap().status.success());
        fs::remove_file(registry).unwrap();
        db.execute("UPDATE agent_usage_records SET tokens_json='{}'", [])
            .unwrap();
        assert!(!export.output().unwrap().status.success());
        assert_eq!(fs::read_to_string(&path).unwrap(), data);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn incomplete_exports_cannot_replace_fleet_history() {
        let dir = cache_test_dir("openbot-gaps");
        let path = dir.join("openbot.jsonl");
        let roots = Roots {
            openbot: Some(path.clone()),
            ..Default::default()
        };
        let read = || read_checked(&roots, since());
        assert_eq!(read().gaps, std::slice::from_ref(&path));
        let line = serde_json::json!({
            "session": "a".repeat(64), "id": "b".repeat(64),
            "at": "2026-12-08T12:00:00Z", "model": "gpt-5.5",
            "input": 1, "output": 1, "read": 0, "write": 0,
        });
        let mut previous = line.clone();
        previous["id"] = "c".repeat(64).into();
        previous["at"] = "2026-11-28T00:00:00Z".into();
        fs::write(&path, format!("{previous}\n{line}\n")).unwrap();
        assert!(roots.all().is_empty());
        let result = read();
        assert_eq!(result.events.len(), 1);
        assert!(!result.events[0].starts_session);
        let file = fs::File::options().write(true).open(&path).unwrap();
        let now = SystemTime::now();
        file.set_modified(now + Duration::from_secs(30)).unwrap();
        assert!(read().gaps.is_empty());
        for modified in [
            now - Duration::from_secs(901),
            now + Duration::from_secs(86_400),
        ] {
            file.set_modified(modified).unwrap();
            let incomplete = read();
            assert_eq!(incomplete.gaps, std::slice::from_ref(&path));
            assert_eq!(incomplete.events.len(), 1);
            assert_eq!(incomplete.openbot_complete, Some(false));
        }
        drop(file);
        for bad in [
            "{".to_owned(),
            line.to_string().replace("gpt-5.5", "bad name"),
        ] {
            fs::write(&path, format!("{line}\n{bad}")).unwrap();
            let partial = read();
            assert!(partial.events.is_empty());
            assert_eq!(partial.openbot_complete, Some(false));
            assert_eq!(partial.gaps, std::slice::from_ref(&path));
        }
        fs::remove_dir_all(dir).unwrap();
    }
}
