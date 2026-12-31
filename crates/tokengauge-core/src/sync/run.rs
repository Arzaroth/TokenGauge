//! One sync cycle: publish what changed, take what the peers published, merge.

use std::collections::BTreeSet;

use super::contribution::{Contribution, DeviceRecord, OPENBOT_INPUT, content_hash};
use super::fleet::{Adoption, FleetStore, LeftOut, ObjectState, STORE_RETENTION_DAYS};
use super::hour::Hour;
use super::report::{DeviceStatus, OverlapNote, SkippedObject, SyncStatus};
use super::{SCHEMA_VERSION, crypto, store, transport};
use crate::TokenGaugeConfig;
use crate::cost::{GapScope, UsageEvent};
use crate::window_history::{SharedWindows, WindowHistory};
use anyhow::{Context, Result};
use chrono::{DateTime, Local, NaiveDate, TimeZone, Utc};
use std::path::PathBuf;

/// What a cycle produced.
pub struct SyncOutcome {
    /// Peer events for `build_report`, alongside the caller's own.
    pub events: Vec<UsageEvent>,
    pub status: SyncStatus,
    /// The merged store, so per-device totals can be taken against the same
    /// price table the report was rated with.
    pub store: FleetStore,
    /// Inputs whose read was not trusted - a transcript root of theirs
    /// could not be read. `events` carries this device's stored record for
    /// them, and the caller drops its own read of them.
    pub held: Vec<&'static str>,
    /// The calls of the caller's read that another device counted first,
    /// which the caller drops before it rates the rest.
    pub left_out: LeftOut,
}

/// Keep the durable store current, and - when sync is on - run a cycle and
/// return the peer events `build_report` should see alongside the caller's own.
///
/// The store is maintained either way. It is the only record of a day once the
/// CLI has rotated its transcript away, and history is read from it on a
/// machine that syncs with nobody; gating it on `[sync] enabled` meant a user
/// who never turned sync on had no past to look at. What sync gates is the
/// cycle: publishing, pulling, and the peer events below.
///
/// Never fails: a transport that is down leaves the durable store in place and
/// the failure in the status, because blanking the totals would be a lie in the
/// other direction. A read with `gaps` - transcripts that are there and could
/// not be read - is the same lie one level down: its missing events are not
/// zero. So it replaces nothing: it is merged into the record hour by hour
/// (`FleetStore::merge_local`), and the report counts this device from the
/// record, which then holds both what was kept and what was new.
pub fn refresh(
    config: &TokenGaugeConfig,
    local_events: &[UsageEvent],
    since: NaiveDate,
    gaps: &[PathBuf],
) -> SyncOutcome {
    refresh_scoped(config, local_events, since, gaps, GapScope::All)
}

