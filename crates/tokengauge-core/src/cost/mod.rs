//! Native cost and token detail, read from the transcripts the coding CLIs
//! already write.
//!
//! TokenGauge reads the token counts itself and rates them against LiteLLM's
//! price table (see [`pricing`]). ccusage remains available as a second opinion
//! - `--doctor` diffs the two - but is no longer required for a cost figure.
//!
//! The unit every reader produces is a [`UsageEvent`]; everything downstream is
//! aggregation, so a new CLI means one more reader and nothing else.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use chrono::{DateTime, Days, Duration as ChronoDuration, Local, NaiveDate, TimeZone, Utc};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::{
    BurnRate, CostInfo, DayCost, DayModelCost, ModelCost, ProviderPayload, WEEKLY_HISTORY_DAYS,
    recent_periods,
};

mod agy_cli;
pub mod claude_code;
pub mod codex_cli;
pub mod grok_cli;
mod jsonl;
pub mod kimi_cli;
mod local;
mod openbot;
pub mod pricing;
pub mod remuda;
pub mod vibe_cli;

/// Where cost figures come from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CostSource {
    /// Native readers, falling back to ccusage when they find no transcripts at
    /// all - a machine driving a CLI TokenGauge does not parse yet.
    #[default]
    Auto,
    /// Native readers only.
    Native,
    /// The ccusage subprocess only. The escape hatch when a figure looks wrong.
    Ccusage,
}

/// Tokens billed at each rate, `input` fresh. The field names are the sync
/// wire format, and remuda's records count in it too, so it lives in Inferfolio.
pub use inferfolio::usage::TokenCounts;
pub use inferfolio::usage::export::Source;

/// One billed call.
#[derive(Debug, Clone)]
pub struct UsageEvent {
    pub attribution: remuda::Attribution,
    pub provider: &'static str,
    pub model: String,
    /// Local calendar day, which is what "today" means in the panel.
    pub date: NaiveDate,
    /// When the call was billed. The day above is this in local time; the
    /// instant itself is what the session window is measured against.
    pub at: DateTime<Utc>,
    pub tokens: TokenCounts,
    /// The reader's dedup key, kept so a day can be fingerprinted without
    /// re-reading the transcripts. `None` where a record carried no identifier
    /// to build one from.
    pub key: Option<u64>,
    pub openbot: bool,
    /// The tokens are one API request - a Claude message, a Codex response -
    /// so whether its prompt ran past a long-context tier can be told. A turn
    /// of several requests, or a peer's hourly bucket, cannot, and is rated at
    /// the base price.
    pub one_request: bool,
    /// The service tier it was billed on, where the transcript records one.
    pub service_tier: pricing::ServiceTier,
    /// The CLI session the request was made in, when the transcript names one.
    pub session: Option<String>,
    /// The session's first billed request, which is where a session is
    /// counted, so a window read again never counts it twice.
    pub starts_session: bool,
    /// The login that spent it, as an account digest, once attributed.
    pub login: Option<String>,
    /// Read from a transcript, or seen only by remuda's proxy.
    pub source: Source,
}

/// A rated event, kept only long enough to measure the current session window.
#[derive(Debug, Clone, Copy)]
pub struct RecentEvent {
    pub at: DateTime<Utc>,
    pub usd: f64,
    pub tokens: u64,
}

/// A 64-bit digest with a **specified** algorithm.
///
/// `DefaultHasher` is explicitly not stable across Rust releases, and both of
/// this crate's 64-bit keys outlive the run that produced them: a day
/// fingerprint that two machines have to agree on, and the hash of the last
/// published contribution. Two machines on different toolchains would never
/// agree, which would silently disable the double-counting check.
///
/// Each part is length-prefixed so `("ab", "c")` and `("a", "bc")` differ.
pub(crate) fn digest_u64(parts: &[&[u8]]) -> u64 {
    let mut hasher = Sha256::new();
    for part in parts {
        hasher.update((part.len() as u64).to_le_bytes());
        hasher.update(part);
    }
    let digest = hasher.finalize();
    u64::from_be_bytes(digest[..8].try_into().expect("sha256 is 32 bytes"))
}

/// Stable 64-bit key for a pair of identifiers, used to drop transcript records
/// a resumed session copied forward. Hashed rather than stored whole so the
/// set stays small enough to persist between runs.
pub fn dedup_key(a: &str, b: &str) -> u64 {
    digest_u64(&[a.as_bytes(), b.as_bytes()])
}

/// Every `.jsonl` under `root` that could hold an event dated `since` or later.
///
/// Transcripts are append-only, so a file untouched since before the window
/// cannot contain an event inside it. A day of slack absorbs clock skew and
/// filesystems with coarse timestamps.
///
/// A directory or entry that is there and cannot be read is pushed to `gaps`:
/// skipping it reads as nothing in it, which is not the same as nothing there.
pub(crate) fn jsonl_files(root: &Path, since: NaiveDate, gaps: &mut Vec<PathBuf>) -> Vec<PathBuf> {
    transcript_files(root, since, gaps, |path| {
        path.extension().is_some_and(|e| e == "jsonl")
    })
}

/// The oldest a file can have been written and still hold an event of `since`.
fn modified_cutoff(since: NaiveDate) -> Option<SystemTime> {
    since
        .checked_sub_days(Days::new(1))
        .and_then(|d| d.and_hms_opt(0, 0, 0))
        .and_then(|dt| Local.from_local_datetime(&dt).single())
        .map(|dt| UNIX_EPOCH + Duration::from_secs(dt.timestamp().max(0) as u64))
}

/// [`jsonl_files`], for the files `keep` names.
pub(crate) fn transcript_files(
    root: &Path,
    since: NaiveDate,
    gaps: &mut Vec<PathBuf>,
    keep: impl Fn(&Path) -> bool,
) -> Vec<PathBuf> {
    let cutoff = modified_cutoff(since);
    let mut files = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let entries = match std::fs::read_dir(&dir) {
            Ok(entries) => entries,
            Err(e) => {
                if e.kind() != std::io::ErrorKind::NotFound {
                    gaps.push(dir);
                }
                continue;
            }
        };
        for entry in entries {
            let Ok(entry) = entry else {
                gaps.push(dir.clone());
                continue;
            };
            let path = entry.path();
            let Ok(kind) = entry.file_type() else {
                gaps.push(path);
                continue;
            };
            if kind.is_dir() {
                stack.push(path);
                continue;
            }
            if !keep(&path) {
                continue;
            }
            if let Some(cutoff) = cutoff
                && let Ok(modified) = entry.metadata().and_then(|m| m.modified())
                && modified < cutoff
            {
                continue;
            }
            files.push(path);
        }
    }
    files.sort();
    files
}

