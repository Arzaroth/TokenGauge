//! Asking every enabled provider at once, and what to do when one does not
//! answer.
//!
//! Each provider is fetched on its own thread behind [`run_with_timeout`],
//! because a hung TLS handshake in one must not hold the bar for the rest, and
//! a panic in one fetcher must not take the process with it.
//!
//! A provider that fails does not go blank. [`apply_stale_fallback`] serves its
//! last good payload with `stale` set, so the bar shows numbers it can say are
//! old rather than an em dash that says nothing. The error rides alongside, so
//! the tooltip can explain the staleness.

use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

use anyhow::Result;
use chrono::Local;
use serde::{Deserialize, Serialize};

use crate::*;
use anyhow::{Context, anyhow};
use std::io::Read;
use std::path::PathBuf;
use std::process::{Child, Command, ExitStatus, Output};
use std::thread;

/// A blocking HTTP client with the per-request timeout wired to the config's
/// `timeout_secs` (the subprocess-kill timeout is gone with codexbar).
pub(crate) fn http_client(timeout: Duration) -> Result<reqwest::blocking::Client> {
    reqwest::blocking::Client::builder()
        .timeout(timeout)
        .build()
        .context("failed to build HTTP client")
}

/// Error from fetching a single provider.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProviderFetchError {
    pub provider: String,
    /// Short, cleaned-up error message for display
    pub message: String,
    /// Full raw error message for debugging
    pub raw: String,
    /// The stored credential whose fetch failed, when the failure is
    /// attributed to one. See [`CredentialInfo::name`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub credential: Option<String>,
    /// True when the fetch that failed was the live login's.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub active: bool,
    /// The account the failed fetch was for, as [`CredentialInfo::account_digest`].
    #[serde(default, skip_serializing)]
    pub account_digest: Option<String>,
    /// When a provider that answered 429 said to ask again.
    #[serde(default, skip_serializing)]
    pub retry_at: Option<chrono::DateTime<chrono::Utc>>,
}

impl std::fmt::Display for ProviderFetchError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let label = crate::provider_label(&self.provider);
        let first = self.message.split([' ', ':']).next().unwrap_or_default();
        if first.eq_ignore_ascii_case(label) || first.eq_ignore_ascii_case(&self.provider) {
            f.write_str(&self.message)
        } else {
            write!(f, "{label}: {}", self.message)
        }
    }
}

impl ProviderFetchError {
    /// Create a new error with both cleaned and raw messages.
    pub fn new(provider: String, raw_message: &str) -> Self {
        Self {
            provider,
            message: clean_error_message(raw_message),
            raw: raw_message.to_string(),
            credential: None,
            active: false,
            account_digest: None,
            retry_at: None,
        }
    }

    /// `raw` as the message, with what `error` says about asking again.
    pub(crate) fn from_error(provider: &str, raw: &str, error: &anyhow::Error) -> Self {
        Self {
            retry_at: error
                .downcast_ref::<crate::provider::RateLimited>()
                .and_then(|limited| limited.retry_at),
            ..Self::new(provider.to_owned(), raw)
        }
    }

    fn is_rate_limit(&self) -> bool {
        self.raw.contains("rate-limited")
    }

    fn is_no_plan(&self) -> bool {
        self.raw.contains(" has no plan - ")
    }
}

/// How long a provider's last figures stay current while it answers 429.
const RATE_LIMIT_GRACE_MINUTES: i64 = 30;

fn within_rate_limit_grace(payload: &ProviderPayload) -> bool {
    payload
        .usage
        .as_ref()
        .and_then(|usage| usage.updated_at.as_deref())
        .and_then(|iso| chrono::DateTime::parse_from_rfc3339(iso).ok())
        .is_some_and(|at| {
            chrono::Utc::now().signed_duration_since(at)
                < chrono::Duration::minutes(RATE_LIMIT_GRACE_MINUTES)
        })
}

/// Shorten a fetch error for display. The native fetchers already produce
/// concise, purpose-written messages, so this only guards against runaway
/// length (e.g. a raw provider error body) and normalizes timeouts.
fn clean_error_message(raw: &str) -> String {
    // reqwest phrases its own timeout "operation timed out". Matching a bare
    // "timeout" rewrote any provider error body that merely mentioned the word -
    // including one telling the user to raise their own timeout setting, which
    // then read as the request having timed out.
    if raw.contains("timed out") {
        return "Request timed out".to_string();
    }
    // Char-boundary-safe truncation: `raw` may be an HTTP body with multi-byte
    // characters, so a byte slice at 57 could split a codepoint and panic.
    if raw.chars().count() <= 60 {
        return raw.to_string();
    }
    let mut s: String = raw.chars().take(57).collect();
    s.push_str("...");
    s
}

/// Result of fetching all providers.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FetchResult {
    pub payloads: Vec<ProviderPayload>,
    pub errors: Vec<ProviderFetchError>,
    #[serde(default)]
    pub costs: HashMap<String, CostInfo>,
    pub sync: sync::SyncStatus,
    /// The credential store as it was before the fetch read it. What the
    /// snapshot records, so a change made mid-fetch still reads as a change.
    #[serde(default)]
    pub store: StoreSeen,
}

/// Run a subprocess with a hard timeout. On timeout, kills the child so it
/// does not leak. Captures stdout/stderr in background threads to avoid
/// deadlocking on full pipes.
pub(crate) fn run_with_timeout(mut command: Command, timeout: Duration) -> Result<Output> {
    let mut child = command
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .context("failed to spawn subprocess")?;

    let mut stdout_pipe = child.stdout.take();
    let mut stderr_pipe = child.stderr.take();
    let stdout_handle = thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(ref mut s) = stdout_pipe {
            let _ = s.read_to_end(&mut buf);
        }
        buf
    });
    let stderr_handle = thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(ref mut s) = stderr_pipe {
            let _ = s.read_to_end(&mut buf);
        }
        buf
    });

    let status = wait_with_timeout(&mut child, timeout)?;
    Ok(Output {
        status,
        stdout: stdout_handle.join().unwrap_or_default(),
        stderr: stderr_handle.join().unwrap_or_default(),
    })
}

/// Wait for a child to exit, killing it at the timeout.
pub(crate) fn wait_with_timeout(child: &mut Child, timeout: Duration) -> Result<ExitStatus> {
    let deadline = Instant::now() + timeout;
    loop {
        if let Some(status) = child.try_wait().context("subprocess wait failed")? {
            return Ok(status);
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            return Err(anyhow!("timeout after {:?}", timeout));
        }
        thread::sleep(Duration::from_millis(50));
    }
}

