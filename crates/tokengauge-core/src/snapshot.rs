//! The snapshot: the one record of what every provider last reported, and the
//! single decision about whether to serve it or refetch.
//!
//! It is state, not cache. It holds the only copy of past days' tokens and
//! costs, which is why every path that rewrites it keeps the prior figures when
//! a fetch reads none.
//!
//! [`cache_is_stale`] is that decision, in one place. A snapshot is stale when
//! it is missing, older than `refresh_secs`, **or** was written before a
//! provider that is enabled now was switched on - [`CacheMeta::providers`]
//! records the set each fetch ran with. Age alone was the old rule, and it is
//! why enabling a provider used to do nothing for ten minutes.
//! [`retain_enabled`] handles the other direction, filtering a provider
//! switched off out of a snapshot that is otherwise fine.

use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::Path;

use anyhow::{Context, Result};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::*;
use std::time::Duration;

/// Bumped when the on-disk snapshot grows a field a reader has to know about.
/// 2: payloads name their credential (decision DEC-0003, `brain/decisions/`).
pub const CACHE_SCHEMA_VERSION: u32 = 2;

/// Provenance of one snapshot write.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CacheMeta {
    pub schema_version: u32,
    pub device: DeviceIdentity,
    /// Unix milliseconds of the write. A merge across machines needs it to
    /// decide which snapshot of the same day is the later one.
    pub updated_at_ms: i64,
    /// Providers enabled at fetch time. See `CachedData::covers`.
    pub providers: Vec<String>,
    /// The credential store's names per provider at the write. See
    /// [`store_moved`].
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub credentials: BTreeMap<String, Vec<String>>,
    /// When `credentials` was read: the start of the fetch, not the write. A
    /// switch between the two is after what the fetch saw, and must still
    /// make the snapshot stale.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub credentials_at_ms: Option<i64>,
}

/// The credential store as a fetch found it, taken before the fetch reads it.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct StoreSeen {
    pub names: BTreeMap<String, Vec<String>>,
    pub at_ms: i64,
}

impl StoreSeen {
    /// The store's names now.
    pub fn now(config: &TokenGaugeConfig) -> Self {
        // The instant first: a switch landing while the store is listed must
        // read as after it, not before.
        let at_ms = now_ms();
        Self {
            names: store_listing(config),
            at_ms,
        }
    }
}

/// Cached data format - stores both payloads and errors.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(untagged)]
pub enum CachedData {
    /// New format with payloads and errors
    Full {
        payloads: Vec<ProviderPayload>,
        errors: Vec<ProviderFetchError>,
        #[serde(default)]
        costs: HashMap<String, CostInfo>,
        /// Absent in snapshots written before 0.21.
        #[serde(default)]
        meta: Option<Box<CacheMeta>>,
        /// Absent unless fleet sync is on. Boxed: a status carries several
        /// vectors, and the legacy variant is a bare list.
        #[serde(default)]
        sync: Option<Box<sync::SyncStatus>>,
    },
    /// Legacy format - just an array of payloads (for backwards compatibility)
    Legacy(Vec<ProviderPayload>),
}

impl CachedData {
    pub fn payloads(&self) -> &[ProviderPayload] {
        match self {
            CachedData::Full { payloads, .. } => payloads,
            CachedData::Legacy(payloads) => payloads,
        }
    }

    pub fn errors(&self) -> &[ProviderFetchError] {
        match self {
            CachedData::Full { errors, .. } => errors,
            CachedData::Legacy(_) => &[],
        }
    }

    pub fn costs(&self) -> HashMap<String, CostInfo> {
        match self {
            CachedData::Full { costs, .. } => costs.clone(),
            CachedData::Legacy(_) => HashMap::new(),
        }
    }

    pub fn meta(&self) -> Option<&CacheMeta> {
        match self {
            CachedData::Full { meta, .. } => meta.as_deref(),
            CachedData::Legacy(_) => None,
        }
    }

    pub fn sync(&self) -> Option<&sync::SyncStatus> {
        match self {
            CachedData::Full { sync, .. } => sync.as_deref(),
            CachedData::Legacy(_) => None,
        }
    }

