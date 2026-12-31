//! Mistral Vibe sessions, under `$VIBE_HOME/logs/session`.
//!
//! Vibe 2.25 and later keep one folder per session in `unified/`. No call is
//! logged with its own tokens for long: the journal rotates, and what stays is
//! the session's running total at a few dated points (`tokenUsage` beside
//! `updatedAt`) in the kept generations and the journal's tail. The increase
//! from one point to the next is spread evenly over the replies made between
//! them, which `chunks/` still dates. A session's total is exact, and so is
//! every reply the journal still holds.
//!
//! Older sessions are a `session_*` folder whose `meta.json` has the whole
//! session's counts and one end time.
//!
//! `inputTokens` includes the cached ones. `contextUsage` is the size of the
//! last prompt, not spend.
use std::collections::{BTreeSet, HashSet};
use std::io;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use chrono::{DateTime, Local, NaiveDate, TimeZone, Utc};
use serde::Deserialize;
use serde::de::DeserializeOwned;

use super::jsonl::{self, FileEvents, LineBuffer};
use super::{Firsts, Source, TokenCounts, UsageEvent, dedup_key, first_seen, modified_cutoff};
use crate::model_to_provider;

const PROVIDER: &str = "mistral";
/// What Vibe runs when the session pins no model.
const DEFAULT_MODEL: &str = "mistral-medium-3.5";

#[derive(Debug, Clone, Copy, Default, PartialEq, Deserialize)]
#[serde(default)]
struct Total {
    #[serde(alias = "inputTokens", alias = "session_prompt_tokens")]
    input_tokens: u64,
    #[serde(alias = "outputTokens", alias = "session_completion_tokens")]
    output_tokens: u64,
    #[serde(alias = "cachedInputTokens", alias = "session_cached_tokens")]
    cached_input_tokens: u64,
}

impl Total {
    fn since(self, before: Self) -> Self {
        Self {
            input_tokens: self.input_tokens.saturating_sub(before.input_tokens),
            output_tokens: self.output_tokens.saturating_sub(before.output_tokens),
            cached_input_tokens: self
                .cached_input_tokens
                .saturating_sub(before.cached_input_tokens),
        }
    }

    fn at_least(self, other: Self) -> Self {
        Self {
            input_tokens: self.input_tokens.max(other.input_tokens),
            output_tokens: self.output_tokens.max(other.output_tokens),
            cached_input_tokens: self.cached_input_tokens.max(other.cached_input_tokens),
        }
    }

    /// Part `index` of `parts`; the parts add up to the whole.
    fn share(self, index: u64, parts: u64) -> Self {
        let of = |n: u64| n * (index + 1) / parts - n * index / parts;
        Self {
            input_tokens: of(self.input_tokens),
            output_tokens: of(self.output_tokens),
            cached_input_tokens: of(self.cached_input_tokens),
        }
    }

    fn counts(self) -> TokenCounts {
        let cache_read = self.cached_input_tokens.min(self.input_tokens);
        TokenCounts {
            input: self.input_tokens - cache_read,
            output: self.output_tokens,
            cache_write_5m: 0,
            cache_write_1h: 0,
            cache_read,
        }
    }
}

#[derive(Default, Deserialize)]
struct Meta {
    #[serde(default)]
    session_id: Option<String>,
    #[serde(default)]
    start_time: Option<DateTime<Utc>>,
    #[serde(default)]
    end_time: Option<DateTime<Utc>>,
    #[serde(default)]
    token_usage: Option<Total>,
    #[serde(default)]
    stats: Option<Total>,
    #[serde(default)]
    config: Option<serde_json::Value>,
}

impl Meta {
    /// The model by a name that says whose it is: an alias is the user's to
    /// choose. `None` is a model of someone else's, run through Vibe.
    fn model(&self) -> Option<String> {
        let config = self.config.as_ref();
        let named: Vec<&str> = ["active_model", "model_name"]
            .iter()
            .filter_map(|field| config?.get(field)?.as_str())
            .filter(|name| !name.trim().is_empty())
            .collect();
        let named = if named.is_empty() {
            vec![DEFAULT_MODEL]
        } else {
            named
        };
        named
            .into_iter()
            .find(|name| model_to_provider(name) == Some(PROVIDER))
            .map(str::to_string)
    }
}

#[derive(Deserialize)]
struct Projection {
    snapshot: Envelope,
}

