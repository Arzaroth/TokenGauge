use std::collections::HashSet;
use std::io;
use std::path::{Path, PathBuf};

use chrono::{DateTime, Local, NaiveDate, Utc};
use serde::Deserialize;

use super::jsonl::{self, FileEvents, LineBuffer};
use super::{
    Firsts, Source, TokenCounts, UsageEvent, dedup_key, first_seen, modified_cutoff,
    transcript_files,
};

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
    let cutoff = modified_cutoff(since);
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
            let paths = transcript_files(&logs, NaiveDate::MIN, gaps, transcript);
            if let Some(cutoff) = cutoff
                && paths.iter().all(|path| {
                    path.metadata()
                        .and_then(|m| m.modified())
                        .is_ok_and(|at| at < cutoff)
                })
            {
                continue;
            }
            for path in paths {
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
            attribution: crate::cost::remuda::Attribution::client("Antigravity"),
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cost::{Roots, build_report, pricing::PriceTable, read_checked};

    const STEP: &str = r#"{"type":"PLANNER_RESPONSE","step_index":3,"model":"gemini-test-unpriced","created_at":"2026-12-20T12:04:19Z","input_tokens":3167,"cache_read_tokens":18378,"output_tokens":185}"#;

    fn write(root: &Path, name: &str, data: impl AsRef<[u8]>) -> PathBuf {
        let path = root.join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, data).unwrap();
        path
    }

    fn roots(path: &Path) -> Roots {
        Roots {
            antigravity: vec![path.to_owned()],
            ..Default::default()
        }
    }

    #[test]
    fn counts_each_planner_step_once() {
        let dir = tempfile::tempdir().unwrap();
        let logs = dir.path().join("a/.system_generated/logs");
        for name in [
            "transcript.jsonl",
            "transcript_full.jsonl",
            "chunks/transcript/00000000.jsonl",
            "chunks/transcript_full/00000000.jsonl",
        ] {
            write(&logs, name, STEP);
        }
        let next = STEP.replace("index\":3", "index\":4");
        write(&logs, "chunks/transcript/00000001.jsonl", &next);
        write(
            &logs,
            "unrelated.jsonl",
            STEP.replace("index\":3", "index\":5"),
        );
        write(dir.path(), "other/scratch/transcript.jsonl", STEP);
        write(
            dir.path(),
            "b/.system_generated/logs/transcript.jsonl",
            STEP,
        );
        let date = "2026-12-01".parse().unwrap();
        let read = read_checked(&roots(dir.path()), date);
        assert!(read.gaps.is_empty());
        assert_eq!(read.events.len(), 3);
        assert_eq!(read.events.iter().filter(|e| e.starts_session).count(), 2);
        for event in &read.events {
            assert_eq!(event.provider, "antigravity");
            assert_eq!(event.tokens.input, 3167);
            assert_eq!(event.tokens.cache_read, 18378);
            assert_eq!(event.tokens.output, 185);
            assert!(event.one_request);
        }
        let report = build_report(
            &read.events,
            &PriceTable::vendored(),
            "2026-12-25".parse().unwrap(),
        );
        assert_eq!(report.costs["antigravity"].monthly_tokens, 3 * 21730);
        assert_eq!(report.unpriced, ["gemini-test-unpriced"]);
    }

    #[test]
    fn the_first_readable_copy_supplies_the_step_counts() {
        let dir = tempfile::tempdir().unwrap();
        let logs = dir.path().join("a/.system_generated/logs");
        write(&logs, "transcript_full.jsonl", STEP.replace("3167", "99"));
        write(&logs, "chunks/transcript/00000000.jsonl", STEP);
        let read = read_checked(&roots(dir.path()), NaiveDate::MIN);
        assert!(read.gaps.is_empty());
        assert_eq!(read.events.len(), 1);
        assert_eq!(read.events[0].tokens.input, 3167);
    }

    #[test]
    fn a_bad_tail_leaves_the_step_to_the_readable_copy() {
        let dir = tempfile::tempdir().unwrap();
        let logs = dir.path().join("a/.system_generated/logs");
        let bad = write(
            &logs,
            "transcript.jsonl",
            [STEP.as_bytes(), b"\n\xff"].concat(),
        );
        write(&logs, "transcript_full.jsonl", STEP.replace("3167", "5"));
        let read = read_checked(&roots(dir.path()), NaiveDate::MIN);
        assert_eq!(read.gaps, [bad]);
        assert_eq!(read.events.len(), 1);
        assert_eq!(read.events[0].tokens.input, 5);
    }

    #[test]
    fn an_old_chunk_keeps_a_resumed_session_out_of_the_start_count() {
        let dir = tempfile::tempdir().unwrap();
        let chunks = dir
            .path()
            .join("a/.system_generated/logs/chunks/transcript");
        let before = STEP
            .replace("12-20", "12-05")
            .replace("index\":3", "index\":1");
        for (name, data, day) in [
            ("00000000.jsonl", before.as_str(), 5),
            ("00000001.jsonl", STEP, 20),
        ] {
            let path = write(&chunks, name, data);
            let modified =
                chrono::TimeZone::with_ymd_and_hms(&Utc, 2026, 12, day, 12, 0, 0).unwrap();
            std::fs::File::options()
                .write(true)
                .open(path)
                .unwrap()
                .set_modified(modified.into())
                .unwrap();
        }
        let read = read_checked(&roots(dir.path()), "2026-12-10".parse().unwrap());
        assert!(read.gaps.is_empty());
        assert_eq!(read.events.len(), 1);
        assert_eq!(read.events[0].tokens.total(), 21730);
        assert!(!read.events[0].starts_session);
    }

    #[test]
    fn an_older_step_keeps_the_session_start_outside_the_window() {
        let dir = tempfile::tempdir().unwrap();
        let before = STEP
            .replace("12-20", "12-05")
            .replace("index\":3", "index\":1");
        let tool = STEP
            .replace("PLANNER_RESPONSE", "TOOL_RESULT")
            .replace("index\":3", "index\":2");
        write(
            dir.path(),
            "a/.system_generated/logs/transcript.jsonl",
            format!("{before}\n{tool}\n{STEP}\n{{"),
        );
        let read = read_checked(&roots(dir.path()), "2026-12-10".parse().unwrap());
        assert_eq!(read.events.len(), 1);
        assert!(!read.events[0].starts_session);
    }
}