/// What a native read produced, plus what it could not price.
#[derive(Debug, Default)]
pub struct NativeCostReport {
    pub costs: HashMap<String, CostInfo>,
    /// Rated events from the last week, per provider, oldest first. Session
    /// spend and burn rate are measured from these once the provider's real
    /// window is known - see [`anchor_burn_rates`].
    pub recent: HashMap<String, Vec<RecentEvent>>,
    /// Models with tokens and no entry in the price table, sorted. Surfaced by
    /// `--doctor`: an unpriced model must read as a gap, never as $0 spent.
    pub unpriced: Vec<String>,
    pub events: usize,
    pub codex_background_only: bool,
    pub codex_ordinary_days: HashSet<NaiveDate>,
    pub local_incomplete: bool,
    pub ccusage_overlap: HashSet<&'static str>,
    /// What the last fleet-sync cycle did, when sync is on.
    pub sync: crate::sync::SyncStatus,
}

impl NativeCostReport {
    pub fn is_empty(&self) -> bool {
        self.events == 0
    }
}

/// The window one read has to cover: month-to-date and the rolling week, which
/// reaches back past the 1st for the first six days of a month.
fn window_start(today: NaiveDate) -> NaiveDate {
    let month_start = crate::month_start(today);
    let week_start = today
        .checked_sub_days(Days::new(WEEKLY_HISTORY_DAYS as u64 - 1))
        .unwrap_or(today);
    month_start.min(week_start)
}

/// Read every transcript in the window and rate it.
pub fn fetch_native(
    cache_file: &Path,
    timeout: Duration,
    today: NaiveDate,
    remuda: Option<PathBuf>,
) -> NativeCostReport {
    rate(
        &read_window(today, remuda).events,
        cache_file,
        timeout,
        today,
    )
}

#[derive(Debug, Clone, Copy, Default)]
pub enum GapScope {
    #[default]
    All,
    Local,
    OpenBot,
    LocalAndOpenBot,
}

/// What one read of the transcripts found.
#[derive(Debug, Default)]
pub struct TranscriptRead {
    pub events: Vec<UsageEvent>,
    /// The bound is part of the answer: it is the slice of history this read
    /// is authoritative for, and the fleet store replaces exactly that much of
    /// its own device's data and no more.
    pub since: NaiveDate,
    /// Directories and files that are there and could not be read. Their
    /// events are missing, not zero, so a read with any is not authoritative
    /// for anything.
    pub gaps: Vec<PathBuf>,
    pub openbot_complete: Option<bool>,
    pub local_incomplete: bool,
    pub gap_scope: GapScope,
    pub ccusage_overlap: HashSet<&'static str>,
}

impl TranscriptRead {
    pub(crate) fn with_local(mut self, providers: &crate::ProvidersConfig) -> Self {
        for event in self.events.iter().filter(|e| e.provider == "local") {
            self.ccusage_overlap
                .insert(crate::ccusage::model_to_provider(&event.model).unwrap_or("codex"));
        }
        if providers.is_enabled("local") {
            if providers.enabled_providers() == ["local"] {
                self.events.retain(|event| event.provider == "local");
            }
            let previous = self.gaps.len();
            let start = self.events.len();
            local::read(&mut self);
            self.ccusage_overlap.extend(
                self.events[start..]
                    .iter()
                    .filter_map(|e| crate::ccusage::model_to_provider(&e.model)),
            );
            if self.gaps.len() > previous {
                self.local_incomplete = true;
                self.gap_scope = match self.gap_scope {
                    GapScope::OpenBot => GapScope::LocalAndOpenBot,
                    _ if previous == 0 => GapScope::Local,
                    scope => scope,
                };
            }
        } else {
            self.events.retain(|event| event.provider != "local");
            self.local_incomplete = false;
        }
        self
    }
}

/// Read every transcript in the window.
pub fn read_window(today: NaiveDate, remuda: Option<PathBuf>) -> TranscriptRead {
    read_checked(&Roots::with_remuda(remuda), window_start(today))
}

/// Every transcript day the store could still hold, for the one-time backfill.
///
/// Far wider than [`read_window`] and far slower with it: reaching back a year
/// defeats the mtime filter [`jsonl_files`] leans on, so this opens most of the
/// tree where a fetch opens a handful of files. It exists because a fetch only
/// ever reads back to the start of the month, which would leave a new store
/// holding a fortnight no matter how much history the CLIs actually kept.
///
/// Run once, behind [`crate::statefiles::backfill_due`]. Never on a poll.
pub fn read_history(today: NaiveDate, remuda: Option<PathBuf>) -> TranscriptRead {
    let since = today
        .checked_sub_days(Days::new(crate::sync::STORE_RETENTION_DAYS as u64))
        .unwrap_or(today);
    read_checked(&Roots::with_remuda(remuda), since)
}

/// Rate a set of events, wherever they were read.
pub fn rate(
    events: &[UsageEvent],
    cache_file: &Path,
    timeout: Duration,
    today: NaiveDate,
) -> NativeCostReport {
    rate_with_prices(events, cache_file, timeout, today).0
}

/// [`rate`], handing back the table it rated against.
///
/// The fleet split has to be built from the same prices as the rows it hangs
/// off, and the table that rated them is not the one [`pricing::load`] returned
/// whenever a counted model went unpriced and bought a refetch.
pub fn rate_with_prices(
    events: &[UsageEvent],
    cache_file: &Path,
    timeout: Duration,
    today: NaiveDate,
) -> (NativeCostReport, pricing::PriceTable) {
    if events.is_empty() {
        return (NativeCostReport::default(), pricing::PriceTable::default());
    }
    if events.iter().all(|e| e.provider == "local") {
        let prices = pricing::PriceTable::default();
        return (build_report(events, &prices, today), prices);
    }
    let (prices, source) = pricing::load_with_source(cache_file, timeout, true);
    let report = build_report(events, &prices, today);
    // Only a table served out of the cache is worth asking about. The other
    // three either just downloaded or just failed to, and asking again in the
    // same breath would fetch the same two megabytes twice.
    if source != pricing::PriceSource::Fresh {
        return (report, prices);
    }
    match pricing::refetch_for_unpriced(cache_file, &report.unpriced, timeout) {
        Some(fresh) => {
            let report = build_report(events, &fresh, today);
            (report, fresh)
        }
        None => (report, prices),
    }
}

