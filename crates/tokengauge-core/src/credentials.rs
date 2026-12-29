//! The credential store a switcher writes, read and never written.
//!
//! One provider can hold several credentials - a work plan and a personal one -
//! and the CLI is signed into one of them at a time. [remuda] keeps a copy of
//! each under `<store>/<provider>/<name>.json`, beside a `<name>.meta.json`
//! sidecar naming whose it is. This module reads that layout, refuses a store
//! anyone else could read or plant tokens in, and finds which stored credential
//! the live login is. Decision DEC-0003 in `brain/decisions/` is the contract,
//! detailed in `brain/architecture/credentials.md`; remuda's side of it is
//! `brain/architecture/store.md` in the remuda repository.
//!
//! Nothing here refreshes, moves or writes a stored credential. A refresh
//! token rotates on use, so two processes refreshing one lock one of them out,
//! and the switcher is the one holding it.
//!
//! [remuda]: https://github.com/Arzaroth/remuda

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::Result;
use chrono::{DateTime, Utc};
use inferfolio::credentials::verified_profile;

use crate::doctor::DoctorCheck;
use crate::holds::Holds;
use crate::provider::RateLimited;
use crate::{CredentialState, ProviderFetchError, ProviderPayload, TokenGaugeConfig};

/// Keychain interaction is process-wide. Keep the guard and the read inside
/// the same critical section so a concurrent provider cannot restore UI early.
/// A caller that already disabled interaction must keep it disabled.
#[cfg(target_os = "macos")]
fn without_keychain_ui<T>(read: impl FnOnce() -> T) -> Option<T> {
    use security_framework::os::macos::keychain::SecKeychain;
    use std::sync::Mutex;

    static READ: Mutex<()> = Mutex::new(());
    let _lock = READ.lock().ok()?;
    let _guard = SecKeychain::user_interaction_allowed()
        .ok()?
        .then(SecKeychain::disable_user_interaction)
        .transpose()
        .ok()?;
    Some(read())
}

/// Do not turn a failed noninteractive lookup into an interactive retry.
/// Keep missing entries distinct from a login that cannot be read silently.
#[cfg(target_os = "macos")]
pub(crate) fn keychain_password(service: &str, account: &str) -> Result<Option<String>> {
    read_keychain_password(|| keyring::Entry::new(service, account)?.get_password())
}

#[cfg(target_os = "macos")]
fn read_keychain_password(
    read: impl FnOnce() -> keyring::Result<String>,
) -> Result<Option<String>> {
    match without_keychain_ui(read) {
        Some(Ok(secret)) => Ok(Some(secret)),
        Some(Err(keyring::Error::NoEntry)) => Ok(None),
        _ => anyhow::bail!(crate::i18n::tr(
            "Cannot read the macOS Keychain without prompting"
        )),
    }
}

#[cfg(all(test, target_os = "macos"))]
#[test]
fn keychain_denial_is_not_a_missing_login_or_an_interactive_retry() {
    use security_framework::os::macos::keychain::SecKeychain;
    let read = |result| {
        read_keychain_password(|| {
            assert!(!SecKeychain::user_interaction_allowed().unwrap());
            result
        })
    };
    assert_eq!(read(Ok("test".into())).unwrap().as_deref(), Some("test"));
    assert_eq!(read(Err(keyring::Error::NoEntry)).unwrap(), None);
    let denied = keyring::Error::NoStorageAccess("synthetic denial".into());
    let message = read(Err(denied)).unwrap_err().to_string();
    assert!(!message.contains("synthetic denial"));
}

#[cfg(all(test, target_os = "macos"))]
#[test]
fn parallel_keychain_reads_never_enable_dialogs() {
    use security_framework::os::macos::keychain::SecKeychain;
    // Inspect only the interaction flag. No login or Keychain item is opened.
    std::thread::scope(|scope| {
        for _ in 0..4 {
            scope.spawn(|| {
                for _ in 0..20 {
                    let allowed = without_keychain_ui(|| {
                        std::thread::yield_now();
                        SecKeychain::user_interaction_allowed().unwrap()
                    });
                    assert_eq!(allowed, Some(false));
                }
            });
        }
    });
}

/// remuda's own refresh period: asking an inactive credential more often than
/// its tokens can change buys nothing but rate limits.
pub const DEFAULT_INACTIVE_REFRESH_SECS: u64 = 1800;

/// Past this share of its 5-hour window, an inactive credential is being spent
/// from somewhere else, another machine or another tool, and is asked as often
/// as the live login. Below it, a window opened by a stray request.
const IN_USE_SESSION_PERCENT: u8 = 10;

const SESSION_WINDOW_MINUTES: u32 = 300;

/// Where remuda keeps its store when nothing moves it.
///
/// Deliberately not remuda's resolution. That reads `$REMUDA_STORE` and
/// `$XDG_DATA_HOME`, and the daemon (a systemd unit's environment) and a
/// frontend's in-process fetch (the compositor's) can see those differently,
/// which would have two processes read two stores into one snapshot.
pub fn default_store() -> PathBuf {
    #[cfg(windows)]
    {
        dirs::data_local_dir()
            .unwrap_or_default()
            .join("remuda")
            .join("credentials")
    }
    #[cfg(not(windows))]
    {
        dirs::home_dir()
            .unwrap_or_default()
            .join(".local/share/remuda/credentials")
    }
}

/// One stored credential, as read.
#[derive(Debug, Clone)]
pub struct StoredCredential {
    pub name: String,
    /// The credential file's text. The digest was taken over these bytes, and
    /// these are the bytes parsed: reading it twice could check one version
    /// and use another.
    pub(crate) text: String,
    /// The sidecar's identity. `None` when its digest names other tokens.
    pub account_id: Option<String>,
    /// The sidecar's label, trusted on the same terms as its identity.
    pub label: Option<String>,
    /// The seat tier the account's profile reported at capture
    /// (`team_standard`), trusted on the same terms.
    pub seat_tier: Option<String>,
    /// The rate-limit tier the profile reported for the user rather than the
    /// organization (`default_claude_max_5x`), trusted on the same terms.
    pub user_rate_limit_tier: Option<String>,
}

impl StoredCredential {
    /// A short digest of the sidecar's identity, for telling whether a name
    /// still holds the account it did without writing the account down.
    pub fn account_digest(&self) -> Option<String> {
        self.account_id
            .as_deref()
            .map(inferfolio::usage::account_digest)
    }

    /// Whether the sidecar was written for these tokens.
    pub fn verified(&self) -> bool {
        self.account_id.is_some()
    }
}

/// One provider's directory, as read.
#[derive(Debug, Default)]
pub struct ProviderStore {
    /// Every credential that could be read, in name order.
    pub entries: Vec<StoredCredential>,
    /// `(name, why)` for every credential file that was not.
    pub skipped: Vec<(String, String)>,
    /// Why the whole directory was refused, when it was.
    pub refused: Option<String>,
}

/// The credential names under `<store>/<provider>/`, sorted.
///
/// A credential is a `.json` file directly under the provider directory that
/// neither starts with `.` nor ends in `.meta.json`: dot-files are the
/// switcher's own, and the other suffix is a sidecar. Only names, so it is
/// cheap enough for [`crate::cache_is_stale`] to call on every render.
pub fn credential_names(store: &Path, provider: &str) -> Vec<String> {
    let Ok(read) = std::fs::read_dir(store.join(provider)) else {
        return Vec::new();
    };
    inferfolio::credentials::names(read)
}

/// When the switcher last changed a provider's active credential, in Unix
/// milliseconds. remuda rewrites `<store>/.last-switch.json` on every switch
/// as `{"<provider>": <ms>}`. A missing or unreadable file is no signal
/// rather than an error: the listing and the refresh period still apply.
pub fn last_switch_ms(store: &Path, provider: &str) -> Option<i64> {
    let text = std::fs::read_to_string(store.join(".last-switch.json")).ok()?;
    let all: BTreeMap<String, i64> = serde_json::from_str(&text).ok()?;
    all.get(provider).copied()
}

pub(crate) fn plan_file(store: &Path) -> Result<Option<Vec<u8>>, String> {
    let path = store.join(".planned-resets.json");
    match path.symlink_metadata() {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.to_string()),
        Ok(meta) if !meta.is_file() => return Err("not a regular file".into()),
        Ok(_) => {}
    }
    private(store, Guard::Writes)?;
    private(&path, Guard::Reads)?;
    std::fs::read(path).map(Some).map_err(|e| e.to_string())
}

/// Read every credential a provider has in the store.
pub fn read_provider(store: &Path, provider: &str) -> ProviderStore {
    let dir = store.join(provider);
    if !dir.is_dir() {
        return ProviderStore::default();
    }
    for path in [store, dir.as_path()] {
        if let Err(why) = private(path, Guard::Writes) {
            return ProviderStore {
                refused: Some(why),
                ..ProviderStore::default()
            };
        }
    }
    let mut out = ProviderStore::default();
    for name in credential_names(store, provider) {
        match read_one(&dir, &name) {
            Ok(entry) => out.entries.push(entry),
            Err(why) => out.skipped.push((name, why)),
        }
    }
    out
}