/// Fetch all enabled providers in parallel.
pub fn fetch_all_providers(config: &TokenGaugeConfig) -> FetchResult {
    let enabled = config.providers.enabled_providers();
    let timeout = Duration::from_secs(config.timeout_secs);
    let store = StoreSeen::now(config);

    if enabled.is_empty() {
        return FetchResult {
            payloads: Vec::new(),
            errors: Vec::new(),
            costs: HashMap::new(),
            sync: sync::SyncStatus::default(),
            store,
        };
    }

    let ccusage_enabled = config.ccusage_enabled;
    // The previous snapshot answers twice: an inactive credential asked
    // recently is carried from it, and a provider that fails is served from it.
    let previous: std::sync::Arc<Vec<ProviderPayload>> = std::sync::Arc::new(
        read_cache_full(&config.cache_file)
            .map(|cached| cached.payloads().to_vec())
            .unwrap_or_default(),
    );

    // Spawn threads for each provider. Each thread self-delays by its index
    // times `stagger_ms` so provider fetches are spread out (rate-limit relief)
    // without blocking the main spawn loop or the cost scan.
    let stagger = Duration::from_millis(config.stagger_ms);
    let shared = std::sync::Arc::new(config.clone());
    let handles: Vec<_> = enabled
        .iter()
        .copied()
        .enumerate()
        .map(|(i, provider)| {
            let (config, previous) = (shared.clone(), previous.clone());
            thread::spawn(move || {
                if !stagger.is_zero() && i > 0 {
                    thread::sleep(stagger.saturating_mul(i as u32));
                }
                let live = || fetch_with_cache(provider, timeout, Some(&config.cache_file));
                match crate::providers::store_reader(provider) {
                    Some(reader) => crate::credentials::fetch_provider(
                        provider, reader, &config, &previous, live,
                    ),
                    None => settle(provider, live()),
                }
            })
        })
        .collect();

    let mut report = if ccusage_enabled {
        std::panic::catch_unwind(|| fetch_costs(config, &enabled)).unwrap_or_default()
    } else {
        NativeCostReport::default()
    };

    let mut payloads = Vec::new();
    let mut errors = Vec::new();
    for handle in handles {
        match handle.join() {
            Ok((provider_payloads, provider_errors)) => {
                payloads.extend(provider_payloads);
                errors.extend(provider_errors);
            }
            Err(_) => {
                // Thread panicked - shouldn't happen normally
                errors.push(ProviderFetchError::new(
                    "unknown".to_string(),
                    "thread panicked",
                ));
            }
        }
    }

    // Serve last-good cached data for providers that failed this round, so a
    // transient 429 / network blip surfaces as `stale` instead of a blank bar.
    if !errors.is_empty() {
        apply_stale_fallback(&mut payloads, &mut errors, &previous);
    }

    let local_disabled = !ccusage_enabled || matches!(config.cost_source, CostSource::Ccusage);
    if (report.local_incomplete || local_disabled)
        && let Some(local) = payloads
            .iter_mut()
            .find(|p| p.provider.eq_ignore_ascii_case("local"))
    {
        local.stale = true;
        local.stale_reason = Some(
            if local_disabled {
                crate::i18n::tr("Enable cost tracking with Auto or Native for Local usage")
            } else {
                crate::i18n::tr("Some local transcripts could not be read")
            }
            .into(),
        );
    }
    // Only now are the provider windows known, and the session figures are
    // measured against the real one rather than an inferred block.
    cost::anchor_burn_rates(&mut report, &payloads);
    fold_reported_costs(&mut report, &payloads);
    FetchResult {
        payloads,
        errors,
        costs: report.costs,
        sync: report.sync,
        store,
    }
}

/// One provider's fetch split into what answered and what failed. A payload
/// carrying an error is a failure, whichever way it arrived.
pub(crate) fn settle(
    provider: &str,
    result: Result<Vec<ProviderPayload>>,
) -> (Vec<ProviderPayload>, Vec<ProviderFetchError>) {
    match result {
        Ok(fetched) => {
            let (failed, answered): (Vec<_>, Vec<_>) =
                fetched.into_iter().partition(ProviderPayload::has_error);
            let errors = failed
                .into_iter()
                .map(|payload| {
                    let msg = payload
                        .error
                        .and_then(|e| e.message)
                        .unwrap_or_else(|| "Unknown error".to_string());
                    ProviderFetchError::new(provider.to_string(), &msg)
                })
                .collect();
            (answered, errors)
        }
        // {:#} prints the full anyhow cause chain ("ctx: cause1: cause2");
        // {} alone drops everything after the topmost context wrap.
        Err(e) => (
            Vec::new(),
            vec![ProviderFetchError::from_error(
                provider,
                &format!("{e:#}"),
                &e,
            )],
        ),
    }
}

/// Fold in the spend a provider reported about itself.
///
/// The third cost source, and the narrowest: it fills a gap, it never
/// overrides a read. A provider a transcript reader covers keeps the reader's
/// answer, because that is the one producing the per-call events fleet sync
/// buckets and history is drawn from - a monthly total with no events behind
/// it can do neither.
///
/// It does outrank ccusage for its own provider, which is the one precedence
/// worth stating: ccusage estimates from transcripts it can find, and a figure
/// from the vendor doing the billing is better than an estimate rather than
/// merely different from one. `fetch_costs` has already filled the gaps it
/// could by the time this runs, so overwriting here is overwriting ccusage
/// specifically.
fn fold_reported_costs(report: &mut NativeCostReport, payloads: &[ProviderPayload]) {
    for payload in payloads {
        let Some(reported) = payload.reported_cost else {
            continue;
        };
        let key = payload.provider.to_lowercase();
        // A reader's answer stands, and whether one exists is already declared
        // rather than inferred: `ProviderMeta.natively_read` is exactly "a
        // transcript reader produces per-call events for this". Testing the
        // cost map instead would not work here - `fetch_costs` has already
        // filled its gaps from ccusage by now, so a present entry says nothing
        // about which source put it there.
        if crate::providers::natively_read().contains(&key.as_str()) {
            continue;
        }
        // Merged rather than inserted: a provider that reported one period and
        // not another must not blank the others.
        reported.apply_to(report.costs.entry(key).or_default());
    }
}