/// The earliest billed request of each session a read came across, whether or
/// not it fell inside the read's window.
pub type Firsts = HashMap<String, DateTime<Utc>>;

pub(crate) fn first_seen(firsts: &mut Firsts, session: &str, at: DateTime<Utc>) {
    firsts
        .entry(session.to_owned())
        .and_modify(|first| *first = (*first).min(at))
        .or_insert(at);
}

/// Each session counts once, on its earliest request in the read. A session
/// whose first record falls before the window began there, and none of its
/// events is marked. The kept copy of a streamed message carries a later
/// time than its first record, so the start is the earliest event, not one
/// whose time matches the record.
fn mark_starts(events: &mut [UsageEvent], firsts: &Firsts, since: NaiveDate) {
    let mut earliest: HashMap<&str, usize> = HashMap::new();
    for (index, event) in events.iter().enumerate() {
        let Some(session) = event.session.as_deref() else {
            continue;
        };
        let began_inside = firsts
            .get(session)
            .is_none_or(|first| first.with_timezone(&Local).date_naive() >= since);
        if !began_inside {
            continue;
        }
        earliest
            .entry(session)
            .and_modify(|kept| {
                if event.at < events[*kept].at {
                    *kept = index;
                }
            })
            .or_insert(index);
    }
    let starts: Vec<usize> = earliest.into_values().collect();
    for index in starts {
        events[index].starts_session = true;
    }
}

/// Where each reader looks.
///
/// One field per reader rather than one argument per reader: adding a CLI is
/// supposed to be a reader and nothing else, and a growing argument list makes
/// it an edit to every caller as well. [`Default`] gives a test the two trees it
/// cares about and empty roots for the rest.
#[derive(Debug, Clone, Default)]
pub struct Roots {
    pub claude: Vec<PathBuf>,
    pub codex: Vec<PathBuf>,
    pub kimi: Vec<PathBuf>,
    pub grok: Vec<PathBuf>,
    pub antigravity: Vec<PathBuf>,
    pub mistral: Vec<PathBuf>,
    pub openbot: Option<PathBuf>,
    /// remuda's store, whose ledger and proxy log say which login spent what.
    /// Not a transcript tree, so not in [`Roots::all`].
    pub remuda: Option<PathBuf>,
}

pub(crate) fn antigravity_root() -> Option<PathBuf> {
    crate::antigravity::sign_in_dir()
        .map(|dir| dir.join("brain"))
        .filter(|root| root.try_exists().unwrap_or(true))
}

impl Roots {
    /// Every reader's own default locations.
    pub fn discover() -> Self {
        Self {
            claude: claude_code::roots(),
            codex: codex_cli::roots(),
            kimi: kimi_cli::roots(),
            grok: grok_cli::roots(),
            antigravity: antigravity_root().into_iter().collect(),
            mistral: vibe_cli::roots(),
            openbot: std::env::var_os("TOKENGAUGE_OPENBOT_USAGE")
                .filter(|path| !path.is_empty())
                .map(PathBuf::from),
            remuda: None,
        }
    }

    /// [`Roots::discover`], with remuda's store when there is one.
    pub fn with_remuda(remuda: Option<PathBuf>) -> Self {
        Self {
            remuda,
            ..Self::discover()
        }
    }

    pub fn all(&self) -> Vec<PathBuf> {
        let mut out = self.claude.clone();
        out.extend(self.codex.iter().cloned());
        out.extend(self.kimi.iter().cloned());
        out.extend(self.grok.iter().cloned());
        out.extend(self.antigravity.iter().cloned());
        out.extend(self.mistral.iter().cloned());
        out
    }
}

/// Read every transcript shape from explicit roots, oldest window bound first.
///
/// Split out from [`fetch_native`] so a test can point at a fixture tree
/// without touching process-global environment variables.
pub fn read_events_from(roots: &Roots, since: NaiveDate) -> Vec<UsageEvent> {
    read_checked(roots, since).events
}

/// [`read_events_from`], with what the walk could not open.
pub fn read_checked(roots: &Roots, since: NaiveDate) -> TranscriptRead {
    // A `seen` set per reader: the keys are only unique within one transcript
    // format, and a shared set would let one reader's hash collide another's
    // and silently drop a call.
    let mut claude_seen = HashMap::new();
    let mut codex_seen = HashSet::new();
    let mut kimi_seen = HashSet::new();
    let mut grok_seen = HashSet::new();
    let mut mistral_seen = HashSet::new();
    let mut firsts = Firsts::new();
    let mut gaps = Vec::new();
    let mut events = claude_code::read_events(
        &roots.claude,
        since,
        &mut claude_seen,
        &mut firsts,
        &mut gaps,
    );
    let before_codex = gaps.len();
    events.extend(codex_cli::read_events(
        &roots.codex,
        since,
        &mut codex_seen,
        &mut firsts,
        &mut gaps,
    ));
    let local_incomplete = gaps.len() > before_codex;
    events.extend(kimi_cli::read_events(
        &roots.kimi,
        since,
        &mut kimi_seen,
        &mut firsts,
        &mut gaps,
    ));
    events.extend(grok_cli::read_events(
        &roots.grok,
        since,
        &mut grok_seen,
        &mut firsts,
        &mut gaps,
    ));
    events.extend(agy_cli::read_events(
        &roots.antigravity,
        since,
        &mut firsts,
        &mut gaps,
    ));
    events.extend(vibe_cli::read_events(
        &roots.mistral,
        since,
        &mut mistral_seen,
        &mut firsts,
        &mut gaps,
    ));
    if let Some(store) = &roots.remuda {
        remuda::merge_requests(store, since, &mut events, &mut gaps);
        remuda::attribute(store, &mut events, &mut gaps);
    }
    events.retain(|e| !e.provider.is_empty());
    let mut gap_scope = GapScope::All;
    let openbot_complete = roots.openbot.as_ref().map(|path| {
        let complete = openbot::read(path, since, &mut firsts, &mut events).is_ok();
        if !complete {
            if gaps.is_empty() {
                gap_scope = GapScope::OpenBot;
            }
            gaps.push(path.clone());
        }
        complete
    });
    mark_starts(&mut events, &firsts, since);
    gaps.sort();
    gaps.dedup();
    TranscriptRead {
        ccusage_overlap: events
            .iter()
            .filter_map(|e| e.attribution.transcript.as_ref().map(|t| t.provider))
            .collect(),
        events,
        since,
        gaps,
        openbot_complete,
        gap_scope,
        local_incomplete,
    }
}