fn read_one(dir: &Path, name: &str) -> std::result::Result<StoredCredential, String> {
    let path = dir.join(format!("{name}.json"));
    private(&path, Guard::Reads)?;
    let bytes = std::fs::read(&path).map_err(|e| format!("cannot read it: {e}"))?;
    let text = String::from_utf8(bytes).map_err(|_| "it is not UTF-8".to_string())?;
    if serde_json::from_str::<serde_json::Value>(&text).is_err() {
        return Err("it is not valid JSON".to_string());
    }
    let meta_path = dir.join(format!("{name}.meta.json"));
    // The sidecar is where identity and label come from: anyone who can write
    // it can make an entry answer for another account.
    if meta_path.exists() {
        private(&meta_path, Guard::Writes)?;
    }
    let meta = match std::fs::read_to_string(&meta_path) {
        Ok(meta) => meta,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Err(format!("it has no {name}.meta.json"));
        }
        Err(e) => return Err(format!("cannot read {name}.meta.json: {e}")),
    };
    let profile = verified_profile(&meta, text.as_bytes())
        .map_err(|e| format!("{name}.meta.json is malformed: {e}"))?;
    Ok(StoredCredential {
        name: name.to_string(),
        text,
        seat_tier: profile.as_ref().and_then(|p| p.seat_tier.clone()),
        user_rate_limit_tier: profile
            .as_ref()
            .and_then(|p| p.user_rate_limit_tier.clone()),
        label: profile.as_ref().and_then(|p| p.label.clone()),
        account_id: profile.map(|p| p.account_id),
    })
}

/// What a path must keep others from doing.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Guard {
    /// Nobody else may write it: the store's directories and the sidecars.
    Writes,
    /// Nobody else may touch it at all: a credential file.
    Reads,
}

/// A store path must be the user's, and closed to others as far as `guard`
/// says.
///
/// "The user" is the owner of the home directory: this crate has no `unsafe`,
/// and that is the one uid it can read without asking the kernel for its own.
/// With no home directory to ask, nothing is the user's.
#[cfg(unix)]
fn private(path: &Path, guard: Guard) -> std::result::Result<(), String> {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    let meta =
        std::fs::metadata(path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    let owner = dirs::home_dir()
        .and_then(|home| std::fs::metadata(home).ok())
        .map(|home| home.uid());
    if owner != Some(meta.uid()) {
        return Err(format!("{} does not belong to you", path.display()));
    }
    let mode = meta.permissions().mode() & 0o777;
    if guard == Guard::Writes && mode & 0o022 != 0 {
        return Err(format!(
            "{} is writable by others (mode {mode:o})",
            path.display()
        ));
    }
    if guard == Guard::Reads && mode & 0o077 != 0 {
        return Err(format!(
            "{} is open to others (mode {mode:o}); it should be 600",
            path.display()
        ));
    }
    Ok(())
}

#[cfg(not(unix))]
fn private(_path: &Path, _guard: Guard) -> std::result::Result<(), String> {
    Ok(())
}

// ---------------------------------------------------------------------------
// The live login, and which stored credential it is
// ---------------------------------------------------------------------------

/// The tokens a login holds, for telling one login from another. Tokens
/// rotate, so equal tokens are proof of the same login and different ones are
/// proof of nothing.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct LoginTokens {
    pub access: Option<String>,
    pub refresh: Option<String>,
}

impl LoginTokens {
    fn same_login(&self, other: &LoginTokens) -> bool {
        let equal = |a: &Option<String>, b: &Option<String>| matches!((a, b), (Some(a), Some(b)) if !a.is_empty() && a == b);
        equal(&self.refresh, &other.refresh) || equal(&self.access, &other.access)
    }
}

/// What the CLI is signed into right now.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct LiveLogin {
    pub tokens: LoginTokens,
    /// The identity the switcher files the login under. `None` when nothing
    /// that describes the token actually sent carries one: an override
    /// variable, a personal access token, an API key.
    pub account: Option<String>,
}

/// A live login that is an API key.
pub(crate) fn key_login(key: Option<String>) -> LiveLogin {
    let key = key.map(|k| k.trim().to_string()).filter(|k| !k.is_empty());
    LiveLogin {
        account: key.as_deref().map(inferfolio::accounts::api_key),
        tokens: LoginTokens {
            access: key,
            refresh: None,
        },
    }
}

/// A stored API key: `{"key": "..."}`.
pub(crate) fn stored_key(text: &str) -> Result<String> {
    // Never serde's message: it quotes the value it rejected.
    let value: serde_json::Value = serde_json::from_str(text)
        .map_err(|_| anyhow::anyhow!("the stored key file was invalid"))?;
    value
        .get("key")
        .and_then(serde_json::Value::as_str)
        .map(str::trim)
        .filter(|k| !k.is_empty())
        .map(str::to_string)
        .ok_or_else(|| anyhow::anyhow!("the stored credential holds no key"))
}

pub(crate) fn stored_key_tokens(text: &str) -> LoginTokens {
    LoginTokens {
        access: stored_key(text).ok(),
        refresh: None,
    }
}

/// A key never expires, so a readable one is always worth asking about.
pub(crate) fn check_stored_key(text: &str, _now: DateTime<Utc>) -> Result<Option<CredentialState>> {
    stored_key(text).map(|_| None)
}

/// A stored credential's weight from its text, its sidecar's seat tier and
/// its sidecar's user rate-limit tier.
pub(crate) type Weigh = fn(&str, Option<&str>, Option<&str>) -> Option<f64>;

/// How one provider's credentials are read, for the providers a switcher
/// stores. Function pointers rather than a trait, like the rest of the
/// provider table.
pub(crate) struct StoreReader {
    /// The live login, read without a network call.
    pub live: fn() -> LiveLogin,
    /// Whether reading the live login costs nothing worth saving (no keychain
    /// prompt, no subprocess), so it is read even with no store, to tell one
    /// key's figures from the next one's.
    pub live_is_cheap: bool,
    /// A stored credential's tokens.
    pub tokens: fn(&str) -> LoginTokens,
    /// Ask about a stored credential: a payload with usage, or one in a
    /// [`CredentialState`] when it is not worth asking.
    pub fetch: fn(&str, Duration, DateTime<Utc>) -> Result<ProviderPayload>,
    /// The fetch's checks without the request, for `--doctor` and to keep a
    /// credential that lost its plan from being carried.
    pub check: fn(&str, DateTime<Utc>) -> Result<Option<CredentialState>>,
    /// A stored credential's plan weight from its text and its sidecar's
    /// profile, for a provider that sells seats the token does not name.
    /// It replaces the fetch's weight on every payload a verified entry
    /// produces, carried ones included.
    pub weigh: Option<Weigh>,
    /// For a provider whose 429s are waited out.
    pub hold: Option<LiveHold>,
}

/// What a wait needs of the live login, which is only opened by its fetch.
pub(crate) struct LiveHold {
    /// The account signed in, when no store was there to read the login for.
    pub account: fn() -> Option<String>,
    /// The fetch's checks without the request: a login that cannot be used
    /// says so, wait or not.
    pub check: fn(DateTime<Utc>) -> Result<()>,
}

/// How a provider's store lines up with its live login.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Resolved {
    /// The entry the live login is. Its stored copy is never read: the live
    /// source can be hours ahead of it.
    pub live: Option<usize>,
    /// Every other entry worth reading, in store order.
    pub others: Vec<usize>,
    /// `(name, why)` for entries left out because another one already stands
    /// for the same account.
    pub duplicates: Vec<(String, String)>,
}

/// Find the live login in the store, the way the switcher does: by refresh
/// token, then by access token, then by the verified sidecar naming its
/// identity.
///
/// Two verified sidecars naming one account would draw the same plan twice
/// and count it twice in the combined figure, so one stands for it - the one
/// the live login is, else the first by name - and the rest are left out.
pub(crate) fn resolve(
    live: Option<&LiveLogin>,
    entries: &[StoredCredential],
    tokens: fn(&str) -> LoginTokens,
) -> Resolved {
    let by_token = live.and_then(|live| {
        entries
            .iter()
            .position(|e| tokens(&e.text).same_login(&live.tokens))
    });
    let by_account = || {
        let account = live?.account.as_deref()?;
        let filed = |id: &str| {
            entries
                .iter()
                .position(|e| e.account_id.as_deref() == Some(id))
        };
        filed(account).or_else(|| filed(inferfolio::accounts::claude_account(account)))
    };
    let matched = by_token.or_else(by_account);

    let mut out = Resolved {
        live: matched,
        ..Resolved::default()
    };
    for (i, entry) in entries.iter().enumerate() {
        if Some(i) == matched {
            continue;
        }
        let keeper = entry.account_id.as_deref().and_then(|account| {
            matched
                .filter(|m| entries[*m].account_id.as_deref() == Some(account))
                .or_else(|| {
                    entries
                        .iter()
                        .position(|e| e.account_id.as_deref() == Some(account))
                })
        });
        match keeper {
            Some(k) if k != i => out.duplicates.push((
                entry.name.clone(),
                format!("the same account as {}", entries[k].name),
            )),
            _ => out.others.push(i),
        }
    }
    out
}

