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

pub(super) fn read(read: &mut TranscriptRead) {
    let mut scan = Scan::default();
    let pi = std::env::var_os("PI_CODING_AGENT_DIR")
        .filter(|p| !p.is_empty())
        .map(std::path::PathBuf::from)
        .or_else(|| dirs::home_dir().map(|dir| dir.join(".pi/agent")));
    if let Some(pi) = pi {
        for file in jsonl_files(&pi.join("sessions"), read.since, &mut read.gaps) {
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
        for (index, line) in BufReader::new(file).lines().enumerate() {
            let Ok(entry) = serde_json::from_str::<Value>(&line?) else {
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
                 WHERE ({created} IS NULL OR {created} >= ?1) AND m.data LIKE '%providerID%'"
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