#[derive(Default)]
struct Totals {
    usd: f64,
    tokens: TokenCounts,
}

impl Totals {
    fn add(&mut self, usd: f64, tokens: &TokenCounts) {
        self.usd += usd;
        self.tokens.add(tokens);
    }
}

/// Rate every event and fold it into one `CostInfo` per provider.
///
/// Split out from the reading so it can be tested on fixtures without a
/// filesystem, and so a second source of events (a new CLI) needs no changes
/// here.
pub fn build_report(
    events: &[UsageEvent],
    prices: &pricing::PriceTable,
    today: NaiveDate,
) -> NativeCostReport {
    let month_start = crate::month_start(today);
    let mut applications: HashMap<&str, std::collections::BTreeMap<_, crate::ApplicationUsage>> =
        HashMap::new();
    // provider -> day -> model -> totals
    let mut buckets: HashMap<&str, HashMap<NaiveDate, HashMap<&str, Totals>>> = HashMap::new();
    let window = window_start(today)..=today;
    let mut unpriced_providers = HashSet::new();
    let mut unpriced: HashSet<String> = HashSet::new();
    let mut recent: HashMap<String, Vec<RecentEvent>> = HashMap::new();
    // A week back covers the longest window any provider reports, so a session
    // figure never has to re-read the transcripts to find its own start.
    //
    // Anchored on the caller's `today`, not the wall clock. The two disagree
    // whenever a date is injected - a fixture, or a fleet replay of another
    // machine's history - and a cutoff measured from `now` silently drops the
    // whole replay. UTC midnight of that date is up to half a day more
    // generous than the local one, which this window can afford.
    let recent_cutoff = today
        .checked_sub_days(chrono::Days::new(WEEKLY_HISTORY_DAYS as u64))
        .and_then(|day| day.and_hms_opt(0, 0, 0))
        .map(|at| at.and_utc())
        .unwrap_or_else(|| Utc::now() - ChronoDuration::days(WEEKLY_HISTORY_DAYS as i64));

    for event in events {
        let price = prices.for_provider(event.provider, &event.model);
        let usd = match price {
            Some(price) if event.one_request => price
                .at_tier(event.service_tier)
                .cost_of_request(&event.tokens),
            Some(price) => price.at_tier(event.service_tier).cost(&event.tokens),
            None => {
                if event.tokens.total() > 0 {
                    unpriced.insert(event.model.clone());
                    if window.contains(&event.date) {
                        unpriced_providers.insert(event.provider);
                    }
                }
                0.0
            }
        };
        if (month_start..=today).contains(&event.date) && event.tokens.total() > 0 {
            let origin = &event.attribution.origin;
            let row = applications
                .entry(event.provider)
                .or_default()
                .entry((origin, &event.model))
                .or_insert_with(|| crate::ApplicationUsage {
                    application: origin.application.clone(),
                    alias: origin.alias.clone(),
                    model: event.model.clone(),
                    tokens: 0,
                    usd: price.map(|_| 0.0),
                });
            row.tokens += event.tokens.total();
            if let Some(total) = &mut row.usd {
                *total += usd;
            }
        }
        if event.at >= recent_cutoff {
            recent
                .entry(event.provider.to_string())
                .or_default()
                .push(RecentEvent {
                    at: event.at,
                    usd,
                    tokens: event.tokens.total(),
                });
        }
        buckets
            .entry(event.provider)
            .or_default()
            .entry(event.date)
            .or_default()
            .entry(event.model.as_str())
            .or_default()
            .add(usd, &event.tokens);
    }

    let periods = recent_periods(today, WEEKLY_HISTORY_DAYS);
    let mut costs = HashMap::new();
    for (provider, days) in buckets {
        let mut today_models: HashMap<&str, Totals> = HashMap::new();
        let mut monthly_models: HashMap<&str, Totals> = HashMap::new();
        let mut per_day: HashMap<String, Totals> = HashMap::new();
        let mut per_day_models: HashMap<String, Vec<DayModelCost>> = HashMap::new();

        for (date, models) in &days {
            let key = date.format("%Y-%m-%d").to_string();
            for (model, totals) in models {
                if *date == today {
                    today_models
                        .entry(model)
                        .or_default()
                        .add(totals.usd, &totals.tokens);
                }
                if *date >= month_start && *date <= today {
                    monthly_models
                        .entry(model)
                        .or_default()
                        .add(totals.usd, &totals.tokens);
                }
                per_day
                    .entry(key.clone())
                    .or_default()
                    .add(totals.usd, &totals.tokens);
                per_day_models
                    .entry(key.clone())
                    .or_default()
                    .push(DayModelCost {
                        model: (*model).to_string(),
                        usd: totals.usd,
                        tokens: totals.tokens.total(),
                    });
            }
        }

        // Every provider covers the same dates, zero-filled where it spent
        // nothing: an idle day is $0, not a day that did not happen.
        let weekly_history: Vec<DayCost> = periods
            .iter()
            .map(|period| {
                let totals = per_day.get(period);
                DayCost {
                    date: period.clone(),
                    usd: totals.map(|t| t.usd).unwrap_or(0.0),
                    tokens: totals.map(|t| t.tokens.total()).unwrap_or(0),
                    by_device: Vec::new(),
                    by_model: DayModelCost::top(per_day_models.remove(period).unwrap_or_default()),
                }
            })
            .collect();

        let (today_usd, today_tokens, today_models) = into_model_costs(today_models);
        let (monthly_usd, monthly_tokens, monthly_models) = into_model_costs(monthly_models);

        costs.insert(
            provider.to_string(),
            CostInfo {
                has_unpriced: unpriced_providers.contains(provider),
                today_usd,
                today_tokens,
                monthly_usd,
                monthly_tokens,
                today_models,
                monthly_models,
                monthly_applications: applications
                    .remove(provider)
                    .unwrap_or_default()
                    .into_values()
                    .collect(),
                burn_rate: None,
                session_usd: 0.0,
                weekly_usd: weekly_history.iter().map(|d| d.usd).sum(),
                weekly_cost_history: weekly_history.iter().map(|d| d.usd).collect(),
                weekly_history,
                by_device: Vec::new(),
                sync_note: None,
            },
        );
    }

    let mut unpriced: Vec<String> = unpriced.into_iter().collect();
    unpriced.sort();
    for series in recent.values_mut() {
        series.sort_by_key(|e| e.at);
    }
    let codex = events
        .iter()
        .filter(|e| e.provider == "codex" && window.contains(&e.date));
    let latest_background = codex.clone().filter(|e| e.openbot).map(|e| e.date).max();
    let mut codex_ordinary_days = HashSet::new();
    let codex_background_only = latest_background.is_some_and(|last| {
        for event in codex.filter(|e| !e.openbot) {
            if event.date >= month_start {
                return false;
            }
            codex_ordinary_days.insert(event.date);
        }
        last >= month_start || codex_ordinary_days.is_empty()
    });
    NativeCostReport {
        costs,
        recent,
        unpriced,
        events: events.len(),
        codex_background_only,
        codex_ordinary_days,
        local_incomplete: false,
        ccusage_overlap: HashSet::new(),
        sync: crate::sync::SyncStatus::default(),
    }
}