pub(crate) fn refresh_scoped(
    config: &TokenGaugeConfig,
    local_events: &[UsageEvent],
    since: NaiveDate,
    gaps: &[PathBuf],
    gap_scope: GapScope,
) -> SyncOutcome {
    let mut status = SyncStatus {
        enabled: config.sync.enabled,
        ..Default::default()
    };

    let now = Utc::now();
    let from = window_hour(since);
    let identity = crate::device_identity(&config.cache_file);
    let device = DeviceRecord::new(&identity, &config.sync.label);

    // Unlocked beats undrawn: a filesystem that cannot lock costs only the
    // race, and costs it to every writer alike.
    let _lock = store::lock(&config.cache_file, || {}).ok();
    let (mut store, store_error) = store::load(&config.cache_file);
    status.error = store_error;

    // Peers first: whether a call of this read is another device's is
    // decided against what they published, and a source that has since
    // dropped a moved session must not keep it out of this read for a cycle.
    let mut fleet = None;
    if config.sync.enabled {
        // A store that would not parse is the more serious of the two, so it
        // keeps the slot if it already claimed it.
        match open_fleet(config, &device, &mut store, &mut status) {
            Ok(opened) => {
                if let Err(e) = pull(&device, &mut store, now, &mut status, &opened) {
                    status.error.get_or_insert(format!("{e:#}"));
                }
                fleet = Some(opened);
            }
            Err(e) => {
                status.error.get_or_insert(format!("{e:#}"));
            }
        }
    }
    let left_out = leave_out(config, &mut store, &device.id, local_events, now);

    let held = match gaps_error(gaps) {
        None => {
            store.upsert_local_leaving(
                &device,
                from,
                local_events,
                &left_out,
                now.timestamp_millis(),
            );
            Vec::new()
        }
        Some(e) => {
            status.error.get_or_insert(e);
            let deferred = store.merge_partial(
                &device,
                from,
                local_events,
                &left_out,
                now.timestamp_millis(),
            );
            let mut held = match gap_scope {
                GapScope::All => store.local_providers(&device.id),
                GapScope::Local => vec!["local"],
                GapScope::OpenBot => vec![OPENBOT_INPUT],
                GapScope::LocalAndOpenBot => vec!["local", OPENBOT_INPUT],
            };
            if !deferred.is_empty() && (config.sync.enabled || matches!(gap_scope, GapScope::All)) {
                held.extend(deferred);
                held.sort_unstable();
                held.dedup();
            }
            held
        }
    };
    if let Some(fleet) = &fleet
        && let Err(e) = publish(config, &device, &mut store, now, &mut status, fleet)
    {
        status.error.get_or_insert(format!("{e:#}"));
    }

    store.compact(now, i64::from(config.sync.retention_days));
    store.prune(now);
    if let Err(e) = store::save(&config.cache_file, &store) {
        status.error.get_or_insert(format!("{e:#}"));
    } else if config.sync.enabled {
        crate::window_history::refresh_fleet_view(
            &config.cache_file,
            &store.peer_windows(&device.id),
            now,
        );
    }

    if !config.sync.enabled {
        return SyncOutcome {
            events: store.held_events(&device.id, &held),
            status,
            store,
            held,
            left_out,
        };
    }

    status.last_pull_ms = store.last_pull_ms;
    status.last_publish_ms = store.last_publish_ms;
    status.devices = device_statuses(&store, &device.id, config, now);
    status.overlaps = store
        .overlaps()
        .into_iter()
        .map(|overlap| OverlapNote {
            date: overlap.date.to_string(),
            devices: overlap
                .devices
                .iter()
                .map(|id| label_for(&store, id))
                .collect(),
            kept: label_for(&store, &overlap.kept),
        })
        .collect();

    status.unreadable_providers = store.unreadable_providers(&device.id);

    let read = local_events.iter().filter(|event| !event.held_by(&held));
    SyncOutcome {
        events: store.synthetic_events(&device.id, from, read),
        status,
        store,
        held,
        left_out,
    }
}

/// What a read leaves out for the peers that counted it first. Nothing with
/// sync off: the report then counts this machine alone, and a call held out
/// for a peer it does not show would be counted nowhere.
///
/// A peer this device left calls out for that the store no longer holds -
/// forgotten, adopted, or of an old fleet key - takes them back, and the ones
/// older than the read window only a deep read reaches, so the backfill runs
/// again.
fn leave_out(
    config: &TokenGaugeConfig,
    store: &mut FleetStore,
    local_id: &str,
    events: &[UsageEvent],
    now: DateTime<Utc>,
) -> LeftOut {
    if !config.sync.enabled {
        return LeftOut::default();
    }
    if store.release_left_out(local_id) {
        crate::statefiles::redo_backfill(&config.cache_file);
    }
    store.left_out(local_id, events, now)
}

/// This machine's device id, for attributing the local row.
pub fn local_device_id(config: &TokenGaugeConfig) -> String {
    crate::device_identity(&config.cache_file).machine_id
}

/// What the one-time backfill found.
#[derive(Debug, Clone)]
pub struct BackfillOutcome {
    pub events: usize,
    /// The oldest day it looked for, which is the store's whole reach.
    pub since: NaiveDate,
    pub error: Option<String>,
}