    /// True when the snapshot was fetched with every currently-enabled
    /// provider in the set. A snapshot written before a provider was switched
    /// on holds no row for it and never will, so serving it leaves the panel
    /// without the provider the user just enabled - which is why enabling one
    /// has to invalidate the cache, not merely age it.
    pub fn covers(&self, providers: &ProvidersConfig) -> bool {
        let Some(meta) = self.meta() else {
            return false;
        };
        providers.enabled_providers().iter().all(|wanted| {
            meta.providers
                .iter()
                .any(|have| have.eq_ignore_ascii_case(wanted))
        })
    }

    pub fn into_parts(
        self,
    ) -> (
        Vec<ProviderPayload>,
        Vec<ProviderFetchError>,
        HashMap<String, CostInfo>,
    ) {
        match self {
            CachedData::Full {
                payloads,
                errors,
                costs,
                ..
            } => (payloads, errors, costs),
            CachedData::Legacy(payloads) => (payloads, Vec::new(), HashMap::new()),
        }
    }
}

/// Read cache, returning both payloads and errors.
pub fn read_cache_full(path: &Path) -> Result<CachedData> {
    let contents = fs::read_to_string(path)
        .with_context(|| format!("failed to read cache file {}", path.display()))?;
    let cached: CachedData = serde_json::from_str(&contents).context("cached JSON was invalid")?;
    Ok(cached)
}

/// Write cache with payloads, errors and optional costs.
///
/// The provider set recorded is the one the fetch ran with, not the set that
/// answered: a provider that errored still counts as covered, or a failing
/// provider would put every reader into a refetch loop.
///
/// Each window's burn is set on `payloads` too, so a caller drawing them shows
/// the pace a reader of the snapshot will.
pub fn write_cache_full(
    path: &Path,
    payloads: &mut [ProviderPayload],
    errors: &[ProviderFetchError],
    costs: &HashMap<String, CostInfo>,
    config: &TokenGaugeConfig,
    sync: Option<&sync::SyncStatus>,
    store: Option<&StoreSeen>,
) -> Result<()> {
    let store = store.cloned().unwrap_or_else(|| StoreSeen::now(config));
    let local = config.sync.enabled.then(|| sync::local_device_id(config));
    let history =
        crate::window_history::record_snapshot(path, payloads, local.as_deref(), Utc::now());
    crate::planned::Plans::load(config).attach(payloads, now_ms());
    let data = CachedData::Full {
        payloads: payloads.to_vec(),
        errors: errors.to_vec(),
        costs: costs.clone(),
        sync: sync.cloned().map(Box::new),
        meta: Some(Box::new(CacheMeta {
            schema_version: CACHE_SCHEMA_VERSION,
            device: device_identity(path),
            updated_at_ms: now_ms(),
            providers: config
                .providers
                .enabled_providers()
                .into_iter()
                .map(str::to_string)
                .collect(),
            credentials: store.names,
            credentials_at_ms: Some(store.at_ms),
        })),
    };
    let contents = serde_json::to_string(&data)?;
    write_atomic(path, contents.as_bytes())
        .with_context(|| format!("failed to write cache {}", path.display()))?;
    bump_revision(path);
    history.context("snapshot saved but window history update failed")
}

/// True when the on-disk snapshot cannot answer for this config: it is
/// missing, it has aged past `refresh_secs`, or it predates a provider that is
/// enabled now. Every reader routes its fetch-or-serve decision through here so
/// none of them can disagree about what stale means.
pub const PANEL_OPEN_FETCH_AFTER: std::time::Duration = std::time::Duration::from_secs(300);

/// Whether opening a panel should fetch: the snapshot is at least
/// [`PANEL_OPEN_FETCH_AFTER`] old. The floor is what keeps opening a panel
/// repeatedly from walking every provider into a 429.
pub fn panel_open_wants_fetch(config: &TokenGaugeConfig) -> bool {
    std::fs::metadata(&config.cache_file)
        .and_then(|meta| meta.modified())
        .ok()
        .and_then(|written_at| written_at.elapsed().ok())
        .is_none_or(|age| age >= PANEL_OPEN_FETCH_AFTER)
}