/// The window a provider says it is currently inside.
fn session_window(payload: &ProviderPayload) -> Option<(DateTime<Utc>, DateTime<Utc>)> {
    let window = payload.usage.as_ref()?.primary.as_ref()?;
    let end = window.resets_at.as_deref()?.parse::<DateTime<Utc>>().ok()?;
    let minutes = window.window_minutes.filter(|m| *m > 0)?;
    Some((end - ChronoDuration::minutes(minutes as i64), end))
}

/// Fill in session spend, burn rate and projection from the provider's **real**
/// window.
///
/// ccusage infers a 5h block by flooring the hour of the first activity and
/// cutting five hours later, because from outside it has nothing better. The
/// provider tells TokenGauge exactly when the window resets and how long it is,
/// and the gauge directly above this row in the panel is already drawn from
/// that. Anchoring here is what makes the two agree.
pub fn anchor_burn_rates(report: &mut NativeCostReport, payloads: &[ProviderPayload]) {
    let now = Utc::now();
    let retention = ChronoDuration::days(WEEKLY_HISTORY_DAYS as i64);
    for payload in payloads {
        // A payload restored from cache carries the window it had when it was
        // written, which may have reset since. Measuring session spend against
        // an expired window invents a figure.
        if payload.stale {
            continue;
        }
        // One figure per provider, and it follows the plan in use: an inactive
        // credential's session window is not the one being billed.
        if payload.credential.active == Some(false) {
            continue;
        }
        let Some((start, end)) = session_window(payload) else {
            continue;
        };
        // `recent` only keeps a week, so a longer window - Codex's lone
        // unknown-duration one, or a GLM quota measured in months - would be
        // measured from a fraction of itself and read as a lull.
        if end - start > retention {
            continue;
        }
        // A window that has already reset is not the current session. Its spend
        // belongs to a period that is over, and projecting from it would report
        // a burn rate for time that is no longer being billed.
        if end <= now {
            continue;
        }
        let key = payload.provider.to_lowercase();
        let Some(cost) = report.costs.get_mut(&key) else {
            continue;
        };
        let Some(events) = report.recent.get(&key) else {
            continue;
        };

        let mut usd = 0.0;
        let mut tokens = 0u64;
        for event in events.iter().filter(|e| e.at >= start && e.at <= end) {
            usd += event.usd;
            tokens += event.tokens;
        }
        cost.session_usd = usd;

        // Elapsed is measured from the window's start, not from its first
        // event: a window that opened an hour ago and was idle for most of it
        // is burning slowly, and saying otherwise overstates the projection.
        let elapsed_minutes = (now - start).num_seconds() as f64 / 60.0;
        let remaining_minutes = (end - now).num_seconds() as f64 / 60.0;
        if elapsed_minutes <= 0.0 || tokens == 0 {
            continue;
        }
        let cost_per_hour = usd / (elapsed_minutes / 60.0);
        let remaining = remaining_minutes.max(0.0);
        cost.burn_rate = Some(BurnRate {
            cost_per_hour,
            tokens_per_minute: (tokens as f64 / elapsed_minutes) as u64,
            remaining_minutes: remaining as u32,
            projected_cost: usd + cost_per_hour * (remaining / 60.0),
        });
    }
}

fn into_model_costs(models: HashMap<&str, Totals>) -> (f64, u64, Vec<ModelCost>) {
    let mut total_usd = 0.0;
    let mut total_tokens = 0;
    let mut rows: Vec<ModelCost> = models
        .into_iter()
        .map(|(model, t)| {
            total_usd += t.usd;
            total_tokens += t.tokens.total();
            ModelCost {
                model: model.to_string(),
                usd: t.usd,
                tokens: t.tokens.total(),
                input_tokens: t.tokens.input,
                output_tokens: t.tokens.output,
                cache_creation_tokens: t.tokens.cache_creation(),
                cache_read_tokens: t.tokens.cache_read,
                by_device: Vec::new(),
            }
        })
        .collect();
    rows.sort_by(|a, b| {
        b.usd
            .partial_cmp(&a.usd)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| a.model.cmp(&b.model))
    });
    (total_usd, total_tokens, rows)
}