#[derive(Deserialize)]
struct Envelope {
    session: SessionState,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SessionState {
    updated_at: i64,
    #[serde(default)]
    token_usage: Option<Total>,
}

#[derive(Deserialize)]
struct Record {
    payload: Payload,
}

#[derive(Deserialize)]
struct Payload {
    #[serde(default)]
    delta: Vec<Change>,
}

#[derive(Deserialize)]
struct Change {
    #[serde(default)]
    state: Option<Envelope>,
}

#[derive(Deserialize)]
struct Entry {
    #[serde(default)]
    role: Option<String>,
    #[serde(default, rename = "createdAt")]
    created_at: Option<i64>,
}

/// Vibe's session folder, wherever `[session_logging] save_dir` puts it. None
/// when its config cannot be read: old sessions left in the default folder
/// would stand in for the ones it names.
pub fn roots() -> Vec<PathBuf> {
    let Some(home) = crate::mistral::vibe::home() else {
        return Vec::new();
    };
    let root = match saved_in(&home) {
        Ok(dir) => dir.unwrap_or_else(|| home.join("logs").join("session")),
        Err(_) => return Vec::new(),
    };
    Some(root)
        .filter(|root| root.is_dir())
        .into_iter()
        .collect()
}

fn saved_in(home: &Path) -> io::Result<Option<PathBuf>> {
    let text = match std::fs::read_to_string(home.join("config.toml")) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        text => text?,
    };
    let config: toml::Value = toml::from_str(&text).map_err(io::Error::other)?;
    let dir = config
        .get("session_logging")
        .and_then(|logging| logging.get("save_dir")?.as_str())
        .filter(|dir| !dir.is_empty());
    Ok(dir.and_then(|dir| match dir.strip_prefix("~/") {
        Some(rest) => Some(dirs::home_dir()?.join(rest)),
        None => Some(PathBuf::from(dir)),
    }))
}

pub fn read_events(
    roots: &[PathBuf],
    since: NaiveDate,
    seen: &mut HashSet<u64>,
    firsts: &mut Firsts,
    gaps: &mut Vec<PathBuf>,
) -> Vec<UsageEvent> {
    let mut events = Vec::new();
    let cutoff = modified_cutoff(since);
    for root in roots {
        let mut sessions = Vec::new();
        for dir in folders(root, gaps) {
            if dir.file_name().is_some_and(|name| name == "unified") {
                sessions.extend(folders(&dir, gaps));
            } else {
                sessions.extend(folders(&dir.join("agents"), gaps));
                sessions.push(dir);
            }
        }
        for dir in sessions {
            let mut file = FileEvents::default();
            let read = touched(&dir, cutoff).and_then(|touched| match touched {
                true => read_session(&dir, since, seen, &mut file),
                false => Ok(()),
            });
            match read {
                Ok(()) => file.commit(seen, firsts, &mut events),
                Err(_) => gaps.push(dir),
            }
        }
    }
    events
}

fn folders(dir: &Path, gaps: &mut Vec<PathBuf>) -> Vec<PathBuf> {
    match files(dir) {
        Ok(mut found) => {
            found.retain(|path| match std::fs::metadata(path) {
                Ok(found) => found.is_dir(),
                Err(e) => {
                    if e.kind() != io::ErrorKind::NotFound {
                        gaps.push(path.clone());
                    }
                    false
                }
            });
            found
        }
        Err(_) => {
            gaps.push(dir.to_path_buf());
            Vec::new()
        }
    }
}

/// What is in `dir`, in name order. Nothing where there is no such folder.
fn files(dir: &Path) -> io::Result<Vec<PathBuf>> {
    let entries = match std::fs::read_dir(dir) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        entries => entries?,
    };
    let mut found = entries
        .map(|entry| Ok(entry?.path()))
        .collect::<io::Result<Vec<_>>>()?;
    found.sort();
    Ok(found)
}

fn touched(session: &Path, cutoff: Option<SystemTime>) -> io::Result<bool> {
    let Some(cutoff) = cutoff else {
        return Ok(true);
    };
    for name in ["meta.json", "CURRENT", "journal"] {
        match std::fs::metadata(session.join(name)).and_then(|m| m.modified()) {
            Ok(modified) if modified >= cutoff => return Ok(true),
            Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
            _ => {}
        }
    }
    Ok(false)
}