/// Fill the store from every transcript still on disk, once.
///
/// A fetch reads back only to the start of the month, so a store created today
/// holds a fortnight however many months of transcripts the CLIs kept. Without
/// this, history would be empty on the day it shipped and take a year to become
/// worth opening. With it, a machine that has been coding since last autumn has
/// last autumn on the chart the first time it draws one.
///
/// Slow by construction - see [`crate::cost::read_history`] - so it is called
/// behind [`crate::statefiles::backfill_due`] and never on a poll.
pub fn backfill(config: &TokenGaugeConfig, today: NaiveDate) -> BackfillOutcome {
    let groups = crate::statefiles::backfill_groups(&config.providers.enabled_providers());
    let crate::cost::TranscriptRead {
        events,
        since,
        gaps,
        ..
    } = crate::cost::read_history(today, config.credentials.store_root())
        .with_local(&config.providers);
    let now = Utc::now();
    let identity = crate::device_identity(&config.cache_file);
    let device = DeviceRecord::new(&identity, &config.sync.label);

    let _lock = store::lock(&config.cache_file, || {}).ok();
    let (mut store, mut error) = store::load(&config.cache_file);
    // A read with gaps: what was read is merged, which loses nothing, and the
    // marker stays off so the backfill runs again whole - an hour on, not on
    // the next fetch, so a gap that lasts costs one deep read an hour.
    let gap = gaps_error(&gaps);
    let left_out = leave_out(config, &mut store, &device.id, &events, now);
    match &gap {
        None => store.backfill_local_leaving(&device, window_hour(since), &events, &left_out, now),
        Some(_) => store.merge_local_leaving(
            &device,
            window_hour(since),
            &events,
            &left_out,
            now.timestamp_millis(),
        ),
    }
    store.compact(now, i64::from(config.sync.retention_days));
    store.prune(now);
    // The marker records that the work *landed*, not that it was attempted. A
    // read that found nothing still marks - a machine with no transcripts must
    // not re-walk the tree on every fetch forever - but a store that would not
    // save has kept none of it, and marking there would leave history
    // permanently empty with the one expensive read that could fill it already
    // spent. A read with gaps is not the work landing either.
    match store::save(&config.cache_file, &store) {
        Ok(()) if gap.is_none() => {
            crate::statefiles::mark_backfill_groups(&config.cache_file, groups)
        }
        Ok(()) => {
            crate::statefiles::defer_backfill(&config.cache_file, now + chrono::Duration::hours(1))
        }
        Err(e) => {
            error.get_or_insert(format!("{e:#}"));
        }
    }
    if let Some(e) = gap {
        error.get_or_insert(e);
    }

    BackfillOutcome {
        events: events.len(),
        since,
        error,
    }
}

fn gaps_error(gaps: &[PathBuf]) -> Option<String> {
    let first = gaps.first()?;
    Some(format!(
        "transcripts under {} could not be read; this machine's history is merged, not replaced, until they can",
        first.display()
    ))
}

/// The key, the transport and our object's name, for one cycle.
struct Fleet {
    key: crypto::FleetKey,
    transport: Box<dyn transport::Transport>,
    own_name: String,
}

fn open_fleet(
    config: &TokenGaugeConfig,
    device: &DeviceRecord,
    store: &mut FleetStore,
    status: &mut SyncStatus,
) -> Result<Fleet> {
    let key = crypto::load_key(&config.cache_file)?.context(
        "no fleet key on this machine; run `--sync-init` here, or `--sync-join <key>` to join an existing fleet",
    )?;
    status.key_id = key.id_hex();
    let key_change = store.adopt_key(&key.id_hex(), &device.id);
    status.dropped = key_change
        .as_ref()
        .map(|change| change.dropped.clone())
        .unwrap_or_default();

    let transport = transport::open(&config.sync, &config.cache_file)?;
    status.transport = transport.describe();

    // Our own object under the old key is unreadable to everyone now, including
    // us. Leaving it in a shared folder is litter nothing would ever collect.
    if let Some(previous) = key_change.and_then(|change| change.previous_object) {
        let _ = transport.delete(&previous);
    }

    let own_name = key.object_name(&device.id);
    Ok(Fleet {
        key,
        transport,
        own_name,
    })
}

fn publish(
    config: &TokenGaugeConfig,
    device: &DeviceRecord,
    store: &mut FleetStore,
    now: DateTime<Utc>,
    status: &mut SyncStatus,
    fleet: &Fleet,
) -> Result<()> {
    let Fleet {
        key,
        transport,
        own_name,
    } = fleet;
    let own_name = own_name.as_str();
    let providers = syncing_providers(config);
    let history_path = crate::window_history::history_path(&config.cache_file);
    if let Some(mut contribution) = store.contribution(
        &device.id,
        now,
        &providers,
        i64::from(config.sync.retention_days),
    ) {
        if let Some(history) = WindowHistory::read(&history_path) {
            let since = now - chrono::Duration::days(i64::from(config.sync.retention_days).max(1));
            contribution.windows = SharedWindows::of(&history, &providers, since);
        }
        let hash = publish_stamp(&contribution, &transport.describe(), own_name);
        if store.published_hash != Some(hash) {
            let body =
                serde_json::to_vec(&contribution).context("could not serialise a contribution")?;
            transport.put(own_name, &key.seal(own_name, &body)?)?;
            store.published_hash = Some(hash);
            store.published_name = Some(own_name.to_string());
            store.last_publish_ms = Some(now.timestamp_millis());
            status.published = true;
        }
    }
    Ok(())
}

