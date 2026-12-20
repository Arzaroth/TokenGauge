use std::collections::HashSet;
use std::io;
use std::path::Path;
use std::time::Duration;

use chrono::{DateTime, Local, NaiveDate, Utc};
use serde::Deserialize;

use super::{
    Firsts, Source, TokenCounts, UsageEvent, dedup_key, first_seen, jsonl, pricing::ServiceTier,
};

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
        let session = format!("openbot:{}", row.session);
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
    if modified
        .elapsed()
        .is_ok_and(|age| age > Duration::from_secs(900))
    {
        return Err(io::ErrorKind::TimedOut.into());
    }
    Ok(())
}
