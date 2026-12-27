use std::collections::HashSet;
use std::io;
use std::path::{Path, PathBuf};

use chrono::{DateTime, Local, NaiveDate, Utc};
use serde::Deserialize;

use super::jsonl::{self, FileEvents, LineBuffer};
use super::{Firsts, Source, TokenCounts, UsageEvent, dedup_key, first_seen, transcript_files};

#[derive(Deserialize)]
struct Step {
    #[serde(rename = "type")]
    kind: String,
    step_index: u64,
    created_at: DateTime<Utc>,
    model: String,
    #[serde(default)]
    input_tokens: u64,
    #[serde(default)]
    cache_read_tokens: u64,
    #[serde(default)]
    output_tokens: u64,
}

fn transcript(path: &Path) -> bool {
    let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
        return false;
    };
    if matches!(name, "transcript.jsonl" | "transcript_full.jsonl") {
        return true;
    }
    path.parent().is_some_and(|p| {
        (p.ends_with("chunks/transcript") || p.ends_with("chunks/transcript_full"))
            && name
                .strip_suffix(".jsonl")
                .is_some_and(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()))
    })
}

pub(super) fn read_events(
    roots: &[PathBuf],
    since: NaiveDate,
    firsts: &mut Firsts,
    gaps: &mut Vec<PathBuf>,
) -> Vec<UsageEvent> {
    let mut seen = HashSet::new();
    let mut events = Vec::new();
    for root in roots {
        let sessions = match std::fs::read_dir(root) {
            Ok(entries) => entries,
            Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
            Err(_) => {
                gaps.push(root.clone());
                continue;
            }
        };
        for entry in sessions {
            let Ok(entry) = entry else {
                gaps.push(root.clone());
                continue;
            };
            let Ok(kind) = entry.file_type() else {
                gaps.push(entry.path());
                continue;
            };
            if !kind.is_dir() {
                continue;
            }
            let session = format!("agy:{}", entry.file_name().to_string_lossy());
            let logs = entry.path().join(".system_generated/logs");
            for path in transcript_files(&logs, since, gaps, transcript) {
                match read_file(&path, &session, since, &seen) {
                    Ok(file) => file.commit(&mut seen, firsts, &mut events),
                    Err(_) => gaps.push(path),
                }
            }
        }
    }
    events
}

fn read_file(
    path: &Path,
    session: &str,
    since: NaiveDate,
    seen: &HashSet<u64>,
) -> io::Result<FileEvents> {
    let mut reader = jsonl::open(path)?;
    let mut line = LineBuffer::default();
    let mut file = FileEvents::default();
    while let Some(raw) = line.read(&mut reader)? {
        let Ok(step) = serde_json::from_str::<Step>(raw) else {
            continue;
        };
        if step.kind != "PLANNER_RESPONSE" || step.model.trim().is_empty() {
            continue;
        }
        let tokens = TokenCounts {
            input: step.input_tokens,
            cache_read: step.cache_read_tokens,
            output: step.output_tokens,
            ..Default::default()
        };
        if tokens.total() == 0 {
            continue;
        }
        let at = step.created_at;
        first_seen(&mut file.firsts, session, at);
        let date = at.with_timezone(&Local).date_naive();
        let key = dedup_key(session, &step.step_index.to_string());
        if date < since || !file.insert(seen, key) {
            continue;
        }
        file.events.push(UsageEvent {
            provider: "antigravity",
            model: step.model,
            date,
            at,
            tokens,
            key: Some(key),
            openbot: false,
            one_request: true,
            service_tier: Default::default(),
            session: Some(session.to_owned()),
            starts_session: false,
            login: None,
            source: Source::Cli,
        });
    }
    Ok(file)
}