fn pull(
    device: &DeviceRecord,
    store: &mut FleetStore,
    now: DateTime<Utc>,
    status: &mut SyncStatus,
    fleet: &Fleet,
) -> Result<()> {
    let Fleet {
        key,
        transport,
        own_name,
    } = fleet;
    let own_name = own_name.as_str();
    let same_target = store.list_target(&transport.describe());
    let entries = transport.list()?;
    let listed: BTreeSet<String> = entries.iter().map(|entry| entry.name.clone()).collect();
    for entry in entries {
        if entry.name == own_name {
            continue;
        }
        let known = store.objects.get(&entry.name).cloned();

        // One object we cannot fetch must not end the pull. Propagating here
        // would drop every other peer's update for this cycle over a single
        // unreadable file, which is the opposite of what the durable store is
        // for. The version is deliberately not recorded, so it is retried.
        let sealed = match transport.get(&entry, known.as_ref().map(|o| o.version.as_str())) {
            Ok(sealed) => sealed,
            Err(e) => {
                status.skipped.push(SkippedObject {
                    name: entry.name,
                    reason: format!("{e:#}"),
                });
                continue;
            }
        };

        let Some(sealed) = sealed else {
            // Unchanged since we last looked. A standing rejection still gets
            // reported, or it would go quiet after the first cycle.
            if let Some(reason) = known.and_then(|o| o.reason) {
                status.skipped.push(SkippedObject {
                    name: entry.name,
                    reason,
                });
            }
            continue;
        };

        let reason = match read_peer(key, &store.retired_key_ids, &entry.name, &sealed) {
            PeerOutcome::Absorbed(contribution) => {
                store.absorb(&contribution);
                None
            }
            PeerOutcome::Ignored => None,
            PeerOutcome::Rejected(reason) => {
                status.skipped.push(SkippedObject {
                    name: entry.name.clone(),
                    reason: reason.clone(),
                });
                Some(reason)
            }
        };
        store.objects.insert(
            entry.name,
            ObjectState {
                version: entry.version,
                reason,
            },
        );
    }

    store.settle_adoptions(&device.id);
    delete_adopted_leftovers(store, &device.id, &listed, key, transport.as_ref());
    // A listing without this machine's own object is not one to delete peers
    // on the strength of: whatever hid ours may have hidden theirs. Ours is
    // put back on the next cycle, or peers would drop this machine while it
    // idles with nothing new to publish.
    let own_listed = listed.contains(own_name);
    if !own_listed {
        store.published_hash = None;
    }
    if same_target && own_listed {
        store.drop_vanished(&device.id, &listed, |id| key.object_name(id));
    }

    store.last_pull_ms = Some(now.timestamp_millis());
    Ok(())
}

/// Delete the object of every device this machine adopted that is still in
/// storage: an adoption whose delete failed, finished here. A device that has
/// written since its adoption is live and was kept by `settle_adoptions`, so
/// its object is left alone.
fn delete_adopted_leftovers(
    store: &mut FleetStore,
    local_id: &str,
    listed: &BTreeSet<String>,
    key: &crypto::FleetKey,
    transport: &dyn transport::Transport,
) {
    let adopted: Vec<String> = store
        .devices
        .get(local_id)
        .map(|slice| slice.adopted.iter().map(|a| a.id.clone()).collect())
        .unwrap_or_default();
    for id in adopted {
        let name = key.object_name(&id);
        if !store.devices.contains_key(&id)
            && listed.contains(&name)
            && transport.delete(&name).is_ok()
        {
            store.objects.remove(&name);
        }
    }
}

fn syncing_providers(config: &TokenGaugeConfig) -> Vec<String> {
    config
        .sync
        .providers
        .resolve(&config.providers.enabled_providers())
}

/// The contribution's content bound to **where** it goes.
///
/// Content alone is not enough: changing the folder, the bucket, the prefix or
/// the fleet key leaves the data identical but sends it to a different object
/// in a different place, and a device that skipped the write would never appear
/// there. The key is folded in through the object name, which is derived from
/// it.
fn publish_stamp(contribution: &Contribution, target: &str, name: &str) -> u64 {
    crate::cost::digest_u64(&[
        &content_hash(contribution).to_le_bytes(),
        target.as_bytes(),
        name.as_bytes(),
    ])
}