pub fn cache_is_stale(config: &TokenGaugeConfig) -> bool {
    let Some(written_at) = fs::metadata(&config.cache_file)
        .and_then(|meta| meta.modified())
        .ok()
    else {
        return true;
    };
    let expired = std::time::SystemTime::now()
        .duration_since(written_at)
        .map(|age| age >= Duration::from_secs(config.refresh_secs))
        .unwrap_or(true);
    if expired {
        return true;
    }
    match read_cache_full(&config.cache_file) {
        Ok(cached) => {
            !cached.covers(&config.providers)
                || store_moved(cached.meta(), config, written_at.into())
                || crate::planned::Plans::load(config).changed(
                    cached.payloads(),
                    cached
                        .meta()
                        .and_then(|m| m.credentials_at_ms)
                        .unwrap_or_else(|| DateTime::<Utc>::from(written_at).timestamp_millis()),
                    now_ms(),
                )
                || rolled_over(cached.payloads(), written_at.into(), Utc::now())
        }
        Err(_) => true,
    }
}

/// Every enabled provider's stored credential names, for the providers that
/// have any.
fn store_listing(config: &TokenGaugeConfig) -> BTreeMap<String, Vec<String>> {
    let Some(store) = config.credentials.store_root() else {
        return BTreeMap::new();
    };
    crate::stored_providers()
        .into_iter()
        .filter(|provider| config.providers.is_enabled(provider))
        .map(|provider| {
            (
                provider.to_string(),
                crate::credentials::credential_names(&store, provider),
            )
        })
        .filter(|(_, names)| !names.is_empty())
        .collect()
}

/// True when the credential store changed under the snapshot.
///
/// Neither change is visible in the payloads: a credential added since the
/// write has no payload yet and never will, and a switch makes another
/// credential the active one without touching any file the snapshot names.
/// So the write records the store's names, and remuda's `.last-switch.json`
/// says when a provider last switched.
fn store_moved(
    meta: Option<&CacheMeta>,
    config: &TokenGaugeConfig,
    written_at: DateTime<Utc>,
) -> bool {
    let recorded = meta.map(|m| m.credentials.clone()).unwrap_or_default();
    let seen_at = meta
        .and_then(|m| m.credentials_at_ms)
        .unwrap_or_else(|| written_at.timestamp_millis());
    if store_listing(config) != recorded {
        return true;
    }
    let Some(store) = config.credentials.store_root() else {
        return false;
    };
    crate::stored_providers()
        .into_iter()
        .filter(|provider| config.providers.is_enabled(provider))
        .filter_map(|provider| crate::credentials::last_switch_ms(&store, provider))
        // A switch stamped in the future is a clock that stepped back, not a
        // switch still to come: honouring it would refetch on every render
        // until the clock caught up.
        .any(|switched| switched > seen_at && switched <= crate::now_ms())
}

/// True when a window this snapshot reported has reset, or a banked reset it
/// reported has expired, since it was written.
///
/// The percentages beside such a window describe a window that no longer
/// exists, so serving them is wrong however young the snapshot is - and the
/// reset is exactly the moment a user looks. The comparison is against the
/// write, not against now alone: a provider that reports an instant already in
/// the past reports the same one on the next fetch, and asking again on every
/// render would never stop.
pub(crate) fn rolled_over(
    payloads: &[ProviderPayload],
    written_at: DateTime<Utc>,
    now: DateTime<Utc>,
) -> bool {
    payloads
        .iter()
        .filter_map(|payload| payload.usage.as_ref())
        .flat_map(|usage| {
            [&usage.primary, &usage.secondary, &usage.tertiary]
                .into_iter()
                .flatten()
                .chain(
                    usage
                        .extra_rate_windows
                        .iter()
                        .filter_map(|e| e.window.as_ref()),
                )
        })
        .filter_map(|window| window.resets_at.as_deref())
        .chain(payloads.iter().filter_map(|payload| {
            payload
                .usage
                .as_ref()?
                .banked_resets
                .as_ref()?
                .expires_at
                .as_deref()
        }))
        .filter_map(|iso| DateTime::parse_from_rfc3339(iso).ok())
        .any(|reset| {
            let reset = reset.with_timezone(&Utc);
            reset <= now && reset > written_at
        })
}