/// Freshness of the last native read, for `--doctor`.
pub fn transcript_roots(providers: &crate::ProvidersConfig) -> Vec<PathBuf> {
    let mut roots = if providers.enabled_providers() == ["local"] {
        codex_cli::roots()
    } else {
        Roots::discover().all()
    };
    if providers.is_enabled("local") {
        roots.extend(local::pi_sessions().filter(|path| path.is_dir()));
        let db = crate::opencode::database_path();
        if db.is_file() {
            roots.push(db);
        }
    }
    roots
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Only a single request can be told to have run past a tier. A bucket of
    /// the same tokens - a peer's hour - is rated at the base price.
    #[test]
    fn only_a_single_request_is_rated_at_its_long_context_tier() {
        let price: pricing::ModelPrice = serde_json::from_str(
            r#"{"input_cost_per_token": 1e-06, "output_cost_per_token": 1e-06,
                "input_cost_per_token_above_200k_tokens": 2e-06}"#,
        )
        .unwrap();
        let prices = pricing::PriceTable::from_models([("claude-sonnet-4-5", price)]);
        let today = Local::now().date_naive();
        let event = |one_request| UsageEvent {
            provider: "claude",
            model: "claude-sonnet-4-5".into(),
            date: today,
            at: Utc::now(),
            tokens: TokenCounts {
                input: 300_000,
                ..Default::default()
            },
            key: None,
            attribution: Default::default(),
            openbot: false,
            one_request,
            service_tier: Default::default(),
            session: None,
            starts_session: false,
            login: None,
            source: crate::cost::Source::Cli,
        };
        let usd = |events: &[UsageEvent]| {
            build_report(events, &prices, today).costs["claude"].monthly_usd
        };
        assert!((usd(&[event(true)]) - 0.6).abs() < 1e-9);
        assert!((usd(&[event(false)]) - 0.3).abs() < 1e-9);
    }

    #[test]
    fn a_request_is_rated_on_the_service_tier_it_ran_on() {
        let price: pricing::ModelPrice = serde_json::from_str(
            r#"{"input_cost_per_token": 1e-06, "output_cost_per_token": 1e-06,
                "input_cost_per_token_priority": 2.5e-06}"#,
        )
        .unwrap();
        let prices = pricing::PriceTable::from_models([("gpt-5.5", price)]);
        let today = Local::now().date_naive();
        let event = |service_tier| UsageEvent {
            provider: "codex",
            model: "gpt-5.5".into(),
            date: today,
            at: Utc::now(),
            tokens: TokenCounts {
                input: 1_000_000,
                ..Default::default()
            },
            key: None,
            attribution: Default::default(),
            openbot: false,
            one_request: true,
            service_tier,
            session: None,
            starts_session: false,
            login: None,
            source: crate::cost::Source::Cli,
        };
        let usd =
            |events: &[UsageEvent]| build_report(events, &prices, today).costs["codex"].monthly_usd;
        assert!((usd(&[event(pricing::ServiceTier::Standard)]) - 1.0).abs() < 1e-9);
        assert!((usd(&[event(pricing::ServiceTier::Priority)]) - 2.5).abs() < 1e-9);
    }

    #[cfg(unix)]
    #[test]
    fn a_root_that_is_there_and_cannot_be_read_is_unreadable() {
        use std::os::unix::fs::PermissionsExt;
        /// Unlocks and removes the tree however the test ends.
        struct Unlock(PathBuf, PathBuf);
        impl Drop for Unlock {
            fn drop(&mut self) {
                let _ = std::fs::set_permissions(&self.1, std::fs::Permissions::from_mode(0o755));
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }
        let base = crate::statefiles::tests::cache_test_dir("unreadable-root");
        let locked = base.join("locked");
        std::fs::create_dir_all(&locked).unwrap();
        let _unlock = Unlock(base.clone(), locked.clone());
        std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o000)).unwrap();
        // Root reads anything, so the check means nothing there.
        if std::fs::read_dir(&locked).is_ok() {
            return;
        }
        let since = NaiveDate::from_ymd_opt(2020, 1, 1).unwrap();
        let roots = Roots {
            claude: vec![locked.clone(), base.join("missing")],
            ..Roots::default()
        };
        assert_eq!(read_checked(&roots, since).gaps, vec![locked.clone()]);
        // Below a readable root counts as much as a root: its files are
        // skipped the same way.
        let nested = Roots {
            codex: vec![base.clone()],
            ..Roots::default()
        };
        assert_eq!(read_checked(&nested, since).gaps, vec![locked.clone()]);
    }

    /// Two machines on different builds have to produce the same day
    /// fingerprint, or the double-counting check goes quietly dead. A literal
    /// pins that: refactoring the length-prefixing would otherwise pass every
    /// other test while breaking mixed-version fleets.
    #[test]
    fn the_dedup_key_is_a_fixed_value_not_whatever_this_build_hashes_to() {
        assert_eq!(dedup_key("msg_01ABC", "req_99"), 5_941_904_215_720_101_304);
        assert_eq!(digest_u64(&[b"", b""]), 3_983_162_290_893_594_069);
        assert_ne!(
            dedup_key("ab", "c"),
            dedup_key("a", "bc"),
            "length prefixing must keep the parts distinct"
        );
    }

    fn day(y: i32, m: u32, d: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, d).expect("valid date")
    }

    fn event(provider: &'static str, model: &str, date: NaiveDate, out: u64) -> UsageEvent {
        UsageEvent {
            provider,
            model: model.into(),
            date,
            at: Local
                .from_local_datetime(&date.and_hms_opt(12, 0, 0).expect("noon"))
                .single()
                .expect("unambiguous")
                .with_timezone(&Utc),
            tokens: TokenCounts {
                output: out,
                ..Default::default()
            },
            key: None,
            attribution: Default::default(),
            openbot: false,
            one_request: false,
            service_tier: Default::default(),
            session: None,
            starts_session: false,
            login: None,
            source: crate::cost::Source::Cli,
        }
    }

    fn payload_with_window(provider: &str, resets_at: &str, minutes: u32) -> ProviderPayload {
        ProviderPayload {
            stale_reason: None,
            reported_cost: None,
            provider: provider.into(),
            version: None,
            source: None,
            usage: Some(crate::UsageSnapshot {
                primary: Some(crate::UsageWindow {
                    used_percent: Some(10),
                    reset_description: None,
                    resets_at: Some(resets_at.into()),
                    window_minutes: Some(minutes),
                    burn: None,
                    opened_at: None,
                }),
                secondary: None,
                tertiary: None,
                updated_at: None,
                login_method: None,
                extra_rate_windows: Vec::new(),
                banked_resets: None,
            }),
            credits: None,
            error: None,
            stale: false,
            credential: Default::default(),
        }
    }

    #[test]
    fn history_is_zero_filled_across_the_whole_window() {
        let prices = pricing::PriceTable::vendored();
        let events = vec![
            event("claude", "claude-opus-5", day(2026, 8, 18), 1000),
            event("claude", "claude-opus-5", day(2026, 8, 24), 2000),
        ];
        let report = build_report(&events, &prices, day(2026, 8, 24));
        let claude = report.costs.get("claude").expect("claude");

        assert_eq!(claude.weekly_history.len(), WEEKLY_HISTORY_DAYS);
        assert_eq!(claude.weekly_history[0].date, "2026-08-18");
        assert_eq!(claude.weekly_history[6].date, "2026-08-24");
        assert_eq!(claude.weekly_history[1].usd, 0.0);
        assert_eq!(claude.weekly_history[1].tokens, 0);
        assert_eq!(claude.today_tokens, 2000);
    }

    #[test]
    fn a_day_carries_the_models_that_spent_it() {
        let prices = pricing::PriceTable::vendored();
        let events = vec![
            event("claude", "claude-opus-5", day(2026, 8, 24), 2000),
            event("claude", "claude-haiku-4-5", day(2026, 8, 24), 500),
            event("claude", "claude-opus-5", day(2026, 8, 23), 100),
        ];
        let report = build_report(&events, &prices, day(2026, 8, 24));
        let claude = report.costs.get("claude").expect("claude");

        let today = claude.weekly_history.last().expect("today");
        assert_eq!(
            today
                .by_model
                .iter()
                .map(|m| (m.model.as_str(), m.tokens))
                .collect::<Vec<_>>(),
            vec![("claude-opus-5", 2000), ("claude-haiku-4-5", 500)]
        );
        assert_eq!(
            today.by_model.iter().map(|m| m.tokens).sum::<u64>(),
            today.tokens
        );
        // Each day splits itself, not the week: yesterday ran one model, and an
        // idle day has nothing to name.
        let yesterday = &claude.weekly_history[WEEKLY_HISTORY_DAYS - 2];
        assert_eq!(yesterday.by_model.len(), 1);
        assert!(claude.weekly_history[0].by_model.is_empty());
    }

    #[test]
    fn today_month_and_week_come_from_one_read() {
        let prices = pricing::PriceTable::vendored();
        let events = vec![
            // Previous month: inside the rolling week, outside the month.
            event("claude", "claude-opus-5", day(2026, 7, 31), 100),
            event("claude", "claude-opus-5", day(2026, 8, 1), 200),
            event("claude", "claude-opus-5", day(2026, 8, 3), 400),
        ];
        let report = build_report(&events, &prices, day(2026, 8, 3));
        let claude = report.costs.get("claude").expect("claude");

        assert_eq!(claude.today_tokens, 400);
        assert_eq!(claude.monthly_tokens, 600);
        assert_eq!(
            claude.weekly_history.iter().map(|d| d.tokens).sum::<u64>(),
            700
        );
        assert!(claude.weekly_usd > claude.monthly_usd);
    }

    #[test]
    fn antigravity_keeps_missing_prices_across_the_daily_fold() {
        let today = day(2026, 12, 1);
        let yesterday = day(2026, 11, 30);
        let mut events = vec![event("antigravity", "a", today, 10)];
        let price: pricing::ModelPrice =
            serde_json::from_str(r#"{"input_cost_per_token":0.01,"output_cost_per_token":0.01}"#)
                .unwrap();
        let prices =
            pricing::PriceTable::from_models(["a", "b", "c", "d"].map(|name| (name, price)));
        for (name, tokens) in [("a", 500), ("b", 400), ("c", 300), ("d", 200)] {
            events.push(event("antigravity", name, yesterday, tokens));
        }
        let report = build_report(&events, &prices, today);
        let priced = &report.costs["antigravity"];
        assert!(
            serde_json::to_value(priced)
                .unwrap()
                .get("has_unpriced")
                .is_none()
        );
        events.push(event("antigravity", "missing", yesterday, 100));
        let report = build_report(&events, &prices, today);
        let cost = &report.costs["antigravity"];
        let other = cost
            .weekly_history
            .iter()
            .find(|d| d.date == "2026-11-30")
            .unwrap()
            .by_model
            .iter()
            .find(|m| m.model == "other")
            .unwrap();
        assert_eq!(other.tokens, 300);
        assert!(other.usd > 0.0);
        let saved = serde_json::to_value(cost).unwrap();
        assert_eq!(saved["has_unpriced"], true);
        assert!(
            serde_json::from_value::<CostInfo>(saved)
                .unwrap()
                .has_unpriced
        );
        let later = build_report(&events, &prices, day(2026, 12, 8));
        assert!(!later.costs["antigravity"].has_unpriced);
    }

    #[test]
    fn an_unpriced_model_is_reported_rather_than_billed_at_zero() {
        let prices = pricing::PriceTable::vendored();
        let events = vec![event(
            "claude",
            "claude-from-the-future-9",
            day(2026, 8, 24),
            5,
        )];
        let report = build_report(&events, &prices, day(2026, 8, 24));

        assert_eq!(
            report.unpriced,
            vec!["claude-from-the-future-9".to_string()]
        );
        // The tokens are still counted; only the money is unknown.
        assert_eq!(report.costs["claude"].today_tokens, 5);
        assert_eq!(report.costs["claude"].today_usd, 0.0);
    }

    #[test]
    fn providers_are_kept_apart() {
        let prices = pricing::PriceTable::vendored();
        let events = vec![
            event("claude", "claude-opus-5", day(2026, 8, 24), 100),
            event("codex", "gpt-5.5", day(2026, 8, 24), 100),
            event("glm", "glm-4.6", day(2026, 8, 24), 100),
        ];
        let report = build_report(&events, &prices, day(2026, 8, 24));
        assert_eq!(report.costs.len(), 3);
        assert!(report.costs.contains_key("glm"));
    }

    #[test]
    fn models_are_ranked_by_spend() {
        let prices = pricing::PriceTable::vendored();
        let events = vec![
            event(
                "claude",
                "claude-haiku-4-5-20251001",
                day(2026, 8, 24),
                1000,
            ),
            event("claude", "claude-opus-5", day(2026, 8, 24), 1000),
        ];
        let report = build_report(&events, &prices, day(2026, 8, 24));
        let models = &report.costs["claude"].today_models;
        assert_eq!(models[0].model, "claude-opus-5");
        assert!(models[0].usd > models[1].usd);
    }

    #[test]
    fn the_session_figure_uses_the_providers_own_window() {
        let now = Utc::now();
        let prices = pricing::PriceTable::vendored();
        let today = now.with_timezone(&Local).date_naive();

        // Two calls an hour apart, one of them before the window opened.
        let mut inside = event("claude", "claude-opus-5", today, 1_000_000);
        inside.at = now - ChronoDuration::minutes(30);
        let mut outside = event("claude", "claude-opus-5", today, 1_000_000);
        outside.at = now - ChronoDuration::hours(6);

        let mut report = build_report(&[inside, outside], &prices, today);
        let resets_at = (now + ChronoDuration::hours(2)).to_rfc3339();
        anchor_burn_rates(
            &mut report,
            &[payload_with_window("claude", &resets_at, 300)],
        );

        let claude = &report.costs["claude"];
        // The call from six hours ago is outside a five-hour window.
        let one_call = prices
            .get("claude-opus-5")
            .expect("priced")
            .cost(&TokenCounts {
                output: 1_000_000,
                ..Default::default()
            });
        assert!((claude.session_usd - one_call).abs() < 1e-9);

        let burn = claude.burn_rate.as_ref().expect("burn rate");
        // Three hours elapsed of a five-hour window, two remaining.
        assert!((118..=121).contains(&burn.remaining_minutes));
        assert!(burn.cost_per_hour > 0.0);
        assert!(burn.projected_cost > claude.session_usd);
    }

    #[test]
    fn a_window_longer_than_the_retained_history_gets_no_burn_rate() {
        let now = Utc::now();
        let prices = pricing::PriceTable::vendored();
        let today = now.with_timezone(&Local).date_naive();
        let mut report = build_report(
            &[event("claude", "claude-opus-5", today, 100)],
            &prices,
            today,
        );
        // 30 days: only the last seven are retained, so any figure would be
        // measured from a fraction of the window.
        let resets_at = (now + ChronoDuration::hours(1)).to_rfc3339();
        anchor_burn_rates(
            &mut report,
            &[payload_with_window("claude", &resets_at, 30 * 24 * 60)],
        );
        assert!(report.costs["claude"].burn_rate.is_none());
        assert_eq!(report.costs["claude"].session_usd, 0.0);
    }

    #[test]
    fn an_already_reset_window_gets_no_burn_rate() {
        let now = Utc::now();
        let prices = pricing::PriceTable::vendored();
        let today = now.with_timezone(&Local).date_naive();
        let mut report = build_report(
            &[event("claude", "claude-opus-5", today, 100)],
            &prices,
            today,
        );
        // Reset an hour ago: that session is over.
        let resets_at = (now - ChronoDuration::hours(1)).to_rfc3339();
        anchor_burn_rates(
            &mut report,
            &[payload_with_window("claude", &resets_at, 300)],
        );
        assert!(report.costs["claude"].burn_rate.is_none());
        assert_eq!(report.costs["claude"].session_usd, 0.0);
    }

    #[test]
    fn a_stale_payload_gets_no_burn_rate() {
        let now = Utc::now();
        let prices = pricing::PriceTable::vendored();
        let today = now.with_timezone(&Local).date_naive();
        let mut report = build_report(
            &[event("claude", "claude-opus-5", today, 100)],
            &prices,
            today,
        );
        let resets_at = (now + ChronoDuration::hours(2)).to_rfc3339();
        let mut payload = payload_with_window("claude", &resets_at, 300);
        payload.stale = true;
        anchor_burn_rates(&mut report, &[payload]);
        assert!(report.costs["claude"].burn_rate.is_none());
    }

    /// Session cost follows the plan in use. With a payload per credential,
    /// whichever was read last used to write the provider's one figure.
    #[test]
    fn an_inactive_credential_never_measures_the_session() {
        let now = Utc::now();
        let prices = pricing::PriceTable::vendored();
        let today = now.with_timezone(&Local).date_naive();
        let mut report = build_report(
            &[event("claude", "claude-opus-5", today, 100)],
            &prices,
            today,
        );
        let mut inactive = payload_with_window(
            "claude",
            &(now + ChronoDuration::hours(2)).to_rfc3339(),
            300,
        );
        inactive.credential.active = Some(false);
        anchor_burn_rates(&mut report, &[inactive]);
        assert!(report.costs["claude"].burn_rate.is_none());
    }

    #[test]
    fn a_provider_that_reports_no_window_keeps_no_burn_rate() {
        let prices = pricing::PriceTable::vendored();
        let today = Utc::now().with_timezone(&Local).date_naive();
        let mut report = build_report(
            &[event("claude", "claude-opus-5", today, 100)],
            &prices,
            today,
        );
        let mut payload = payload_with_window("claude", "not-a-timestamp", 300);
        anchor_burn_rates(&mut report, std::slice::from_ref(&payload));
        assert!(report.costs["claude"].burn_rate.is_none());

        payload.usage = None;
        anchor_burn_rates(&mut report, &[payload]);
        assert!(report.costs["claude"].burn_rate.is_none());
    }

    /// Checks the readers against ccusage on this machine's real transcripts,
    /// over a window wide enough to include Codex history. Ignored by default:
    /// it needs both a populated home directory and a ccusage runner.
    ///
    /// `cargo test -p tokengauge-core -- --ignored --nocapture agrees_with_ccusage`
    #[test]
    #[ignore = "reads the developer's own transcripts and shells out to ccusage"]
    fn agrees_with_ccusage_on_real_transcripts() {
        let since = day(2026, 1, 1);
        let events = read_events_from(&Roots::discover(), since);
        assert!(!events.is_empty(), "no transcripts to check against");

        let mut ours: HashMap<&str, u64> = HashMap::new();
        for event in &events {
            *ours.entry(event.provider).or_default() += event.tokens.total();
        }

        for (agent, provider) in [("claude", "claude"), ("codex", "codex")] {
            let output = std::process::Command::new("bunx")
                .args([
                    "ccusage",
                    agent,
                    "daily",
                    "--since",
                    "20260101",
                    "--offline",
                    "--json",
                ])
                .output()
                .expect("run ccusage");
            let parsed: serde_json::Value =
                serde_json::from_slice(&output.stdout).expect("ccusage json");
            let theirs = parsed["totals"]["totalTokens"].as_u64().unwrap_or(0);
            let mine = ours.get(provider).copied().unwrap_or(0);
            let drift = (mine as f64 - theirs as f64).abs() / theirs.max(1) as f64;
            println!(
                "{provider}: native {mine} vs ccusage {theirs} ({:.3}%)",
                drift * 100.0
            );
            assert!(drift < 0.01, "{provider} drifted {:.3}%", drift * 100.0);
        }
    }

    #[test]
    fn the_window_covers_the_month_and_the_rolling_week() {
        // Early in a month the week reaches back further than the 1st.
        assert_eq!(window_start(day(2026, 8, 3)), day(2026, 7, 28));
        // Late in a month the month reaches back further than the week.
        assert_eq!(window_start(day(2026, 8, 24)), day(2026, 8, 1));
    }
}