/// What one peer object turned out to be.
///
/// Split out of the pull loop so the decision is made once, from one decrypt,
/// and can be tested on bytes instead of only through a folder.
#[derive(Debug)]
enum PeerOutcome {
    Absorbed(Box<Contribution>),
    /// Ours, sealed under a key we have retired. Passed over in silence: it is
    /// our own past, not another fleet sharing the storage.
    Ignored,
    Rejected(String),
}

fn read_peer(key: &crypto::FleetKey, retired: &[String], name: &str, sealed: &[u8]) -> PeerOutcome {
    let plain = match key.open(name, sealed) {
        Ok(plain) => plain,
        Err(crypto::OpenError::ForeignKey { key_id }) if retired.contains(&key_id) => {
            return PeerOutcome::Ignored;
        }
        Err(e) => return PeerOutcome::Rejected(e.to_string()),
    };
    let contribution = match serde_json::from_slice::<Contribution>(&plain) {
        Ok(contribution) => contribution,
        Err(e) => return PeerOutcome::Rejected(format!("contribution did not parse: {e}")),
    };
    if contribution.schema_version > SCHEMA_VERSION {
        return PeerOutcome::Rejected(format!(
            "written by a newer TokenGauge (schema {})",
            contribution.schema_version
        ));
    }
    PeerOutcome::Absorbed(Box::new(contribution))
}

fn device_statuses(
    store: &FleetStore,
    local_id: &str,
    config: &TokenGaugeConfig,
    now: DateTime<Utc>,
) -> Vec<DeviceStatus> {
    let cutoff = i64::from(config.sync.peer_max_age_days) * 86_400_000;
    store
        .devices
        .iter()
        .map(|(id, slice)| DeviceStatus {
            device_id: id.clone(),
            label: slice.device.display().to_string(),
            hostname: slice.device.hostname.clone(),
            updated_at_ms: slice.updated_at_ms,
            is_local: id == local_id,
            stale: id != local_id && now.timestamp_millis() - slice.updated_at_ms > cutoff,
        })
        .collect()
}

fn label_for(store: &FleetStore, id: &str) -> String {
    store
        .devices
        .get(id)
        .map(|slice| slice.device.display().to_string())
        .unwrap_or_else(|| id.to_string())
}

/// The local midnight the transcript read started from, as a UTC hour.
fn window_hour(since: NaiveDate) -> Hour {
    let midnight = since.and_hms_opt(0, 0, 0).unwrap_or_default();
    let at = Local
        .from_local_datetime(&midnight)
        .single()
        .map(|dt| dt.with_timezone(&Utc))
        .unwrap_or_else(|| midnight.and_utc());
    Hour::containing(at)
}

/// Write a probe object, read it back, and remove it.
///
/// Exercises what a cycle actually needs and nothing more: write access, read
/// access, the key, and delete. The probe's name is deliberately not a valid
/// object name, so a peer mid-test lists nothing new.
pub fn test_round_trip(config: &TokenGaugeConfig) -> Result<Vec<String>> {
    let mut steps = Vec::new();
    let key = crypto::load_key(&config.cache_file)?
        .context("no fleet key on this machine; run `--sync-init` or `--sync-join <key>` first")?;
    steps.push(format!("fleet key {}", key.id_hex()));

    let transport = transport::open(&config.sync, &config.cache_file)?;
    steps.push(transport.describe());

    let device = crate::device_identity(&config.cache_file);
    let name = format!("probe-{}.tgsync", device.machine_id);
    let body = b"tokengauge sync probe";
    transport.put(&name, &key.seal(&name, body)?)?;
    steps.push("wrote a probe".to_string());

    let entry = transport::PeerEntry {
        name: name.clone(),
        version: String::new(),
        size: 0,
    };
    // The probe is removed whatever the read does, or a failed test leaves
    // litter in the user's folder that no command ever cleans up.
    let checked = (|| -> Result<()> {
        let read = transport
            .get(&entry, None)?
            .context("the probe could not be read back")?;
        let opened = key
            .open(&name, &read)
            .map_err(|e| anyhow::anyhow!("the probe did not open: {e}"))?;
        anyhow::ensure!(opened == body, "the probe read back different bytes");
        Ok(())
    })();
    let removed = transport.delete(&name);
    checked?;
    steps.push("read it back and opened it".to_string());
    removed?;
    steps.push("removed it".to_string());
    Ok(steps)
}