/// Replace each failed fetch's error with its previous good payload (marked
/// stale) when the cache still holds one. A failure with no cached fallback
/// keeps its error.
///
/// Per credential, not per provider: an inactive credential that failed is
/// served from its own last payload even while the live login answered, and
/// never from another credential's.
pub(crate) fn apply_stale_fallback(
    payloads: &mut Vec<ProviderPayload>,
    errors: &mut Vec<ProviderFetchError>,
    previous: &[ProviderPayload],
) {
    errors.retain(|err| {
        // An error with no credential stands for the live login, or for a
        // provider that has no store: whatever was not a stored credential's.
        let same_slot = |p: &ProviderPayload| {
            p.provider.eq_ignore_ascii_case(&err.provider)
                && match &err.credential {
                    Some(name) => p.credential.name.as_deref() == Some(name.as_str()),
                    None => p.credential.active != Some(false),
                }
        };
        // A provider can return several payloads; if one succeeded and another
        // errored, a per-slot stale clone would duplicate the live row - and a
        // second error for the same slot would clone it again. Skip once the
        // slot already has any payload (live or an earlier stale restore).
        if payloads.iter().any(same_slot) {
            return false;
        }
        // The last figures were the plan's that lapsed, not the account's now.
        if err.is_no_plan() {
            return true;
        }
        let answered = |p: &ProviderPayload| {
            p.credential.name.as_ref().is_some_and(|name| {
                payloads.iter().any(|q| {
                    q.provider.eq_ignore_ascii_case(&p.provider)
                        && q.credential.name.as_ref() == Some(name)
                })
            })
        };
        // Restore every cached payload for the slot, not just the first, so a
        // full outage doesn't drop all but one row - except a credential this
        // round already answered for, which a switch can leave in the live
        // slot of the previous snapshot.
        // Another account's figures are not this one's last figures: a key
        // changed for one that fails stands with its error.
        let same_account =
            |p: &ProviderPayload| match (&p.credential.account_digest, &err.account_digest) {
                (Some(was), Some(is)) => was == is,
                _ => true,
            };
        let cached: Vec<ProviderPayload> = previous
            .iter()
            .filter(|p| !p.has_error() && same_slot(p) && !answered(p) && same_account(p))
            .cloned()
            .collect();
        if cached.is_empty() {
            true // no fallback, keep the error
        } else {
            payloads.extend(cached.into_iter().map(|mut payload| {
                // A 429 says only "not now". Figures a few minutes old are
                // still the account's figures, and a window that reset in the
                // meantime is expired at render whatever this says.
                let held = err.is_rate_limit() && within_rate_limit_grace(&payload);
                payload.stale = !held;
                // The error is about to be dropped, and it is the only record
                // of why these figures stopped moving. A cached payload can
                // already carry an older reason; this round's is the true one.
                payload.stale_reason = (!held).then(|| err.message.clone());
                payload.credential.retry_at = err.retry_at;
                if payload.credential.active.is_some() {
                    payload.credential.active = Some(err.active);
                }
                payload
            }));
            false // drop the error, we have last-good data
        }
    });
}

/// Produce cost figures through whichever mechanism `source` selects.
///
/// `Auto` prefers the native readers and falls back to ccusage only when they
/// found no transcripts at all, which is what a machine driving a CLI
/// TokenGauge cannot parse yet looks like. A machine that simply has not used
/// its assistants this month reads as zero spend, not as a missing source, so
/// the fallback keys on events read rather than on dollars.
pub fn fetch_costs(config: &TokenGaugeConfig, enabled: &[&str]) -> NativeCostReport {
    let today = Local::now().date_naive();
    let timeout = Duration::from_secs(config.ccusage_timeout_secs.max(1));
    match config.cost_source {
        CostSource::Ccusage => NativeCostReport {
            costs: fetch_ccusage_costs(timeout),
            sync: sync::SyncStatus {
                enabled: config.sync.enabled,
                error: config.sync.enabled.then(|| {
                    "cost_source = ccusage produces no usage events, so there is nothing to sync"
                        .to_string()
                }),
                ..Default::default()
            },
            ..Default::default()
        },
        CostSource::Native => native_costs(config, today, timeout),
        CostSource::Auto => {
            let mut report = native_costs(config, today, timeout);
            let missing = missing_providers(&report, enabled);
            if missing.is_empty() {
                return report;
            }
            // ccusage reads 22 agent formats; TokenGauge parses two trees. A
            // Kimi or Grok plan driven from its own CLI leaves nothing in
            // either, and dropping the cost row it had yesterday would be a
            // regression dressed up as an optimisation. Only the providers the
            // native read came up empty on are taken from ccusage, so the
            // common Claude/Codex machine never spawns it at all.
            for (provider, cost) in fetch_ccusage_costs(timeout) {
                if missing.contains(&provider) {
                    report.include_fallback(provider, cost);
                }
            }
            report
        }
    }
}

/// The native read, with the fleet folded in when sync is on.
///
/// Peer buckets arrive as synthetic events, so `build_report` sees one kind of
/// input and needs to know nothing about any of this.
///
/// `sync::refresh` runs either way, because the durable store it maintains is
/// what history is read from and is the only record of a day once a CLI rotates
/// its transcript away. Sync gates the cycle, not the store.
fn native_costs(
    config: &TokenGaugeConfig,
    today: chrono::NaiveDate,
    timeout: Duration,
) -> NativeCostReport {
    // Once, before the first fetch leaves the store holding a fortnight: read
    // back as far as the store can hold, so the first history chart is worth
    // opening instead of a week of bars on an empty year.
    if crate::statefiles::backfill_due(
        &config.cache_file,
        chrono::Utc::now(),
        &config.providers.enabled_providers(),
    ) {
        sync::backfill(config, today);
    }

    let mut read =
        cost::read_window(today, config.credentials.store_root()).with_local(&config.providers);
    let (store, status) = merge_usage(config, &mut read);
    let (mut report, prices) =
        cost::rate_with_prices(&read.events, &config.cache_file, timeout, today);
    // Only a fleet gets a per-device split: the presence of `by_device` is what
    // tells a reader the figures above cover more than this machine.
    if config.sync.enabled {
        attach_fleet(
            &mut report,
            &store,
            &prices,
            today,
            &sync::local_device_id(config),
            sync::note(&status, config.refresh_secs, now_ms()),
        );
    }
    report.local_incomplete = read.local_incomplete;
    report.ccusage_overlap = read.ccusage_overlap;
    report.sync = status;
    report
}

fn merge_usage(
    config: &TokenGaugeConfig,
    read: &mut cost::TranscriptRead,
) -> (sync::FleetStore, sync::SyncStatus) {
    let outcome =
        sync::refresh_scoped(config, &read.events, read.since, &read.gaps, read.gap_scope);
    outcome.left_out.drop_from(&mut read.events);
    read.events.retain(|event| !event.held_by(&outcome.held));
    read.events.extend(outcome.events);
    (outcome.store, outcome.status)
}

