//! What remuda knows about who spent what: its proxy's request log and its
//! attribution ledger (`inferfolio::usage`), read beside the transcripts.
//!
use std::collections::HashMap;
use std::path::{Path, PathBuf};

use chrono::{DateTime, Local, NaiveDate, Utc};
use inferfolio::usage::account_digest;
use inferfolio::usage::ledger::{self, Ledger};
use inferfolio::usage::requests;

use super::{Source, UsageEvent, dedup_key};
use crate::providers::PROVIDERS;

#[derive(
    Debug,
    Clone,
    Default,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    Hash,
    serde::Serialize,
    serde::Deserialize,
)]
pub struct Origin {
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub application: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub alias: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Transcript {
    pub provider: &'static str,
    pub model: String,
    pub tokens: super::TokenCounts,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Attribution {
    #[serde(flatten)]
    pub origin: Origin,
    #[serde(skip)]
    pub transcript: Option<Box<Transcript>>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub receipts: Vec<Receipt>,
}

impl Attribution {
    pub fn client(name: &str) -> Self {
        Self {
            origin: Origin {
                application: name.to_owned(),
                alias: None,
            },
            ..Self::default()
        }
    }

    pub fn is_empty(&self) -> bool {
        self.origin.application.is_empty()
            && self.origin.alias.is_none()
            && self.receipts.is_empty()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize)]
pub struct Receipt {
    pub id: Option<u64>,
    pub usage: Option<u64>,
    pub start: i64,
    pub end: i64,
}

fn usage_key(session_digest: &str, tokens: &super::TokenCounts) -> u64 {
    super::digest_u64(&[
        session_digest.as_bytes(),
        &tokens.input.to_le_bytes(),
        &tokens.output.to_le_bytes(),
        &tokens.cache_read.to_le_bytes(),
        &tokens.cache_write_5m.to_le_bytes(),
        &tokens.cache_write_1h.to_le_bytes(),
    ])
}

impl Receipt {
    fn new(entry: &requests::Entry) -> Self {
        let r = &entry.request;
        let id = r.dedup_parts().map(|(m, r)| dedup_key(m, r));
        let usage = entry
            .attribution
            .as_ref()
            .and_then(|a| a.session_digest.as_deref())
            .filter(|_| r.tokens.total() > 0)
            .map(|session| usage_key(session, &r.tokens));
        Self {
            id,
            usage,
            start: r.at,
            end: r.at.saturating_add_unsigned(r.latency_ms),
        }
    }
}

pub(crate) fn matches(events: &[UsageEvent], receipts: &[&Receipt]) -> HashMap<usize, usize> {
    if receipts.is_empty() {
        return HashMap::new();
    }
    let mut ids = HashMap::new();
    let mut usage: HashMap<u64, Vec<usize>> = HashMap::new();
    for (i, r) in receipts.iter().enumerate() {
        if let Some(key) = r.id {
            ids.insert(key, i);
        }
        if let Some(key) = r.usage {
            usage.entry(key).or_default().push(i);
        }
    }
    let mut pairs = HashMap::new();
    let mut candidates: HashMap<usize, Option<usize>> = HashMap::new();
    for (index, event) in events.iter().enumerate() {
        if event.source == Source::Proxy
            || !event.attribution.receipts.is_empty()
            || event.provider == "local"
            || event.openbot
        {
            continue;
        }
        if event.attribution.origin.application == "Claude Code" {
            if let Some(&receipt) = event.key.as_ref().and_then(|k| ids.get(k)) {
                pairs.insert(receipt, index);
            }
            continue;
        }
        if usage.is_empty() {
            continue;
        }
        let Some(session) = event.session.as_deref() else {
            continue;
        };
        let key = usage_key(&requests::session_digest(session), &event.tokens);
        let Some(options) = usage.get(&key) else {
            continue;
        };
        let at = event.at.timestamp_millis();
        let mut eligible = options.iter().copied().filter(|&i| {
            let r = receipts[i];
            (r.start.saturating_sub(2000)..=r.end.saturating_add(10000)).contains(&at)
        });
        if let Some(first) = eligible.next() {
            if let Some(second) = eligible.next() {
                for i in [first, second].into_iter().chain(eligible) {
                    candidates.insert(i, None);
                }
            } else {
                candidates
                    .entry(first)
                    .and_modify(|v| *v = None)
                    .or_insert(Some(index));
            }
        }
    }
    for (receipt, event) in candidates {
        if let Some(index) = event {
            pairs.entry(receipt).or_insert(index);
        }
    }
    pairs
}

pub fn merge_requests(
    store: &Path,
    since: NaiveDate,
    events: &mut Vec<UsageEvent>,
    gaps: &mut Vec<PathBuf>,
) {
    let Ok(logged) = requests::read_entries(store) else {
        gaps.push(store.join(requests::FILE));
        return;
    };
    let mut requests: Vec<(requests::Entry, &str, DateTime<Utc>, Receipt)> = Vec::new();
    let mut seen = HashMap::new();
    for entry in logged {
        let r = &entry.request;
        let Some(provider) = PROVIDERS.iter().copied().find(|p| *p == r.provider) else {
            continue;
        };
        let Some(at) = DateTime::<Utc>::from_timestamp_millis(r.at) else {
            continue;
        };
        let receipt = Receipt::new(&entry);
        let index = receipt
            .id
            .map(|key| *seen.entry(key).or_insert(requests.len()));
        let item = (entry, provider, at, receipt);
        if let Some(slot) = index.and_then(|i| requests.get_mut(i)) {
            if item.0.request.tokens.total() > 0 || slot.0.request.tokens.total() == 0 {
                *slot = item;
            }
        } else {
            requests.push(item);
        }
    }
    let receipts: Vec<_> = requests.iter().map(|(_, _, _, r)| r).collect();
    let pairs = matches(events, &receipts);
    for (i, (entry, provider, at, receipt)) in requests.into_iter().enumerate() {
        let request = entry.request;
        let login = request.account_id.as_deref().map(account_digest);
        let meta = entry.attribution.unwrap_or_default();
        let alias = meta.alias.filter(|s| !s.is_empty());
        let application = meta.application.filter(|s| !s.is_empty());
        if let Some(event) = pairs.get(&i).and_then(|&index| events.get_mut(index)) {
            if event.provider != provider {
                if !event.provider.is_empty() {
                    event.attribution.transcript = Some(Box::new(Transcript {
                        provider: event.provider,
                        model: std::mem::take(&mut event.model),
                        tokens: event.tokens,
                    }));
                }
                event.login = None;
            }
            if event.tokens.total() == 0 {
                event.tokens = request.tokens;
            }
            event.provider = provider;
            event.model = request.model;
            if login.is_some() {
                event.login = login;
            }
            if let Some(label) = application
                && (label != "Codex" || event.attribution.origin.application == "Codex")
            {
                event.attribution.origin.application = label;
            }
            event.attribution.origin.alias = alias;
            event.attribution.receipts.push(receipt);
            continue;
        }
        let date = at.with_timezone(&Local).date_naive();
        if date < since || request.tokens.total() == 0 {
            continue;
        }
        let application = application.or_else(|| alias.clone()).unwrap_or_else(|| {
            request
                .key
                .as_deref()
                .map(|key| format!("Remuda · {}", &account_digest(key)[..8]))
                .unwrap_or_else(|| "Remuda".into())
        });
        let key = receipt.id;
        events.push(UsageEvent {
            provider,
            model: request.model,
            date,
            at,
            tokens: request.tokens,
            key,
            attribution: Attribution {
                origin: Origin { application, alias },
                transcript: None,
                receipts: if key.is_some() || receipt.usage.is_some() {
                    vec![receipt]
                } else {
                    vec![]
                },
            },
            openbot: false,
            one_request: true,
            service_tier: Default::default(),
            session: None,
            starts_session: false,
            login,
            source: Source::Proxy,
        });
    }
}

/// Gives each event nothing named yet the login the ledger says spent it.
pub fn attribute(store: &Path, events: &mut [UsageEvent], gaps: &mut Vec<PathBuf>) {
    let ledger = match Ledger::load(store) {
        Ok(ledger) => ledger,
        Err(_) => {
            gaps.push(store.join(ledger::FILE));
            return;
        }
    };
    for event in events.iter_mut().filter(|e| e.login.is_none()) {
        event.login = ledger
            .login_at(
                event.provider,
                event.session.as_deref(),
                event.at.timestamp_millis(),
            )
            .map(account_digest);
    }
}

#[cfg(test)]
mod tests {
    use inferfolio::usage::TokenCounts;
    use inferfolio::usage::ledger::Entry;
    use inferfolio::usage::requests::{Outcome, Request};

    use super::*;
    use crate::cost::{Roots, read_checked};

    struct Fixture {
        dir: PathBuf,
    }

    impl Fixture {
        fn new(tag: &str) -> Self {
            let dir = std::env::temp_dir().join(format!(
                "tg-remuda-usage-{tag}-{}-{}",
                std::process::id(),
                crate::now_ms()
            ));
            std::fs::create_dir_all(dir.join("claude/project")).unwrap();
            std::fs::create_dir_all(dir.join("store")).unwrap();
            Fixture { dir }
        }

        fn store(&self) -> PathBuf {
            self.dir.join("store")
        }

        fn transcript(&self, lines: &[String]) {
            std::fs::write(
                self.dir.join("claude/project/session.jsonl"),
                lines.join("\n"),
            )
            .unwrap();
        }

        fn read(&self) -> Vec<UsageEvent> {
            let roots = Roots {
                claude: vec![self.dir.join("claude")],
                remuda: Some(self.store()),
                ..Roots::default()
            };
            read_checked(&roots, day("2026-10-01")).events
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    fn day(text: &str) -> NaiveDate {
        text.parse().unwrap()
    }

    fn ms(text: &str) -> i64 {
        text.parse::<DateTime<Utc>>().unwrap().timestamp_millis()
    }

    fn line(at: &str, session: &str, message: &str, request: &str) -> String {
        serde_json::json!({
            "timestamp": at,
            "sessionId": session,
            "requestId": request,
            "message": {"id": message, "model": "claude-opus-4-5", "usage": {"input_tokens": 10, "output_tokens": 5}},
        })
        .to_string()
    }

    fn request(at: &str, message: &str, account: &str) -> Request {
        Request {
            at: ms(at),
            provider: "claude".into(),
            model: "claude-opus-4-5".into(),
            account_id: Some(account.into()),
            name: None,
            key: Some("k".into()),
            format: "messages".into(),
            stream: true,
            outcome: Outcome::Ok,
            status: 200,
            first_byte_ms: None,
            latency_ms: 10,
            tokens: TokenCounts {
                input: 100,
                output: 50,
                ..TokenCounts::default()
            },
            reasoning: 0,
            message_id: Some(message.into()),
            request_id: Some("req_p".into()),
            speed: None,
        }
    }

    fn live(at: &str, account: Option<&str>) -> Entry {
        Entry::Live {
            at: ms(at),
            provider: "claude".into(),
            account_id: account.map(str::to_owned),
            name: None,
        }
    }

    #[test]
    fn a_request_the_transcript_holds_counts_once_and_takes_the_proxy_s_login() {
        let f = Fixture::new("dedup");
        f.transcript(&[line("2026-10-20T10:00:00Z", "s1", "msg_1", "req_p")]);
        ledger::append(&f.store(), &live("2026-10-01T00:00:00Z", Some("u-live"))).unwrap();
        requests::append(
            &f.store(),
            &request("2026-10-20T10:00:00Z", "msg_1", "u-proxy"),
        )
        .unwrap();

        let events = f.read();

        assert_eq!(events.len(), 1);
        assert_eq!(events[0].tokens.input, 10, "the transcript's count stands");
        assert_eq!(events[0].source, Source::Cli);
        assert_eq!(events[0].login, Some(account_digest("u-proxy")));
    }

    #[test]
    fn a_request_no_transcript_holds_is_an_event_of_its_own() {
        let f = Fixture::new("proxy-only");
        f.transcript(&[]);
        requests::append(
            &f.store(),
            &request("2026-10-20T10:00:00Z", "chatcmpl-1", "u-proxy"),
        )
        .unwrap();
        let mut empty = request("2026-10-20T11:00:00Z", "chatcmpl-2", "u-proxy");
        empty.tokens = TokenCounts::default();
        requests::append(&f.store(), &empty).unwrap();
        requests::append(
            &f.store(),
            &request("2026-09-01T10:00:00Z", "chatcmpl-3", "u-proxy"),
        )
        .unwrap();

        let events = f.read();

        assert_eq!(events.len(), 1);
        assert_eq!(events[0].source, Source::Proxy);
        assert_eq!(events[0].provider, "claude");
        assert_eq!(events[0].tokens.output, 50);
        assert_eq!(events[0].login, Some(account_digest("u-proxy")));
    }

    #[test]
    fn the_ledger_names_the_rest_and_a_run_session_beats_the_live_login() {
        let f = Fixture::new("ledger");
        f.transcript(&[
            line("2026-10-05T10:00:00Z", "s-old", "m0", "r0"),
            line("2026-10-20T10:00:00Z", "s-live", "m1", "r1"),
            line("2026-10-20T10:05:00Z", "s-run", "m2", "r2"),
        ]);
        ledger::append(&f.store(), &live("2026-10-10T00:00:00Z", Some("u-live"))).unwrap();
        ledger::append(
            &f.store(),
            &Entry::Run {
                at: ms("2026-10-20T10:04:00Z"),
                provider: "claude".into(),
                session: "s-run".into(),
                account_id: "u-run".into(),
                name: None,
            },
        )
        .unwrap();

        let events = f.read();
        let login = |session: &str| {
            events
                .iter()
                .find(|e| e.session.as_deref() == Some(session))
                .unwrap()
                .login
                .clone()
        };

        assert_eq!(login("s-old"), None, "before the ledger, nobody's");
        assert_eq!(login("s-live"), Some(account_digest("u-live")));
        assert_eq!(login("s-run"), Some(account_digest("u-run")));
    }

    #[test]
    fn a_streamed_or_synthetic_first_record_still_starts_its_session() {
        let f = Fixture::new("streamed");
        let mut partial: serde_json::Value =
            serde_json::from_str(&line("2026-10-20T10:00:00Z", "s-stream", "m1", "r1")).unwrap();
        partial["message"]["usage"]["output_tokens"] = serde_json::json!(1);
        let mut synthetic: serde_json::Value =
            serde_json::from_str(&line("2026-10-20T08:00:00Z", "s-synth", "m9", "r9")).unwrap();
        synthetic["message"]["model"] = serde_json::json!("<synthetic>");
        f.transcript(&[
            partial.to_string(),
            line("2026-10-20T10:00:05Z", "s-stream", "m1", "r1"),
            synthetic.to_string(),
            line("2026-10-20T09:00:00Z", "s-synth", "m2", "r2"),
        ]);

        let events = f.read();
        let starts: Vec<(&str, bool)> = events
            .iter()
            .map(|e| (e.session.as_deref().unwrap(), e.starts_session))
            .collect();

        assert_eq!(starts, [("s-stream", true), ("s-synth", true)]);
    }

    #[test]
    fn a_session_counts_once_and_only_where_it_began() {
        let f = Fixture::new("sessions");
        f.transcript(&[
            line("2026-09-20T10:00:00Z", "s-before", "m0", "r0"),
            line("2026-10-20T10:00:00Z", "s-before", "m1", "r1"),
            line("2026-10-20T11:00:00Z", "s-new", "m2", "r2"),
            line("2026-10-21T11:00:00Z", "s-new", "m3", "r3"),
        ]);

        let events = f.read();
        let starts: Vec<(&str, bool)> = events
            .iter()
            .map(|e| (e.session.as_deref().unwrap(), e.starts_session))
            .collect();

        assert_eq!(
            starts,
            [("s-before", false), ("s-new", true), ("s-new", false)]
        );
    }
    #[test]
    fn proxy_routes_override_familiar_and_unknown_claude_aliases() {
        let f = Fixture::new("aliases");
        let at = "2026-10-20T10:00:00Z";
        let mut lines = vec![];
        for (i, alias) in ["claude-front", "review"].into_iter().enumerate() {
            let id = format!("msg_{i}");
            lines.push(line(at, "private-session", &id, "req_p").replace("claude-opus-4-5", alias));
            let mut r = request(at, &id, "proxy-login");
            r.provider = "codex".into();
            r.model = "gpt-5".into();
            let entry = requests::Entry {
                request: r,
                attribution: Some(requests::Attribution {
                    alias: Some(alias.into()),
                    ..Default::default()
                }),
            };
            requests::append_entry(&f.store(), &entry).unwrap();
            requests::append_entry(&f.store(), &entry).unwrap();
        }
        lines.push(line(at, "unrelated", "unmatched", "req").replace("claude-opus-4-5", "unknown"));
        f.transcript(&lines);
        let read = read_checked(
            &Roots {
                claude: vec![f.dir.join("claude")],
                remuda: Some(f.store()),
                ..Default::default()
            },
            day("2026-10-01"),
        );
        assert!(read.ccusage_overlap.contains("claude"));
        let events = read.events;
        assert_eq!(events.len(), 2);
        for event in &events {
            assert_eq!(event.provider, "codex");
            assert_eq!(event.model, "gpt-5");
            assert_eq!(event.login, Some(account_digest("proxy-login")));
            assert_eq!(event.session.as_deref(), Some("private-session"));
            assert_eq!(event.attribution.origin.application, "Claude Code");
            assert_eq!(event.attribution.receipts.len(), 1);
        }
        assert_eq!(events.iter().filter(|e| e.starts_session).count(), 1);
        let report = crate::cost::build_report(&events, &Default::default(), events[0].date);
        let cost = &report.costs["codex"];
        assert_eq!(cost.monthly_tokens, 30);
        assert_eq!(cost.monthly_applications.len(), 2);
        assert_eq!(
            cost.monthly_applications[1].alias.as_deref(),
            Some("review")
        );
        assert_eq!(cost.monthly_applications[1].usd, None);
    }

    #[test]
    fn a_codex_rollout_needs_one_matching_session_usage_and_time() {
        let f = Fixture::new("codex");
        let at = "2026-10-20T10:00:00Z";
        let dir = f.dir.join("codex");
        std::fs::create_dir(&dir).unwrap();
        let log = [
            serde_json::json!({"type":"session_meta","payload":{"id":"session-a","model_provider":"remuda","originator":"T3 Code","creator_user_id":"creator","creator_account_id":"codex-seat"}}),
            serde_json::json!({"type":"turn_context","payload":{"model":"review"}}),
            serde_json::json!({"timestamp":at,"type":"event_msg","payload":{"type":"token_count","info":{
                "total_token_usage":{"input_tokens":100,"output_tokens":50,"total_tokens":150},
                "last_token_usage":{"input_tokens":100,"output_tokens":50,"total_tokens":150}}}}),
        ];
        std::fs::write(
            dir.join("rollout-2026-10-20-a.jsonl"),
            log.map(|v| v.to_string()).join("\n"),
        )
        .unwrap();
        let roots = Roots {
            codex: vec![dir],
            remuda: Some(f.store()),
            ..Default::default()
        };
        let mut entry = requests::Entry {
            request: request(at, "response-a", "login"),
            attribution: Some(requests::Attribution {
                application: Some("Codex".into()),
                alias: Some("review".into()),
                session_digest: Some(requests::session_digest("session-a")),
            }),
        };
        entry.request.format = "responses".into();
        entry.request.account_id = None;
        ledger::append(
            &f.store(),
            &live("2026-10-01T00:00:00Z", Some("claude-seat")),
        )
        .unwrap();
        requests::append_entry(&f.store(), &entry).unwrap();
        let events = read_checked(&roots, day("2026-10-01")).events;
        assert_eq!(events.len(), 1);
        let event = &events[0];
        assert_eq!(event.session.as_deref(), Some("session-a"));
        assert_eq!(event.login, Some(account_digest("claude-seat")));
        assert_eq!(event.provider, "claude");
        assert_eq!(event.attribution.origin.application, "T3 Code");
        assert_eq!(event.tokens.total(), 150);
        let mut store = crate::sync::FleetStore::new();
        let device =
            crate::sync::DeviceRecord::new(&crate::device_identity(&f.dir.join("cache.json")), "");
        let hour = crate::sync::Hour::containing(event.at);
        store.upsert_local(&device, hour, &events, 1);
        let rotated = Roots {
            remuda: None,
            ..roots
        };
        let bare = read_checked(&rotated, day("2026-10-01")).events;
        assert_eq!(bare[0].provider, "codex");
        store.merge_local(&device, hour, &bare, 2);
        store.upsert_local(&device, hour, &bare, 3);
        let held = store.held_events(&device.id, &["codex", "claude"]);
        assert_eq!(held.len(), 1);
        assert_eq!(held[0].provider, "claude");
        assert_eq!(held[0].tokens.total(), 150);
        let mut original = event.clone();
        original.attribution = Attribution::client("Codex");
        let receipt = &event.attribution.receipts[0];
        assert_eq!(
            matches(&[original.clone(), original.clone()], &[receipt]).len(),
            0
        );
        assert_eq!(
            matches(std::slice::from_ref(&original), &[receipt, receipt]).len(),
            0
        );
        let mut other = original.clone();
        other.session = Some("session-b".into());
        assert!(matches(&[other], &[receipt]).is_empty());
        original.at += chrono::Duration::minutes(1);
        assert!(matches(&[original], &[receipt]).is_empty());
    }

    #[test]
    fn one_alias_can_spend_two_providers_without_leaking_keys() {
        let f = Fixture::new("fallback");
        for (provider, model) in [("codex", "gpt-5"), ("claude", "claude-opus-4-5")] {
            let mut r = request("2026-10-20T10:00:00Z", model, provider);
            r.provider = provider.into();
            r.model = model.into();
            r.key = Some("private-key".into());
            requests::append_entry(
                &f.store(),
                &requests::Entry {
                    request: r,
                    attribution: Some(requests::Attribution {
                        alias: Some("ocr".into()),
                        ..Default::default()
                    }),
                },
            )
            .unwrap();
        }
        let events = f.read();
        assert_eq!(events.len(), 2);
        for e in events {
            assert_eq!(e.attribution.origin.application, "ocr");
            assert_eq!(e.login, Some(account_digest(e.provider)));
            assert!(
                !serde_json::to_string(&e.attribution)
                    .unwrap()
                    .contains("private-key")
            );
        }
    }

    #[test]
    fn exact_ids_retain_proxy_login_without_proxy_tokens() {
        let f = Fixture::new("zero-proxy");
        let at = "2026-10-20T10:00:00Z";
        f.transcript(&[line(at, "s", "msg", "req_p")]);
        let mut r = request(at, "msg", "proxy");
        r.tokens = TokenCounts::default();
        requests::append(&f.store(), &r).unwrap();
        ledger::append(&f.store(), &live("2026-10-01T00:00:00Z", Some("other"))).unwrap();
        let events = f.read();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].tokens.total(), 15);
        assert_eq!(events[0].login, Some(account_digest("proxy")));
    }

    #[test]
    fn an_empty_alias_transcript_uses_the_proxy_tokens() {
        let f = Fixture::new("zero-transcript");
        let at = "2026-10-20T10:00:00Z";
        let mut row: serde_json::Value =
            serde_json::from_str(&line(at, "s", "msg", "req_p")).unwrap();
        row["message"]["model"] = serde_json::json!("review");
        row["message"]["usage"] = serde_json::json!({});
        f.transcript(&[row.to_string()]);
        requests::append(&f.store(), &request(at, "msg", "proxy")).unwrap();
        let events = f.read();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].tokens.total(), 150);
        assert!(events[0].starts_session);
    }

    #[test]
    fn unknown_duplicate_cannot_hide_a_mapped_message() {
        let f = Fixture::new("unresolved");
        let mapped = line("2026-10-20T10:00:00Z", "s", "msg", "req_p");
        let mut other: serde_json::Value = serde_json::from_str(&mapped).unwrap();
        other["message"]["model"] = serde_json::json!("unmapped");
        other["message"]["usage"]["output_tokens"] = serde_json::json!(20);
        for lines in [
            [mapped.clone(), other.to_string()],
            [other.to_string(), mapped],
        ] {
            f.transcript(&lines);
            for remuda in [None, Some(f.store())] {
                let read = read_checked(
                    &Roots {
                        claude: vec![f.dir.join("claude")],
                        remuda,
                        ..Roots::default()
                    },
                    day("2026-10-01"),
                );
                assert_eq!(read.events.len(), 1);
                assert_eq!(read.events[0].tokens.total(), 15);
            }
        }
    }
}