/// Drop a device from the fleet: delete its object and forget its buckets.
///
/// Matched on device id or label, because nobody remembers a machine id.
pub fn forget(config: &TokenGaugeConfig, wanted: &str, waiting: impl FnOnce()) -> Result<String> {
    let _lock = store::lock(&config.cache_file, waiting).ok();
    let (mut store, _) = store::load(&config.cache_file);
    let local = crate::device_identity(&config.cache_file).machine_id;
    let id = resolve_device(&store, wanted)?;
    anyhow::ensure!(
        id != local,
        "that is this machine; turn sync off in the config instead"
    );

    let label = store
        .devices
        .get(&id)
        .map(|slice| slice.device.display().to_string())
        .unwrap_or_else(|| id.clone());

    // A delete that failed used to be swallowed, reporting success while the
    // object stayed in storage and the device rejoined on the next cycle.
    if let Some(key) = crypto::load_key(&config.cache_file)? {
        let transport = transport::open(&config.sync, &config.cache_file)?;
        let name = key.object_name(&id);
        transport.delete(&name)?;
        store.objects.remove(&name);
    }
    store.devices.remove(&id);
    store::save(&config.cache_file, &store)?;
    Ok(label)
}

/// Take over a retired device's history - the same machine before a reinstall
/// gave it a new machine id - and drop it from the fleet.
///
/// Its days predating this machine's coverage move into this machine's slice
/// (see [`FleetStore::adopt`]), which is then published with everything the
/// store holds rather than the wire retention, so peers receive the history
/// too. Only once that publish lands is the retired object deleted; a delete
/// that fails is an error, and running the command again finishes the job.
pub fn adopt(config: &TokenGaugeConfig, wanted: &str, waiting: impl FnOnce()) -> Result<Adoption> {
    let _lock = store::lock(&config.cache_file, waiting).ok();
    let (mut store, error) = store::load(&config.cache_file);
    if let Some(error) = error {
        anyhow::bail!("{error}");
    }
    let local = crate::device_identity(&config.cache_file).machine_id;
    let id = resolve_device(&store, wanted)?;
    anyhow::ensure!(
        id != local,
        "that is this machine; name the old entry it replaced"
    );
    anyhow::ensure!(
        store.devices.contains_key(&local),
        "this machine has recorded nothing yet; let one fetch run first"
    );
    let adoption = store
        .adopt(&id, &local, Utc::now().timestamp_millis())
        .context("the device could not be adopted")?;

    // With sync off the fold is local: a key and a transport left in the
    // config are not an invitation to upload the whole store.
    let key = if config.sync.enabled {
        crypto::load_key(&config.cache_file)?
    } else {
        None
    };
    if let Some(key) = key {
        let transport = transport::open(&config.sync, &config.cache_file)?;
        let now = Utc::now();
        let own_name = key.object_name(&local);
        if let Some(contribution) = store.contribution(
            &local,
            now,
            &syncing_providers(config),
            STORE_RETENTION_DAYS,
        ) {
            let body =
                serde_json::to_vec(&contribution).context("could not serialise a contribution")?;
            transport
                .put(&own_name, &key.seal(&own_name, &body)?)
                .context("could not publish the adopted history; nothing was deleted")?;
            store.published_hash = Some(publish_stamp(
                &contribution,
                &transport.describe(),
                &own_name,
            ));
            store.published_name = Some(own_name);
            store.last_publish_ms = Some(now.timestamp_millis());
        }
        // Saved before the delete, so the only other copy never goes first. A
        // delete that fails here is retried by every cycle after.
        store::save(&config.cache_file, &store)?;
        let name = key.object_name(&id);
        transport.delete(&name).with_context(|| {
            format!(
                "adopted {} and saved it, but could not delete its object; the next sync cycle retries",
                adoption.device.display()
            )
        })?;
        store.objects.remove(&name);
    }
    store::save(&config.cache_file, &store)?;
    Ok(adoption)
}

