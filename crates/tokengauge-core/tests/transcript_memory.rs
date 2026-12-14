#![cfg(target_os = "linux")]

use std::io::Write;

use chrono::NaiveDate;
use tokengauge_core::cost::{Roots, read_checked};

fn peak_kib() -> u64 {
    std::fs::read_to_string("/proc/self/status")
        .unwrap()
        .lines()
        .find_map(|line| line.strip_prefix("VmHWM:"))
        .unwrap()
        .split_whitespace()
        .next()
        .unwrap()
        .parse()
        .unwrap()
}

#[test]
fn a_large_transcript_with_one_call_does_not_need_a_file_sized_buffer() {
    let dir = std::env::temp_dir().join(format!("tokengauge-memory-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let mut file = std::fs::File::create(dir.join("rollout.jsonl")).unwrap();
    let block = format!("{{\"text\":\"{}\"}}\n", "x".repeat(8192));
    for _ in 0..4096 {
        file.write_all(block.as_bytes()).unwrap();
    }
    write!(
        file,
        r#"{{"timestamp":"2026-03-01T10:00:00Z","model":"gpt-5","usage":{{"input_tokens":17}}}}"#
    )
    .unwrap();
    drop(file);

    let roots = Roots {
        codex: vec![dir.clone()],
        ..Roots::default()
    };
    let before = peak_kib();
    let read = read_checked(&roots, NaiveDate::from_ymd_opt(2026, 1, 1).unwrap());
    let growth = peak_kib().saturating_sub(before);
    std::fs::remove_dir_all(dir).unwrap();
    assert!(read.gaps.is_empty());
    assert_eq!(read.events.len(), 1);
    assert_eq!(read.events[0].tokens.input, 17);
    assert!(growth < 16 * 1024, "peak RSS grew by {growth} KiB");
}