/// Attach the fleet view to a rated report: who spent what this month, and what
/// the panel should say about sync.
///
/// Split from the reading because that is the seam where peer buckets actually
/// reach the panel, and reading needs a home directory while this needs
/// nothing.
pub fn attach_fleet(
    report: &mut NativeCostReport,
    store: &sync::FleetStore,
    prices: &cost::pricing::PriceTable,
    today: chrono::NaiveDate,
    local_id: &str,
    note: Option<panel::SyncNote>,
) {
    let month_start = fmt::month_start(today);
    let offset = *Local::now().offset();
    for (provider, cost) in report.costs.iter_mut() {
        cost.by_device = store.device_totals(
            provider,
            (month_start, today),
            offset,
            prices,
            local_id,
            None,
        );
        // On a lone machine the split restates the row it hangs off, so the day
        // and model rows only carry one once there is something to attribute.
        if cost.by_device.len() > 1 {
            for day in cost.weekly_history.iter_mut() {
                let Ok(date) = day.date.parse::<chrono::NaiveDate>() else {
                    continue;
                };
                day.by_device =
                    store.device_totals(provider, (date, date), offset, prices, local_id, None);
            }
            for model in cost.monthly_models.iter_mut() {
                let want = model.model.clone();
                model.by_device = store.device_totals(
                    provider,
                    (month_start, today),
                    offset,
                    prices,
                    local_id,
                    Some(&want),
                );
            }
        }
        cost.sync_note = note.clone();
    }
}

/// Enabled providers the native readers produced nothing for.
///
/// Keyed on events rather than on dollars: a provider that is enabled and
/// simply unused this month has a real answer, and it is zero.
fn missing_providers(report: &NativeCostReport, enabled: &[&str]) -> HashSet<String> {
    enabled
        .iter()
        .map(|p| p.to_lowercase())
        .filter(|p| {
            p != "local"
                && !report.ccusage_overlap.contains(p.as_str())
                && (!report.costs.contains_key(p) || (p == "codex" && report.codex_background_only))
        })
        .collect()
}

/// What `--doctor` needs to say about where cost figures come from, and
/// whether the native readers agree with ccusage.
#[derive(Debug, Default)]
pub struct CostDiagnostics {
    pub source: CostSource,
    pub events: usize,
    pub elapsed: Duration,
    pub roots: Vec<PathBuf>,
    pub prices: usize,
    /// Which of the four fallbacks the price table came from. A cold or
    /// offline machine rates everything against the compiled-in copy, which
    /// is correct and completely invisible from the cost row.
    pub price_source: cost::pricing::PriceSource,
    pub unpriced: Vec<String>,
    /// Month-to-date tokens and spend per provider, from each source. The
    /// token counts are the parser check: they come from the transcripts and
    /// must agree. Cost can differ legitimately if the two rate against
    /// different price data.
    pub native: HashMap<String, (u64, f64)>,
    pub openbot_tokens: u64,
    pub openbot_complete: Option<bool>,
    pub ccusage_overlap: HashSet<&'static str>,
    pub ccusage: Option<HashMap<String, (u64, f64)>>,
}

impl CostDiagnostics {
    /// Largest month-to-date token disagreement between the two sources, as a
    /// fraction. `None` when there is nothing to compare.
    ///
    /// A provider that one side reports and the other does not is full drift,
    /// not a skip - a Claude reader that breaks after a format change reports
    /// no `claude` key at all, and comparing only the keys it did produce would
    /// call that agreement. Restricted to the trees the readers actually parse:
    /// Kimi or Grok driven from its own CLI is legitimately ccusage-only, and
    /// the `auto` fallback exists precisely to cover it.
    pub fn worst_token_drift(&self) -> Option<(String, f64)> {
        let ccusage = self.ccusage.as_ref()?;
        let mut worst: Option<(String, f64)> = None;
        let mut consider = |provider: &String, drift: f64| {
            if worst.as_ref().is_none_or(|(_, w)| drift > *w) {
                worst = Some((provider.clone(), drift));
            }
        };

        let providers: std::collections::BTreeSet<&String> =
            self.native.keys().chain(ccusage.keys()).collect();
        for provider in providers {
            if provider == "local" || self.ccusage_overlap.contains(provider.as_str()) {
                continue;
            }
            let mine = self.native.get(provider).map(|(tokens, _)| {
                if provider == "codex" {
                    tokens.saturating_sub(self.openbot_tokens)
                } else {
                    *tokens
                }
            });
            let theirs = ccusage.get(provider).map(|(t, _)| *t);
            match (mine, theirs) {
                (Some(mine), Some(theirs)) => {
                    let denominator = theirs.max(mine) as f64;
                    if denominator > 0.0 {
                        consider(provider, (mine as f64 - theirs as f64).abs() / denominator);
                    }
                }
                // Present on one side only. Meaningful for the trees we parse,
                // expected for anything the fallback covers.
                (mine, theirs)
                    if natively_read().contains(&provider.as_str())
                        && (mine.unwrap_or(0) > 0 || theirs.unwrap_or(0) > 0) =>
                {
                    consider(provider, 1.0);
                }
                _ => {}
            }
        }
        worst
    }
}

