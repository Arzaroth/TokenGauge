use std::collections::HashSet;
use std::io::{BufRead, BufReader};
use std::path::Path;

use chrono::{DateTime, Local, NaiveDate, Utc};
use rusqlite::{Connection, OpenFlags};
use serde_json::Value;

use super::{
    Firsts, Source, TokenCounts, TranscriptRead, UsageEvent, digest_u64, first_seen, jsonl_files,
    mark_starts, pricing::ServiceTier,
};

pub(super) fn self_hosted(provider: &str, model: &str) -> bool {
    let model = model.to_ascii_lowercase();
    let provider = provider.to_ascii_lowercase();
    !model.is_empty()
        && !model.ends_with(":cloud")
        && !model.ends_with("-cloud")
        && !model.starts_with("ollama-cloud/")
        && (matches!(
            provider.as_str(),
            "omarchy-local"
                | "ollama"
                | "lmstudio"
                | "lm-studio"
                | "llamacpp"
                | "llama.cpp"
                | "llama-cpp"
                | "vllm"
                | "local"
        ) || provider.starts_with("omarchy-local-"))
}

pub(super) fn pi_sessions() -> Option<std::path::PathBuf> {
    std::env::var_os("PI_CODING_AGENT_DIR")
        .filter(|p| !p.is_empty())
        .map(std::path::PathBuf::from)
        .or_else(|| dirs::home_dir().map(|dir| dir.join(".pi/agent")))
        .map(|dir| dir.join("sessions"))
}

pub(super) fn read(read: &mut TranscriptRead) {
    let mut scan = Scan::default();
    if let Some(pi) = pi_sessions() {
        for file in jsonl_files(&pi, read.since, &mut read.gaps) {
            if scan.pi(&file, read.since).is_err() {
                read.gaps.push(file);
            }
        }
    }
    let db = crate::opencode::database_path();
    if db.try_exists().unwrap_or(true) && scan.opencode(&db, read.since).is_err() {
        read.gaps.push(db);
    }
    mark_starts(&mut scan.events, &scan.firsts, read.since);
    read.events.extend(scan.events);
}

#[derive(Default)]
struct Scan {
    seen: HashSet<u64>,
    firsts: Firsts,
    events: Vec<UsageEvent>,
}

fn timestamp(value: &Value) -> Option<DateTime<Utc>> {
    value
        .as_i64()
        .and_then(DateTime::from_timestamp_millis)
        .or_else(|| value.as_str()?.parse().ok())
}

fn number(value: &Value) -> u64 {
    value.as_u64().unwrap_or(0)
}

impl Scan {
    fn record(
        &mut self,
        since: NaiveDate,
        session: &str,
        key: u64,
        at: DateTime<Utc>,
        model: &str,
        tokens: TokenCounts,
    ) {
        if tokens.total() == 0 || !self.seen.insert(key) {
            return;
        }
        first_seen(&mut self.firsts, session, at);
        let date = at.with_timezone(&Local).date_naive();
        if date < since {
            return;
        }
        self.events.push(UsageEvent {
            provider: "local",
            model: model.to_owned(),
            at,
            date,
            tokens,
            key: Some(key),
            attribution: crate::cost::remuda::Attribution::client(if session.starts_with("pi:") {
                "Pi"
            } else {
                "OpenCode"
            }),
            openbot: false,
            one_request: true,
            service_tier: ServiceTier::Standard,
            session: Some(session.to_owned()),
            starts_session: false,
            login: None,
            source: Source::Cli,
        });
    }

    fn pi(&mut self, path: &Path, since: NaiveDate) -> std::io::Result<()> {
        let mut session = format!("pi:{}", path.display());
        let file = std::fs::File::open(path)?;
        let mut reader = BufReader::new(file);
        let mut malformed = false;
        let mut line = Vec::new();
        for index in 0.. {
            line.clear();
            if reader.read_until(b'\n', &mut line)? == 0 {
                break;
            }
            let Ok(entry) = serde_json::from_slice::<Value>(&line) else {
                malformed |= line.ends_with(b"\n") && !line.iter().all(u8::is_ascii_whitespace);
                continue;
            };
            if entry["type"] == "session"
                && let Some(id) = entry["id"].as_str()
            {
                session = format!("pi:{id}");
                continue;
            }
            let msg = &entry["message"];
            let model = msg["model"].as_str().unwrap_or_default();
            if entry["type"] != "message"
                || msg["role"] != "assistant"
                || !self_hosted(msg["provider"].as_str().unwrap_or_default(), model)
            {
                continue;
            }
            let Some(at) = timestamp(&msg["timestamp"]).or_else(|| timestamp(&entry["timestamp"]))
            else {
                continue;
            };
            let id = msg["responseId"]
                .as_str()
                .filter(|s| !s.is_empty())
                .or_else(|| entry["id"].as_str())
                .map(str::to_owned)
                .unwrap_or_else(|| format!("{session}:{index}"));
            let key = digest_u64(&[b"pi", id.as_bytes(), &at.timestamp_millis().to_be_bytes()]);
            let u = &msg["usage"];
            self.record(
                since,
                &session,
                key,
                at,
                model,
                TokenCounts {
                    input: number(&u["input"]),
                    output: number(&u["output"]),
                    cache_read: number(&u["cacheRead"]),
                    cache_write_5m: number(&u["cacheWrite"]),
                    cache_write_1h: 0,
                },
            );
        }
        if malformed {
            return Err(std::io::ErrorKind::InvalidData.into());
        }
        Ok(())
    }