// ---------------------------------------------------------------------------
// Fetching
// ---------------------------------------------------------------------------

/// Everything a provider's credentials say: the live login as it always was,
/// then every stored credential it is not.
///
/// The live login is asked on every refresh. An inactive credential is asked
/// only once its last payload is older than `inactive_refresh_secs`
/// (`refresh_secs` while it is [`in_use`]) or a window it reported has reset
/// since; otherwise that payload is carried unchanged, its own `updatedAt`
/// and all. Each one that is asked gets its own
/// thread, spaced by `stagger_ms`, so a store of several credentials costs one
/// request's time rather than their sum.
pub(crate) fn fetch_provider(
    provider: &'static str,
    reader: &StoreReader,
    config: &TokenGaugeConfig,
    previous: &[ProviderPayload],
    live_fetch: impl FnOnce() -> Result<Vec<ProviderPayload>>,
) -> (Vec<ProviderPayload>, Vec<ProviderFetchError>) {
    let now = Utc::now();
    let timeout = Duration::from_secs(config.timeout_secs);
    let read = config
        .credentials
        .store_root()
        .map(|store| read_provider(&store, provider))
        .unwrap_or_default();
    // No store, no reason to open the live login twice.
    let live = if read.entries.is_empty() && !reader.live_is_cheap {
        LiveLogin::default()
    } else {
        (reader.live)()
    };
    let resolved = resolve(
        (live != LiveLogin::default()).then_some(&live),
        &read.entries,
        reader.tokens,
    );
    let matched = resolved.live.map(|i| &read.entries[i]);
    let holds = reader
        .hold
        .as_ref()
        .map(|_| Holds::read(&config.cache_file, now))
        .unwrap_or_default();
    let mut told = Vec::new();

    // The stored credentials are asked while the live login is, so a store of
    // several costs one request's time rather than two.
    let age = |secs: u64| {
        i64::try_from(secs)
            .ok()
            .and_then(chrono::Duration::try_seconds)
            .unwrap_or(chrono::Duration::MAX)
    };
    let max_age = age(config.credentials.inactive_refresh_secs);
    let in_use_max_age = max_age.min(age(config.refresh_secs));
    let mut slots: Vec<Option<ProviderPayload>> = Vec::new();
    let plans = crate::planned::Plans::load(config);
    let mut asks = Vec::new();
    for &i in &resolved.others {
        let entry = &read.entries[i];
        if !entry.verified() {
            let mut payload =
                ProviderPayload::live(provider, "store", crate::UsageSnapshot::at(now));
            payload.credential.state = Some(CredentialState::Unverified);
            slots.push(Some(stored(payload, entry, reader)));
            continue;
        }
        let state = (reader.check)(&entry.text, now);
        let no_plan = matches!(state, Ok(Some(CredentialState::NoPlan)));
        if !no_plan
            && let Some(mut payload) =
                carried(provider, entry, previous, now, max_age, in_use_max_age)
            && !plans
                .for_login(provider, Some(&entry.name), now.timestamp_millis())
                .any(|plan| plan.pending(&payload, now))
        {
            payload.credential.carried = true;
            slots.push(Some(stored(payload, entry, reader)));
            continue;
        }
        let hold = matches!(state, Ok(None))
            .then(|| holds.until(provider, entry.account_digest().as_deref()))
            .flatten();
        let stagger = Duration::from_millis(config.stagger_ms).saturating_mul(asks.len() as u32);
        let (text, fetch) = (entry.text.clone(), reader.fetch);
        asks.push((
            slots.len(),
            i,
            std::thread::spawn(move || {
                if let Some(until) = hold {
                    return Err(RateLimited::held(crate::provider_label(provider), until).into());
                }
                if !stagger.is_zero() {
                    std::thread::sleep(stagger);
                }
                fetch(&text, timeout, now)
            }),
        ));
        slots.push(None);
    }

    let live_digest = matched.map_or_else(
        || {
            live.account
                .as_deref()
                .map(inferfolio::usage::account_digest)
        },
        StoredCredential::account_digest,
    );
    // Kept off the payloads: an account named there is shared with the fleet.
    let live_holder = live_digest.clone().or_else(|| {
        (reader.hold.as_ref()?.account)()
            .as_deref()
            .map(inferfolio::usage::account_digest)
    });
    let asked = match (&reader.hold, holds.until(provider, live_holder.as_deref())) {
        (Some(live), Some(until)) => (live.check)(now)
            .and_then(|()| Err(RateLimited::held(crate::provider_label(provider), until).into())),
        _ => live_fetch(),
    };
    // A login switched since it was read above would file one account's
    // figures under the other's name.
    let asked = asked.and_then(|payloads| {
        let other = |p: &ProviderPayload| {
            let sent = p.credential.account_digest.as_ref();
            sent.zip(live_digest.as_ref())
                .is_some_and(|(sent, read)| sent != read)
        };
        anyhow::ensure!(
            !payloads.iter().any(other),
            "the login changed during the refresh"
        );
        Ok(payloads)
    });
    if let Err(e) = &asked {
        told.extend(live_holder.zip(RateLimited::until(e)));
    }
    let (mut payloads, mut errors) = crate::fetch::settle(provider, asked);
    // A live login that matches nothing may still be one of the stored
    // credentials read beside it. With no identity to rule that out, or an
    // unverified entry it could be, it stays out of the combined figure.
    let may_be_stored = matched.is_none()
        && !read.entries.is_empty()
        && (live.account.is_none() || read.entries.iter().any(|e| !e.verified()));
    for payload in &mut payloads {
        payload.credential.active = Some(true);
        payload.credential.name = matched.map(|e| e.name.clone());
        payload.credential.label = matched.and_then(|e| e.label.clone());
        payload.credential.account_digest = live_digest.clone();
        if may_be_stored {
            payload.credential.plan_weight = None;
        }
    }
    for error in &mut errors {
        error.active = true;
        error.credential = matched.map(|e| e.name.clone());
        error.account_digest = live_digest.clone();
    }

    for (slot, i, handle) in asks {
        let entry = &read.entries[i];
        match handle
            .join()
            .unwrap_or_else(|_| Err(anyhow::anyhow!("thread panicked")))
        {
            Ok(payload) => slots[slot] = Some(stored(payload, entry, reader)),
            Err(e) => {
                told.extend(entry.account_digest().zip(RateLimited::until(&e)));
                // Named in the message itself: every frontend already draws an
                // error as provider and message, and "Claude: 401" beside a
                // healthy panel reads as the live login failing.
                let mut error = ProviderFetchError::new(
                    provider.to_string(),
                    &format!("{}: {e:#}", entry.name),
                );
                error.credential = Some(entry.name.clone());
                error.account_digest = entry.account_digest();
                errors.push(error);
            }
        }
    }
    payloads.extend(slots.into_iter().flatten());
    Holds::record(&config.cache_file, provider, &told);
    (payloads, errors)
}

/// A payload made a stored credential's.
fn stored(
    mut payload: ProviderPayload,
    entry: &StoredCredential,
    reader: &StoreReader,
) -> ProviderPayload {
    if let Some(weigh) = reader.weigh.filter(|_| entry.verified()) {
        payload.credential.plan_weight = weigh(
            &entry.text,
            entry.seat_tier.as_deref(),
            entry.user_rate_limit_tier.as_deref(),
        );
    }
    payload.credential.name = Some(entry.name.clone());
    payload.credential.active = Some(false);
    payload.credential.label = entry.label.clone();
    payload.credential.account_digest = entry.account_digest();
    payload
}

/// The last payload a stored credential produced, when it is still worth
/// serving: asked within `max_age` (`in_use_max_age` while it is
/// [`in_use`]), a live answer rather than a fallback, and with no window that
/// has reset since it was asked.
///
/// And only while the name still holds the same account: a name re-captured
/// for another account would otherwise carry the old one's figures.
fn carried(
    provider: &str,
    entry: &StoredCredential,
    previous: &[ProviderPayload],
    now: DateTime<Utc>,
    max_age: chrono::Duration,
    in_use_max_age: chrono::Duration,
) -> Option<ProviderPayload> {
    let payload = previous.iter().find(|p| {
        p.provider.eq_ignore_ascii_case(provider)
            && p.credential.name.as_deref() == Some(entry.name.as_str())
            && p.credential.account_digest.is_some()
            && p.credential.account_digest == entry.account_digest()
            && !p.stale
            && !p.has_error()
            && p.credential.state.is_none()
    })?;
    let usage = payload.usage.as_ref()?;
    let asked = DateTime::parse_from_rfc3339(usage.updated_at.as_deref()?)
        .ok()?
        .with_timezone(&Utc);
    let max_age = if in_use(usage) {
        in_use_max_age
    } else {
        max_age
    };
    if now - asked >= max_age || asked > now {
        return None;
    }
    let reset_since = crate::snapshot::rolled_over(std::slice::from_ref(payload), asked, now);
    (!reset_since).then(|| payload.clone())
}