/// Run the native readers, and ccusage alongside them when asked, so the two
/// can be compared. This is what keeps the dependency earning its keep: a
/// transcript format change shows up here as drift rather than as a number
/// that quietly stopped growing.
pub fn diagnose_costs(config: &TokenGaugeConfig, compare: bool) -> CostDiagnostics {
    let cache_file = &config.cache_file;
    let timeout = Duration::from_secs(config.ccusage_timeout_secs.max(1));
    let today = Local::now().date_naive();
    let started = Instant::now();
    let read =
        cost::read_window(today, config.credentials.store_root()).with_local(&config.providers);
    let report = cost::rate(&read.events, cache_file, timeout, today);
    let elapsed = started.elapsed();

    let month_totals = |costs: &HashMap<String, CostInfo>| -> HashMap<String, (u64, f64)> {
        costs
            .iter()
            .map(|(provider, c)| (provider.clone(), (c.monthly_tokens, c.monthly_usd)))
            .collect()
    };

    // No network here: --doctor reports the table the cost path would use, and
    // a download from inside the diagnosis would report a freshness the real
    // fetch did not have.
    let (prices, price_source) = cost::pricing::load_with_source(cache_file, timeout, false);

    CostDiagnostics {
        source: config.cost_source,
        events: report.events,
        elapsed,
        roots: cost::transcript_roots(&config.providers),
        prices: prices.len(),
        price_source,
        native: month_totals(&report.costs),
        openbot_tokens: read.openbot_month_tokens(today),
        openbot_complete: read.openbot_complete,
        ccusage_overlap: read.ccusage_overlap,
        ccusage: (compare && config.providers.enabled_providers() != ["local"])
            .then(|| month_totals(&fetch_ccusage_costs(timeout))),
        unpriced: report.unpriced,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reporting(provider: &str, today: f64, monthly: f64) -> ProviderPayload {
        ProviderPayload {
            stale_reason: None,
            reported_cost: Some(ReportedCost {
                today_usd: Some(today),
                weekly_usd: Some(today * 4.0),
                monthly_usd: Some(monthly),
            }),
            provider: provider.into(),
            version: None,
            source: None,
            usage: None,
            credits: None,
            error: None,
            stale: false,
            credential: Default::default(),
        }
    }

    /// The third cost source, and the narrowest. A provider no reader covers
    /// gets its own figures, because nothing else can answer at all.
    #[test]
    fn a_provider_that_reports_its_own_spend_fills_a_gap_no_reader_can() {
        let mut report = NativeCostReport::default();
        fold_reported_costs(&mut report, &[reporting("OpenRouter", 1.25, 31.5)]);

        let cost = report.costs.get("openrouter").expect("a cost row");
        assert_eq!(cost.today_usd, 1.25);
        assert_eq!(cost.monthly_usd, 31.5);
        assert_eq!(cost.weekly_usd, 5.0);
        assert_eq!(
            cost.today_tokens, 0,
            "the vendor billed money and never said how many tokens for"
        );
    }

    /// It outranks ccusage for its own provider - a figure from whoever did
    /// the billing beats an estimate - and `fetch_costs` has already filled
    /// what gaps it could by the time this runs, so an entry here is ccusage's.
    #[test]
    fn a_reported_figure_outranks_the_ccusage_estimate_it_replaces() {
        let mut report = NativeCostReport::default();
        report.costs.insert("openrouter".into(), zero_cost());
        fold_reported_costs(&mut report, &[reporting("OpenRouter", 4.0, 40.0)]);
        assert_eq!(report.costs["openrouter"].monthly_usd, 40.0);
    }

    /// But it never overrides a transcript reader. That answer is the one
    /// producing the per-call events fleet sync buckets and history is drawn
    /// from, and a monthly total with no events behind it can do neither.
    ///
    /// Whether a reader exists is declared rather than inferred: it is exactly
    /// what `ProviderMeta.natively_read` means.
    #[test]
    fn a_reported_figure_never_overrides_a_provider_a_reader_covers() {
        let read = crate::providers::natively_read();
        let covered = read.first().expect("some provider has a reader");

        let mut report = NativeCostReport::default();
        report.costs.insert((*covered).into(), zero_cost());
        fold_reported_costs(&mut report, &[reporting(covered, 99.0, 999.0)]);

        assert_eq!(
            report.costs[*covered].monthly_usd, 0.0,
            "{covered} has a reader, so the reader's answer had to stand"
        );
    }

    /// A period the provider did not report must not blank whatever else had
    /// answered for it. The old code collapsed every absent period to zero and
    /// inserted the lot, so a response carrying only today's spend replaced a
    /// month's estimate with nothing.
    #[test]
    fn a_period_that_went_unreported_leaves_the_existing_figure_alone() {
        let mut report = NativeCostReport::default();
        report.costs.insert(
            "openrouter".into(),
            CostInfo {
                today_usd: 9.0,
                weekly_usd: 90.0,
                monthly_usd: 900.0,
                ..CostInfo::default()
            },
        );

        let mut only_today = reporting("OpenRouter", 1.25, 0.0);
        only_today.reported_cost = Some(ReportedCost {
            today_usd: Some(1.25),
            weekly_usd: None,
            monthly_usd: None,
        });
        fold_reported_costs(&mut report, &[only_today]);

        let cost = &report.costs["openrouter"];
        assert_eq!(cost.today_usd, 1.25, "the period it did report");
        assert_eq!(
            cost.weekly_usd, 90.0,
            "the week it did not report was blanked"
        );
        assert_eq!(
            cost.monthly_usd, 900.0,
            "the month it did not report was blanked"
        );
    }

    /// A payload with nothing to report changes nothing, which is every
    /// provider but one.
    #[test]
    fn a_payload_with_no_reported_spend_is_left_alone() {
        let mut report = NativeCostReport::default();
        let quiet = ProviderPayload {
            stale_reason: None,
            reported_cost: None,
            provider: "claude".into(),
            version: None,
            source: None,
            usage: None,
            credits: None,
            error: None,
            stale: false,
            credential: Default::default(),
        };
        fold_reported_costs(&mut report, &[quiet]);
        assert!(report.costs.is_empty());
    }

    fn credential(name: Option<&str>, active: bool) -> ProviderPayload {
        let mut payload =
            ProviderPayload::live("claude", "oauth", UsageSnapshot::at(chrono::Utc::now()));
        payload.credential.name = name.map(str::to_string);
        payload.credential.active = Some(active);
        payload
    }

    /// An inactive credential that failed is served from its own last payload
    /// while the live login answered beside it - and never from another's.
    #[test]
    fn a_failed_credential_falls_back_to_its_own_last_payload() {
        let previous = vec![
            credential(Some("work"), true),
            credential(Some("perso"), false),
        ];
        let mut payloads = vec![credential(Some("work"), true)];
        let mut failed = ProviderFetchError::new("claude".into(), "HTTP 502");
        failed.credential = Some("perso".into());
        let mut errors = vec![failed];

        apply_stale_fallback(&mut payloads, &mut errors, &previous);

        assert!(errors.is_empty());
        assert_eq!(payloads.len(), 2);
        let perso = &payloads[1];
        assert_eq!(perso.credential.name.as_deref(), Some("perso"));
        assert!(perso.stale && perso.credential.active == Some(false));
        assert_eq!(perso.stale_reason.as_deref(), Some("HTTP 502"));
    }

    /// After a switch, the previous snapshot's live payload belongs to a
    /// credential this round read as a stored one. Restoring it for a failed
    /// live login would draw that credential twice.
    #[test]
    fn a_failed_live_login_is_not_restored_as_a_credential_already_read() {
        let previous = vec![credential(Some("work"), true)];
        let mut payloads = vec![credential(Some("work"), false)];
        let mut failed = ProviderFetchError::new("claude".into(), "timed out");
        failed.active = true;
        let mut errors = vec![failed];

        apply_stale_fallback(&mut payloads, &mut errors, &previous);

        assert_eq!(payloads.len(), 1, "work drawn twice");
        assert_eq!(
            errors.len(),
            1,
            "the live login's failure has nowhere to go"
        );
    }

    fn claude_fetched_minutes_ago(minutes: i64) -> ProviderPayload {
        let fetched = chrono::Utc::now() - chrono::Duration::minutes(minutes);
        ProviderPayload {
            stale_reason: None,
            reported_cost: None,
            provider: "claude".into(),
            version: None,
            source: None,
            usage: Some(crate::UsageSnapshot {
                primary: None,
                secondary: None,
                tertiary: None,
                updated_at: Some(fetched.to_rfc3339()),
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
    fn a_429_keeps_figures_current_until_the_grace_runs_out() {
        let ladder = crate::provider::check_status(
            reqwest::StatusCode::TOO_MANY_REQUESTS,
            "Claude",
            "log in",
        )
        .unwrap_err()
        .to_string();

        for (minutes, stale) in [(5, false), (RATE_LIMIT_GRACE_MINUTES + 1, true)] {
            let mut payloads = Vec::new();
            let mut errors = vec![ProviderFetchError::new("claude".into(), &ladder)];
            apply_stale_fallback(
                &mut payloads,
                &mut errors,
                &[claude_fetched_minutes_ago(minutes)],
            );
            assert!(errors.is_empty());
            assert_eq!(payloads[0].stale, stale, "{minutes} minutes old");
            assert_eq!(payloads[0].stale_reason.is_some(), stale);
        }
    }

    #[test]
    fn an_account_with_no_plan_keeps_its_error_and_drops_its_old_figures() {
        let mut payloads = Vec::new();
        let mut errors = vec![ProviderFetchError::new(
            "claude".into(),
            &crate::provider::no_plan("Claude").to_string(),
        )];
        apply_stale_fallback(&mut payloads, &mut errors, &[claude_fetched_minutes_ago(1)]);
        assert!(payloads.is_empty());
        assert_eq!(errors.len(), 1);
        assert_eq!(errors[0].message, "Claude has no plan - no usage to report");
    }

    #[test]
    fn a_429_holds_nothing_it_cannot_date() {
        for updated_at in [None, Some("yesterday".to_string())] {
            let mut cached = claude_fetched_minutes_ago(1);
            cached.usage.as_mut().unwrap().updated_at = updated_at;
            let mut payloads = Vec::new();
            let mut errors = vec![ProviderFetchError::new(
                "claude".into(),
                "Claude rate-limited - try again shortly",
            )];
            apply_stale_fallback(&mut payloads, &mut errors, &[cached]);
            assert!(payloads[0].stale);
        }
    }

    #[test]
    fn any_other_error_goes_stale_at_once() {
        let mut payloads = Vec::new();
        let mut errors = vec![ProviderFetchError::new("claude".into(), "HTTP 502")];
        apply_stale_fallback(&mut payloads, &mut errors, &[claude_fetched_minutes_ago(1)]);
        assert!(payloads[0].stale);
    }

    /// ai-usagebar #721: a key swapped for one that fails is not served the
    /// old key's figures; an error with no account still is.
    #[test]
    fn another_accounts_figures_are_not_a_fallback() {
        let mut old_key = claude_fetched_minutes_ago(1);
        old_key.credential.account_digest = Some("old".into());
        let fails = |digest: Option<&str>| {
            let mut payloads = Vec::new();
            let mut error = ProviderFetchError::new("claude".into(), "HTTP 401");
            error.account_digest = digest.map(str::to_string);
            let mut errors = vec![error];
            apply_stale_fallback(&mut payloads, &mut errors, std::slice::from_ref(&old_key));
            (payloads.len(), errors.len())
        };
        assert_eq!(fails(Some("new")), (0, 1));
        assert_eq!(fails(Some("old")), (1, 0));
        assert_eq!(fails(None), (1, 0));
    }

    #[test]
    fn apply_stale_fallback_serves_last_good_and_keeps_uncovered_errors() {
        let good_claude = ProviderPayload {
            stale_reason: None,
            reported_cost: None,
            provider: "claude".into(),
            version: None,
            source: None,
            usage: None,
            credits: None,
            error: None,
            stale: false,
            credential: Default::default(),
        };
        let previous = vec![good_claude];

        let mut payloads: Vec<ProviderPayload> = Vec::new();
        let mut errors = vec![
            ProviderFetchError::new("claude".into(), "429"),
            ProviderFetchError::new("codex".into(), "boom"),
        ];

        apply_stale_fallback(&mut payloads, &mut errors, &previous);

        // claude had a cached good payload -> served stale, error dropped.
        assert_eq!(payloads.len(), 1);
        assert_eq!(payloads[0].provider, "claude");
        assert!(payloads[0].stale);
        // codex had no fallback -> error retained.
        assert_eq!(errors.len(), 1);
        assert_eq!(errors[0].provider, "codex");
    }

    #[test]
    fn apply_stale_fallback_skips_providers_with_a_live_payload() {
        let cached = ProviderPayload {
            stale_reason: None,
            reported_cost: None,
            provider: "claude".into(),
            version: None,
            source: None,
            usage: None,
            credits: None,
            error: None,
            stale: false,
            credential: Default::default(),
        };
        let previous = vec![cached];

        // claude already has a live payload this round plus an error for a
        // sibling sub-payload; a stale clone must not be added (no dup row).
        let mut payloads = vec![ProviderPayload {
            stale_reason: None,
            reported_cost: None,
            provider: "claude".into(),
            version: None,
            source: None,
            usage: None,
            credits: None,
            error: None,
            stale: false,
            credential: Default::default(),
        }];
        let mut errors = vec![
            ProviderFetchError::new("claude".into(), "429"),
            ProviderFetchError::new("claude".into(), "429 again"),
        ];

        apply_stale_fallback(&mut payloads, &mut errors, &previous);

        assert_eq!(payloads.len(), 1, "no duplicate stale row: {payloads:?}");
        assert!(!payloads[0].stale);
        assert!(
            errors.is_empty(),
            "errors covered by live payload: {errors:?}"
        );
    }

    #[test]
    fn apply_stale_fallback_restores_all_cached_payloads_for_a_failed_provider() {
        // Provider with two cached payloads (e.g. two accounts/windows).
        let previous = vec![
            ProviderPayload {
                stale_reason: None,
                reported_cost: None,
                provider: "claude".into(),
                version: None,
                source: Some("oauth".into()),
                usage: None,
                credits: None,
                error: None,
                stale: false,
                credential: Default::default(),
            },
            ProviderPayload {
                stale_reason: None,
                reported_cost: None,
                provider: "claude".into(),
                version: None,
                source: Some("cli".into()),
                usage: None,
                credits: None,
                error: None,
                stale: false,
                credential: Default::default(),
            },
        ];

        // Full outage this round: no live payloads, one error for the provider.
        let mut payloads: Vec<ProviderPayload> = Vec::new();
        let mut errors = vec![ProviderFetchError::new("claude".into(), "timeout")];

        apply_stale_fallback(&mut payloads, &mut errors, &previous);

        assert_eq!(payloads.len(), 2, "both cached rows restored: {payloads:?}");
        assert!(payloads.iter().all(|p| p.stale));
        assert!(errors.is_empty());
    }

    // ------------------------------------------------------------------------
    // Error message cleaning tests
    // ------------------------------------------------------------------------

    /// The shape `{e:#}` actually produces for a reqwest timeout - the whole
    /// anyhow chain, ending in the transport's own words.
    #[test]
    fn a_transport_timeout_is_said_in_one_line() {
        let raw = "Codex usage request failed: error sending request: operation timed out";
        let error = ProviderFetchError::new("codex".to_string(), raw);
        assert_eq!(error.message, "Request timed out");
        assert_eq!(error.raw, raw);
    }

    /// A provider error body that mentions the word is not a timeout. Matching
    /// a bare "timeout" turned advice about raising one into a report that the
    /// request had timed out.
    #[test]
    fn an_error_body_about_timeouts_is_not_rewritten_as_one() {
        let error =
            ProviderFetchError::new("glm".to_string(), "z.ai error: raise your request timeout");
        assert_eq!(error.message, "z.ai error: raise your request timeout");
    }

    #[test]
    fn provider_fetch_error_short_message_unchanged() {
        let error = ProviderFetchError::new("test".to_string(), "Short error");
        assert_eq!(error.message, "Short error");
    }

    #[test]
    fn provider_fetch_error_long_message_truncated() {
        let long_msg = "a".repeat(100);
        let error = ProviderFetchError::new("test".to_string(), &long_msg);
        assert!(error.message.chars().count() <= 60);
        assert!(error.message.ends_with("..."));
    }

    #[test]
    fn provider_fetch_error_multibyte_truncation_does_not_panic() {
        // A long body with a multi-byte char straddling byte 57 must not panic.
        let raw = "é".repeat(100);
        let error = ProviderFetchError::new("claude".to_string(), &raw);
        assert!(error.message.ends_with("..."));
    }

    fn diagnostics(native: &[(&str, u64)], ccusage: &[(&str, u64)]) -> CostDiagnostics {
        CostDiagnostics {
            native: native
                .iter()
                .map(|(p, t)| (p.to_string(), (*t, 0.0)))
                .collect(),
            ccusage: Some(
                ccusage
                    .iter()
                    .map(|(p, t)| (p.to_string(), (*t, 0.0)))
                    .collect(),
            ),
            ..Default::default()
        }
    }

    #[test]
    fn background_usage_stays_out_of_transcript_drift() {
        let mut d = diagnostics(&[("codex", 230)], &[]);
        d.openbot_tokens = 230;
        assert!(d.worst_token_drift().is_none());
        d.native.insert("codex".into(), (330, 1.0));
        assert_eq!(d.worst_token_drift(), Some(("codex".into(), 1.0)));
        d.ccusage
            .as_mut()
            .unwrap()
            .insert("codex".into(), (100, 1.0));
        assert_eq!(d.worst_token_drift(), Some(("codex".into(), 0.0)));
    }

    #[test]
    fn drift_is_measured_where_both_sources_report() {
        let d = diagnostics(
            &[("claude", 100), ("codex", 50)],
            &[("claude", 100), ("codex", 55)],
        );
        let (provider, drift) = d.worst_token_drift().expect("drift");
        assert_eq!(provider, "codex");
        assert!((drift - 5.0 / 55.0).abs() < 1e-9);
    }

    #[test]
    fn a_reader_that_stopped_producing_anything_is_full_drift() {
        // The failure the check exists for: a format change and the Claude
        // reader returns nothing. Comparing only the keys it produced would
        // call that agreement, because there is no `claude` key left to compare.
        let d = diagnostics(&[("codex", 50)], &[("claude", 1_000_000), ("codex", 50)]);
        let (provider, drift) = d.worst_token_drift().expect("drift");
        assert_eq!(provider, "claude");
        assert_eq!(drift, 1.0);
    }

    #[test]
    fn a_provider_only_ccusage_can_see_is_not_drift() {
        // GLM has no reader of its own - it is read only when the plan is
        // driven through Claude Code - so the `auto` fallback is what covers a
        // GLM CLI, and its absence from a native read is not a fault. Kimi and
        // Grok have their own readers now, so for those the same shape *is*
        // drift: it says the reader missed a session ccusage found.
        let d = diagnostics(&[("claude", 100)], &[("claude", 100), ("glm", 900)]);
        let (provider, drift) = d.worst_token_drift().expect("claude is comparable");
        assert_eq!(provider, "claude");
        assert_eq!(drift, 0.0, "glm being ccusage-only must not read as drift");

        // And with nothing comparable at all, there is no verdict to give.
        let empty = diagnostics(&[], &[("glm", 900)]);
        assert!(empty.worst_token_drift().is_none());
    }

    #[test]
    fn local_calls_cannot_be_compared_or_added_twice() {
        let mut comparison = diagnostics(&[("local", 110)], &[("codex", 110)]);
        comparison.ccusage_overlap.insert("codex");
        assert!(comparison.worst_token_drift().is_none());
        let report = NativeCostReport {
            ccusage_overlap: comparison.ccusage_overlap,
            ..Default::default()
        };
        assert!(missing_providers(&report, &["local", "codex"]).is_empty());
    }

    #[test]
    fn peer_background_usage_keeps_the_codex_fallback() {
        let hour = sync::Hour::parse("2026-12-10T12").unwrap();
        let device = sync::DeviceRecord {
            id: "peer".into(),
            ..Default::default()
        };
        let mut publisher = sync::FleetStore::new();
        let event = background_call(hour.utc_date());
        publisher.upsert_local(&device, hour, &[event], 1);
        let contribution = publisher
            .contribution("peer", hour.start(), &["codex".into()], 35)
            .unwrap();
        let mut store = sync::FleetStore::new();
        store.absorb(&contribution);
        let events = store.synthetic_events("local", hour, &[]);
        let today = events[0].date;
        let prices = cost::pricing::PriceTable::vendored();
        let mut report = cost::build_report(&events, &prices, today);
        assert!(missing_providers(&report, &["codex"]).contains("codex"));
        report.include_fallback(
            "codex".into(),
            CostInfo {
                monthly_tokens: 100,
                ..Default::default()
            },
        );
        assert_eq!(report.costs["codex"].monthly_tokens, 107);
    }

    fn background_call(today: chrono::NaiveDate) -> crate::cost::UsageEvent {
        crate::cost::UsageEvent {
            provider: "codex",
            model: "gpt-5".into(),
            date: today,
            at: today.and_hms_opt(12, 0, 0).unwrap().and_utc(),
            tokens: crate::cost::TokenCounts {
                output: 7,
                ..Default::default()
            },
            key: Some(1),
            openbot: true,
            one_request: false,
            service_tier: Default::default(),
            session: Some(format!("openbot:{}", "a".repeat(64))),
            starts_session: true,
            login: None,
            source: crate::cost::Source::Cli,
        }
    }

    #[test]
    fn openbot_gaps_preserve_live_codex_pricing_and_saved_usage() {
        use crate::cost::pricing::{PriceTable, ServiceTier};
        use std::{fs, time::SystemTime};

        let price = serde_json::from_str(
            r#"{"input_cost_per_token":1e-6,"output_cost_per_token":1e-6,"input_cost_per_token_priority":2.5e-6}"#,
        ).unwrap();
        let prices = PriceTable::from_models([("gpt-5", price)]);
        let now = sync::Hour::containing(chrono::Utc::now()).start();
        let today = now.with_timezone(&Local).date_naive();
        for enabled in [true, false] {
            let root = crate::statefiles::tests::cache_test_dir("openbot-rating");
            let mut config = TokenGaugeConfig {
                cache_file: root.join("cache.json"),
                ..Default::default()
            };
            config.sync.enabled = enabled;
            config.sync.dir.path = root.join("fleet");
            if enabled {
                sync::store_key(&config.cache_file, &sync::FleetKey::generate(), false).unwrap();
            }
            let path = root.join("openbot.jsonl");
            let roots = cost::Roots {
                openbot: Some(path.clone()),
                ..Default::default()
            };
            let line = serde_json::json!({
                "session":"a".repeat(64), "id":"b".repeat(64), "at":now,
                "model":"gpt-5", "input":0, "output":7, "read":0, "write":0
            });
            let mut ordinary = background_call(today);
            ordinary.openbot = false;
            ordinary.session = Some("rollout".into());
            ordinary.at = now;
            ordinary.one_request = true;
            ordinary.service_tier = ServiceTier::Priority;
            ordinary.tokens = cost::TokenCounts {
                input: 1_000_000,
                ..Default::default()
            };
            fs::write(&path, line.to_string()).unwrap();
            let read = || {
                let mut read = cost::read_checked(&roots, today);
                read.events.push(ordinary.clone());
                let (_, status) = merge_usage(&config, &mut read);
                let result = cost::build_report(&read.events, &prices, today);
                let cost = &result.costs["codex"];
                assert_eq!(cost.today_tokens, 1_000_007);
                assert!(
                    (cost.today_usd - 2.500007).abs() < 1e-9,
                    "sync {enabled}, got {}",
                    cost.today_usd
                );
                status.error
            };
            assert!(read().is_none());
            fs::File::options()
                .write(true)
                .open(&path)
                .unwrap()
                .set_modified(SystemTime::now() - Duration::from_secs(901))
                .unwrap();
            assert!(read().is_some());
            fs::remove_file(&path).unwrap();
            assert!(read().is_some());
            fs::write(&path, "{").unwrap();
            assert!(read().is_some());
            fs::write(&path, line.to_string()).unwrap();
            assert!(read().is_none());
            fs::remove_dir_all(root).unwrap();
        }
    }

    #[test]
    fn background_usage_at_month_start_preserves_the_previous_week() {
        let today = chrono::NaiveDate::from_ymd_opt(2026, 12, 3).unwrap();
        let prices = cost::pricing::PriceTable::vendored();
        let ordinary = |date, tokens| {
            let mut call = background_call(date);
            call.openbot = false;
            call.tokens.output = tokens;
            call
        };
        let last_month = today - chrono::Days::new(3);
        let previous_only = cost::build_report(&[background_call(last_month)], &prices, today);
        assert!(missing_providers(&previous_only, &["codex"]).contains("codex"));
        let november = ordinary(last_month, 40);
        let december = ordinary(today, 100);
        let background = background_call(today);
        let mut report =
            cost::build_report(&[november.clone(), background.clone()], &prices, today);
        assert!(missing_providers(&report, &["codex"]).contains("codex"));
        let fallback = cost::build_report(&[november.clone(), december.clone()], &prices, today)
            .costs
            .remove("codex")
            .unwrap();
        report.include_fallback("codex".into(), fallback);
        let combined = &report.costs["codex"];
        assert_eq!(combined.monthly_tokens, 107);
        assert_eq!(
            combined
                .weekly_history
                .iter()
                .map(|d| d.tokens)
                .sum::<u64>(),
            147
        );
        let mixed = cost::build_report(&[november, background, december], &prices, today);
        assert!(missing_providers(&mixed, &["codex"]).is_empty());
        assert!((combined.weekly_usd - mixed.costs["codex"].weekly_usd).abs() < 1e-10);
    }

    #[test]
    fn background_usage_alone_keeps_the_codex_fallback() {
        let today = chrono::NaiveDate::from_ymd_opt(2026, 12, 10).unwrap();
        let event = background_call(today);
        let mut ordinary = event.clone();
        ordinary.openbot = false;
        ordinary.session = Some("openbot:ordinary-rollout".into());
        ordinary.tokens.output = 100;
        let prices = cost::pricing::PriceTable::vendored();
        let mixed = cost::build_report(&[event.clone(), ordinary.clone()], &prices, today);
        assert!(missing_providers(&mixed, &["codex"]).is_empty());
        let mut report = cost::build_report(&[event], &prices, today);
        assert!(missing_providers(&report, &["codex"]).contains("codex"));
        let mut fallback = cost::build_report(&[ordinary], &prices, today)
            .costs
            .remove("codex")
            .unwrap();
        fallback.session_usd = 1.25;
        report.include_fallback("codex".into(), fallback);
        let combined = &report.costs["codex"];
        assert_eq!(combined.monthly_tokens, 107);
        assert_eq!(combined.today_tokens, 107);
        assert_eq!(combined.today_models[0].output_tokens, 107);
        assert_eq!(combined.monthly_models.len(), 1);
        assert_eq!(combined.monthly_models[0].tokens, 107);
        assert_eq!(
            combined.weekly_history.last().unwrap().by_model[0].tokens,
            107
        );
        assert!((combined.monthly_usd - mixed.costs["codex"].monthly_usd).abs() < 1e-10);
        assert_eq!(combined.session_usd, 1.25);
        assert!(!report.recent.contains_key("codex"));
    }

    #[test]
    fn auto_asks_ccusage_only_about_providers_the_readers_missed() {
        let mut report = NativeCostReport {
            events: 100,
            ..Default::default()
        };
        report.costs.insert("claude".into(), zero_cost());
        report.costs.insert("codex".into(), zero_cost());

        // A Claude/Codex machine never spawns the subprocess.
        assert!(missing_providers(&report, &["claude", "codex"]).is_empty());

        // Kimi enabled with nothing any reader found: the machine may be on a
        // wire format this build does not parse, so ccusage is still asked.
        let missing = missing_providers(&report, &["claude", "codex", "kimi"]);
        assert_eq!(missing.len(), 1);
        assert!(missing.contains("kimi"));
    }

    #[test]
    fn a_provider_with_native_spend_is_never_taken_from_ccusage() {
        let mut report = NativeCostReport {
            events: 1,
            ..Default::default()
        };
        report.costs.insert("glm".into(), zero_cost());
        // GLM driven through Claude Code lands in the native read; asking
        // ccusage as well would overwrite it with a coarser answer.
        assert!(missing_providers(&report, &["GLM"]).is_empty());
    }

    fn zero_cost() -> CostInfo {
        CostInfo {
            today_usd: 0.0,
            today_tokens: 0,
            monthly_usd: 0.0,
            monthly_tokens: 0,
            today_models: Vec::new(),
            monthly_models: Vec::new(),
            burn_rate: None,
            session_usd: 0.0,
            weekly_usd: 0.0,
            weekly_cost_history: Vec::new(),
            weekly_history: Vec::new(),
            by_device: Vec::new(),
            sync_note: None,
        }
    }
}