    fn opencode(&mut self, path: &Path, since: NaiveDate) -> rusqlite::Result<()> {
        let db = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        for (table, role) in [("session_message", "type"), ("message", "NULL")] {
            if !db.table_exists(None, table)? {
                continue;
            }
            let created = if db.column_exists(None, table, "time_created")? {
                "time_created"
            } else {
                "NULL"
            };
            let session_table = if table == "session_message" {
                "session_v2"
            } else {
                "session"
            };
            let fork = if db.table_exists(None, session_table)?
                && db.column_exists(None, session_table, "time_created")?
            {
                format!("(SELECT s.time_created FROM {session_table} s WHERE s.id = m.session_id)")
            } else {
                "NULL".into()
            };
            let mut query = db.prepare(&format!(
                "SELECT m.id, m.session_id, {role}, {created}, m.data, {fork} FROM {table} m
                 WHERE m.session_id IN (
                    SELECT session_id FROM {table} WHERE {created} IS NULL OR {created} >= ?1
                 ) AND m.data LIKE '%providerID%'"
            ))?;
            let start = since
                .and_hms_opt(0, 0, 0)
                .unwrap()
                .and_utc()
                .timestamp_millis()
                .saturating_sub(86_400_000);
            let mut rows = query.query([start])?;
            while let Some(row) = rows.next()? {
                let Ok(entry) = serde_json::from_slice::<Value>(row.get_ref(4)?.as_bytes()?) else {
                    continue;
                };
                let role = entry["role"]
                    .as_str()
                    .or_else(|| row.get_ref(2).ok()?.as_str().ok());
                if !matches!(role, Some("assistant" | "compaction")) {
                    continue;
                }
                let nested = &entry["model"];
                let provider = entry["providerID"]
                    .as_str()
                    .or_else(|| nested["providerID"].as_str())
                    .unwrap_or_default();
                let model = entry["modelID"]
                    .as_str()
                    .or_else(|| nested["id"].as_str())
                    .or_else(|| nested["modelID"].as_str())
                    .unwrap_or_default();
                if !self_hosted(provider, model) {
                    continue;
                }
                let Some(at) = timestamp(&entry["time"]["created"])
                    .or_else(|| DateTime::from_timestamp_millis(row.get(3).ok()?))
                else {
                    continue;
                };
                if row
                    .get::<_, Option<i64>>(5)?
                    .is_some_and(|start| at.timestamp_millis() < start)
                {
                    continue;
                }
                let key = digest_u64(&[b"opencode", row.get_ref(0)?.as_bytes()?]);
                let session = format!("opencode:{}", row.get_ref(1)?.as_str()?);
                let u = &entry["tokens"];
                self.record(
                    since,
                    &session,
                    key,
                    at,
                    model,
                    TokenCounts {
                        input: number(&u["input"]),
                        output: number(&u["output"]).saturating_add(number(&u["reasoning"])),
                        cache_read: number(&u["cache"]["read"]),
                        cache_write_5m: number(&u["cache"]["write"]),
                        cache_write_1h: 0,
                    },
                );
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cost::{build_report, pricing::PriceTable};

    #[test]
    fn cloud_routes_are_not_local_even_when_using_the_ollama_daemon() {
        assert!(self_hosted("omarchy-local-workstation", "qwen"));
        assert!(self_hosted("llama.cpp", "gpt-4o"));
        assert!(!self_hosted("ollama", "gpt-oss:120b-cloud"));
        assert!(!self_hosted("ollama", "gpt-oss:cloud"));
        assert!(!self_hosted("ollama-cloud", "gpt-oss"));
        assert!(!self_hosted("openrouter", "llama"));
    }

    #[test]
    fn resumed_opencode_sessions_keep_their_original_start() {
        let path = std::env::temp_dir().join(format!("tg-resume-{}.db", std::process::id()));
        let db = Connection::open(&path).unwrap();
        db.execute_batch(
            "CREATE TABLE message(id TEXT, session_id TEXT, time_created INTEGER, data TEXT)",
        )
        .unwrap();
        for (id, day) in [("early", "2026-05-25"), ("late", "2026-06-10")] {
            let at = format!("{day}T12:00:00Z").parse::<DateTime<Utc>>().unwrap();
            db.execute("INSERT INTO message VALUES (?1, 'same', ?2, ?3)",
                rusqlite::params![id, at.timestamp_millis(), r#"{"role":"assistant","providerID":"ollama","modelID":"m","tokens":{"input":10}}"#]).unwrap();
        }
        drop(db);
        let mut scan = Scan::default();
        let since = NaiveDate::from_ymd_opt(2026, 6, 1).unwrap();
        scan.opencode(&path, since).unwrap();
        std::fs::remove_file(path).unwrap();
        mark_starts(&mut scan.events, &scan.firsts, since);
        assert_eq!(scan.events.len(), 1);
        assert!(!scan.events[0].starts_session);
    }

    #[test]
    fn pi_and_both_opencode_formats_count_each_local_reply_once() {
        let dir = std::env::temp_dir().join(format!("tg-local-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let pi = dir.join("s.jsonl");
        let db_path = dir.join("opencode.db");
        let since = NaiveDate::from_ymd_opt(2026, 1, 1).unwrap();
        std::fs::write(&pi, r#"{"type":"session","id":"s"}
{"type":"message","id":"m","timestamp":"2026-05-10T12:00:00Z","message":{"role":"assistant","provider":"omarchy-local","model":"gpt-4o","usage":{"input":10,"output":6,"cacheRead":4,"cacheWrite":5}}}
{"type":"message","id":"c","timestamp":"2026-05-10T12:00:00Z","message":{"role":"assistant","provider":"openai","model":"gpt-4o","usage":{"input":500}}}
"#).unwrap();
        let db = Connection::open(&db_path).unwrap();
        db.execute_batch(r#"
            CREATE TABLE session_message(id TEXT, session_id TEXT, type TEXT, time_created INTEGER, data TEXT);
            CREATE TABLE session_v2(id TEXT, time_created INTEGER);
            INSERT INTO session_v2 VALUES ('s', 1778414390000);
            INSERT INTO session_message VALUES ('m1','s','assistant',1778414400000,
              '{"model":{"providerID":"ollama","id":"gpt-4o"},"tokens":{"input":20,"output":5,"reasoning":2,"cache":{"read":6,"write":2}}}');
            INSERT INTO session_message VALUES ('fork','s','assistant',1778414300000,
              '{"model":{"providerID":"ollama","id":"gpt-4o"},"tokens":{"input":700}}');
            CREATE TABLE message(id TEXT, session_id TEXT, data TEXT);
            INSERT INTO message VALUES ('m1','s','{"role":"assistant","providerID":"ollama","modelID":"gpt-4o","time":{"created":1778414400000},"tokens":{"input":100}}');
            INSERT INTO message VALUES ('m2','s','{"role":"assistant","providerID":"vllm","modelID":"gpt-4o","time":{"created":1778414400000},"tokens":{"input":40}}');
        "#).unwrap();
        drop(db);
        let mut scan = Scan::default();
        let original = std::fs::read_to_string(&pi).unwrap();
        std::fs::write(&pi, format!("invalid\n{original}")).unwrap();
        assert!(scan.pi(&pi, since).is_err());
        assert_eq!(scan.events.len(), 1);
        std::fs::write(&pi, format!("{original}\n{{")).unwrap();
        scan.pi(&pi, since).unwrap();
        scan.opencode(&db_path, since).unwrap();
        std::fs::remove_dir_all(dir).unwrap();
        assert_eq!(scan.events.len(), 3);
        let prices = PriceTable::vendored();
        assert!(prices.get("gpt-4o").is_some());
        let today = scan.events[0].date;
        let report = build_report(&scan.events, &prices, today);
        let local = &report.costs["local"];
        assert_eq!(local.monthly_tokens, 100);
        assert_eq!(local.monthly_usd, 0.);
        assert!(report.unpriced.is_empty());
        let payload = crate::fetch_single_provider("local", std::time::Duration::ZERO).unwrap();
        let rows = crate::payload_to_rows_with_costs(payload, &report.costs);
        let panel = crate::panel_spec(&rows[0], &Default::default());
        let ids: Vec<_> = panel.iter().map(|s| s.id).collect();
        assert_eq!(ids, ["tokens_by_day", "tokens_by_model", "tokens_by_app"]);
    }
}