/// `None` for a file Vibe rotated away since it was listed. One that is not what
/// it should be is an error: taken as empty, it would erase what was counted.
fn json<T: DeserializeOwned>(path: &Path) -> io::Result<Option<T>> {
    match std::fs::read(path) {
        Ok(raw) => Ok(Some(serde_json::from_slice(&raw)?)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

fn read_session(
    dir: &Path,
    since: NaiveDate,
    seen: &HashSet<u64>,
    file: &mut FileEvents,
) -> io::Result<()> {
    let Some(meta) = json::<Meta>(&dir.join("meta.json"))? else {
        return match points(dir)?
            .iter()
            .any(|(_, total)| *total != Total::default())
        {
            true => Err(io::ErrorKind::InvalidData.into()),
            false => Ok(()),
        };
    };
    let Some(model) = meta.model() else {
        return Ok(());
    };
    let session = meta
        .session_id
        .clone()
        .or_else(|| Some(dir.file_name()?.to_str()?.to_string()))
        .unwrap_or_default();
    let mut points = points(dir)?;
    if let (Some(total), Some(at)) = (
        meta.token_usage.or(meta.stats),
        meta.end_time.or(meta.start_time),
    ) {
        points.push((at.timestamp_millis(), total));
    }
    points.sort_by_key(|(at, total)| (*at, total.input_tokens + total.output_tokens));

    let replies = replies(dir)?;
    let mut from = i64::MIN;
    let mut counted = Total::default();
    for (at, total) in points {
        let added = total.since(counted);
        if added != Total::default() {
            let mut times: Vec<i64> = replies
                .range((
                    std::ops::Bound::Excluded(from),
                    std::ops::Bound::Included(at),
                ))
                .copied()
                .collect();
            if times.is_empty() {
                times.push(at);
            }
            let parts = times.len() as u64;
            for (index, time) in (0..).zip(times) {
                let Some(time) = Utc.timestamp_millis_opt(time).single() else {
                    continue;
                };
                let tokens = added.share(index, parts).counts();
                first_seen(&mut file.firsts, &session, time);
                let date = time.with_timezone(&Local).date_naive();
                let key = dedup_key(&session, &time.timestamp_millis().to_string());
                if tokens.total() == 0 || date < since || !file.insert(seen, key) {
                    continue;
                }
                file.events.push(UsageEvent {
                    provider: PROVIDER,
                    model: model.clone(),
                    date,
                    at: time,
                    tokens,
                    key: Some(key),
                    attribution: crate::cost::remuda::Attribution::client("Vibe"),
                    openbot: false,
                    one_request: false,
                    service_tier: Default::default(),
                    session: Some(session.clone()),
                    starts_session: false,
                    login: None,
                    source: Source::Cli,
                });
            }
        }
        counted = counted.at_least(total);
        from = at;
    }
    Ok(())
}

fn points(dir: &Path) -> io::Result<Vec<(i64, Total)>> {
    let mut states = Vec::new();
    for generation in files(&dir.join("generations"))? {
        let kept = json::<Projection>(&generation.join("projection-state.json"))?;
        states.extend(kept.map(|kept| kept.snapshot.session));
    }
    let mut buffer = LineBuffer::default();
    for path in files(&dir.join("journal"))? {
        let mut reader = match jsonl::open(&path) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
            reader => reader?,
        };
        while let Some(line) = buffer.read(&mut reader)? {
            if !line.contains("\"tokenUsage\"") {
                continue;
            }
            if let Ok(record) = serde_json::from_str::<Record>(line) {
                let changes = record.payload.delta.into_iter();
                states.extend(changes.filter_map(|change| Some(change.state?.session)));
            }
        }
    }
    Ok(states
        .into_iter()
        .map(|state| (state.updated_at, state.token_usage.unwrap_or_default()))
        .collect())
}

/// When each reply came, from the history Vibe never rotates.
fn replies(dir: &Path) -> io::Result<BTreeSet<i64>> {
    let mut times = BTreeSet::new();
    for chunk in files(&dir.join("chunks"))? {
        let entries = json::<Vec<Entry>>(&chunk)?.unwrap_or_default();
        times.extend(
            entries
                .into_iter()
                .filter(|entry| entry.role.as_deref() == Some("assistant"))
                .filter_map(|entry| entry.created_at),
        );
    }
    Ok(times)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    const DAY: i64 = 86_400_000;
    const NOON: i64 = 1_797_681_600_000;

    fn write(path: PathBuf, body: &str) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, body).unwrap();
    }

    fn state(at: i64, input: u64, output: u64, cached: u64) -> Value {
        json!({"session": {
            "updatedAt": at,
            "contextUsage": {"inputTokens": 999_999, "outputTokens": 9, "totalTokens": 1_000_008},
            "tokenUsage": {"inputTokens": input, "outputTokens": output,
                           "totalTokens": input + output, "cachedInputTokens": cached},
        }})
    }

    fn unified(root: &Path, id: &str, meta: Value) -> PathBuf {
        let dir = root.join("unified").join(id);
        write(dir.join("meta.json"), &meta.to_string());
        dir
    }

    fn read(root: &Path) -> (Vec<UsageEvent>, Vec<PathBuf>) {
        let mut gaps = Vec::new();
        let events = read_events(
            &[root.to_path_buf()],
            NaiveDate::from_ymd_opt(2026, 1, 1).unwrap(),
            &mut HashSet::new(),
            &mut Firsts::new(),
            &mut gaps,
        );
        (events, gaps)
    }

    /// The layout Vibe 3.2.9 leaves after four turns over three days: the first
    /// two only in a generation's total, the last two in the journal.
    fn three_days(root: &Path) -> PathBuf {
        let dir = unified(
            root,
            "s1",
            json!({"session_id": "s1", "start_time": "2026-12-19T12:00:00+00:00",
                   "end_time": "2026-12-21T12:00:01+00:00",
                   "config": {"active_model": "mistral-medium-3.5",
                              "model_name": "mistral-vibe-cli-latest"},
                   "token_usage": {"input_tokens": 10_000, "output_tokens": 100,
                                   "total_tokens": 10_100, "cached_input_tokens": 1000}}),
        );
        let reply = |at: i64| json!({"type": "message", "role": "assistant", "createdAt": at});
        let user = |at: i64| json!({"type": "message", "role": "user", "createdAt": at});
        write(
            dir.join("chunks/a.json"),
            &json!([user(NOON - 5), reply(NOON), reply(NOON + DAY)]).to_string(),
        );
        write(
            dir.join("chunks/b.json"),
            &json!([reply(NOON + DAY), reply(NOON + 2 * DAY)]).to_string(),
        );
        write(
            dir.join("chunks/c.json"),
            r#"[{"message": {"role": "assistant"}}]"#,
        );
        write(
            dir.join("generations/0000000000000016/projection-state.json"),
            &json!({"snapshot": state(NOON + DAY, 3000, 31, 300)}).to_string(),
        );
        let line = |state: Value| {
            json!({"type": "projection_delta", "payload": {"delta": [
                {"op": "append_entry", "entry": {}}, {"op": "set_envelope", "state": state}]}})
        };
        write(
            dir.join("journal/0000000000000017.jsonl"),
            &format!(
                "{}\n{}\nnot json \"tokenUsage\"\n{}\n",
                line(state(NOON + 2 * DAY - 9, 3000, 31, 300)),
                line(state(NOON + 2 * DAY, 6000, 61, 600)),
                line(state(NOON + 2 * DAY + 900, 10_000, 100, 1000)),
            ),
        );
        dir
    }

    #[test]
    fn rotated_turns_are_spread_over_their_replies_and_the_total_is_exact() {
        let root = tempfile::tempdir().unwrap();
        three_days(root.path());
        let (events, gaps) = read(root.path());
        assert!(gaps.is_empty());
        let rows: Vec<_> = events
            .iter()
            .map(|e| {
                let t = e.tokens;
                (
                    e.at.timestamp_millis() - NOON,
                    t.input,
                    t.cache_read,
                    t.output,
                )
            })
            .collect();
        assert_eq!(
            rows,
            [
                (0, 1350, 150, 15),
                (DAY, 1350, 150, 16),
                (2 * DAY, 2700, 300, 30),
                (2 * DAY + 900, 3600, 400, 39),
            ]
        );
        assert!(events.iter().all(|e| e.provider == "mistral"
            && e.model == "mistral-medium-3.5"
            && e.session.as_deref() == Some("s1")));
    }

    /// A read with gaps adds only the calls it has not counted, so a turn has
    /// to keep its key once the journal lets go of it.
    #[test]
    fn a_turn_keeps_its_key_when_the_journal_rotates() {
        let root = tempfile::tempdir().unwrap();
        let dir = three_days(root.path());
        let before = read(root.path()).0;
        std::fs::remove_dir_all(dir.join("journal")).unwrap();
        let after = read(root.path()).0;
        assert_eq!(before[2].key, after[2].key);
        let total = |events: &[UsageEvent]| events.iter().map(|e| e.tokens.total()).sum::<u64>();
        assert_eq!(total(&before), 10_100);
        assert_eq!(total(&after), 10_100);
    }

    #[test]
    fn a_model_is_named_by_whichever_name_says_whose_it_is() {
        let model = |config: Value| {
            serde_json::from_value::<Meta>(json!({"config": config}))
                .unwrap()
                .model()
        };
        let mistral = |name: &str| Some(name.to_string());
        assert_eq!(
            model(json!({"active_model": "work", "model_name": "devstral-latest"})),
            mistral("devstral-latest")
        );
        assert_eq!(model(json!({"active_model": ""})), mistral(DEFAULT_MODEL));
        assert_eq!(model(Value::Null), mistral(DEFAULT_MODEL));
        assert_eq!(
            model(json!({"active_model": "claude-work", "model_name": "pixtral-large-latest"})),
            mistral("pixtral-large-latest")
        );
        for other in ["llama3", "claude-sonnet-5"] {
            assert_eq!(model(json!({"active_model": other})), None, "{other}");
        }
    }

    #[test]
    fn a_session_that_cannot_be_read_is_a_gap_and_an_empty_one_is_not() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("active")).unwrap();
        std::fs::create_dir_all(dir.path().join("unified/new/journal")).unwrap();
        three_days(dir.path());
        let (whole, gaps) = read(dir.path());
        assert!(!whole.is_empty() && gaps.is_empty(), "{gaps:?}");

        let torn = unified(dir.path(), "torn", json!({}));
        write(torn.join("meta.json"), "{\"session_id\": ");
        let bare = dir.path().join("unified/bare");
        let kept = json!({"snapshot": state(NOON, 10, 1, 0)}).to_string();
        write(bare.join("generations/1/projection-state.json"), &kept);
        write(bare.join("CURRENT"), "1");
        let (events, gaps) = read(dir.path());
        assert_eq!(events.len(), whole.len());
        assert_eq!(gaps, [bare, torn]);
    }

    #[test]
    fn an_older_session_and_its_agents_count_once_each_at_their_end() {
        let root = tempfile::tempdir().unwrap();
        let meta = |id: &str, input: u64| {
            json!({"session_id": id, "start_time": "2026-10-24T12:00:00+00:00",
                   "end_time": "2026-10-24T12:00:09+00:00",
                   "stats": {"session_prompt_tokens": input, "session_completion_tokens": 121,
                             "session_cached_tokens": 2176, "session_cost": 0.005},
                   "config": {"active_model": "mistral-medium-3.5"}})
            .to_string()
        };
        let dir = root.path().join("session_20261024_120000_0c3e1f4a");
        write(dir.join("meta.json"), &meta("parent", 4945));
        write(dir.join("agents/one/meta.json"), &meta("child", 3000));
        let (events, gaps) = read(root.path());
        assert!(gaps.is_empty());
        let mut inputs: Vec<_> = events.iter().map(|e| e.tokens.input).collect();
        inputs.sort_unstable();
        assert_eq!(inputs, [824, 2769]);
        assert_eq!(events[0].at.to_rfc3339(), "2026-10-24T12:00:09+00:00");
    }

    #[test]
    fn the_session_folder_follows_vibes_config() {
        let home = tempfile::tempdir().unwrap();
        assert_eq!(saved_in(home.path()).unwrap(), None);
        write(
            home.path().join("config.toml"),
            "[session_logging]\nsave_dir = \"/data/vibe\"\n",
        );
        assert_eq!(
            saved_in(home.path()).unwrap(),
            Some(PathBuf::from("/data/vibe"))
        );
        write(
            home.path().join("config.toml"),
            "[session_logging]\nsave_dir = \"\"\n",
        );
        assert_eq!(saved_in(home.path()).unwrap(), None);
        write(home.path().join("config.toml"), "[session_logging");
        assert!(saved_in(home.path()).is_err());
    }
}