/// Drop cached payloads and errors for providers that are no longer enabled.
/// The cache is written by whichever provider set was enabled at fetch time, so
/// a later toggle leaves it holding rows the user just disabled. Every read of
/// the cache is config-scoped through here; the cache file itself only catches
/// up on the next fetch.
pub fn retain_enabled(
    payloads: &mut Vec<ProviderPayload>,
    errors: &mut Vec<ProviderFetchError>,
    providers: &ProvidersConfig,
) {
    let enabled = providers.enabled_providers();
    let is_enabled = |name: &str| enabled.iter().any(|p| p.eq_ignore_ascii_case(name.trim()));
    payloads.retain(|p| is_enabled(&p.provider));
    errors.retain(|e| is_enabled(&e.provider));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::statefiles::tests::cache_test_dir;

    fn payload_resetting_at(resets_at: Option<&str>) -> ProviderPayload {
        ProviderPayload {
            stale_reason: None,
            reported_cost: None,
            provider: "claude".into(),
            version: None,
            source: None,
            usage: Some(UsageSnapshot {
                primary: Some(UsageWindow {
                    used_percent: Some(69),
                    reset_description: None,
                    resets_at: resets_at.map(str::to_string),
                    window_minutes: Some(300),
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
    fn opening_a_panel_fetches_only_past_the_floor() {
        let dir = std::env::temp_dir().join(format!("tg-open-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let cache_file = dir.join("snapshot.json");
        let config = TokenGaugeConfig {
            cache_file: cache_file.clone(),
            ..Default::default()
        };
        assert!(panel_open_wants_fetch(&config), "no snapshot at all");

        std::fs::write(&cache_file, "{}").unwrap();
        assert!(!panel_open_wants_fetch(&config));

        let aged = std::time::SystemTime::now() - PANEL_OPEN_FETCH_AFTER;
        std::fs::File::options()
            .write(true)
            .open(&cache_file)
            .unwrap()
            .set_modified(aged)
            .unwrap();
        assert!(panel_open_wants_fetch(&config));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_window_that_reset_since_the_write_is_stale_however_young_the_snapshot() {
        let now = Utc::now();
        let written_at = now - chrono::Duration::minutes(5);
        let rolled = payload_resetting_at(Some(&(now - chrono::Duration::minutes(2)).to_rfc3339()));
        assert!(rolled_over(&[rolled], written_at, now));

        let pending = payload_resetting_at(Some(&(now + chrono::Duration::hours(2)).to_rfc3339()));
        assert!(!rolled_over(&[pending], written_at, now));
    }

    #[test]
    fn a_banked_reset_that_expired_since_the_write_is_stale() {
        let now = Utc::now();
        let written_at = now - chrono::Duration::minutes(5);
        let banked = |at: chrono::DateTime<Utc>| {
            let mut p = payload_resetting_at(None);
            p.usage.as_mut().unwrap().banked_resets = Some(crate::BankedResets {
                available: 1,
                expires_at: Some(at.to_rfc3339()),
                kinds: Vec::new(),
                client_too_old: false,
            });
            p
        };
        assert!(rolled_over(
            &[banked(now - chrono::Duration::minutes(1))],
            written_at,
            now
        ));
        assert!(!rolled_over(
            &[banked(now + chrono::Duration::days(2))],
            written_at,
            now
        ));
        assert!(!rolled_over(
            &[banked(now - chrono::Duration::hours(1))],
            written_at,
            now
        ));
    }

    #[test]
    fn a_reset_time_already_past_at_the_write_never_asks_again() {
        // Otherwise a provider reporting a stale instant would have every
        // render refetch, and every fetch report the same instant.
        let now = Utc::now();
        let written_at = now - chrono::Duration::minutes(5);
        let stuck = payload_resetting_at(Some(&(now - chrono::Duration::hours(1)).to_rfc3339()));
        assert!(!rolled_over(&[stuck], written_at, now));
    }

    #[test]
    fn a_window_with_no_reset_time_never_rolls_over() {
        let now = Utc::now();
        assert!(!rolled_over(
            &[payload_resetting_at(None)],
            now - chrono::Duration::minutes(5),
            now
        ));
    }

    #[test]
    fn retain_enabled_drops_disabled_providers_from_cache() {
        let payload = |name: &str| ProviderPayload {
            stale_reason: None,
            reported_cost: None,
            provider: name.into(),
            version: None,
            source: None,
            usage: None,
            credits: None,
            error: None,
            stale: false,
            credential: Default::default(),
        };
        // Cache written while codex was still enabled; config since toggled it off.
        let mut payloads = vec![payload("codex"), payload("Claude")];
        let mut errors = vec![
            ProviderFetchError::new("codex".into(), "boom"),
            ProviderFetchError::new("claude".into(), "429"),
        ];
        let providers = ProvidersConfig {
            codex: Some(false),
            claude: Some(true),
            ..Default::default()
        };

        retain_enabled(&mut payloads, &mut errors, &providers);

        // Disabled provider is gone from both lists; the enabled one survives
        // regardless of the case the cache happened to store it in.
        assert_eq!(payloads.len(), 1);
        assert_eq!(payloads[0].provider, "Claude");
        assert_eq!(errors.len(), 1);
        assert_eq!(errors[0].provider, "claude");
    }

    fn write_test_cache(path: &Path, providers: &ProvidersConfig) {
        let config = TokenGaugeConfig {
            providers: providers.clone(),
            credentials: CredentialsConfig::off(),
            ..TokenGaugeConfig::default()
        };
        write_cache_full(path, &mut [], &[], &HashMap::new(), &config, None, None)
            .expect("write cache");
    }

    #[test]
    fn cache_written_before_a_provider_was_enabled_does_not_cover_it() {
        let dir = cache_test_dir("cover");
        let cache = dir.join("tokengauge-usage.json");

        let claude_only = ProvidersConfig {
            codex: Some(false),
            claude: Some(true),
            ..Default::default()
        };
        write_test_cache(&cache, &claude_only);
        let cached = read_cache_full(&cache).expect("read cache");

        // Same set, and the subset left after switching one off: both answer.
        assert!(cached.covers(&claude_only));
        assert!(cached.covers(&ProvidersConfig {
            codex: Some(false),
            claude: Some(false),
            ..Default::default()
        }));
        // A provider switched on since the fetch has no row here and never
        // will, so the cache cannot answer for it.
        assert!(!cached.covers(&ProvidersConfig {
            codex: Some(true),
            claude: Some(true),
            ..Default::default()
        }));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn cache_without_meta_never_covers() {
        // Every snapshot written before 0.21, and the legacy array format.
        let unknown = CachedData::Full {
            sync: None,
            payloads: Vec::new(),
            errors: Vec::new(),
            costs: HashMap::new(),
            meta: None,
        };
        assert!(!unknown.covers(&ProvidersConfig::default()));
        assert!(!CachedData::Legacy(Vec::new()).covers(&ProvidersConfig::default()));
    }

    #[test]
    fn cache_records_the_writing_device_and_provider_set() {
        let dir = cache_test_dir("meta");
        let cache = dir.join("tokengauge-usage.json");

        write_test_cache(
            &cache,
            &ProvidersConfig {
                claude: Some(true),
                codex: Some(false),
                ..Default::default()
            },
        );
        let cached = read_cache_full(&cache).expect("read cache");
        let meta = cached.meta().expect("meta");

        assert_eq!(meta.schema_version, CACHE_SCHEMA_VERSION);
        assert_eq!(meta.providers, vec!["claude".to_string()]);
        assert!(!meta.device.machine_id.is_empty());
        assert!(!meta.device.hostname.is_empty());
        assert!(meta.updated_at_ms > 0);
        let raw: serde_json::Value = serde_json::from_slice(&fs::read(&cache).unwrap()).unwrap();
        let view = inferfolio::snapshot::Snapshot::read(&raw).unwrap();
        assert_eq!(view.updated_at_ms, Some(meta.updated_at_ms));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn every_cache_write_changes_the_revision() {
        let dir = cache_test_dir("revision");
        let cache = dir.join("tokengauge-usage.json");
        let providers = ProvidersConfig::default();

        assert_eq!(read_revision(&cache), "");
        write_test_cache(&cache, &providers);
        let first = read_revision(&cache);
        assert!(!first.is_empty());

        // Back to back, so the millisecond is likely to be the same one: a
        // frontend comparing contents still has to see a change.
        write_test_cache(&cache, &providers);
        assert_ne!(read_revision(&cache), first);

        let _ = fs::remove_dir_all(&dir);
    }

    // ------------------------------------------------------------------------
    // CachedData tests
    // ------------------------------------------------------------------------

    #[test]
    fn cached_data_full_format() {
        let payload = ProviderPayload {
            stale_reason: None,
            reported_cost: None,
            provider: "claude".to_string(),
            version: Some("2.0".to_string()),
            source: None,
            usage: None,
            credits: None,
            error: None,
            stale: false,
            credential: Default::default(),
        };
        let error = ProviderFetchError {
            provider: "codex".to_string(),
            message: "timeout".to_string(),
            raw: "raw error".to_string(),
            credential: None,
            active: false,
            account_digest: None,
        };
        let cached = CachedData::Full {
            sync: None,
            payloads: vec![payload.clone()],
            errors: vec![error.clone()],
            costs: HashMap::new(),
            meta: None,
        };

        assert_eq!(cached.payloads().len(), 1);
        assert_eq!(cached.errors().len(), 1);

        let (payloads, errors, costs) = cached.into_parts();
        assert_eq!(payloads.len(), 1);
        assert_eq!(errors.len(), 1);
        assert!(costs.is_empty());
    }

    #[test]
    fn cached_data_legacy_format() {
        let payload = ProviderPayload {
            stale_reason: None,
            reported_cost: None,
            provider: "claude".to_string(),
            version: None,
            source: None,
            usage: None,
            credits: None,
            error: None,
            stale: false,
            credential: Default::default(),
        };
        let cached = CachedData::Legacy(vec![payload]);

        assert_eq!(cached.payloads().len(), 1);
        assert_eq!(cached.errors().len(), 0); // legacy has no errors

        let (payloads, errors, costs) = cached.into_parts();
        assert_eq!(payloads.len(), 1);
        assert!(errors.is_empty());
        assert!(costs.is_empty());
    }

    fn store_config(cache: &Path, store: &Path) -> TokenGaugeConfig {
        TokenGaugeConfig {
            cache_file: cache.to_path_buf(),
            providers: ProvidersConfig {
                claude: Some(true),
                ..Default::default()
            },
            credentials: CredentialsConfig {
                store: store.to_path_buf(),
                ..CredentialsConfig::default()
            },
            ..TokenGaugeConfig::default()
        }
    }

    /// A credential captured since the write has no payload and never will,
    /// and a switch changes which one is active without touching anything the
    /// snapshot names. Age alone would leave both invisible for ten minutes.
    #[test]
    fn a_store_that_changed_since_the_write_makes_the_snapshot_stale() {
        use crate::credentials::tests::{put, temp_store};
        let dir = cache_test_dir("store-moved");
        let cache = dir.join("tokengauge-usage.json");
        let store = temp_store("store-moved");
        put(&store, "claude", "work", "{}", "u-1");
        let config = store_config(&cache, &store);

        write_cache_full(&cache, &mut [], &[], &HashMap::new(), &config, None, None).unwrap();
        assert!(!cache_is_stale(&config), "a snapshot fresh from the fetch");
        let meta = read_cache_full(&cache).unwrap().meta().unwrap().clone();
        assert_eq!(meta.credentials["claude"], ["work"]);
        assert_eq!(meta.schema_version, 2);

        put(&store, "claude", "perso", "{}", "u-2");
        assert!(
            cache_is_stale(&config),
            "a credential added since the write"
        );

        write_cache_full(&cache, &mut [], &[], &HashMap::new(), &config, None, None).unwrap();
        assert!(!cache_is_stale(&config));
        // Switched before the write: the snapshot already describes it.
        std::fs::write(store.join(".last-switch.json"), r#"{"claude": 1}"#).unwrap();
        assert!(!cache_is_stale(&config));
        std::thread::sleep(std::time::Duration::from_millis(20));
        let later = crate::now_ms();
        std::fs::write(
            store.join(".last-switch.json"),
            format!(r#"{{"claude": {later}, "codex": 1}}"#),
        )
        .unwrap();
        assert!(cache_is_stale(&config), "a switch after the write");

        write_cache_full(&cache, &mut [], &[], &HashMap::new(), &config, None, None).unwrap();
        let ahead = crate::now_ms() + 3_600_000;
        std::fs::write(
            store.join(".last-switch.json"),
            format!(r#"{{"claude": {ahead}}}"#),
        )
        .unwrap();
        assert!(
            !cache_is_stale(&config),
            "a clock that stepped back is not a switch"
        );

        let _ = fs::remove_dir_all(&dir);
        let _ = fs::remove_dir_all(&store);
    }

    /// 0.44.0 recorded the seats chosen in remuda as `meta.seats`. A snapshot
    /// it wrote still reads, and the key no longer moves the store.
    #[test]
    fn a_snapshot_that_recorded_chosen_seats_still_reads() {
        use crate::credentials::tests::{put, temp_store};
        let dir = cache_test_dir("seats");
        let cache = dir.join("tokengauge-usage.json");
        let store = temp_store("seats");
        put(&store, "claude", "work", "{}", "u-1");
        let config = store_config(&cache, &store);
        write_cache_full(&cache, &mut [], &[], &HashMap::new(), &config, None, None).unwrap();

        let mut json: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&cache).unwrap()).unwrap();
        json["meta"]["seats"] = serde_json::json!({"claude": {"work": "team_premium"}});
        fs::write(&cache, serde_json::to_string(&json).unwrap()).unwrap();

        assert!(read_cache_full(&cache).unwrap().meta().is_some());
        assert!(!cache_is_stale(&config));

        let _ = fs::remove_dir_all(&dir);
        let _ = fs::remove_dir_all(&store);
    }

    #[test]
    fn the_writer_sets_the_burn_on_the_payloads_it_was_given() {
        let dir = cache_test_dir("writer-burn");
        let cache = dir.join("tokengauge-usage.json");
        let now = Utc::now();
        let mut payloads: Vec<ProviderPayload> = serde_json::from_value(serde_json::json!([{
            "provider": "claude",
            "usage": {
                "updatedAt": now.to_rfc3339(),
                "primary": {
                    "usedPercent": 30,
                    "resetsAt": (now + chrono::Duration::hours(3)).to_rfc3339(),
                    "windowMinutes": 300
                }
            }
        }]))
        .unwrap();
        let config = TokenGaugeConfig::default();
        write_cache_full(
            &cache,
            &mut payloads,
            &[],
            &HashMap::new(),
            &config,
            None,
            None,
        )
        .unwrap();

        let given = payloads[0]
            .usage
            .as_ref()
            .unwrap()
            .primary
            .as_ref()
            .unwrap();
        let (written, _, _) = read_cache_full(&cache).unwrap().into_parts();
        let written = written[0].usage.as_ref().unwrap().primary.as_ref().unwrap();
        assert_eq!(given.burn.as_ref().map(|b| b.per_hour), Some(15.0));
        assert_eq!(given.burn, written.burn);

        let _ = fs::remove_dir_all(&dir);
    }

    /// A store change made while the fetch ran is after what the fetch read,
    /// however late the write lands.
    #[test]
    fn a_store_change_made_mid_fetch_still_makes_the_snapshot_stale() {
        use crate::credentials::tests::{put, temp_store};
        let dir = cache_test_dir("mid-fetch");
        let cache = dir.join("tokengauge-usage.json");
        let store = temp_store("mid-fetch");
        put(&store, "claude", "work", "{}", "u-1");
        let config = store_config(&cache, &store);

        let seen = StoreSeen::now(&config);
        put(&store, "claude", "perso", "{}", "u-2");
        write_cache_full(
            &cache,
            &mut [],
            &[],
            &HashMap::new(),
            &config,
            None,
            Some(&seen),
        )
        .unwrap();
        assert!(cache_is_stale(&config), "a credential captured mid-fetch");

        let seen = StoreSeen::now(&config);
        std::thread::sleep(std::time::Duration::from_millis(20));
        std::fs::write(
            store.join(".last-switch.json"),
            format!(r#"{{"claude": {}}}"#, crate::now_ms()),
        )
        .unwrap();
        std::thread::sleep(std::time::Duration::from_millis(20));
        write_cache_full(
            &cache,
            &mut [],
            &[],
            &HashMap::new(),
            &config,
            None,
            Some(&seen),
        )
        .unwrap();
        assert!(cache_is_stale(&config), "a switch made mid-fetch");

        let _ = fs::remove_dir_all(&dir);
        let _ = fs::remove_dir_all(&store);
    }
}