/// The one device `wanted` names: by label, hostname, id, or a prefix of the
/// id at least six digits long, since a whole one is 32.
fn resolve_device(store: &FleetStore, wanted: &str) -> Result<String> {
    let prefix = (wanted.len() >= 6 && wanted.bytes().all(|b| b.is_ascii_hexdigit()))
        .then(|| wanted.to_ascii_lowercase());
    let matched: Vec<String> = store
        .devices
        .iter()
        .filter(|(id, slice)| {
            id.eq_ignore_ascii_case(wanted)
                || prefix
                    .as_ref()
                    .is_some_and(|prefix| id.starts_with(prefix.as_str()))
                || slice.device.display().eq_ignore_ascii_case(wanted)
                || slice.device.hostname.eq_ignore_ascii_case(wanted)
        })
        .map(|(id, _)| id.clone())
        .collect();

    let [id] = matched.as_slice() else {
        anyhow::bail!(
            "{} device matches '{wanted}'; known devices: {}",
            if matched.is_empty() {
                "no"
            } else {
                "more than one"
            },
            store
                .devices
                .iter()
                .map(|(id, slice)| format!("{} ({id})", slice.device.display()))
                .collect::<Vec<_>>()
                .join(", ")
        );
    };
    Ok(id.clone())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sync::contribution::{Bucket, DeviceRecord, Granularity};

    fn contribution(schema: u32) -> Contribution {
        Contribution {
            schema_version: schema,
            device: DeviceRecord {
                id: "peer".into(),
                hostname: "laptop".into(),
                label: String::new(),
                os: "linux".into(),
            },
            written_at_ms: 1,
            tz_offset_minutes: 0,
            covers_from: Hour::containing(Utc::now()).minus_days(30),
            providers: vec!["claude".into()],
            buckets: vec![Bucket {
                hour: Hour::containing(Utc::now()),
                provider: "claude".into(),
                model: "opus".into(),
                attribution: Default::default(),
                openbot: false,
                granularity: Granularity::Hour,
                login: None,
                sessions: 0,
                source: crate::cost::Source::Cli,
                tokens: Default::default(),
            }],
            days: Vec::new(),
            adopted: Vec::new(),
            windows: Default::default(),
            session_prints: Default::default(),
        }
    }

    fn sealed(key: &crypto::FleetKey, name: &str, schema: u32) -> Vec<u8> {
        let body = serde_json::to_vec(&contribution(schema)).expect("serialise");
        key.seal(name, &body).expect("seal")
    }

    #[test]
    fn every_way_a_peer_object_can_be_unusable_is_named() {
        let key = crypto::FleetKey::generate();
        let name = key.object_name("peer");
        let retired = Vec::new();

        assert!(matches!(
            read_peer(&key, &retired, &name, &sealed(&key, &name, SCHEMA_VERSION)),
            PeerOutcome::Absorbed(_)
        ));

        let mut tampered = sealed(&key, &name, SCHEMA_VERSION);
        let last = tampered.len() - 1;
        tampered[last] ^= 1;
        match read_peer(&key, &retired, &name, &tampered) {
            PeerOutcome::Rejected(why) => assert!(why.contains("authentication"), "{why}"),
            other => panic!("a tampered object must be rejected, got {other:?}"),
        }

        let not_json = key.seal(&name, b"{ not a contribution").expect("seal");
        match read_peer(&key, &retired, &name, &not_json) {
            PeerOutcome::Rejected(why) => assert!(why.contains("did not parse"), "{why}"),
            other => panic!("expected a parse rejection, got {other:?}"),
        }

        match read_peer(
            &key,
            &retired,
            &name,
            &sealed(&key, &name, SCHEMA_VERSION + 1),
        ) {
            PeerOutcome::Rejected(why) => assert!(why.contains("newer TokenGauge"), "{why}"),
            other => panic!("expected a schema rejection, got {other:?}"),
        }
    }

    #[test]
    fn our_own_retired_key_is_passed_over_but_a_strangers_is_reported() {
        let mine = crypto::FleetKey::generate();
        let old = crypto::FleetKey::generate();
        let stranger = crypto::FleetKey::generate();
        let name = mine.object_name("peer");

        let ours = sealed(&old, &name, SCHEMA_VERSION);
        assert!(matches!(
            read_peer(&mine, &[old.id_hex()], &name, &ours),
            PeerOutcome::Ignored
        ));

        let theirs = sealed(&stranger, &name, SCHEMA_VERSION);
        match read_peer(&mine, &[old.id_hex()], &name, &theirs) {
            PeerOutcome::Rejected(why) => assert!(why.contains("another fleet key"), "{why}"),
            other => panic!("a stranger's object must be reported, got {other:?}"),
        }
    }
}