/// Whether a credential's 5-hour window says something is spending from it.
fn in_use(usage: &crate::UsageSnapshot) -> bool {
    [&usage.primary, &usage.secondary, &usage.tertiary]
        .into_iter()
        .flatten()
        .chain(
            usage
                .extra_rate_windows
                .iter()
                .filter_map(|e| e.window.as_ref()),
        )
        .any(|w| {
            w.window_minutes == Some(SESSION_WINDOW_MINUTES)
                && w.used_percent
                    .is_some_and(|used| used > IN_USE_SESSION_PERCENT)
        })
}

// ---------------------------------------------------------------------------
// --doctor
// ---------------------------------------------------------------------------

/// What `--doctor` says about the store: one line for a store that is off,
/// absent or refused, and one validated line per stored credential.
///
/// Validated, not statted, under the same rule as the Credentials section:
/// each line runs the parse, digest, expiry and scope checks the fetch makes,
/// offline, so a green line is a credential the next fetch will ask about.
pub fn doctor_checks(config: &TokenGaugeConfig, now: DateTime<Utc>) -> Vec<DoctorCheck> {
    checks_with(config, now, crate::providers::store_reader)
}

fn checks_with(
    config: &TokenGaugeConfig,
    now: DateTime<Utc>,
    reader_for: impl Fn(&str) -> Option<&'static StoreReader>,
) -> Vec<DoctorCheck> {
    let check = |label: String, ok: bool, detail: String| DoctorCheck { label, ok, detail };
    let Some(store) = config.credentials.store_root() else {
        return vec![check(
            "credential store".into(),
            true,
            "off ([credentials] store is empty)".into(),
        )];
    };
    let label = format!("credential store: {}", store.display());
    if !store.exists() {
        return vec![check(
            label,
            true,
            "none there - remuda is not in use, or keeps its store elsewhere".into(),
        )];
    }
    if !store.is_dir() {
        return vec![check(label, false, "not a directory".into())];
    }
    if let Err(why) = private(&store, Guard::Writes) {
        return vec![check(label, false, format!("refused: {why}"))];
    }
    let mut out = vec![check(label, true, String::new())];
    if let Err(why) = crate::planned::Plans::read(&store) {
        out.push(check(
            "planned resets".into(),
            false,
            format!(".planned-resets.json: {why}"),
        ));
    }
    for provider in crate::stored_providers() {
        if !config.providers.is_enabled(provider) {
            continue;
        }
        let Some(reader) = reader_for(provider) else {
            continue;
        };
        let read = read_provider(&store, provider);
        if let Some(why) = read.refused {
            out.push(check(
                format!("{provider} store"),
                false,
                format!("refused: {why}"),
            ));
            continue;
        }
        let live = (reader.live)();
        let resolved = resolve(Some(&live), &read.entries, reader.tokens);
        for (i, entry) in read.entries.iter().enumerate() {
            let label = format!("{provider}/{}", entry.name);
            if Some(i) == resolved.live {
                let detail = if entry.verified() {
                    "active - read from the CLI's own login"
                } else {
                    "active, but its sidecar names other tokens - remuda confirms whose on its next run"
                };
                out.push(check(label, true, detail.into()));
                continue;
            }
            if resolved
                .duplicates
                .iter()
                .any(|(name, _)| *name == entry.name)
            {
                continue;
            }
            if !entry.verified() {
                out.push(check(
                    label,
                    false,
                    "unverified - its sidecar names other tokens; remuda re-identifies it on its next run".into(),
                ));
                continue;
            }
            match (reader.check)(&entry.text, now) {
                Ok(None) => out.push(check(label, true, "inactive".into())),
                Ok(Some(CredentialState::Expired)) => out.push(check(
                    label,
                    false,
                    "access token expired - remuda's timer refreshes it (`remuda refresh`)".into(),
                )),
                Ok(Some(CredentialState::NoPlan)) => out.push(check(
                    label,
                    true,
                    "no plan - its account has no subscription, so it is not asked".into(),
                )),
                Ok(Some(state)) => out.push(check(label, false, format!("{state:?}"))),
                Err(e) => out.push(check(label, false, format!("{e:#}"))),
            }
        }
        for (name, why) in read.skipped.iter().chain(resolved.duplicates.iter()) {
            out.push(check(
                format!("{provider}/{name}"),
                false,
                format!("skipped: {why}"),
            ));
        }
        if resolved.live.is_none() && !read.entries.is_empty() && live != LiveLogin::default() {
            out.push(check(
                format!("{provider} live login"),
                true,
                "matches no stored credential - drawn on its own".into(),
            ));
        }
    }
    out
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// remuda files a key under the first 16 hex digits of its SHA-256.
    #[test]
    fn a_key_is_filed_as_remuda_files_it() {
        let login = key_login(Some(" sk-aaaa1234\n".into()));
        assert_eq!(login.tokens.access.as_deref(), Some("sk-aaaa1234"));
        let account = login.account.unwrap();
        assert_eq!(account, inferfolio::accounts::api_key("sk-aaaa1234"));
        assert_eq!(account.len(), "key-".len() + 16);
        assert!(!account.contains("aaaa"));
        assert_eq!(key_login(Some("  ".into())), LiveLogin::default());
        assert_eq!(stored_key(r#"{"key": " k "}"#).unwrap(), "k");
        assert!(stored_key(r#"{"key": ""}"#).is_err());
        assert!(check_stored_key("[]", Utc::now()).is_err());
    }

    pub(crate) fn temp_store(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "tg-store-{tag}-{}-{}",
            std::process::id(),
            crate::now_ms()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        set_mode(&dir, 0o700);
        dir
    }

    #[cfg(unix)]
    pub(crate) fn set_mode(path: &Path, mode: u32) {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
    }

    #[cfg(not(unix))]
    pub(crate) fn set_mode(_path: &Path, _mode: u32) {}

    /// Write a credential and its sidecar the way remuda does: the file at
    /// 0600, and a digest over its exact bytes.
    pub(crate) fn put(store: &Path, provider: &str, name: &str, creds: &str, account: &str) {
        let dir = store.join(provider);
        std::fs::create_dir_all(&dir).unwrap();
        set_mode(&dir, 0o700);
        let path = dir.join(format!("{name}.json"));
        std::fs::write(&path, creds).unwrap();
        set_mode(&path, 0o600);
        let meta = serde_json::json!({
            "accountId": account,
            "email": format!("{account}@example.com"),
            "capturedAt": 1,
            "label": format!("{name} label"),
            "credsDigest": inferfolio::credentials::digest(creds.as_bytes()),
        });
        let meta_path = dir.join(format!("{name}.meta.json"));
        std::fs::write(&meta_path, serde_json::to_string(&meta).unwrap()).unwrap();
        set_mode(&meta_path, 0o600);
    }

    /// Give a sidecar `put` wrote the `oauthAccount` remuda restores on a
    /// switch, as its value.
    fn put_account(store: &Path, provider: &str, name: &str, account: serde_json::Value) {
        let meta_path = store.join(provider).join(format!("{name}.meta.json"));
        let mut meta: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&meta_path).unwrap()).unwrap();
        meta["oauthAccount"] = account;
        std::fs::write(&meta_path, serde_json::to_string(&meta).unwrap()).unwrap();
        set_mode(&meta_path, 0o600);
    }

    fn tokens_of(text: &str) -> LoginTokens {
        let v: serde_json::Value = serde_json::from_str(text).unwrap();
        LoginTokens {
            access: v["access"].as_str().map(str::to_string),
            refresh: v["refresh"].as_str().map(str::to_string),
        }
    }

    fn creds(access: &str, refresh: &str) -> String {
        format!(r#"{{"access":"{access}","refresh":"{refresh}"}}"#)
    }

    fn entry(name: &str, account: Option<&str>, access: &str, refresh: &str) -> StoredCredential {
        StoredCredential {
            name: name.into(),
            text: creds(access, refresh),
            account_id: account.map(str::to_string),
            label: None,
            seat_tier: None,
            user_rate_limit_tier: None,
        }
    }

    fn live(access: &str, refresh: &str, account: Option<&str>) -> LiveLogin {
        LiveLogin {
            tokens: LoginTokens {
                access: Some(access.into()),
                refresh: Some(refresh.into()),
            },
            account: account.map(str::to_string),
        }
    }

    #[test]
    fn the_store_is_listed_by_credential_file_and_nothing_else() {
        let store = temp_store("listing");
        put(&store, "claude", "work", "{}", "u-1");
        put(&store, "claude", "perso", "{}", "u-2");
        let dir = store.join("claude");
        std::fs::write(dir.join(".set-aside-u-1-5.json"), "{}").unwrap();
        std::fs::write(dir.join("orphan.meta.json"), "{}").unwrap();
        std::fs::write(dir.join("notes.txt"), "").unwrap();
        std::fs::write(store.join(".last-switch.json"), r#"{"claude": 42}"#).unwrap();

        assert_eq!(credential_names(&store, "claude"), ["perso", "work"]);
        assert!(credential_names(&store, "codex").is_empty());
        assert_eq!(last_switch_ms(&store, "claude"), Some(42));
        assert_eq!(last_switch_ms(&store, "codex"), None);
        let _ = std::fs::remove_dir_all(&store);
    }

    #[test]
    fn a_seat_tier_is_read_off_a_sidecar_written_for_these_tokens() {
        let store = temp_store("seat-tier");
        let seated = |tier: &str| {
            serde_json::json!({
                "accountUuid": "u",
                "seatTier": tier,
                "organizationRateLimitTier": "default_raven",
                "userRateLimitTier": " default_claude_max_5x ",
            })
        };
        put(&store, "claude", "work", r#"{"a":1}"#, "u-1");
        put_account(&store, "claude", "work", seated(" team_tier_1 "));
        put(&store, "claude", "moved", r#"{"b":1}"#, "u-2");
        put_account(&store, "claude", "moved", seated("team_tier_1"));
        let path = store.join("claude/moved.json");
        std::fs::write(&path, r#"{"b":2}"#).unwrap();
        set_mode(&path, 0o600);
        put(&store, "claude", "odd", r#"{"c":1}"#, "u-3");
        put_account(&store, "claude", "odd", serde_json::json!("not an object"));
        put(&store, "claude", "plain", r#"{"d":1}"#, "u-4");
        put_account(
            &store,
            "claude",
            "plain",
            serde_json::json!({"seatTier": null}),
        );

        let read = read_provider(&store, "claude");
        let entry = |name: &str| {
            read.entries
                .iter()
                .find(|e| e.name == name)
                .unwrap_or_else(|| panic!("{name} was not read: {:?}", read.skipped))
        };
        let tier = |name: &str| entry(name).seat_tier.clone();
        assert_eq!(tier("work").as_deref(), Some("team_tier_1"));
        assert_eq!(
            entry("work").user_rate_limit_tier.as_deref(),
            Some("default_claude_max_5x")
        );
        assert_eq!(
            tier("moved"),
            None,
            "a seat tier from other tokens' sidecar"
        );
        assert_eq!(entry("moved").user_rate_limit_tier, None);
        assert_eq!(tier("odd"), None);
        assert_eq!(tier("plain"), None);
        assert_eq!(entry("plain").user_rate_limit_tier, None);
        let _ = std::fs::remove_dir_all(&store);
    }

    #[test]
    fn a_sidecar_written_for_other_tokens_is_not_trusted() {
        let store = temp_store("digest");
        put(&store, "claude", "work", r#"{"a":1}"#, "u-1");
        // The credential moved on and the sidecar did not: the crash between
        // remuda's two renames.
        let path = store.join("claude/work.json");
        std::fs::write(&path, r#"{"a":2}"#).unwrap();
        set_mode(&path, 0o600);
        put(&store, "claude", "perso", r#"{"b":1}"#, "u-2");

        let read = read_provider(&store, "claude");
        let work = read.entries.iter().find(|e| e.name == "work").unwrap();
        assert!(!work.verified());
        assert_eq!(
            work.label, None,
            "a label from another credential's sidecar"
        );
        let perso = read.entries.iter().find(|e| e.name == "perso").unwrap();
        assert_eq!(perso.account_id.as_deref(), Some("u-2"));
        assert_eq!(perso.label.as_deref(), Some("perso label"));
        let _ = std::fs::remove_dir_all(&store);
    }

    #[test]
    fn a_sidecar_from_before_the_digest_is_trusted() {
        let store = temp_store("legacy");
        put(&store, "claude", "work", "{}", "u-1");
        std::fs::write(
            store.join("claude/work.meta.json"),
            r#"{"accountId":"u-1","email":"x","capturedAt":1}"#,
        )
        .unwrap();
        let read = read_provider(&store, "claude");
        assert_eq!(read.entries[0].account_id.as_deref(), Some("u-1"));
        let _ = std::fs::remove_dir_all(&store);
    }

    #[test]
    fn an_entry_that_cannot_be_read_is_skipped_and_named() {
        let store = temp_store("skipped");
        put(&store, "claude", "work", "{}", "u-1");
        put(&store, "claude", "bad", "not json", "u-2");
        let lonely = store.join("claude/lonely.json");
        std::fs::write(&lonely, "{}").unwrap();
        set_mode(&lonely, 0o600);

        let read = read_provider(&store, "claude");
        assert_eq!(read.entries.len(), 1);
        let why: BTreeMap<_, _> = read.skipped.into_iter().collect();
        assert_eq!(why["lonely"], "it has no lonely.meta.json");
        assert_eq!(why["bad"], "it is not valid JSON");
        let _ = std::fs::remove_dir_all(&store);
    }

    #[cfg(unix)]
    #[test]
    fn a_store_others_can_reach_is_refused() {
        let store = temp_store("private");
        put(&store, "claude", "work", "{}", "u-1");
        put(&store, "claude", "open", "{}", "u-2");
        set_mode(&store.join("claude/open.json"), 0o644);

        let read = read_provider(&store, "claude");
        assert_eq!(read.entries.len(), 1);
        assert!(read.skipped[0].1.contains("open to others"), "{read:?}");
        let _ = std::fs::remove_file(store.join("claude/open.json"));

        put(&store, "claude", "forged", "{}", "u-3");
        set_mode(&store.join("claude/forged.meta.json"), 0o666);
        let read = read_provider(&store, "claude");
        assert!(
            read.skipped
                .iter()
                .any(|(n, why)| n == "forged" && why.contains("writable by others")),
            "{read:?}"
        );

        set_mode(&store.join("claude"), 0o777);
        let read = read_provider(&store, "claude");
        assert!(read.entries.is_empty());
        assert!(
            read.refused
                .as_deref()
                .unwrap()
                .contains("writable by others"),
            "{read:?}"
        );
        set_mode(&store.join("claude"), 0o700);
        let _ = std::fs::remove_dir_all(&store);
    }

    #[test]
    fn a_missing_store_is_no_store() {
        let read = read_provider(Path::new("/nonexistent/tg-store"), "claude");
        assert!(read.entries.is_empty() && read.skipped.is_empty() && read.refused.is_none());
    }

    #[test]
    fn the_live_login_is_found_by_token_before_identity() {
        let entries = [
            entry("perso", Some("u-2"), "a-2", "r-2"),
            entry("work", Some("u-1"), "a-1", "r-1"),
        ];
        // The sidecar says u-2, the tokens say work: tokens are proof.
        let found = resolve(Some(&live("a-1", "r-1", Some("u-2"))), &entries, tokens_of);
        assert_eq!(found.live, Some(1));
        assert_eq!(found.others, [0]);

        // Rotated since the switcher's last copy: identity decides.
        let found = resolve(Some(&live("a-9", "r-9", Some("u-1"))), &entries, tokens_of);
        assert_eq!(found.live, Some(1));

        // Nothing matches: every entry is read on its own.
        let found = resolve(Some(&live("a-9", "r-9", None)), &entries, tokens_of);
        assert_eq!(found.live, None);
        assert_eq!(found.others, [0, 1]);
    }

    #[test]
    fn an_unverified_entry_is_never_matched_by_identity() {
        let entries = [entry("work", None, "a-1", "r-1")];
        let found = resolve(Some(&live("a-9", "r-9", Some("u-1"))), &entries, tokens_of);
        assert_eq!(found.live, None);
        // Its own tokens are still proof of which login it is.
        let found = resolve(Some(&live("a-1", "r-9", None)), &entries, tokens_of);
        assert_eq!(found.live, Some(0));
    }

    #[test]
    fn two_entries_for_one_account_are_read_once() {
        let entries = [
            entry("a-copy", Some("u-1"), "a-1", "r-1"),
            entry("perso", Some("u-2"), "a-2", "r-2"),
            entry("work", Some("u-1"), "a-3", "r-3"),
        ];
        let found = resolve(None, &entries, tokens_of);
        assert_eq!(found.others, [0, 1]);
        assert_eq!(
            found.duplicates,
            [("work".to_string(), "the same account as a-copy".to_string())]
        );

        // The one the live login is stands for the account.
        let found = resolve(Some(&live("a-3", "r-3", None)), &entries, tokens_of);
        assert_eq!(found.live, Some(2));
        assert_eq!(found.others, [1]);
        assert_eq!(found.duplicates[0].0, "a-copy");
    }

    #[test]
    fn one_account_on_two_organizations_is_two_logins() {
        let entries = [
            entry("perso", Some("u-1__o-perso"), "a-1", "r-1"),
            entry("team", Some("u-1__o-team"), "a-2", "r-2"),
        ];
        let found = resolve(
            Some(&live("a-9", "r-9", Some("u-1__o-team"))),
            &entries,
            tokens_of,
        );
        assert_eq!(found.live, Some(1));
        assert_eq!(found.others, [0]);
        assert!(found.duplicates.is_empty());
    }

    #[test]
    fn a_store_keyed_before_organizations_still_finds_the_live_login() {
        let entries = [
            entry("perso", Some("u-2"), "a-2", "r-2"),
            entry("work", Some("u-1"), "a-1", "r-1"),
        ];
        let found = resolve(
            Some(&live("a-9", "r-9", Some("u-1__o-team"))),
            &entries,
            tokens_of,
        );
        assert_eq!(found.live, Some(1));
    }

    fn nobody() -> LiveLogin {
        LiveLogin::default()
    }

    /// Claude's own parsing and checks, with a live login that is nobody's: a
    /// test never reads the developer's login or keychain.
    const FAKE_CLAUDE: StoreReader = StoreReader {
        live: nobody,
        live_is_cheap: false,
        tokens: crate::claude::stored_tokens,
        fetch: crate::claude::fetch_stored,
        check: crate::claude::check_stored,
        weigh: Some(crate::claude::stored_weight),
        hold: None,
    };

    fn claude_creds(expires_ms: i64) -> String {
        format!(
            r#"{{"claudeAiOauth":{{"accessToken":"tg-test-{expires_ms}","refreshToken":"tg-test-r-{expires_ms}","expiresAt":{expires_ms},"scopes":["user:profile"]}}}}"#
        )
    }

    #[test]
    fn doctor_reports_invalid_plans_without_disclosing_their_contents() {
        let store = temp_store("plan-doctor");
        let mut config = TokenGaugeConfig::default();
        config.credentials.store = store.clone();
        let check = || {
            checks_with(&config, Utc::now(), |_| None)
                .into_iter()
                .find(|c| c.label == "planned resets")
        };
        assert!(check().is_none());
        let file = store.join(".planned-resets.json");
        std::fs::write(&file, "private-value").unwrap();
        set_mode(&file, 0o600);
        let invalid = check().unwrap();
        assert!(!invalid.ok);
        assert!(invalid.detail.contains("invalid"));
        assert!(!invalid.detail.contains("private-value"));
        std::fs::write(&file, "[]").unwrap();
        assert!(check().is_none());
        #[cfg(unix)]
        {
            set_mode(&file, 0o644);
            assert!(!check().unwrap().ok);
        }
        std::fs::remove_dir_all(store).unwrap();
    }

    /// Validated, not statted: an expired or unverified credential is a red
    /// line, and one the next fetch would ask about is a green one.
    #[test]
    fn the_doctor_validates_every_stored_credential() {
        let store = temp_store("doctor");
        let now = Utc::now();
        let soon = now.timestamp_millis() + 3_600_000;
        let gone = now.timestamp_millis() - 1;
        put(&store, "claude", "fine", &claude_creds(soon), "tg-test-u-1");
        put(
            &store,
            "claude",
            "stale",
            &claude_creds(gone),
            "tg-test-u-2",
        );
        put(
            &store,
            "claude",
            "moved",
            &claude_creds(soon + 1),
            "tg-test-u-3",
        );
        let moved = store.join("claude/moved.json");
        std::fs::write(&moved, claude_creds(soon + 2)).unwrap();
        set_mode(&moved, 0o600);
        put(
            &store,
            "claude",
            "twin",
            &claude_creds(soon + 3),
            "tg-test-u-1",
        );

        let mut config = TokenGaugeConfig::default();
        config.credentials.store = store.clone();
        config.providers.codex = Some(false);
        let checks = checks_with(&config, now, |_| Some(&FAKE_CLAUDE));
        let line = |name: &str| {
            checks
                .iter()
                .find(|c| c.label == format!("claude/{name}"))
                .unwrap_or_else(|| panic!("no line for {name}"))
        };
        assert!(line("fine").ok, "{}", line("fine").detail);
        assert!(!line("stale").ok && line("stale").detail.contains("expired"));
        assert!(!line("moved").ok && line("moved").detail.contains("unverified"));
        assert!(!line("twin").ok && line("twin").detail.contains("same account as fine"));
        assert!(
            checks.iter().all(|c| !c.detail.contains("tg-test-")),
            "a token reached the report"
        );

        #[cfg(unix)]
        {
            set_mode(&store, 0o777);
            let refused = checks_with(&config, now, |_| Some(&FAKE_CLAUDE));
            assert!(
                !refused[0].ok && refused[0].detail.starts_with("refused"),
                "{}",
                refused[0].detail
            );
            set_mode(&store, 0o700);
        }

        config.credentials.store = PathBuf::new();
        assert!(doctor_checks(&config, now)[0].detail.starts_with("off"));
        config.credentials.store = store.join("absent");
        let absent = doctor_checks(&config, now);
        assert!(absent[0].ok && absent.len() == 1);
        let _ = std::fs::remove_dir_all(&store);
    }

    // -----------------------------------------------------------------------
    // fetch_provider
    // -----------------------------------------------------------------------

    fn fake_live() -> LiveLogin {
        live("a-work", "r-work", Some("u-work"))
    }

    /// Answers from the credential's own text: `"fail"` errors, `"expired"`
    /// comes back in that state, anything else is asked and answers `fetched`.
    fn fake_fetch(text: &str, _: Duration, now: DateTime<Utc>) -> Result<ProviderPayload> {
        let access = tokens_of(text).access.unwrap_or_default();
        if access == "fail" {
            anyhow::bail!("Claude rate-limited - try again shortly");
        }
        let mut payload = ProviderPayload::live("claude", "fetched", crate::UsageSnapshot::at(now));
        if access == "expired" {
            payload.credential.state = Some(CredentialState::Expired);
        }
        payload.credential.plan_weight = Some(5.0);
        Ok(payload)
    }

    /// Claude's seats over the 5x every fake credential's token reads as.
    fn fake_weigh(text: &str, seat_tier: Option<&str>, user_tier: Option<&str>) -> Option<f64> {
        crate::claude::stored_weight(text, seat_tier, user_tier).or(Some(5.0))
    }

    fn fake_check(_: &str, _: DateTime<Utc>) -> Result<Option<CredentialState>> {
        Ok(None)
    }

    const FAKE: StoreReader = StoreReader {
        live: fake_live,
        live_is_cheap: false,
        tokens: tokens_of,
        fetch: fake_fetch,
        check: fake_check,
        weigh: Some(fake_weigh),
        hold: None,
    };

    fn live_payload() -> Result<Vec<ProviderPayload>> {
        let mut payload =
            ProviderPayload::live("claude", "oauth", crate::UsageSnapshot::at(Utc::now()));
        payload.credential.plan_weight = Some(20.0);
        Ok(vec![payload])
    }

    fn store_with_every_kind(tag: &str) -> (PathBuf, TokenGaugeConfig) {
        let store = temp_store(tag);
        put(
            &store,
            "claude",
            "work",
            &creds("a-work", "r-work"),
            "u-work",
        );
        put(
            &store,
            "claude",
            "perso",
            &creds("a-perso", "r-perso"),
            "u-perso",
        );
        put(
            &store,
            "claude",
            "broken",
            &creds("fail", "r-fail"),
            "u-broken",
        );
        put(&store, "claude", "old", &creds("expired", "r-old"), "u-old");
        put(
            &store,
            "claude",
            "moved",
            &creds("a-moved", "r-moved"),
            "u-moved",
        );
        let moved = store.join("claude/moved.json");
        std::fs::write(&moved, creds("a-moved-2", "r-moved-2")).unwrap();
        set_mode(&moved, 0o600);
        let mut config = TokenGaugeConfig::default();
        config.credentials.store = store.clone();
        config.timeout_secs = 1;
        config.cache_file = store.join("tokengauge-usage.json");
        (store, config)
    }

    fn named<'a>(payloads: &'a [ProviderPayload], name: &str) -> &'a ProviderPayload {
        payloads
            .iter()
            .find(|p| p.credential.name.as_deref() == Some(name))
            .unwrap_or_else(|| panic!("no payload for {name}"))
    }

    #[test]
    fn figures_of_a_login_switched_to_meanwhile_are_not_filed_under_the_old_name() {
        let (store, config) = store_with_every_kind("switched");
        let fetch = |account: &str| {
            let digest = inferfolio::usage::account_digest(account);
            fetch_provider("claude", &FAKE, &config, &[], || {
                let mut payloads = live_payload()?;
                payloads[0].credential.account_digest = Some(digest);
                Ok(payloads)
            })
        };
        let (payloads, errors) = fetch("u-work");
        assert_eq!(named(&payloads, "work").credential.active, Some(true));
        assert!(errors.iter().all(|e| !e.active));

        let (payloads, errors) = fetch("u-perso");
        assert!(payloads.iter().all(|p| p.credential.active == Some(false)));
        let live = errors.iter().find(|e| e.active).expect("the live error");
        assert_eq!(live.credential.as_deref(), Some("work"));
        assert!(live.message.contains("login changed"), "{}", live.message);
        let _ = std::fs::remove_dir_all(store);
    }

    #[test]
    fn every_stored_credential_comes_through_named_and_in_its_state() {
        let (store, config) = store_with_every_kind("fetch");
        let (payloads, errors) = fetch_provider("claude", &FAKE, &config, &[], live_payload);

        // The live login is work's, and work's stored copy is never asked.
        assert_eq!(payloads[0].credential.name.as_deref(), Some("work"));
        assert_eq!(payloads[0].credential.active, Some(true));
        assert_eq!(payloads[0].credential.label.as_deref(), Some("work label"));
        assert_eq!(payloads[0].source.as_deref(), Some("oauth"));
        assert_eq!(
            payloads
                .iter()
                .filter(|p| p.credential.name.as_deref() == Some("work"))
                .count(),
            1
        );

        let perso = named(&payloads, "perso");
        assert_eq!(perso.credential.active, Some(false));
        assert_eq!(perso.source.as_deref(), Some("fetched"));
        assert_eq!(
            named(&payloads, "old").credential.state,
            Some(CredentialState::Expired)
        );
        let moved = named(&payloads, "moved");
        assert_eq!(moved.credential.state, Some(CredentialState::Unverified));
        assert_eq!(moved.credential.label, None);

        // A failure is an error attributed to its credential, not a payload.
        assert_eq!(errors.len(), 1);
        assert_eq!(errors[0].credential.as_deref(), Some("broken"));
        assert!(
            errors[0].message.starts_with("broken: "),
            "{}",
            errors[0].message
        );
        assert!(!errors[0].active);
        assert_eq!(
            errors[0].account_digest,
            Some(inferfolio::usage::account_digest("u-broken"))
        );
        // Store order after the live login, whatever order the threads end in.
        let order: Vec<_> = payloads
            .iter()
            .filter_map(|p| p.credential.name.as_deref())
            .collect();
        assert_eq!(order, ["work", "moved", "old", "perso"]);
        let _ = std::fs::remove_dir_all(&store);
    }

    #[test]
    fn a_planned_reset_rechecks_an_inactive_login() {
        let (store, config) = store_with_every_kind("planned-refetch");
        let now = Utc::now();
        let mut recent = ProviderPayload::live(
            "claude",
            "carried",
            crate::UsageSnapshot::at(now - chrono::Duration::minutes(1)),
        );
        recent.credential.name = Some("perso".into());
        recent.credential.active = Some(false);
        recent.credential.account_digest = Some(inferfolio::usage::account_digest("u-perso"));
        let path = store.join(".planned-resets.json");
        for (login, source) in [("work", "carried"), ("perso", "fetched")] {
            let at = now.timestamp_millis() - 1000;
            let plan = serde_json::json!([{
                "provider":"claude", "login":login, "minutes":null, "created":at-1000, "at":at
            }]);
            std::fs::write(&path, plan.to_string()).unwrap();
            set_mode(&path, 0o600);
            let (payloads, _) = fetch_provider(
                "claude",
                &FAKE,
                &config,
                std::slice::from_ref(&recent),
                live_payload,
            );
            assert_eq!(named(&payloads, "perso").source.as_deref(), Some(source));
        }
        std::fs::remove_dir_all(store).unwrap();
    }

    /// Asked recently and nothing has reset since: carried, not asked again.
    /// A window that has reset since makes the carried figures wrong however
    /// young they are.
    #[test]
    fn an_inactive_credential_is_carried_until_it_is_due() {
        let (store, config) = store_with_every_kind("carry");
        let now = Utc::now();
        let mut recent = ProviderPayload::live(
            "claude",
            "carried",
            crate::UsageSnapshot {
                primary: Some(crate::UsageWindow {
                    used_percent: Some(40),
                    reset_description: None,
                    resets_at: Some((now + chrono::Duration::hours(2)).to_rfc3339()),
                    window_minutes: Some(300),
                    burn: None,
                    opened_at: None,
                }),
                ..crate::UsageSnapshot::at(now - chrono::Duration::minutes(5))
            },
        );
        recent.credential.name = Some("perso".into());
        recent.credential.active = Some(false);
        recent.credential.account_digest = Some(inferfolio::usage::account_digest("u-perso"));

        let (payloads, _) =
            fetch_provider("claude", &FAKE, &config, &[recent.clone()], live_payload);
        assert_eq!(named(&payloads, "perso").source.as_deref(), Some("carried"));

        // Weighed as the store reads now, not as it read when it was asked.
        let mut seated = recent.clone();
        seated.credential.plan_weight = Some(6.25);
        seated.usage.as_mut().unwrap().login_method = Some("Claude Team".into());
        let (payloads, _) = fetch_provider("claude", &FAKE, &config, &[seated], live_payload);
        let perso = named(&payloads, "perso");
        assert_eq!(perso.source.as_deref(), Some("carried"));
        assert_eq!(perso.credential.plan_weight, Some(5.0));
        let cache = store.join("carried-cache.json");
        crate::window_history::record(&cache, &mut [perso.clone()], &[], now).unwrap();
        let history = crate::window_history::WindowHistory::read(
            &crate::window_history::history_path(&cache),
        )
        .unwrap();
        assert!(history.trails[0].plans.is_empty());

        // The same name, re-captured for another account, is asked afresh.
        let mut other = recent.clone();
        other.credential.account_digest = Some(inferfolio::usage::account_digest("u-someone-else"));
        let (payloads, _) = fetch_provider("claude", &FAKE, &config, &[other], live_payload);
        assert_eq!(named(&payloads, "perso").source.as_deref(), Some("fetched"));

        let mut rolled = recent.clone();
        rolled
            .usage
            .as_mut()
            .unwrap()
            .primary
            .as_mut()
            .unwrap()
            .resets_at = Some((now - chrono::Duration::minutes(1)).to_rfc3339());
        let (payloads, _) = fetch_provider("claude", &FAKE, &config, &[rolled], live_payload);
        assert_eq!(named(&payloads, "perso").source.as_deref(), Some("fetched"));

        let mut due = recent;
        due.usage.as_mut().unwrap().updated_at =
            Some((now - chrono::Duration::hours(1)).to_rfc3339());
        let (payloads, _) = fetch_provider("claude", &FAKE, &config, &[due], live_payload);
        assert_eq!(named(&payloads, "perso").source.as_deref(), Some("fetched"));
        let _ = std::fs::remove_dir_all(&store);
    }

    const HELD: StoreReader = StoreReader {
        fetch: refuse_perso,
        hold: Some(LiveHold {
            account: || Some("u-solo".into()),
            check: |_| Ok(()),
        }),
        ..FAKE
    };

    fn refused() -> anyhow::Error {
        RateLimited::held("Claude", Utc::now() + chrono::Duration::minutes(10)).into()
    }

    fn refuse_perso(text: &str, timeout: Duration, now: DateTime<Utc>) -> Result<ProviderPayload> {
        if tokens_of(text).access.as_deref() == Some("a-perso") {
            return Err(refused());
        }
        fake_fetch(text, timeout, now)
    }

    fn live_not_due() -> Result<Vec<ProviderPayload>> {
        panic!("the live login was asked during its wait")
    }

    fn message(errors: &[ProviderFetchError], name: Option<&str>) -> String {
        errors
            .iter()
            .find(|e| e.credential.as_deref() == name)
            .unwrap_or_else(|| panic!("no error for {name:?}"))
            .message
            .clone()
    }

    #[test]
    fn an_account_told_to_wait_is_not_asked_before_its_time() {
        let (store, config) = store_with_every_kind("hold");
        let (_, errors) = fetch_provider("claude", &HELD, &config, &[], || Err(refused()));
        assert!(message(&errors, Some("work")).contains("rate-limited"));

        // No figures were ever cached, and the next refresh still waits.
        let asked_anyway = StoreReader {
            fetch: fake_fetch,
            ..HELD
        };
        let (payloads, errors) =
            fetch_provider("claude", &asked_anyway, &config, &[], live_not_due);
        for name in ["work", "perso"] {
            assert!(message(&errors, Some(name)).contains("Claude rate-limited"));
            assert!(
                !payloads
                    .iter()
                    .any(|p| p.credential.name.as_deref() == Some(name))
            );
        }

        let switched = StoreReader {
            live: || live("a-perso", "r-perso", Some("u-perso")),
            ..asked_anyway
        };
        let (_, errors) = fetch_provider("claude", &switched, &config, &[], live_not_due);
        assert!(message(&errors, Some("perso")).contains("Claude rate-limited"));
        let _ = std::fs::remove_dir_all(&store);
    }

    #[test]
    fn a_login_that_cannot_be_used_says_so_and_keeps_its_wait() {
        let (store, config) = store_with_every_kind("hold-expired");
        let _ = fetch_provider("claude", &HELD, &config, &[], || Err(refused()));

        let expired = StoreReader {
            fetch: |_, _, now| {
                let mut payload =
                    ProviderPayload::live("claude", "store", crate::UsageSnapshot::at(now));
                payload.credential.state = Some(CredentialState::Expired);
                Ok(payload)
            },
            check: |_, _| Ok(Some(CredentialState::Expired)),
            hold: Some(LiveHold {
                account: || None,
                check: |_| anyhow::bail!("Claude token expired - run `claude` to log in"),
            }),
            ..HELD
        };
        let (payloads, errors) = fetch_provider("claude", &expired, &config, &[], live_not_due);
        assert!(message(&errors, Some("work")).contains("Claude token expired"));
        assert_eq!(
            named(&payloads, "perso").credential.state,
            Some(CredentialState::Expired)
        );

        let renewed = StoreReader {
            fetch: fake_fetch,
            ..HELD
        };
        let (_, errors) = fetch_provider("claude", &renewed, &config, &payloads, live_not_due);
        for name in ["work", "perso"] {
            assert!(message(&errors, Some(name)).contains("Claude rate-limited"));
        }
        let _ = std::fs::remove_dir_all(&store);
    }

    #[test]
    fn with_no_store_the_wait_is_the_signed_in_accounts() {
        let dir = temp_store("hold-solo");
        let config = TokenGaugeConfig {
            credentials: crate::CredentialsConfig::off(),
            cache_file: dir.join("tokengauge-usage.json"),
            ..TokenGaugeConfig::default()
        };
        let _ = fetch_provider("claude", &HELD, &config, &[], || Err(refused()));
        let (_, errors) = fetch_provider("claude", &HELD, &config, &[], live_not_due);
        assert!(message(&errors, None).contains("Claude rate-limited"));
        assert_eq!(errors[0].account_digest, None);

        for account in [|| Some("u-other".to_string()), || None] {
            let other = StoreReader {
                hold: Some(LiveHold {
                    account,
                    check: |_| Ok(()),
                }),
                ..HELD
            };
            let (payloads, errors) = fetch_provider("claude", &other, &config, &[], live_payload);
            assert!(errors.is_empty());
            assert_eq!(payloads[0].credential.account_digest, None);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_credential_whose_account_lost_its_plan_is_not_carried() {
        fn no_plan(_: &str, _: DateTime<Utc>) -> Result<Option<CredentialState>> {
            Ok(Some(CredentialState::NoPlan))
        }
        let reader = StoreReader {
            check: no_plan,
            ..FAKE
        };
        let (store, config) = store_with_every_kind("lapsed");
        let mut recent = ProviderPayload::live(
            "claude",
            "carried",
            crate::UsageSnapshot::at(Utc::now() - chrono::Duration::minutes(5)),
        );
        recent.credential.name = Some("perso".into());
        recent.credential.active = Some(false);
        recent.credential.account_digest = Some(inferfolio::usage::account_digest("u-perso"));

        let (payloads, _) = fetch_provider("claude", &reader, &config, &[recent], live_payload);
        assert_eq!(named(&payloads, "perso").source.as_deref(), Some("fetched"));
        let _ = std::fs::remove_dir_all(&store);
    }

    /// A 5-hour window filling while the CLI is signed in elsewhere is another
    /// machine spending from it: asked as often as the live login, not left to
    /// reach 100% inside one 30-minute carry. A weekly window says nothing
    /// about now, and a few percent is a stray request.
    #[test]
    fn an_inactive_credential_in_use_is_asked_as_often_as_the_live_login() {
        let (store, mut config) = store_with_every_kind("in-use");
        config.refresh_secs = 600;
        let now = Utc::now();
        let asked = |minutes: u32, used: u8| {
            let mut payload = ProviderPayload::live(
                "claude",
                "carried",
                crate::UsageSnapshot {
                    primary: Some(crate::UsageWindow {
                        used_percent: Some(used),
                        reset_description: None,
                        resets_at: Some((now + chrono::Duration::hours(2)).to_rfc3339()),
                        window_minutes: Some(minutes),
                        burn: None,
                        opened_at: None,
                    }),
                    ..crate::UsageSnapshot::at(now - chrono::Duration::minutes(15))
                },
            );
            payload.credential.name = Some("perso".into());
            payload.credential.active = Some(false);
            payload.credential.account_digest = Some(inferfolio::usage::account_digest("u-perso"));
            payload
        };
        let source = |config: &TokenGaugeConfig, previous: ProviderPayload| {
            let (payloads, _) = fetch_provider("claude", &FAKE, config, &[previous], live_payload);
            named(&payloads, "perso").source.clone()
        };

        assert_eq!(source(&config, asked(300, 40)).as_deref(), Some("fetched"));
        assert_eq!(source(&config, asked(300, 10)).as_deref(), Some("carried"));
        assert_eq!(
            source(&config, asked(10080, 90)).as_deref(),
            Some("carried")
        );

        // Never asked more often than inactive_refresh_secs says, either.
        config.credentials.inactive_refresh_secs = 300;
        config.refresh_secs = 3600;
        assert_eq!(
            source(&config, asked(10080, 90)).as_deref(),
            Some("fetched")
        );
        let _ = std::fs::remove_dir_all(&store);
    }

    /// The token cannot tell a premium Team seat from a standard one, so the
    /// profile the sidecar recorded decides, expired or not: a user tier
    /// naming a multiplier, else a seat tier naming the seat. One that names
    /// no known seat leaves the fetch's own weight.
    #[test]
    fn a_stored_team_seat_weighs_what_its_profile_says() {
        let (store, config) = store_with_every_kind("seat-weight");
        let seated = |tier: &str| serde_json::json!({"seatTier": tier});
        let premium = serde_json::json!({
            "seatTier": "team_tier_1",
            "organizationRateLimitTier": "default_raven",
            "userRateLimitTier": "default_claude_max_5x",
        });
        put_account(&store, "claude", "perso", premium.clone());
        put_account(&store, "claude", "old", seated("team_standard"));
        put_account(&store, "claude", "moved", premium);
        put(
            &store,
            "claude",
            "corp",
            &creds("a-corp", "r-corp"),
            "u-corp",
        );
        put_account(&store, "claude", "corp", seated("team_tier_1"));
        let (payloads, _) = fetch_provider("claude", &FAKE, &config, &[], live_payload);
        assert_eq!(named(&payloads, "perso").credential.plan_weight, Some(6.25));
        assert_eq!(named(&payloads, "old").credential.plan_weight, Some(1.25));
        assert_eq!(named(&payloads, "corp").credential.plan_weight, Some(5.0));
        assert_eq!(
            named(&payloads, "moved").credential.plan_weight,
            None,
            "a seat tier from a sidecar written for other tokens"
        );

        let unseated = StoreReader {
            weigh: None,
            ..FAKE
        };
        let (payloads, _) = fetch_provider("claude", &unseated, &config, &[], live_payload);
        assert_eq!(named(&payloads, "perso").credential.plan_weight, Some(5.0));
        let _ = std::fs::remove_dir_all(&store);
    }

    /// A live login that matches nothing, with no identity to tell it from the
    /// stored ones being read beside it, may be one of them: it stays out of
    /// the combined figure rather than counting a plan twice.
    #[test]
    fn a_live_login_that_matches_nothing_is_not_counted_twice() {
        fn anonymous() -> LiveLogin {
            live("a-env", "r-env", None)
        }
        let reader = StoreReader {
            live: anonymous,
            ..FAKE
        };
        let (store, config) = store_with_every_kind("unmatched");
        let (payloads, _) = fetch_provider("claude", &reader, &config, &[], live_payload);
        let live = &payloads[0];
        assert_eq!(live.credential.active, Some(true));
        assert_eq!(live.credential.name, None);
        assert_eq!(live.credential.plan_weight, None);
        // Every stored credential is read, work included.
        assert_eq!(named(&payloads, "work").credential.active, Some(false));
        let _ = std::fs::remove_dir_all(&store);
    }

    /// Identified, but an unverified entry could be it: still out of the total.
    #[test]
    fn an_unverified_entry_keeps_an_unmatched_live_login_out_of_the_total() {
        fn stranger() -> LiveLogin {
            live("a-new", "r-new", Some("u-new"))
        }
        let reader = StoreReader {
            live: stranger,
            ..FAKE
        };
        let (store, config) = store_with_every_kind("unverified-arm");
        let (payloads, _) = fetch_provider("claude", &reader, &config, &[], live_payload);
        assert_eq!(payloads[0].credential.plan_weight, None);

        std::fs::remove_file(store.join("claude/moved.json")).unwrap();
        let (payloads, _) = fetch_provider("claude", &reader, &config, &[], live_payload);
        assert_eq!(
            payloads[0].credential.plan_weight,
            Some(20.0),
            "an identity no entry holds is a plan of its own"
        );
        let _ = std::fs::remove_dir_all(&store);
    }

    #[test]
    fn with_no_store_the_live_login_is_still_marked_active() {
        let config = TokenGaugeConfig {
            credentials: crate::CredentialsConfig::off(),
            ..TokenGaugeConfig::default()
        };
        let (payloads, errors) = fetch_provider("claude", &FAKE, &config, &[], live_payload);
        assert_eq!(payloads.len(), 1);
        assert!(errors.is_empty());
        assert_eq!(payloads[0].credential.active, Some(true));
        assert_eq!(payloads[0].credential.name, None);
        assert_eq!(payloads[0].credential.plan_weight, Some(20.0));
    }
}
