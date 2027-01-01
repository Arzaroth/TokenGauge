//! The durable record: buckets keyed by device and hour, this machine included.
//!
//! A contribution cannot be rebuilt from transcripts alone, because
//! `cost::window_start` reaches back only to the start of the current month.
//! Regenerated every cycle it would forget its own history twelve times a year,
//! and asymmetrically, since peers keep what the writer lost.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use chrono::{DateTime, FixedOffset, NaiveDate, Utc};
use serde::{Deserialize, Serialize};

use super::contribution::{
    Adopted, Bucket, BucketKey, Contribution, DayDigest, DeviceRecord, Granularity, OPENBOT_INPUT,
    Print, PrintKey, Prints, SCHEMA_VERSION, WIRE_RETENTION_DAYS, bucketize, day_digests,
    intern_provider, merge_adopted, print_key, session_prints, sort_key, syncable,
};
use super::hour::Hour;
use crate::cost::pricing::{PriceArchive, PriceTable, month_key};
use crate::cost::{Source, TokenCounts, UsageEvent};
use crate::window_history::SharedWindows;
use inferfolio::usage::export::{
    self as usage_export, Device as UsageDevice, Row as UsageRow, TypeCosts, UsageExport,
};

/// The calendar step a history series advances by.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    Day,
    Month,
}

impl Step {
    fn key(self, date: NaiveDate) -> String {
        match self {
            Step::Day => date.to_string(),
            Step::Month => month_key(date),
        }
    }
}

/// Days of buckets the local store keeps. Once a CLI rotates a transcript away
/// the store holds the only record of that day, and a bucket is small.
pub const STORE_RETENTION_DAYS: i64 = 400;

/// Days of buckets kept at hour granularity. Past this a bucket is rolled up
/// into one per UTC day, provider and model: an hourly year is most of a
/// megabyte rewritten on every fetch, and nothing reading history that far back
/// reads the hour.
///
/// Must stay wider than the widest window [`crate::cost::read_window`] re-reads
/// (31 days, on the last day of a month) and no narrower than the wire
/// retention. Narrower than the first and a re-read would land beside a
/// rolled-up copy of the same tokens instead of replacing it; narrower than the
/// second and a contribution would carry a granularity no peer has been sent
/// before.
pub const HOURLY_RETENTION_DAYS: i64 = 35;

// Both halves of that, checked at compile time rather than left to a test that
// would only fail once someone had already shipped the change.
//
// `upsert_local` replaces this device's buckets from `from` on, and the widest
// window `cost::read_window` asks for is the last day of a month, 30 days back.
// A rolled-up bucket at or after that mark would be landed beside rather than
// replaced on the next re-read, and the day would count twice.
const _: () = assert!(HOURLY_RETENTION_DAYS > 31);
const _: () = assert!(HOURLY_RETENTION_DAYS >= WIRE_RETENTION_DAYS);

/// What one device has contributed, as this machine holds it.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", from = "StoredSlice")]
pub struct DeviceSlice {
    pub device: DeviceRecord,
    pub updated_at_ms: i64,
    /// The oldest hour this device has ever been observed to cover. Derived
    /// from the read window rather than from the oldest bucket, so a quiet
    /// stretch does not read as missing data.
    pub covers_from: Option<Hour>,
    #[serde(default)]
    pub buckets: Vec<Bucket>,
    #[serde(default)]
    pub days: Vec<DayDigest>,
    /// Devices whose history this one took over with [`FleetStore::adopt`].
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub adopted: Vec<Adopted>,
    /// The calls this device's own hourly buckets count, per provider and
    /// hour, by the readers' dedup key, so a read with gaps can add what is
    /// new without counting again what is already in. Local only: nothing
    /// here is published.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub counted: BTreeMap<String, BTreeMap<Hour, KeySet>>,
    /// Per provider, the hour from which `counted` holds every call a whole
    /// read found. Below it, or for a provider absent here, the keys say
    /// nothing either way.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub counted_from: BTreeMap<String, Hour>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    transcripts: TranscriptIndex,
    /// The session prints of this device's buckets, kept as long as they are,
    /// past the hours a contribution carries: a deep read reaches calls
    /// older than any peer still publishes, and leaves out what these say a
    /// peer counted first.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub session_prints: Prints,
    /// The session-hours this device's reads held and left out, by the peer
    /// that counted them first, for when the peer's own prints are gone from
    /// this store: a peer republishing its history wider replaces them with
    /// those its contribution carries. Local only.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub left_out: BTreeMap<String, Prints>,
    /// A peer's limit windows as it last published them. Never this
    /// device's own: those live in the window history.
    #[serde(default, skip_serializing_if = "SharedWindows::is_empty")]
    pub windows: SharedWindows,
}

type TranscriptIndex = BTreeMap<Hour, Vec<TranscriptBucket>>;

#[derive(Debug, Clone, Serialize, Deserialize)]
struct TranscriptBucket {
    bucket: BucketKey,
    calls: Vec<CountedCall>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
struct CountedCall {
    #[serde(rename = "r", default, skip_serializing_if = "std::ops::Not::not")]
    routed: bool,
    #[serde(rename = "k")]
    key: u64,
    #[serde(rename = "s", default, skip_serializing_if = "Option::is_none")]
    session: Option<u32>,
    #[serde(rename = "first", default, skip_serializing_if = "std::ops::Not::not")]
    starts_session: bool,
    #[serde(flatten)]
    tokens: TokenCounts,
}

impl DeviceSlice {
    fn record_transcript(&mut self, event: &UsageEvent, printed: bool) {
        let Some(key) = event.key else { return };
        let receipts = &event.attribution.receipts;
        let routed = receipts.iter().any(|r| r.id == Some(key));
        if event.openbot || event.provider == "local" {
            return;
        }
        if !routed
            && (event.source != Source::Cli
                || !receipts.is_empty()
                || (event.session.is_none()
                    && event.provider != "claude"
                    && event.attribution.origin.application != "Claude Code"))
        {
            return;
        }
        let call = CountedCall {
            routed,
            key,
            session: if printed {
                print_key(event).map(|(_, _, id)| id)
            } else {
                None
            },
            starts_session: event.starts_session,
            tokens: event.tokens,
        };
        let bucket = BucketKey::for_event(event);
        let groups = self.transcripts.entry(bucket.hour).or_default();
        if let Some(group) = groups.iter_mut().find(|g| g.bucket == bucket) {
            group.calls.push(call);
        } else {
            groups.push(TranscriptBucket {
                bucket,
                calls: vec![call],
            });
        }
    }

    fn refresh_rotated(&mut self, events: &[UsageEvent], floor: Hour) {
        let mut receipts = HashMap::new();
        for (index, bucket) in self.buckets.iter().enumerate() {
            if bucket.granularity != Granularity::Hour {
                continue;
            }
            for key in bucket.attribution.receipts.iter().filter_map(|r| r.id) {
                receipts
                    .entry(key)
                    .and_modify(|slot| *slot = None)
                    .or_insert(Some(index));
            }
        }
        if receipts.is_empty() {
            return;
        }
        for event in events {
            if event.source != Source::Cli
                || event.openbot
                || event.provider == "local"
                || event.attribution.origin.application != "Claude Code"
                || !event.attribution.receipts.is_empty()
                || Hour::containing(event.at) < floor
            {
                continue;
            }
            let Some(key) = event.key else { continue };
            let Some(&Some(index)) = receipts.get(&key) else {
                continue;
            };
            let bucket = &mut self.buckets[index];
            let Some(groups) = self.transcripts.get_mut(&bucket.hour) else {
                continue;
            };
            let route = BucketKey::of(bucket);
            let mut candidates = groups
                .iter_mut()
                .filter(|g| g.bucket == route)
                .flat_map(|g| &mut g.calls)
                .filter(|c| c.routed && c.key == key);
            let Some(call) = candidates.next() else {
                continue;
            };
            if candidates.next().is_some() || event.tokens.total() <= call.tokens.total() {
                continue;
            }
            if let Some(mut updated) = subtract_usage(bucket.tokens, call.tokens) {
                updated.add(&event.tokens);
                bucket.tokens = updated;
                call.tokens = event.tokens;
            }
        }
    }

    fn recorded_call(&self, provider: &str, hour: Hour, key: u64) -> Option<(usize, usize)> {
        let mut matches = self
            .transcripts
            .get(&hour)?
            .iter()
            .enumerate()
            .filter(|(_, group)| group.bucket.provider == provider)
            .flat_map(|(i, group)| {
                group
                    .calls
                    .iter()
                    .enumerate()
                    .filter(move |(_, call)| !call.routed && call.key == key)
                    .map(move |(j, _)| (i, j))
            });
        let found = matches.next()?;
        matches.next().is_none().then_some(found)
    }

    pub fn print(&self, provider: &str, hour: Hour, session: u32) -> Option<Print> {
        self.session_prints.get(provider)?.get(&hour)?.get(session)
    }

    fn may_hold_transcript_key(
        &self,
        provider: &str,
        hour: Hour,
        key: u64,
        session: Option<&str>,
    ) -> bool {
        self.counted
            .get(provider)
            .and_then(|hours| hours.get(&hour))
            .is_some_and(|keys| keys.contains(key))
            || session.is_some_and(|session| {
                self.print(provider, hour, super::contribution::session_id(session))
                    .is_some_and(|print| {
                        print.calls > 1
                            || (print.calls == 1
                                && print.digest == super::contribution::fold_key(key))
                    })
            })
    }

    fn previous_routes(&self, events: &[UsageEvent]) -> HashMap<usize, &'static str> {
        let (receipts, providers): (Vec<_>, Vec<_>) = self
            .buckets
            .iter()
            .flat_map(|bucket| {
                bucket
                    .attribution
                    .receipts
                    .iter()
                    .map(|r| (r, bucket.provider.as_str()))
            })
            .unzip();
        let mut previous = HashMap::new();
        for (receipt, index) in crate::cost::remuda::matches(events, &receipts) {
            if let Some(provider) = intern_provider(providers[receipt])
                && provider != events[index].provider
            {
                previous.insert(index, provider);
            }
        }
        for (index, event) in events.iter().enumerate() {
            if let Some(old) = &event.attribution.transcript
                && !matches!(
                    retirement(self, event, old, Hour::containing(event.at)),
                    Retirement::Absent
                )
            {
                previous.insert(index, old.provider);
            }
        }
        previous
    }

    fn left_out_for(&self, holder: &str, (provider, hour, session): PrintKey) -> Option<Print> {
        self.left_out
            .get(holder)?
            .get(provider)?
            .get(&hour)?
            .get(session)
    }
}

/// The calls of a read that another device counted first, and who that is.
///
/// A session moved or copied between machines keeps every call's dedup key,
/// and only the device reading the transcript knows each call's tokens, so
/// that device is the one that leaves them out: its buckets never hold a call
/// another device's buckets already count, and every fleet view adds the
/// buckets up as they are.
#[derive(Debug, Clone, Default)]
pub struct LeftOut {
    calls: Vec<bool>,
    groups: BTreeMap<String, BTreeMap<PrintKey, Print>>,
}

impl LeftOut {
    fn exclude_receipts<'a>(
        &mut self,
        events: &[UsageEvent],
        buckets: impl Iterator<Item = &'a Bucket>,
    ) {
        let receipts: Vec<_> = buckets.flat_map(|b| &b.attribution.receipts).collect();
        for index in crate::cost::remuda::matches(events, &receipts).into_values() {
            self.calls[index] = true;
        }
    }

    fn retained(slice: &DeviceSlice, events: &[UsageEvent], floors: &BTreeMap<&str, Hour>) -> Self {
        let mut excluded = Self {
            calls: vec![false; events.len()],
            ..Default::default()
        };
        excluded.exclude_receipts(
            events,
            slice.buckets.iter().filter(|b| {
                floors
                    .get(b.input_key())
                    .is_none_or(|first| b.hour < *first)
            }),
        );
        for (index, event) in events.iter().enumerate() {
            if let Some(old) = &event.attribution.transcript {
                let hour = Hour::containing(event.at);
                if floors.get(old.provider).is_none_or(|first| hour < *first)
                    && matches!(retirement(slice, event, old, hour), Retirement::Deferred)
                {
                    excluded.calls[index] = true;
                }
            }
        }
        excluded
    }

    pub fn contains(&self, index: usize) -> bool {
        self.calls.get(index).copied().unwrap_or(false)
    }

    pub fn count(&self) -> usize {
        self.calls.iter().filter(|left| **left).count()
    }

    /// Drop the calls left out from the read they were found in.
    pub fn drop_from(&self, events: &mut Vec<UsageEvent>) {
        let mut index = 0;
        events.retain(|_| {
            index += 1;
            !self.contains(index - 1)
        });
    }

    fn kept<'a>(&'a self, events: &'a [UsageEvent]) -> impl Iterator<Item = &'a UsageEvent> {
        events
            .iter()
            .enumerate()
            .filter(|(index, _)| !self.contains(*index))
            .map(|(_, event)| event)
    }
}

/// A [`DeviceSlice`] as the store file holds it. `counted` is an index the
/// next whole read rebuilds, while the buckets beside it are the only record
/// of their days, so keys in a shape this build cannot read are dropped rather
/// than failing the store. `counted_from` goes with them: kept alone, it would
/// say every call from there on is uncounted.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct StoredSlice {
    device: DeviceRecord,
    updated_at_ms: i64,
    covers_from: Option<Hour>,
    #[serde(default)]
    buckets: Vec<Bucket>,
    #[serde(default)]
    days: Vec<DayDigest>,
    #[serde(default)]
    adopted: Vec<Adopted>,
    #[serde(default)]
    counted: Lenient<BTreeMap<String, BTreeMap<Hour, KeySet>>>,
    #[serde(default)]
    counted_from: BTreeMap<String, Hour>,
    #[serde(default)]
    transcripts: Lenient<TranscriptIndex>,
    #[serde(default)]
    session_prints: Lenient<Prints>,
    #[serde(default)]
    left_out: Lenient<BTreeMap<String, Prints>>,
    #[serde(default)]
    windows: SharedWindows,
}

/// An index the next whole read rebuilds, read leniently: one in a shape this
/// build cannot read is dropped rather than failing the store.
#[derive(Deserialize)]
#[serde(untagged)]
enum Lenient<T> {
    Read(T),
    Unreadable(serde::de::IgnoredAny),
}

impl<T: Default> Default for Lenient<T> {
    fn default() -> Self {
        Self::Read(T::default())
    }
}

impl From<StoredSlice> for DeviceSlice {
    fn from(stored: StoredSlice) -> Self {
        let (counted, counted_from) = match stored.counted {
            Lenient::Read(counted) => (counted, stored.counted_from),
            Lenient::Unreadable(_) => (BTreeMap::new(), BTreeMap::new()),
        };
        Self {
            device: stored.device,
            updated_at_ms: stored.updated_at_ms,
            covers_from: stored.covers_from,
            buckets: stored.buckets,
            days: stored.days,
            adopted: stored.adopted,
            counted,
            counted_from,
            transcripts: match stored.transcripts {
                Lenient::Read(index) => index,
                Lenient::Unreadable(_) => BTreeMap::new(),
            },
            session_prints: match stored.session_prints {
                Lenient::Read(prints) => prints,
                Lenient::Unreadable(_) => BTreeMap::new(),
            },
            left_out: match stored.left_out {
                Lenient::Read(left_out) => left_out,
                Lenient::Unreadable(_) => BTreeMap::new(),
            },
            windows: stored.windows,
        }
    }
}

/// The keys of the calls one hour of one provider counts, folded to 32 bits
/// and written as one base64 blob: stored a key at a time, a heavy month of
/// calls was forty times the rest of the store. Two calls collide only within
/// one provider-hour, a few hundred keys in four billion.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct KeySet(BTreeSet<u32>);

impl KeySet {
    fn fold(key: u64) -> u32 {
        (key ^ (key >> 32)) as u32
    }

    pub fn contains(&self, key: u64) -> bool {
        self.0.contains(&Self::fold(key))
    }

    pub fn insert(&mut self, key: u64) {
        self.0.insert(Self::fold(key));
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl Serialize for KeySet {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let bytes: Vec<u8> = self.0.iter().flat_map(|key| key.to_le_bytes()).collect();
        serializer.serialize_str(&crate::provider::base64_encode(&bytes))
    }
}

impl<'de> Deserialize<'de> for KeySet {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let raw = String::deserialize(deserializer)?;
        let bytes = crate::provider::base64_decode(&raw)
            .ok_or_else(|| serde::de::Error::custom("counted keys are not base64"))?;
        Ok(Self(
            bytes
                .as_chunks::<4>()
                .0
                .iter()
                .map(|c| u32::from_le_bytes(*c))
                .collect(),
        ))
    }
}

/// What [`FleetStore::adopt`] moved from the retired device.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Adoption {
    pub device: DeviceRecord,
    pub buckets: usize,
    /// Buckets the adopting device already held its own figures for.
    pub left_out: usize,
    /// The UTC dates of the oldest and newest bucket moved, when any was.
    pub range: Option<(NaiveDate, NaiveDate)>,
}

/// Two devices that read the same transcripts for the same day.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Overlap {
    pub date: NaiveDate,
    pub devices: Vec<String>,
    /// The one whose buckets are counted. Both sides pick the same id without
    /// having to agree on anything.
    pub kept: String,
}

/// One day of one model on one device, for `--export`.
#[derive(Debug, Clone, PartialEq)]
pub struct ExportRow {
    pub date: NaiveDate,
    pub provider: String,
    pub model: String,
    /// The stable id. Two machines can share a label or a hostname, so this is
    /// what the rows are actually kept apart by.
    pub device_id: String,
    /// The label or hostname, for a human reading the file.
    pub device: String,
    pub tokens: TokenCounts,
    pub total_tokens: u64,
    /// `None` when the model has no price in the table for its month. A gap,
    /// never a zero: `$0.00` beside a million tokens reads as free usage.
    pub usd: Option<f64>,
}

/// The local calendar date a bucket belongs to.
///
/// An hourly bucket knows its hour, so it converts. A **day** bucket does not:
/// it *is* a whole UTC day, rolled up by [`FleetStore::compact`] and parked at
/// midday. Converting that to a local date would invent precision it no longer
/// has, and past UTC+12 it invents the wrong one - at UTC+14 midday on the 14th
/// reads as the 15th, so a whole day's tokens land on the wrong date in
/// Kiritimati and nowhere else.
/// One walk of the buckets, per calendar step.
#[derive(Debug, Default)]
pub struct StepTotals {
    /// Tokens and dollars, keyed by the step's own key.
    pub steps: BTreeMap<String, (u64, f64)>,
    /// Models with tokens in the range and no price for their month. Their
    /// tokens are in the totals above and their money is not, so whatever
    /// draws these totals has to say so rather than let a short bar imply a
    /// cheap month.
    pub unpriced: BTreeSet<String>,
}

/// What an export row is folded on: date, provider, model, device **id**.
type ExportKey = (NaiveDate, String, String, String);

/// What accumulates under one [`ExportKey`]. The money is `None` once any
/// bucket in the group had no price.
type ExportTotals = (TokenCounts, Option<f64>);

fn bucket_date(bucket: &Bucket, offset: FixedOffset) -> NaiveDate {
    match bucket.granularity {
        Granularity::Hour => bucket.hour.date_at(offset),
        Granularity::Day => bucket.hour.utc_date(),
    }
}

/// One device's share of a period, for the `tokens_by_device` section.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceCost {
    pub device_id: String,
    pub label: String,
    pub tokens: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cache_read_tokens: Option<u64>,
    pub usd: f64,
    pub updated_at_ms: i64,
    /// The device's coverage starts inside the period, so its share understates
    /// what that machine really spent.
    pub partial: bool,
    pub is_local: bool,
}

impl Default for FleetStore {
    fn default() -> Self {
        Self {
            schema_version: SCHEMA_VERSION,
            devices: BTreeMap::new(),
            objects: BTreeMap::new(),
            last_pull_ms: None,
            last_publish_ms: None,
            published_hash: None,
            key_id: None,
            retired_key_ids: Vec::new(),
            published_name: None,
            objects_target: None,
        }
    }
}

/// Buckets keyed by device and hour, covering every device including this one.
///
/// The durable record. A contribution cannot be rebuilt from transcripts alone,
/// because `cost::window_start` reaches back only to the start of the current
/// month: regenerated every cycle it would forget its own history twelve times
/// a year, and asymmetrically, since peers keep what the writer lost.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FleetStore {
    pub schema_version: u32,
    #[serde(default)]
    pub devices: BTreeMap<String, DeviceSlice>,
    /// What each peer object looked like when it was last read, so an unchanged
    /// object costs a listing rather than a transfer.
    #[serde(default)]
    pub objects: BTreeMap<String, ObjectState>,
    #[serde(default)]
    pub last_pull_ms: Option<i64>,
    #[serde(default)]
    pub last_publish_ms: Option<i64>,
    /// Content hash of the last contribution actually published, so a device
    /// that has done nothing since does not churn the storage.
    #[serde(default)]
    pub published_hash: Option<u64>,
    /// The fleet key this store was last built under. See [`FleetStore::adopt_key`].
    #[serde(default)]
    pub key_id: Option<String>,
    /// Keys this machine used to hold. An object sealed under one of these is
    /// our own past, so it is passed over in silence; an object under a key we
    /// have never held is a different fleet sharing the storage, which is worth
    /// saying out loud.
    #[serde(default)]
    pub retired_key_ids: Vec<String>,
    /// The object name this device last published under, so a re-key can take
    /// its own unreadable litter out of a shared folder.
    #[serde(default)]
    pub published_name: Option<String>,
    /// The transport `objects` was listed from. See [`FleetStore::drop_vanished`].
    #[serde(default)]
    pub objects_target: Option<String>,
}

/// What changing the fleet key cost.
#[derive(Debug, Clone, Default)]
pub struct KeyChange {
    /// Peers that belonged to the old fleet.
    pub dropped: Vec<String>,
    /// What this device published under the old key.
    pub previous_object: Option<String>,
}

/// One peer object as we last saw it. A `reason` means it was rejected, and is
/// kept so the rejection keeps being reported without re-downloading it.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ObjectState {
    pub version: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

impl FleetStore {
    pub fn new() -> Self {
        Self::default()
    }

    /// Take on a fleet key, returning the peers dropped because the key changed.
    ///
    /// A different key is a different fleet. The old peers' objects are sealed
    /// under a key this machine no longer has, so they would be reported as
    /// foreign on every cycle from here to forever, and their rows would show
    /// machines this one no longer shares anything with. Rotating a key across
    /// the same machines costs only what predates the wire retention, because
    /// each of them republishes on its next cycle.
    ///
    /// This device's own history stays: it is ours, and the store is the only
    /// record of it.
    pub fn adopt_key(&mut self, key_id: &str, local_id: &str) -> Option<KeyChange> {
        if self.key_id.as_deref() == Some(key_id) {
            return None;
        }
        let first_time = self.key_id.is_none();
        let change = KeyChange {
            dropped: self
                .devices
                .iter()
                .filter(|(id, _)| id.as_str() != local_id)
                .map(|(_, slice)| slice.device.display().to_string())
                .collect(),
            previous_object: self.published_name.clone(),
        };

        if let Some(retired) = self.key_id.take() {
            self.retired_key_ids.retain(|id| *id != retired);
            self.retired_key_ids.push(retired);
            // A handful is plenty: this only exists to recognise our own litter.
            let excess = self.retired_key_ids.len().saturating_sub(8);
            self.retired_key_ids.drain(..excess);
        }
        self.devices.retain(|id, _| id == local_id);
        self.objects.clear();
        self.published_hash = None;
        self.published_name = None;
        self.key_id = Some(key_id.to_string());

        if first_time { None } else { Some(change) }
    }

    /// Replace this device's buckets for each provider the read found, from
    /// that provider's oldest event in `[from, ..]`, and leave everything
    /// older untouched: a re-read only ever covers the window the transcripts
    /// were scanned for, and the months before it survive only here.
    ///
    /// Not from `from` itself: an hour inside the window that no transcript
    /// holds any more - adopted from the machine a reinstall replaced, or
    /// rotated away - is unknown, not zero.
    pub fn upsert_local(
        &mut self,
        device: &DeviceRecord,
        from: Hour,
        events: &[UsageEvent],
        now_ms: i64,
    ) {
        self.upsert_local_leaving(device, from, events, &LeftOut::default(), now_ms);
    }

    /// [`Self::upsert_local`], without the calls in `left_out`.
    pub fn upsert_local_leaving(
        &mut self,
        device: &DeviceRecord,
        from: Hour,
        events: &[UsageEvent],
        left_out: &LeftOut,
        now_ms: i64,
    ) {
        let slice = self.devices.entry(device.id.clone()).or_default();
        slice.device = device.clone();
        slice.updated_at_ms = now_ms;
        slice.covers_from = Some(match slice.covers_from {
            Some(existing) => existing.min(from),
            None => from,
        });
        replace_read(slice, from, events, left_out);
    }

    /// The deep re-read: each provider's buckets are replaced from the oldest
    /// event its transcripts still hold, and coverage reaches back to `reach`.
    ///
    /// Not from `reach`, and not from the oldest event overall. A day no
    /// transcript mentions is unknown, not zero - its file was rotated away,
    /// or it was adopted from a machine this one replaced - and one provider
    /// that keeps its sessions forever says nothing about another that
    /// deletes them after a month.
    pub fn backfill_local(
        &mut self,
        device: &DeviceRecord,
        reach: Hour,
        events: &[UsageEvent],
        now: DateTime<Utc>,
    ) {
        self.backfill_local_leaving(device, reach, events, &LeftOut::default(), now);
    }

    /// [`Self::backfill_local`], without the calls in `left_out`.
    pub fn backfill_local_leaving(
        &mut self,
        device: &DeviceRecord,
        reach: Hour,
        events: &[UsageEvent],
        left_out: &LeftOut,
        now: DateTime<Utc>,
    ) {
        let slice = self.devices.entry(device.id.clone()).or_default();
        slice.device = device.clone();
        slice.updated_at_ms = now.timestamp_millis();
        slice.covers_from = Some(slice.covers_from.map_or(reach, |covers| covers.min(reach)));

        replace_read(slice, reach, events, left_out);
    }

    /// Fold a retired device's history into `into_id` and drop the retired
    /// slice.
    ///
    /// Only what predates `into_id`'s oldest bucket moves: from there on its
    /// own buckets are authoritative, and a retired copy of the same day would
    /// count it twice. The edge is the data, not `covers_from`, which records
    /// how far back a read *looked*: after a backfill it sits 400 days back
    /// and would leave nothing to move. A rolled-up day straddling the edge
    /// is left out with the overlap, because it can no longer be split at the
    /// hour.
    pub fn adopt(&mut self, retired_id: &str, into_id: &str, now_ms: i64) -> Option<Adoption> {
        if retired_id == into_id || !self.devices.contains_key(into_id) {
            return None;
        }
        let retired = self.devices.remove(retired_id)?;
        let into = self.devices.get_mut(into_id)?;
        let edge = into.buckets.iter().map(bucket_start).min();
        let older = |bucket: &Bucket| {
            edge.is_none_or(|edge| match bucket.granularity {
                Granularity::Hour => bucket.hour < edge,
                Granularity::Day => day_start(bucket.hour.utc_date().succ_opt()) <= edge,
            })
        };

        let (moved, left_out): (Vec<Bucket>, Vec<Bucket>) =
            retired.buckets.into_iter().partition(older);
        let range = moved
            .iter()
            .map(|bucket| bucket.hour.utc_date())
            .min()
            .zip(moved.iter().map(|bucket| bucket.hour.utc_date()).max());
        let count = moved.len();
        into.buckets.extend(moved);
        into.buckets.sort_by(sort_key);
        into.transcripts.extend(
            retired
                .transcripts
                .into_iter()
                .filter(|(hour, _)| edge.is_none_or(|edge| *hour < edge)),
        );

        into.days.extend(
            retired
                .days
                .into_iter()
                .filter(|day| edge.is_none_or(|edge| day.date < edge.utc_date())),
        );
        into.days.sort_by_key(|day| day.date);

        for (provider, hours) in retired.session_prints {
            let held = into.session_prints.entry(provider).or_default();
            for (hour, prints) in hours {
                if edge.is_none_or(|edge| hour < edge) {
                    held.entry(hour).or_insert(prints);
                }
            }
        }
        into.session_prints.retain(|_, hours| !hours.is_empty());

        for slice in self.devices.values_mut() {
            let Some(mut prints) = slice.left_out.remove(retired_id) else {
                continue;
            };
            let moved = slice.left_out.entry(into_id.to_string()).or_default();
            for (provider, hours) in prints.iter_mut() {
                let older: Vec<Hour> = hours
                    .keys()
                    .copied()
                    .filter(|hour| edge.is_none_or(|edge| *hour < edge))
                    .collect();
                let held = moved.entry(provider.clone()).or_default();
                for hour in older {
                    if let Some(set) = hours.remove(&hour) {
                        held.entry(hour).or_default().0.extend(set.0);
                    }
                }
            }
            prints.retain(|_, hours| !hours.is_empty());
            if !prints.is_empty() {
                slice.left_out.insert(retired_id.to_string(), prints);
            }
            slice.left_out.retain(|_, prints| {
                prints.retain(|_, hours| !hours.is_empty());
                !prints.is_empty()
            });
        }
        let into = self.devices.get_mut(into_id)?;

        into.covers_from = match (into.covers_from, retired.covers_from) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        };
        merge_adopted(
            &mut into.adopted,
            std::iter::once(Adopted {
                id: retired_id.to_string(),
                at_ms: now_ms,
            })
            .chain(retired.adopted),
        );

        Some(Adoption {
            device: retired.device,
            buckets: count,
            left_out: left_out.len(),
            range,
        })
    }

    /// Take a peer's contribution. Its covered range replaces what we hold;
    /// anything older we already have survives, because the wire is capped
    /// tighter than the store.
    pub fn absorb(&mut self, contribution: &Contribution) {
        let from = contribution.covers_from;
        let slice = self
            .devices
            .entry(contribution.device.id.clone())
            .or_default();
        slice.device = contribution.device.clone();
        slice.updated_at_ms = contribution.written_at_ms;
        slice.covers_from = Some(match slice.covers_from {
            Some(existing) => existing.min(from),
            None => from,
        });

        slice.buckets.retain(|bucket| bucket.hour < from);
        slice.transcripts.retain(|hour, _| *hour < from);
        slice.buckets.extend(contribution.buckets.iter().cloned());
        slice.buckets.sort_by(sort_key);

        let from_date = from.utc_date();
        slice.days.retain(|day| day.date < from_date);
        slice.days.extend(contribution.days.iter().cloned());
        slice.days.sort_by_key(|day| day.date);

        for hours in slice.session_prints.values_mut() {
            hours.retain(|hour, _| *hour < from);
        }
        for (provider, hours) in &contribution.session_prints {
            slice
                .session_prints
                .entry(provider.clone())
                .or_default()
                .extend(hours.iter().map(|(hour, prints)| (*hour, prints.clone())));
        }
        slice.session_prints.retain(|_, hours| !hours.is_empty());

        merge_adopted(&mut slice.adopted, contribution.adopted.iter().cloned());
        slice.windows = contribution.windows.clone();
    }

    /// Every peer's limit windows, for folding into this machine's history.
    pub fn peer_windows(&self, local_id: &str) -> Vec<&SharedWindows> {
        self.devices
            .iter()
            .filter(|(id, slice)| id.as_str() != local_id && !slice.windows.is_empty())
            .map(|(_, slice)| &slice.windows)
            .collect()
    }

    /// Carry out every adoption a device has announced, on our own copy of the
    /// retired device. Run on every cycle rather than once on receipt: a
    /// retired object that lingers in a lagging folder is absorbed again, and
    /// has to be folded away again. A peer naming this machine as retired is
    /// never obeyed, and neither is one naming a device that has written since
    /// the adoption: that device is live.
    pub fn settle_adoptions(&mut self, local_id: &str) {
        let claims: Vec<(Adopted, String)> = self
            .devices
            .iter()
            .flat_map(|(into, slice)| {
                slice
                    .adopted
                    .iter()
                    .map(move |retired| (retired.clone(), into.clone()))
            })
            .collect();
        for (retired, into) in claims {
            let stale = self
                .devices
                .get(&retired.id)
                .is_some_and(|slice| slice.updated_at_ms <= retired.at_ms);
            if retired.id != local_id && stale {
                self.adopt(&retired.id, &into, retired.at_ms);
            }
        }
    }

    /// Record which transport `objects` is about to be listed from, and
    /// whether it is the one it was listed from last time. A different one
    /// starts `objects` over, so [`Self::drop_vanished`] never reads a peer
    /// that has not moved to a new folder or bucket yet as one that left.
    pub fn list_target(&mut self, target: &str) -> bool {
        if self.objects_target.as_deref() == Some(target) {
            return true;
        }
        self.objects.clear();
        self.objects_target = Some(target.to_string());
        false
    }

    /// Drop every peer whose object the target used to list and no longer
    /// does: it was forgotten or adopted on another machine, and a slice kept
    /// past that would count its days beside whoever took them over.
    ///
    /// Nobody is dropped when every known peer is gone at once. That is what
    /// an unmounted share or a reset folder looks like - the listing holds
    /// only the object this cycle just wrote - and a peer re-absorbed after it
    /// comes back keeps only the wire retention.
    pub fn drop_vanished(
        &mut self,
        local_id: &str,
        listed: &BTreeSet<String>,
        object_name: impl Fn(&str) -> String,
    ) -> Vec<String> {
        let gone: BTreeSet<String> = self
            .objects
            .keys()
            .filter(|name| !listed.contains(*name))
            .cloned()
            .collect();
        if gone.len() == self.objects.len() {
            return Vec::new();
        }
        self.objects.retain(|name, _| !gone.contains(name));
        let dropped: Vec<String> = self
            .devices
            .keys()
            .filter(|id| *id != local_id && gone.contains(&object_name(id)))
            .cloned()
            .collect();
        for id in &dropped {
            self.devices.remove(id);
        }
        dropped
    }

    pub fn prune(&mut self, now: DateTime<Utc>) {
        let floor = Hour::containing(now).minus_days(STORE_RETENTION_DAYS);
        let floor_date = floor.utc_date();
        for slice in self.devices.values_mut() {
            slice.buckets.retain(|bucket| bucket.hour >= floor);
            slice.transcripts.retain(|hour, _| *hour >= floor);
            slice.days.retain(|day| day.date >= floor_date);
            slice.windows.trails.retain(|trail| trail.resets_at > now);
            for hours in slice.session_prints.values_mut() {
                hours.retain(|hour, _| *hour >= floor);
            }
            slice.session_prints.retain(|_, hours| !hours.is_empty());
            slice.left_out.retain(|_, prints| {
                for hours in prints.values_mut() {
                    hours.retain(|hour, _| *hour >= floor);
                }
                prints.retain(|_, hours| !hours.is_empty());
                !prints.is_empty()
            });
            slice.covers_from = Some(match slice.covers_from {
                Some(existing) => existing.max(floor),
                None => floor,
            });
        }
    }

    /// Roll buckets older than `hourly_days` into one per UTC day, provider and
    /// model, and leave everything newer at the hour.
    ///
    /// Idempotent, because a day bucket rolls up to itself: it is already the
    /// only bucket for its date and it is re-emitted at the same hour.
    pub fn compact(&mut self, now: DateTime<Utc>, hourly_days: i64) {
        let floor = Hour::containing(now).minus_days(hourly_days.max(HOURLY_RETENTION_DAYS));
        for slice in self.devices.values_mut() {
            // Keys go with the hourly buckets they describe.
            for hours in slice.counted.values_mut() {
                hours.retain(|hour, _| *hour >= floor);
            }
            slice.counted.retain(|_, hours| !hours.is_empty());
            slice.transcripts.retain(|hour, _| *hour >= floor);
            for from in slice.counted_from.values_mut() {
                *from = (*from).max(floor);
            }
            type Day = (
                NaiveDate,
                String,
                String,
                Option<String>,
                Source,
                bool,
                crate::cost::remuda::Origin,
            );
            let mut rolled: BTreeMap<Day, (TokenCounts, u64, Vec<crate::cost::remuda::Receipt>)> =
                BTreeMap::new();
            let mut kept: Vec<Bucket> = Vec::with_capacity(slice.buckets.len());
            for bucket in slice.buckets.drain(..) {
                if bucket.hour >= floor {
                    kept.push(bucket);
                    continue;
                }
                let day = rolled
                    .entry((
                        bucket.hour.utc_date(),
                        bucket.provider,
                        bucket.model,
                        bucket.login,
                        bucket.source,
                        bucket.openbot,
                        bucket.attribution.origin,
                    ))
                    .or_default();
                day.0.add(&bucket.tokens);
                day.1 += bucket.sessions;
                day.2.extend(bucket.attribution.receipts);
            }
            kept.extend(rolled.into_iter().map(
                |(
                    (date, provider, model, login, source, openbot, origin),
                    (tokens, sessions, mut receipts),
                )| {
                    receipts.sort_unstable();
                    Bucket {
                        attribution: crate::cost::remuda::Attribution {
                            transcript: None,
                            origin,
                            receipts,
                        },
                        hour: Hour::midday(date),
                        provider,
                        model,
                        openbot,
                        granularity: Granularity::Day,
                        login,
                        sessions,
                        source,
                        tokens,
                    }
                },
            ));
            kept.sort_by(sort_key);
            slice.buckets = kept;
        }
    }

    /// What this device should publish: its own slice, capped to the wire
    /// retention and to the providers taking part.
    pub fn contribution(
        &self,
        device_id: &str,
        now: DateTime<Utc>,
        providers: &[String],
        retention_days: i64,
    ) -> Option<Contribution> {
        let slice = self.devices.get(device_id)?;
        let floor = Hour::containing(now).minus_days(retention_days.max(1));
        let taking_part =
            |name: &str| syncable(name) && providers.iter().any(|p| p.eq_ignore_ascii_case(name));

        let mut excluded_days = BTreeSet::new();
        let buckets: Vec<Bucket> = slice
            .buckets
            .iter()
            .filter(|bucket| {
                if taking_part(&bucket.provider) {
                    bucket.hour >= floor
                } else {
                    excluded_days.insert(bucket.hour.utc_date());
                    false
                }
            })
            .cloned()
            .collect();
        let prints = slice
            .session_prints
            .iter()
            .filter(|(input, _)| taking_part(wire_provider(input)))
            .filter_map(|(input, hours)| {
                let retained: BTreeMap<_, _> = hours
                    .range(floor..)
                    .map(|(hour, prints)| (*hour, prints.clone()))
                    .collect();
                (!retained.is_empty()).then(|| (input.clone(), retained))
            })
            .collect();

        let covers_from = slice.covers_from.unwrap_or(floor).max(floor);
        let floor_date = covers_from.utc_date();

        Some(Contribution {
            schema_version: SCHEMA_VERSION,
            device: slice.device.clone(),
            written_at_ms: now.timestamp_millis(),
            tz_offset_minutes: chrono::Local::now().offset().local_minus_utc() / 60,
            covers_from,
            providers: providers.iter().filter(|p| syncable(p)).cloned().collect(),
            buckets,
            days: slice
                .days
                .iter()
                .filter(|day| day.date >= floor_date && !excluded_days.contains(&day.date))
                .cloned()
                .collect(),
            adopted: slice.adopted.clone(),
            windows: SharedWindows::default(),
            session_prints: prints,
        })
    }

    /// Two devices that read the same transcripts for the same day, which is
    /// what a synced `~/.claude/projects` looks like from here.
    pub fn overlaps(&self) -> Vec<Overlap> {
        let mut by_fingerprint: BTreeMap<(NaiveDate, u64, &str), Vec<&str>> = BTreeMap::new();
        for (id, slice) in &self.devices {
            for day in &slice.days {
                // An all-zero digest means no record that day carried an
                // identifier, which is not evidence of anything.
                if day.events == 0 || day.digest.chars().all(|c| c == '0') {
                    continue;
                }
                by_fingerprint
                    .entry((day.date, day.events, day.digest.as_str()))
                    .or_default()
                    .push(id);
            }
        }
        by_fingerprint
            .into_iter()
            .filter(|(_, devices)| devices.len() > 1)
            .map(|((date, _, _), devices)| {
                let kept = devices
                    .iter()
                    .min()
                    .copied()
                    .unwrap_or_default()
                    .to_string();
                Overlap {
                    date,
                    devices: devices.into_iter().map(str::to_string).collect(),
                    kept,
                }
            })
            .collect()
    }

    /// The calls of this device's read that another device counted first.
    ///
    /// A session-hour is left out when a peer publishes the same print for
    /// it: the same session, the same number of calls, the same keys. The
    /// device that published first keeps it, which is the one that does not
    /// leave it out here: a device holding the print in its own record
    /// counted it before it saw the peer's, and then the smaller id keeps it.
    /// Where this store no longer holds the peer's print, past the hours a
    /// contribution carries, this device's own record of what it left out
    /// answers instead, while the peer it left them out for is still in the
    /// store.
    pub fn left_out(&self, local_id: &str, events: &[UsageEvent], now: DateTime<Utc>) -> LeftOut {
        let own = self.devices.get(local_id);
        let aged = Hour::containing(now).minus_days(HOURLY_RETENTION_DAYS);
        let mut excluded = if let Some(slice) = own {
            let from = events
                .iter()
                .map(|e| Hour::containing(e.at))
                .min()
                .unwrap_or(aged);
            LeftOut::retained(slice, events, &replacement_floors(slice, from, events))
        } else {
            LeftOut {
                calls: vec![false; events.len()],
                ..Default::default()
            }
        };
        excluded.exclude_receipts(
            events,
            self.devices
                .iter()
                .filter(|(id, _)| id.as_str() != local_id)
                .flat_map(|(_, slice)| &slice.buckets),
        );
        let mut leave = BTreeSet::new();
        for (group, print) in session_prints(excluded.kept(events)) {
            if let Some(holder) = self.holder(local_id, own, group, print, aged) {
                excluded
                    .groups
                    .entry(holder)
                    .or_default()
                    .insert(group, print);
                leave.insert(group);
            }
        }
        for (call, event) in excluded.calls.iter_mut().zip(events) {
            *call |= print_key(event).is_some_and(|group| leave.contains(&group));
        }
        excluded
    }

    fn holder(
        &self,
        local_id: &str,
        own: Option<&DeviceSlice>,
        group: PrintKey,
        print: Print,
        aged: Hour,
    ) -> Option<String> {
        let (provider, hour, session) = group;
        let first = self
            .devices
            .iter()
            .find(|(id, slice)| {
                id.as_str() != local_id && slice.print(provider, hour, session) == Some(print)
            })
            .map(|(id, _)| id.as_str());
        if let Some(first) = first {
            let ours = own.is_some_and(|slice| slice.print(provider, hour, session) == Some(print));
            return (!ours || first < local_id).then(|| first.to_string());
        }
        if hour >= aged {
            return None;
        }
        let own = own?;
        own.left_out
            .keys()
            .find(|holder| {
                self.devices.contains_key(holder.as_str())
                    && own.left_out_for(holder, group) == Some(print)
            })
            .cloned()
    }

    /// Forget what this device left out for peers the store no longer holds,
    /// returning whether there was any: those calls are counted nowhere now,
    /// and only a deep read reaches the ones older than the read window.
    pub fn release_left_out(&mut self, local_id: &str) -> bool {
        let known: BTreeSet<String> = self.devices.keys().cloned().collect();
        let Some(slice) = self.devices.get_mut(local_id) else {
            return false;
        };
        let before = slice.left_out.len();
        slice.left_out.retain(|holder, _| known.contains(holder));
        slice.left_out.len() != before
    }

    /// Events for `build_report`, minus what the caller already holds.
    ///
    /// The local device's buckets are skipped where the caller's real events
    /// speak for them - per provider, from its oldest event at or after
    /// `local_from` - because those carry exact timestamps rather than the
    /// start of an hour, and there is no reason to make the local session
    /// figure coarser than it already is. A local bucket the read does not
    /// cover, adopted or rotated away, is counted from here.
    pub fn synthetic_events<'a>(
        &self,
        local_id: &str,
        local_from: Hour,
        local_events: impl IntoIterator<Item = &'a UsageEvent>,
    ) -> Vec<UsageEvent> {
        let dropped = self.dropped_days();
        let floors = read_floors(local_from, local_events);

        let offset = *chrono::Local::now().offset();
        let mut events = Vec::new();
        for (id, slice) in &self.devices {
            for bucket in &slice.buckets {
                if id == local_id
                    && floors
                        .get(bucket.input_key())
                        .is_some_and(|first| bucket.hour >= *first)
                {
                    continue;
                }
                if is_dropped(&dropped, bucket, id) {
                    continue;
                }
                events.extend(bucket_event(bucket, offset));
            }
        }
        events
    }

    /// Fold a read with gaps in, adding only what the record does not hold.
    ///
    /// Nothing is replaced, so an hour the read could not reach keeps its
    /// record. Where `counted` is authoritative a call is added unless its key
    /// is already counted: distinct usage lands even in an hour the missing
    /// part also covered, and overlapping usage is never counted twice. Older
    /// than that, or for a provider with no keys yet, nothing can tell a call
    /// already in a bucket from a new one, so a read only fills a day the
    /// record holds nothing for - which also keeps a rolled-up day from
    /// having hours landed beside it on every retry.
    pub fn merge_local(
        &mut self,
        device: &DeviceRecord,
        from: Hour,
        events: &[UsageEvent],
        now_ms: i64,
    ) {
        self.merge_local_leaving(device, from, events, &LeftOut::default(), now_ms);
    }

    /// [`Self::merge_local`], without the calls in `left_out`. Their keys are
    /// still recorded as counted, so a later merge does not add them either.
    pub fn merge_local_leaving(
        &mut self,
        device: &DeviceRecord,
        from: Hour,
        events: &[UsageEvent],
        left_out: &LeftOut,
        now_ms: i64,
    ) {
        self.merge_partial(device, from, events, left_out, now_ms);
    }

    pub(super) fn merge_partial(
        &mut self,
        device: &DeviceRecord,
        from: Hour,
        events: &[UsageEvent],
        left_out: &LeftOut,
        now_ms: i64,
    ) -> BTreeSet<&'static str> {
        let slice = self.devices.entry(device.id.clone()).or_default();
        slice.device = device.clone();
        slice.updated_at_ms = now_ms;
        slice.covers_from = Some(slice.covers_from.map_or(from, |covers| covers.min(from)));
        slice.refresh_rotated(events, from);
        let previous = slice.previous_routes(events);
        let mut deferred = BTreeSet::new();
        let held_days: BTreeSet<(NaiveDate, String, String)> = slice
            .buckets
            .iter()
            .map(|b| {
                (
                    b.hour.utc_date(),
                    b.input_key().to_string(),
                    b.model.clone(),
                )
            })
            .collect();
        for (index, event) in events.iter().enumerate() {
            let hour = Hour::containing(event.at);
            if hour < from {
                continue;
            }
            if let Some(&old) = previous.get(&index) {
                deferred.extend([old, event.provider]);
                continue;
            }
            let left = left_out.contains(index);
            let authoritative = slice
                .counted_from
                .get(event.input_key())
                .is_some_and(|first| hour >= *first);
            if authoritative {
                let Some(key) = event.key else {
                    continue;
                };
                let keys = slice
                    .counted
                    .entry(event.input_key().to_string())
                    .or_default()
                    .entry(hour)
                    .or_default();
                if keys.contains(key) {
                    continue;
                }
                keys.insert(key);
                if left {
                    continue;
                }
                if let Some((provider, hour, session)) = print_key(event) {
                    slice
                        .session_prints
                        .entry(provider.to_string())
                        .or_default()
                        .entry(hour)
                        .or_default()
                        .add(session, key);
                }
            } else if left
                || held_days.contains(&(
                    hour.utc_date(),
                    event.input_key().to_string(),
                    event.model.clone(),
                ))
            {
                continue;
            }
            slice.record_transcript(event, authoritative);
            match slice.buckets.iter_mut().find(|b| {
                b.granularity == Granularity::Hour
                    && b.hour == hour
                    && b.input_key() == event.input_key()
                    && b.model == event.model
                    && b.login == event.login
                    && b.source == event.source
                    && b.attribution.origin == event.attribution.origin
            }) {
                Some(bucket) => {
                    bucket
                        .attribution
                        .receipts
                        .extend_from_slice(&event.attribution.receipts);
                    bucket.attribution.receipts.sort_unstable();
                    bucket.tokens.add(&event.tokens);
                    bucket.sessions += u64::from(event.starts_session);
                }
                None => slice.buckets.push(Bucket {
                    hour,
                    provider: event.provider.to_string(),
                    model: event.model.clone(),
                    attribution: event.attribution.clone(),
                    openbot: event.openbot,
                    granularity: Granularity::Hour,
                    login: event.login.clone(),
                    sessions: u64::from(event.starts_session),
                    source: event.source,
                    tokens: event.tokens,
                }),
            }
        }
        slice.buckets.sort_by(sort_key);
        deferred
    }

    /// Every provider this device's record carries.
    pub fn local_providers(&self, local_id: &str) -> Vec<&'static str> {
        let mut providers: Vec<&'static str> = self
            .devices
            .get(local_id)
            .into_iter()
            .flat_map(|slice| &slice.buckets)
            .filter_map(|bucket| intern_provider(&bucket.provider))
            .collect();
        providers.sort_unstable();
        providers.dedup();
        providers
    }

    /// This device's own record for `providers`, as events. What the report
    /// counts for a provider whose read could not be trusted, in place of it.
    pub fn held_events(&self, local_id: &str, providers: &[&str]) -> Vec<UsageEvent> {
        let offset = *chrono::Local::now().offset();
        self.devices
            .get(local_id)
            .map(|slice| {
                slice
                    .buckets
                    .iter()
                    .filter(|bucket| {
                        providers.contains(&bucket.provider.as_str())
                            || providers.contains(&bucket.input_key())
                    })
                    .filter_map(|bucket| bucket_event(bucket, offset))
                    .collect()
            })
            .unwrap_or_default()
    }

    /// The day a device read that another device already reported.
    ///
    /// Two machines that sync `~/.claude/projects` between them read the same
    /// transcripts, so the same day arrives twice. `synthetic_events` keeps one
    /// copy, which means everything that attributes those totals has to drop
    /// the same copy or a split will out-run the row it splits.
    fn dropped_days(&self) -> Vec<(NaiveDate, String)> {
        let mut dropped = Vec::new();
        for overlap in self.overlaps() {
            for id in &overlap.devices {
                if *id != overlap.kept {
                    dropped.push((overlap.date, id.clone()));
                }
            }
        }
        dropped
    }

    /// Providers held in the store that this build cannot rate.
    ///
    /// `synthetic_events` has to skip them: a `UsageEvent` carries a
    /// `&'static str`, so a name this binary does not know cannot become one. A
    /// peer on a newer TokenGauge syncing a provider added since would
    /// otherwise have its tokens vanish from the fleet total with nothing said,
    /// which is the failure this whole design treats as worse than breaking.
    pub fn unreadable_providers(&self, local_id: &str) -> Vec<String> {
        let mut unknown: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();
        for (id, slice) in &self.devices {
            if id == local_id {
                continue;
            }
            for bucket in &slice.buckets {
                if intern_provider(&bucket.provider).is_none() {
                    unknown.insert(bucket.provider.clone());
                }
            }
        }
        unknown.into_iter().collect()
    }

    /// Per-device share of one provider's spend over a local-calendar range,
    /// narrowed to a single model when `model` is set.
    ///
    /// The narrowing is what lets a day row and a model row answer "which
    /// machine did this come from" from the same buckets the section total is
    /// built out of, so the split cannot disagree with the row above it.
    pub fn device_totals(
        &self,
        provider: &str,
        range: (NaiveDate, NaiveDate),
        offset: FixedOffset,
        prices: &PriceTable,
        local_id: &str,
        model: Option<&str>,
    ) -> Vec<DeviceCost> {
        let (from, to) = range;
        let dropped = self.dropped_days();
        let mut rows: Vec<DeviceCost> = self
            .devices
            .iter()
            .map(|(id, slice)| {
                let mut tokens = TokenCounts::default();
                let mut usd = 0.0;
                for bucket in &slice.buckets {
                    if !bucket.provider.eq_ignore_ascii_case(provider) {
                        continue;
                    }
                    if model.is_some_and(|want| !bucket.model.eq_ignore_ascii_case(want)) {
                        continue;
                    }
                    if is_dropped(&dropped, bucket, id) {
                        continue;
                    }
                    // Month-to-date today, so every bucket here is still
                    // hourly - but a wider range would reach the rolled-up
                    // ones, and this is the rule for those.
                    let date = bucket_date(bucket, offset);
                    if date < from || date > to {
                        continue;
                    }
                    tokens.add(&bucket.tokens);
                    if let Some(price) = prices.for_provider(&bucket.provider, &bucket.model) {
                        usd += price.cost(&bucket.tokens);
                    }
                }
                let partial = slice
                    .covers_from
                    .is_some_and(|covers| covers.date_at(offset) > from);
                DeviceCost {
                    device_id: id.clone(),
                    label: slice.device.display().to_string(),
                    tokens: tokens.total(),
                    cache_read_tokens: Some(tokens.cache_read),
                    usd,
                    updated_at_ms: slice.updated_at_ms,
                    partial,
                    is_local: id == local_id,
                }
            })
            .filter(|row| row.tokens > 0)
            .collect();
        rows.sort_by(|a, b| b.tokens.cmp(&a.tokens).then_with(|| a.label.cmp(&b.label)));
        rows
    }

    /// One day of one model on one device, as `--export` writes it.
    ///
    /// Folded to a day rather than left at the hour, because past
    /// [`HOURLY_RETENTION_DAYS`] half the store has no hour left to report and
    /// a column that is exact for a month and rounded for a year is worse than
    /// one that is honest throughout.
    /// What `--usage-json` prints: the record per local day, provider, model,
    /// login and source, across every device, each rate priced at its month's
    /// prices. A model with no price for its month has no cost at all, a gap
    /// rather than a zero. `by_hour` splits each day into the stretches the
    /// store kept: an hour, or the UTC day of a bucket past hourly retention.
    /// `devices` is when each device last reported, oldest first: the record
    /// holds nothing a device spent since.
    #[allow(clippy::too_many_arguments)]
    pub fn usage_export(
        &self,
        since: Option<NaiveDate>,
        offset: FixedOffset,
        prices: &PriceTable,
        archive: &PriceArchive,
        now_ms: i64,
        by_hour: bool,
    ) -> UsageExport {
        type Key = (
            NaiveDate,
            Option<(i64, i64)>,
            String,
            String,
            Option<String>,
            Source,
        );
        let dropped = self.dropped_days();
        let mut tables: HashMap<String, PriceTable> = HashMap::new();
        let mut folded: BTreeMap<Key, (TokenCounts, u64, Option<TypeCosts>)> = BTreeMap::new();
        let mut covers_from: Option<NaiveDate> = None;
        for (id, slice) in &self.devices {
            for bucket in &slice.buckets {
                if is_dropped(&dropped, bucket, id) {
                    continue;
                }
                let date = bucket_date(bucket, offset);
                covers_from = Some(covers_from.map_or(date, |from| from.min(date)));
                if since.is_some_and(|from| date < from) {
                    continue;
                }
                let month = month_key(date);
                let table = tables
                    .entry(month.clone())
                    .or_insert_with(|| prices.as_of(archive, &month));
                let span = by_hour.then(|| bucket_span(bucket));
                let entry = folded
                    .entry((
                        date,
                        span,
                        bucket.provider.clone(),
                        bucket.model.clone(),
                        bucket.login.clone(),
                        bucket.source,
                    ))
                    .or_insert((TokenCounts::default(), 0, Some(TypeCosts::default())));
                entry.0.add(&bucket.tokens);
                entry.1 += bucket.sessions;
                match table.for_provider(&bucket.provider, &bucket.model) {
                    Some(price) => {
                        if let Some(usd) = entry.2.as_mut() {
                            usd.add(&price.cost_by_type(&bucket.tokens));
                        }
                    }
                    None => entry.2 = None,
                }
            }
        }
        let mut devices: Vec<UsageDevice> = self
            .devices
            .values()
            .map(|slice| UsageDevice {
                reported_at: slice.updated_at_ms,
            })
            .collect();
        devices.sort_by_key(|device| device.reported_at);
        UsageExport {
            schema_version: usage_export::SCHEMA_VERSION,
            generated_at: now_ms,
            currency: "USD".into(),
            covers_from: covers_from.map(|date| date.to_string()),
            devices,
            rows: folded
                .into_iter()
                .map(
                    |((date, span, provider, model, login, source), (tokens, sessions, usd))| {
                        UsageRow {
                            date: date.to_string(),
                            provider,
                            model,
                            login,
                            source,
                            from: span.map(|(from, _)| from),
                            until: span.map(|(_, until)| until),
                            sessions,
                            tokens,
                            usd,
                        }
                    },
                )
                .collect(),
        }
    }

    pub fn export_rows(
        &self,
        since: Option<NaiveDate>,
        offset: FixedOffset,
        prices: &PriceTable,
        archive: &PriceArchive,
    ) -> Vec<ExportRow> {
        let dropped = self.dropped_days();
        let mut tables: HashMap<String, PriceTable> = HashMap::new();
        // Keyed by device *id*, never by its display name: a label is user-set
        // and a hostname is not unique either, so folding on one silently
        // merges two machines that happen to share it into a single row.
        let mut folded: BTreeMap<ExportKey, ExportTotals> = BTreeMap::new();
        for (id, slice) in &self.devices {
            for bucket in &slice.buckets {
                if is_dropped(&dropped, bucket, id) {
                    continue;
                }
                let date = bucket_date(bucket, offset);
                if since.is_some_and(|from| date < from) {
                    continue;
                }
                let month = month_key(date);
                let table = tables
                    .entry(month.clone())
                    .or_insert_with(|| prices.as_of(archive, &month));
                let entry = folded
                    .entry((
                        date,
                        bucket.provider.clone(),
                        bucket.model.clone(),
                        id.clone(),
                    ))
                    .or_insert((TokenCounts::default(), Some(0.0)));
                entry.0.add(&bucket.tokens);
                // A group is one model on one date, so it is priced or it is
                // not - and an unpriced model has to reach the file as a gap
                // rather than as a row claiming the tokens were free.
                match table.for_provider(&bucket.provider, &bucket.model) {
                    Some(price) => {
                        if let Some(usd) = entry.1.as_mut() {
                            *usd += price.cost(&bucket.tokens);
                        }
                    }
                    None => entry.1 = None,
                }
            }
        }
        folded
            .into_iter()
            .map(|((date, provider, model, device_id), (tokens, usd))| {
                let device = self
                    .devices
                    .get(&device_id)
                    .map(|slice| slice.device.display().to_string())
                    .unwrap_or_else(|| device_id.clone());
                ExportRow {
                    date,
                    provider,
                    model,
                    device_id,
                    device,
                    total_tokens: tokens.total(),
                    tokens,
                    usd,
                }
            })
            .collect()
    }

    /// Tokens and dollars per calendar step over a local-calendar range.
    ///
    /// The same buckets and the same dropped-day rule as [`Self::device_totals`],
    /// which is why it lives beside it: a history chart that counted a
    /// double-read day the section above it drops would disagree with the row
    /// it zooms out from.
    ///
    /// Each bucket is rated at the prices of *its own* month rather than
    /// today's. That is the difference between a chart that stays put and one
    /// that quietly rewrites its past every time LiteLLM moves a number.
    pub fn totals_by_step(
        &self,
        provider: &str,
        range: (NaiveDate, NaiveDate),
        offset: FixedOffset,
        step: Step,
        prices: &PriceTable,
        archive: &PriceArchive,
    ) -> StepTotals {
        let (from, to) = range;
        let dropped = self.dropped_days();
        let mut tables: HashMap<String, PriceTable> = HashMap::new();
        let mut out = StepTotals::default();
        for (id, slice) in &self.devices {
            for bucket in &slice.buckets {
                if !bucket.provider.eq_ignore_ascii_case(provider) {
                    continue;
                }
                if is_dropped(&dropped, bucket, id) {
                    continue;
                }
                let date = bucket_date(bucket, offset);
                if date < from || date > to {
                    continue;
                }
                let month = month_key(date);
                let table = tables
                    .entry(month.clone())
                    .or_insert_with(|| prices.as_of(archive, &month));
                let entry = out.steps.entry(step.key(date)).or_default();
                entry.0 += bucket.tokens.total();
                match table.for_provider(&bucket.provider, &bucket.model) {
                    Some(price) => entry.1 += price.cost(&bucket.tokens),
                    // Counted, not rated. Collected rather than swallowed: the
                    // bar is drawn from the money, so a step carrying one of
                    // these is shorter than it was, and a step carrying only
                    // these draws as nothing at all beside a real token count.
                    None => {
                        out.unpriced.insert(bucket.model.clone());
                    }
                }
            }
        }
        out
    }
}

/// Each provider's oldest event in the read, no earlier than `floor`: where a
/// re-read starts to speak for that provider.
fn bucket_event(bucket: &Bucket, offset: FixedOffset) -> Option<UsageEvent> {
    let provider = intern_provider(&bucket.provider)?;
    Some(UsageEvent {
        provider,
        model: bucket.model.clone(),
        // A rolled-up day sits at UTC noon and is that UTC date wherever it is
        // read; local time would move it a day for a reader past UTC+12.
        date: bucket_date(bucket, offset),
        at: bucket.hour.start(),
        tokens: bucket.tokens,
        key: None,
        attribution: crate::cost::remuda::Attribution {
            transcript: None,
            origin: bucket.attribution.origin.clone(),
            receipts: vec![],
        },
        openbot: provider == "codex" && bucket.openbot,
        one_request: false,
        service_tier: Default::default(),
        session: None,
        starts_session: false,
        login: bucket.login.clone(),
        source: bucket.source,
    })
}

fn wire_provider(input: &str) -> &str {
    if input == OPENBOT_INPUT {
        "codex"
    } else {
        input
    }
}

fn read_floors<'a>(
    floor: Hour,
    events: impl IntoIterator<Item = &'a UsageEvent>,
) -> BTreeMap<&'static str, Hour> {
    let mut floors: BTreeMap<&'static str, Hour> = BTreeMap::new();
    for event in events {
        let at = Hour::containing(event.at).max(floor);
        floors
            .entry(event.input_key())
            .and_modify(|first| *first = (*first).min(at))
            .or_insert(at);
    }
    floors
}

fn subtract_usage(total: TokenCounts, part: TokenCounts) -> Option<TokenCounts> {
    Some(TokenCounts {
        input: total.input.checked_sub(part.input)?,
        output: total.output.checked_sub(part.output)?,
        cache_read: total.cache_read.checked_sub(part.cache_read)?,
        cache_write_5m: total.cache_write_5m.checked_sub(part.cache_write_5m)?,
        cache_write_1h: total.cache_write_1h.checked_sub(part.cache_write_1h)?,
    })
}

fn sole_legacy_call(
    slice: &DeviceSlice,
    old: &crate::cost::remuda::Transcript,
    hour: Hour,
    key: u64,
    session: &str,
) -> Option<(usize, CountedCall)> {
    let keys = slice.counted.get(old.provider)?.get(&hour)?;
    if keys.len() != 1 || !keys.contains(key) {
        return None;
    }
    let session = super::contribution::session_id(session);
    let print = slice.print(old.provider, hour, session)?;
    if print.calls != 1 || print.digest != super::contribution::fold_key(key) {
        return None;
    }
    let mut buckets = slice.buckets.iter().enumerate().filter(|(_, b)| {
        b.hour == hour && b.input_key() == old.provider && b.granularity == Granularity::Hour
    });
    let (index, bucket) = buckets.next()?;
    if buckets.next().is_some()
        || bucket.model != old.model
        || bucket.sessions > 1
        || bucket.source != Source::Cli
        || !bucket.attribution.receipts.is_empty()
    {
        return None;
    }
    Some((
        index,
        CountedCall {
            routed: false,
            key,
            session: Some(session),
            starts_session: bucket.sessions == 1,
            tokens: bucket.tokens,
        },
    ))
}

enum Retirement {
    Absent,
    Deferred,
    Remove {
        index: usize,
        call: CountedCall,
        recorded: Option<(usize, usize)>,
        remaining: TokenCounts,
    },
}

fn retirement(
    slice: &DeviceSlice,
    event: &UsageEvent,
    old: &crate::cost::remuda::Transcript,
    hour: Hour,
) -> Retirement {
    let Some(key) = event.key else {
        return Retirement::Absent;
    };
    let recorded = slice.recorded_call(old.provider, hour, key);
    let (index, call) = if let Some((group_index, call_index)) = recorded {
        let group = &slice.transcripts[&hour][group_index];
        let Some(index) = slice.buckets.iter().position(|b| {
            b.hour == hour && b.granularity == Granularity::Hour && BucketKey::of(b) == group.bucket
        }) else {
            return Retirement::Absent;
        };
        (index, group.calls[call_index])
    } else {
        if !slice.may_hold_transcript_key(old.provider, hour, key, event.session.as_deref()) {
            return Retirement::Absent;
        }
        let groups = slice.transcripts.get(&hour);
        let unindexed = slice.buckets.iter().any(|b| {
            if b.input_key() != old.provider || b.model != old.model || b.source != Source::Cli {
                return false;
            }
            if b.granularity == Granularity::Day {
                return b.hour.utc_date() == hour.utc_date();
            }
            if b.hour != hour {
                return false;
            }
            let key = BucketKey::of(b);
            let indexed = groups.and_then(|groups| groups.iter().find(|g| g.bucket == key));
            indexed.is_none_or(|group| {
                let mut total = TokenCounts::default();
                for call in &group.calls {
                    total.add(&call.tokens);
                }
                total != b.tokens
            })
        });
        if !unindexed {
            return Retirement::Absent;
        }
        if groups.is_some_and(|groups| groups.iter().any(|g| g.bucket.provider == old.provider)) {
            return Retirement::Deferred;
        }
        let Some(legacy) = event
            .session
            .as_deref()
            .and_then(|session| sole_legacy_call(slice, old, hour, key, session))
        else {
            return Retirement::Deferred;
        };
        legacy
    };
    let Some(remaining) = subtract_usage(slice.buckets[index].tokens, call.tokens) else {
        return Retirement::Deferred;
    };
    Retirement::Remove {
        index,
        call,
        recorded,
        remaining,
    }
}

fn retire_transcript(
    slice: &mut DeviceSlice,
    event: &UsageEvent,
    old: &crate::cost::remuda::Transcript,
    hour: Hour,
) {
    let Retirement::Remove {
        index,
        call,
        recorded,
        remaining,
    } = retirement(slice, event, old, hour)
    else {
        return;
    };
    let key = call.key;
    let bucket = &mut slice.buckets[index];
    bucket.tokens = remaining;
    bucket.sessions = bucket
        .sessions
        .saturating_sub(u64::from(call.starts_session));
    if remaining.total() == 0 && bucket.sessions == 0 {
        slice.buckets.remove(index);
    }
    if let Some(session) = call.session
        && let Some(prints) = slice
            .session_prints
            .get_mut(old.provider)
            .and_then(|hours| hours.get_mut(&hour))
    {
        prints.remove_call(session, key);
    }
    if let Some(keys) = slice
        .counted
        .get_mut(old.provider)
        .and_then(|hours| hours.get_mut(&hour))
    {
        keys.0.remove(&KeySet::fold(key));
    }
    if let Some((group_index, call_index)) = recorded
        && let Some(groups) = slice.transcripts.get_mut(&hour)
    {
        groups[group_index].calls.swap_remove(call_index);
        if groups[group_index].calls.is_empty() {
            groups.swap_remove(group_index);
        }
    }
}

fn replacement_floors(
    slice: &DeviceSlice,
    floor: Hour,
    events: &[UsageEvent],
) -> BTreeMap<&'static str, Hour> {
    let mut floors = read_floors(floor, events);
    for (provider, first) in floors.iter_mut() {
        let date = first.utc_date();
        let rolled_up = slice.buckets.iter().any(|bucket| {
            bucket.granularity == Granularity::Day
                && bucket.hour.utc_date() == date
                && bucket.input_key() == *provider
        });
        if rolled_up && *first > day_start(Some(date)) {
            *first = day_start(date.succ_opt());
        }
    }
    floors
}

/// Replace a slice's buckets with a read's, provider by provider, from
/// [`read_floors`]. A floor inside a rolled-up day moves to the next one: that
/// day was built while its transcripts were all there, and re-read hours
/// landed beside it would count the rest of it twice.
fn replace_read(slice: &mut DeviceSlice, floor: Hour, events: &[UsageEvent], left_out: &LeftOut) {
    let floors = replacement_floors(slice, floor, events);
    let local;
    let left_out = if left_out.calls.is_empty() {
        local = LeftOut::retained(slice, events, &floors);
        &local
    } else {
        left_out
    };
    let replaced = |bucket: &Bucket| {
        floors
            .get(bucket.input_key())
            .is_some_and(|first| bucket.hour >= *first)
    };

    for event in events {
        if let Some(old) = &event.attribution.transcript {
            let hour = Hour::containing(event.at);
            if hour >= floor
                && floors
                    .get(event.input_key())
                    .is_some_and(|first| hour >= *first)
                && floors.get(old.provider).is_none_or(|first| hour < *first)
            {
                retire_transcript(slice, event, old, hour);
            }
        }
    }

    let retained_codex: BTreeSet<_> = slice
        .buckets
        .iter()
        .filter(|b| {
            (b.openbot || (b.provider == "codex" && floors.contains_key(OPENBOT_INPUT)))
                && !replaced(b)
        })
        .map(|b| b.hour.utc_date())
        .collect();
    slice.buckets.retain(|bucket| !replaced(bucket));
    slice.refresh_rotated(events, floor);
    slice.buckets.extend(
        bucketize(left_out.kept(events))
            .into_iter()
            .filter(|bucket| replaced(bucket)),
    );
    slice.buckets.sort_by(sort_key);

    slice.transcripts.retain(|hour, groups| {
        groups.retain(|g| {
            floors
                .get(g.bucket.provider.as_str())
                .is_none_or(|first| hour < first)
        });
        !groups.is_empty()
    });
    for event in left_out.kept(events) {
        if floors
            .get(event.input_key())
            .is_some_and(|first| Hour::containing(event.at) >= *first)
        {
            slice.record_transcript(event, true);
        }
    }

    // A whole read: its keys are now the complete list from each floor on.
    for (provider, first) in &floors {
        if let Some(hours) = slice.counted.get_mut(*provider) {
            hours.retain(|hour, _| *hour < *first);
        }
    }
    for event in events {
        let hour = Hour::containing(event.at);
        if let Some(key) = event.key
            && floors
                .get(event.input_key())
                .is_some_and(|first| hour >= *first)
        {
            slice
                .counted
                .entry(event.input_key().to_string())
                .or_default()
                .entry(hour)
                .or_default()
                .insert(key);
        }
    }
    for (provider, first) in &floors {
        if let Some(hours) = slice.session_prints.get_mut(*provider) {
            hours.retain(|hour, _| *hour < *first);
        }
    }
    for ((provider, hour, session), print) in session_prints(left_out.kept(events)) {
        if floors.get(provider).is_some_and(|first| hour >= *first) {
            slice
                .session_prints
                .entry(provider.to_string())
                .or_default()
                .entry(hour)
                .or_default()
                .insert(session, print);
        }
    }
    slice.session_prints.retain(|_, hours| !hours.is_empty());

    for prints in slice.left_out.values_mut() {
        for (provider, hours) in prints.iter_mut() {
            if let Some(first) = floors.get(provider.as_str()) {
                hours.retain(|hour, _| *hour < *first);
            }
        }
    }
    for (holder, groups) in &left_out.groups {
        let prints = slice.left_out.entry(holder.clone()).or_default();
        for ((provider, hour, session), print) in groups {
            if floors.get(provider).is_some_and(|first| *hour >= *first) {
                prints
                    .entry(provider.to_string())
                    .or_default()
                    .entry(*hour)
                    .or_default()
                    .insert(*session, *print);
            }
        }
    }
    slice.left_out.retain(|_, prints| {
        prints.retain(|_, hours| !hours.is_empty());
        !prints.is_empty()
    });

    for (provider, first) in &floors {
        slice
            .counted_from
            .entry(provider.to_string())
            .and_modify(|from| *from = (*from).min(*first))
            .or_insert(*first);
    }

    let floor_date = floor.utc_date();
    let read_days: BTreeSet<NaiveDate> = events
        .iter()
        .map(|event| event.at.date_naive())
        .filter(|date| *date >= floor_date)
        .collect();
    let fresh: Vec<DayDigest> = day_digests(left_out.kept(events))
        .into_iter()
        .filter(|day| day.date >= floor_date && !retained_codex.contains(&day.date))
        .collect();
    slice.days.retain(|day| !read_days.contains(&day.date));
    slice.days.extend(fresh);
    slice.days.sort_by_key(|day| day.date);
}

/// The first hour a bucket spans.
fn bucket_start(bucket: &Bucket) -> Hour {
    match bucket.granularity {
        Granularity::Hour => bucket.hour,
        Granularity::Day => day_start(Some(bucket.hour.utc_date())),
    }
}

/// The first hour of a UTC date.
fn bucket_span(bucket: &Bucket) -> (i64, i64) {
    let (start, hours) = match bucket.granularity {
        Granularity::Hour => (bucket.hour, 1),
        Granularity::Day => (day_start(Some(bucket.hour.utc_date())), 24),
    };
    let from = start.start().timestamp_millis();
    (from, from + hours * 3_600_000)
}

fn day_start(date: Option<NaiveDate>) -> Hour {
    let midnight = date
        .and_then(|date| date.and_hms_opt(0, 0, 0))
        .unwrap_or_default();
    Hour::containing(midnight.and_utc())
}

/// Whether this bucket belongs to the copy of a day that the fleet drops.
fn is_dropped(dropped: &[(NaiveDate, String)], bucket: &Bucket, device_id: &str) -> bool {
    dropped
        .iter()
        .any(|(date, id)| *date == bucket.hour.utc_date() && id == device_id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cost::TokenCounts;
    use crate::cost::build_report;
    use crate::sync::contribution::{WIRE_RETENTION_DAYS, content_hash};
    use chrono::Local;

    fn hour(text: &str) -> Hour {
        Hour::parse(text).expect("hour stamp")
    }

    /// A read with gaps adds what the record does not count, by key: a
    /// call already in is not counted again, a missing hour keeps its record,
    /// and distinct usage in an hour the missing part also covered still lands.
    #[test]
    fn a_merge_adds_only_the_calls_the_record_has_not_counted() {
        let mut store = FleetStore::default();
        let me = device("a");
        let from = hour("2026-08-01T00");
        store.upsert_local(
            &me,
            from,
            &[
                event("claude", "m", hour("2026-08-02T10"), 100, Some(1)),
                event("claude", "m", hour("2026-08-02T11"), 100, Some(2)),
            ],
            1,
        );
        let partial = [
            // Already counted: not again.
            event("claude", "m", hour("2026-08-02T10"), 100, Some(1)),
            // New, in an hour the unreadable part also fed.
            event("claude", "m", hour("2026-08-02T11"), 20, Some(3)),
            event("claude", "m", hour("2026-08-02T12"), 50, Some(4)),
        ];
        store.merge_local(&me, from, &partial, 2);
        // A retry of the same read changes nothing.
        store.merge_local(&me, from, &partial, 3);
        let hours: Vec<(String, u64)> = store.devices["a"]
            .buckets
            .iter()
            .map(|b| (b.hour.to_string(), b.tokens.output))
            .collect();
        assert_eq!(
            hours,
            [
                ("2026-08-02T10".to_string(), 100),
                ("2026-08-02T11".to_string(), 120),
                ("2026-08-02T12".to_string(), 50),
            ]
        );
    }

    /// Before any whole read has counted keys, or past the hourly window, a
    /// call cannot be told apart from one already in a bucket, so a read with
    /// gaps only fills a day the record holds nothing for. Retried, it counts
    /// once; beside a rolled-up day, not at all.
    #[test]
    fn without_keys_a_merge_only_fills_empty_days() {
        let mut store = FleetStore::default();
        let me = device("a");
        let from = hour("2026-01-01T00");
        let slice = store.devices.entry(me.id.clone()).or_default();
        slice.buckets.push(Bucket {
            hour: Hour::midday(NaiveDate::from_ymd_opt(2026, 3, 1).unwrap()),
            provider: "claude".into(),
            model: "m".into(),
            attribution: Default::default(),
            openbot: false,
            granularity: Granularity::Day,
            login: None,
            sessions: 0,
            source: crate::cost::Source::Cli,
            tokens: TokenCounts {
                output: 100,
                ..Default::default()
            },
        });
        let old = [
            event("claude", "m", hour("2026-03-01T08"), 40, Some(1)),
            event("claude", "m", hour("2026-03-02T08"), 30, Some(2)),
            event("claude", "m", hour("2026-03-02T09"), 30, Some(3)),
        ];
        store.merge_local(&me, from, &old, 1);
        store.merge_local(&me, from, &old, 2);
        let total: u64 = store.devices["a"]
            .buckets
            .iter()
            .map(|b| b.tokens.output)
            .sum();
        assert_eq!(
            total, 160,
            "the rolled-up day as it was, the empty one filled once"
        );
    }

    #[test]
    fn counted_keys_survive_the_store_file() {
        let mut keys = KeySet::default();
        for key in [1u64, 0xdead_beef_0000_0001, u64::MAX, 42] {
            keys.insert(key);
        }
        let json = serde_json::to_string(&keys).unwrap();
        assert!(json.starts_with('"'), "one string, not a list: {json}");
        let back: KeySet = serde_json::from_str(&json).unwrap();
        assert_eq!(back, keys);
        assert!(back.contains(0xdead_beef_0000_0001));
        assert!(!back.contains(7));
    }

    /// A pre-release build of the keys wrote them call by call, as
    /// `{provider: {key: hour}}`. Read as a store error, that discarded every
    /// past day the slice held for the sake of an index the next read rebuilds.
    #[test]
    fn unreadable_counted_keys_cost_the_keys_not_the_store() {
        let mut store = FleetStore::default();
        store.upsert_local(
            &device("a"),
            hour("2026-08-01T00"),
            &[event("claude", "m", hour("2026-08-02T10"), 100, Some(1))],
            1,
        );
        let mut json = serde_json::to_value(&store).unwrap();
        let slice = &mut json["devices"]["a"];
        assert!(slice["counted"].is_object(), "the fixture carries keys");
        slice["counted"] = serde_json::json!({"claude": {"1014577875095342": "2026-08-02T10"}});
        slice["countedFrom"] = serde_json::json!({"claude": "2026-08-01T00"});

        let back: FleetStore = serde_json::from_value(json).unwrap();
        let slice = &back.devices["a"];
        assert_eq!(tokens_for(&back, "a"), 100, "the buckets survive");
        assert!(slice.counted.is_empty());
        assert!(
            slice.counted_from.is_empty(),
            "without its keys, a floor would read every call as uncounted"
        );
    }

    #[test]
    fn counted_keys_round_trip_through_the_store_file() {
        let mut store = FleetStore::default();
        store.upsert_local(
            &device("a"),
            hour("2026-08-01T00"),
            &[event("claude", "m", hour("2026-08-02T10"), 100, Some(1))],
            1,
        );
        let back: FleetStore =
            serde_json::from_str(&serde_json::to_string(&store).unwrap()).unwrap();
        let (before, after) = (&store.devices["a"], &back.devices["a"]);
        assert!(!after.counted.is_empty());
        assert_eq!(after.counted, before.counted);
        assert_eq!(after.counted_from, before.counted_from);
    }

    /// A rolled-up day is its UTC date for every reader. Read through local
    /// time, Jan 31 at UTC noon is Feb 1 at UTC+14, and moves to another month.
    #[test]
    fn a_rolled_up_day_keeps_its_utc_date_east_of_twelve() {
        let bucket = Bucket {
            hour: hour("2026-01-31T12"),
            provider: "claude".into(),
            model: "m".into(),
            attribution: Default::default(),
            openbot: false,
            granularity: Granularity::Day,
            login: None,
            sessions: 0,
            source: crate::cost::Source::Cli,
            tokens: TokenCounts::default(),
        };
        let east = FixedOffset::east_opt(14 * 3600).unwrap();
        let event = bucket_event(&bucket, east).unwrap();
        assert_eq!(event.date, NaiveDate::from_ymd_opt(2026, 1, 31).unwrap());
    }

    fn event(
        provider: &'static str,
        model: &str,
        at: Hour,
        out: u64,
        key: Option<u64>,
    ) -> UsageEvent {
        let at = at.start();
        UsageEvent {
            provider,
            model: model.into(),
            date: at.with_timezone(&Local).date_naive(),
            at,
            tokens: TokenCounts {
                output: out,
                ..Default::default()
            },
            key,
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

    fn device(id: &str) -> DeviceRecord {
        DeviceRecord {
            id: id.into(),
            hostname: format!("{id}-host"),
            label: String::new(),
            os: "linux".into(),
        }
    }

    fn tokens_for(store: &FleetStore, id: &str) -> u64 {
        store.devices[id]
            .buckets
            .iter()
            .map(|b| b.tokens.total())
            .sum()
    }

    #[test]
    fn events_inside_one_hour_fold_into_one_bucket() {
        let at = hour("2026-08-25T14");
        let mut late = event("claude", "opus", at, 5, None);
        late.at = at.start() + chrono::Duration::minutes(59);
        let buckets = bucketize(&[event("claude", "opus", at, 7, None), late]);

        assert_eq!(buckets.len(), 1);
        assert_eq!(buckets[0].tokens.output, 12);
        assert_eq!(buckets[0].hour, at);
    }

    #[test]
    fn one_bucket_set_reads_as_two_calendars() {
        // 02:00 UTC is still the 24th in Montreal and already the 25th in Paris.
        let at = hour("2026-08-25T02");
        let paris = FixedOffset::east_opt(2 * 3600).expect("offset");
        let montreal = FixedOffset::west_opt(4 * 3600).expect("offset");

        assert_eq!(at.date_at(paris).to_string(), "2026-08-25");
        assert_eq!(at.date_at(montreal).to_string(), "2026-08-24");
    }

    #[test]
    fn a_reread_replaces_its_window_and_keeps_the_months_before_it() {
        // The trap this store exists for: on the 1st, `cost::window_start`
        // reaches back seven days, so a contribution rebuilt from transcripts
        // alone drops everything older.
        let mut store = FleetStore::new();
        let july = hour("2026-07-14T09");
        let august = hour("2026-08-20T09");

        store.upsert_local(
            &device("a"),
            hour("2026-07-01T00"),
            &[
                event("claude", "opus", july, 100, Some(1)),
                event("claude", "opus", august, 40, Some(2)),
            ],
            1,
        );
        assert_eq!(tokens_for(&store, "a"), 140);

        store.upsert_local(
            &device("a"),
            hour("2026-08-01T00"),
            &[event("claude", "opus", august, 55, Some(2))],
            2,
        );

        assert_eq!(
            tokens_for(&store, "a"),
            155,
            "July survived, August replaced"
        );
        assert_eq!(store.devices["a"].covers_from, Some(hour("2026-07-01T00")));
    }

    #[test]
    fn compacted_openbot_history_needs_a_full_day_on_each_receiver() {
        let start = hour("2026-08-03T00");
        let at = hour("2026-08-03T18");
        let now = hour("2026-09-22T18").start();
        let mut call = event("codex", "gpt-5", at, 7, Some(1));
        call.openbot = true;
        let mut source = FleetStore::new();
        source.upsert_local(&device("old"), start, &[call], 1);
        let publish = |days| {
            source
                .contribution("old", now, &["codex".into()], days)
                .unwrap()
        };
        let mut legacy = publish(51);
        legacy.buckets[0].openbot = false;
        let mut receiver = FleetStore::new();
        receiver.absorb(&legacy);
        receiver.compact(now, 35);
        assert_eq!(
            receiver.devices["old"].buckets[0].hour,
            Hour::midday(at.utc_date())
        );
        let mut offline: FleetStore =
            serde_json::from_slice(&serde_json::to_vec(&receiver).unwrap()).unwrap();
        let repair = publish(51);
        assert_eq!(repair.covers_from, start);
        receiver.absorb(&repair);
        offline.absorb(&publish(35));
        assert!(!offline.devices["old"].buckets[0].openbot);
        offline.absorb(&repair);
        for store in [&receiver, &offline] {
            assert_eq!(tokens_for(store, "old"), 7);
            assert!(store.devices["old"].buckets[0].openbot);
        }
    }

    #[test]
    fn a_fresh_openbot_publication_repairs_an_older_receivers_cache() {
        let early = hour("2026-08-03T08");
        let late = hour("2026-08-25T14");
        let mut background = event("codex", "gpt-5", early, 7, Some(1));
        background.openbot = true;
        background.session = Some("openbot:private".into());
        let ordinary = event("codex", "gpt-5", late, 40, Some(2));
        let mut publisher = FleetStore::new();
        publisher.upsert_local(&device("old"), early, std::slice::from_ref(&background), 1);
        let fresh = publisher
            .contribution("old", late.start(), &["codex".into()], 35)
            .unwrap();
        let mut legacy = serde_json::to_value(&fresh).unwrap();
        legacy["buckets"][0]
            .as_object_mut()
            .unwrap()
            .remove("bg")
            .unwrap();
        let mut receiver = FleetStore::new();
        receiver.absorb(&serde_json::from_value(legacy).unwrap());
        let mut receiver: FleetStore =
            serde_json::from_slice(&serde_json::to_vec(&receiver).unwrap()).unwrap();
        assert!(!receiver.devices["old"].buckets[0].openbot);
        let narrow = publisher
            .contribution("old", late.start(), &["codex".into()], 7)
            .unwrap();
        receiver.absorb(&narrow);
        assert!(!receiver.devices["old"].buckets[0].openbot);
        receiver.absorb(&fresh);
        assert!(receiver.devices["old"].buckets[0].openbot);
        let me = device("new");
        receiver.upsert_local(&me, early, std::slice::from_ref(&ordinary), 2);
        receiver.adopt("old", "new", 3).unwrap();
        receiver.backfill_local(&me, early, &[ordinary, background], late.start());
        assert_eq!(tokens_for(&receiver, "new"), 47);
    }

    #[test]
    fn adopted_openbot_history_is_replaced_on_restore() {
        let early = hour("2026-08-03T08");
        let late = hour("2026-08-25T14");
        let mut background = event("codex", "gpt-5", early, 7, Some(1));
        background.openbot = true;
        background.session = Some("openbot:private".into());
        let ordinary = event("codex", "gpt-5", late, 40, Some(2));
        let mut old = FleetStore::new();
        old.upsert_local(&device("old"), early, std::slice::from_ref(&background), 1);
        let wire = old
            .contribution("old", late.start(), &["codex".into()], 35)
            .unwrap();
        let excluded = old
            .contribution("old", late.start(), &["claude".into()], 35)
            .unwrap();
        assert!(excluded.buckets.is_empty() && excluded.session_prints.is_empty());
        let data = serde_json::to_string(&wire).unwrap();
        assert!(!data.contains("private"));
        let mut new = FleetStore::new();
        new.absorb(&serde_json::from_str(&data).unwrap());
        let me = device("new");
        new.upsert_local(&me, early, std::slice::from_ref(&ordinary), 2);
        new.adopt("old", "new", 3).unwrap();
        assert_eq!(tokens_for(&new, "new"), 47);
        let restored = [ordinary, background];
        for _ in 0..2 {
            new.backfill_local(&me, early, &restored, late.start());
            assert_eq!(tokens_for(&new, "new"), 47);
        }
        let mut unmarked = wire.clone();
        unmarked.buckets[0].openbot = false;
        assert_ne!(
            crate::sync::content_hash(&wire),
            crate::sync::content_hash(&unmarked)
        );
        assert_eq!(new.devices["new"].session_prints.len(), 1);
    }

    #[test]
    fn openbot_and_rollouts_have_independent_history() {
        let mut store = FleetStore::new();
        let me = device("a");
        let from = hour("2026-08-01T00");
        let early = hour("2026-08-03T08");
        let late = hour("2026-08-25T14");
        let now = late.start();
        let archived = event("codex", "gpt-5", early, 100, Some(1));
        let current = event("codex", "gpt-5", late, 40, Some(2));
        let mut background = event("codex", "gpt-5", early, 7, Some(3));
        background.openbot = true;
        background.session = Some(format!("openbot:{}", "a".repeat(64)));
        let mixed = [current.clone(), background.clone()];
        store.upsert_local(&me, from, &[archived.clone(), current.clone()], 1);
        store.upsert_local(&me, from, &mixed, 2);
        assert_eq!(tokens_for(&store, "a"), 147);
        store.backfill_local(&me, from, &mixed, now);
        assert_eq!(tokens_for(&store, "a"), 147);
        assert!(
            store.devices["a"]
                .days
                .iter()
                .all(|day| day.date != early.utc_date())
        );
        let prior = store.synthetic_events("a", from, &mixed);
        assert_eq!(prior.iter().map(|e| e.tokens.total()).sum::<u64>(), 100);
        store.merge_local(&me, from, &mixed, 3);
        assert_eq!(tokens_for(&store, "a"), 147);
        let mut store: FleetStore =
            serde_json::from_slice(&serde_json::to_vec(&store).unwrap()).unwrap();
        store.upsert_local(&me, from, &[archived.clone(), current.clone()], 4);
        assert_eq!(tokens_for(&store, "a"), 147);
        let held = store.held_events("a", &["codex"]);
        assert_eq!(
            held.iter()
                .filter(|e| e.openbot)
                .map(|e| e.tokens.total())
                .sum::<u64>(),
            7
        );
        store.upsert_local(&me, from, std::slice::from_ref(&background), 5);
        assert_eq!(tokens_for(&store, "a"), 147);
        let wire = store.contribution("a", now, &["codex".into()], 35).unwrap();
        assert_eq!(
            wire.buckets.iter().map(|b| b.tokens.total()).sum::<u64>(),
            147
        );
        assert!(!serde_json::to_string(&wire).unwrap().contains("openbot"));
        assert_eq!(wire.buckets.len(), 3);
        assert_eq!(wire.buckets.iter().filter(|b| b.openbot).count(), 1);
        assert!(wire.buckets.iter().all(|b| b.provider == "codex"));
        let mut peer = FleetStore::new();
        peer.absorb(&wire);
        assert_eq!(peer.left_out("b", &mixed, now).count(), 1);
        let later = hour("2026-11-01T00").start();
        store.compact(later, 35);
        store.backfill_local(&me, from, &[archived, current], later);
        assert_eq!(tokens_for(&store, "a"), 147);
    }

    #[test]
    fn a_backfill_replaces_only_what_the_transcripts_still_hold() {
        let mut store = FleetStore::new();
        store.upsert_local(
            &device("a"),
            hour("2026-03-01T00"),
            &[
                event("claude", "opus", hour("2026-03-10T09"), 100, Some(1)),
                event("claude", "opus", hour("2026-08-20T09"), 40, Some(2)),
            ],
            1,
        );
        let now = hour("2026-08-25T12").start();
        let reach = hour("2025-08-01T00");

        store.backfill_local(
            &device("a"),
            reach,
            &[
                event("claude", "opus", hour("2026-08-20T09"), 55, Some(2)),
                event("codex", "gpt", hour("2026-02-01T09"), 1, Some(3)),
            ],
            now,
        );
        assert_eq!(
            tokens_for(&store, "a"),
            156,
            "March has no Claude transcript left, so it survives a Codex one older still"
        );
        assert_eq!(store.devices["a"].covers_from, Some(reach));

        let recent = Bucket {
            hour: hour("2026-08-25T12"),
            ..store.devices["a"].buckets[0].clone()
        };
        store
            .devices
            .get_mut("a")
            .expect("slice")
            .buckets
            .push(recent);
        let before = tokens_for(&store, "a");
        store.backfill_local(&device("a"), reach, &[], now);
        assert_eq!(
            tokens_for(&store, "a"),
            before,
            "finding nothing erases nothing, not even this hour's"
        );
    }

    #[test]
    fn a_backfill_never_lands_beside_a_rolled_up_day() {
        let mut store = FleetStore::new();
        store.upsert_local(&device("a"), hour("2026-03-01T00"), &[], 1);
        store
            .devices
            .get_mut("a")
            .expect("slice")
            .buckets
            .push(Bucket {
                hour: Hour::midday("2026-03-10".parse().expect("date")),
                provider: "claude".into(),
                model: "opus".into(),
                attribution: Default::default(),
                openbot: false,
                granularity: Granularity::Day,
                login: None,
                sessions: 0,
                source: crate::cost::Source::Cli,
                tokens: TokenCounts {
                    output: 1000,
                    ..Default::default()
                },
            });

        store.backfill_local(
            &device("a"),
            hour("2025-08-01T00"),
            &[
                event("claude", "opus", hour("2026-03-10T15"), 7, Some(1)),
                event("claude", "opus", hour("2026-03-11T09"), 20, Some(2)),
            ],
            hour("2026-08-25T12").start(),
        );
        assert_eq!(
            tokens_for(&store, "a"),
            1020,
            "the day stands whole and the re-read starts the day after"
        );
    }

    #[test]
    fn adopting_moves_only_what_predates_the_new_device() {
        let mut store = FleetStore::new();
        store.upsert_local(
            &device("old"),
            hour("2025-09-15T00"),
            &[
                event("claude", "opus", hour("2026-09-29T09"), 1, Some(1)),
                event("claude", "opus", hour("2026-09-30T21"), 2, Some(2)),
                event("claude", "opus", hour("2026-09-30T23"), 4, Some(3)),
                event("claude", "opus", hour("2026-10-12T09"), 8, Some(4)),
            ],
            1,
        );
        let slice = store.devices.get_mut("old").expect("old slice");
        for (date, out) in [("2026-01-14", 16), ("2026-09-30", 32)] {
            slice.buckets.push(Bucket {
                hour: Hour::midday(date.parse().expect("date")),
                provider: "claude".into(),
                model: "opus".into(),
                attribution: Default::default(),
                openbot: false,
                granularity: Granularity::Day,
                login: None,
                sessions: 0,
                source: crate::cost::Source::Cli,
                tokens: TokenCounts {
                    output: out,
                    ..Default::default()
                },
            });
        }
        store.upsert_local(
            &device("new"),
            hour("2026-09-30T22"),
            &[
                event("claude", "opus", hour("2026-09-30T23"), 64, Some(3)),
                event("claude", "opus", hour("2026-10-12T09"), 128, Some(5)),
            ],
            2,
        );

        // What a backfill leaves behind: coverage reaching far past the data.
        store.devices.get_mut("new").expect("new slice").covers_from = Some(hour("2025-08-01T00"));

        let adoption = store.adopt("old", "new", 3).expect("adopted");
        assert_eq!(adoption.buckets, 3);
        assert_eq!(adoption.left_out, 3);
        assert_eq!(
            adoption.range,
            Some((
                "2026-01-14".parse().expect("date"),
                "2026-09-30".parse().expect("date")
            ))
        );
        assert!(!store.devices.contains_key("old"));
        assert_eq!(
            tokens_for(&store, "new"),
            16 + 1 + 2 + 64 + 128,
            "the new device's own window wins, and the straddling day stays out"
        );
        let new = &store.devices["new"];
        assert_eq!(new.covers_from, Some(hour("2025-08-01T00")));
        assert_eq!(
            new.adopted,
            vec![Adopted {
                id: "old".into(),
                at_ms: 3
            }]
        );
        let days: Vec<String> = new.days.iter().map(|d| d.date.to_string()).collect();
        assert_eq!(days, ["2026-09-29", "2026-09-30", "2026-10-12"]);
        assert_eq!(
            new.days.last().map(|d| d.events),
            Some(1),
            "the new device's digest for a shared day is the one kept"
        );

        assert!(
            store.adopt("old", "new", 4).is_none(),
            "nothing left to adopt"
        );
        assert!(store.adopt("new", "new", 4).is_none());

        let now = hour("2026-10-21T12").start();
        store.compact(now, WIRE_RETENTION_DAYS);
        store.prune(now);
        let once = store.devices["new"].buckets.clone();
        store.compact(now, WIRE_RETENTION_DAYS);
        store.prune(now);
        assert_eq!(once, store.devices["new"].buckets);
        assert_eq!(
            tokens_for(&store, "new"),
            16 + 1 + 2 + 64 + 128,
            "compacting an adopted slice moves tokens, it does not lose them"
        );
    }

    #[test]
    fn an_adoption_is_settled_only_on_a_device_silent_since() {
        let mut store = FleetStore::new();
        for (id, at) in [("old", "2026-01-10T09"), ("new", "2026-03-10T09")] {
            store.upsert_local(
                &device(id),
                hour(at),
                &[event("claude", "opus", hour(at), 5, None)],
                10,
            );
        }
        store.devices.get_mut("new").expect("new").adopted = vec![Adopted {
            id: "old".into(),
            at_ms: 9,
        }];
        store.settle_adoptions("local");
        assert!(
            store.devices.contains_key("old"),
            "old wrote after the adoption, so it is live and stays"
        );

        store.devices.get_mut("new").expect("new").adopted[0].at_ms = 10;
        store.settle_adoptions("old");
        assert!(store.devices.contains_key("old"), "never fold this machine");

        store.settle_adoptions("local");
        assert!(!store.devices.contains_key("old"));
        assert_eq!(tokens_for(&store, "new"), 10);
    }

    #[test]
    fn a_peer_contribution_never_shortens_what_we_already_hold() {
        let mut store = FleetStore::new();
        store.upsert_local(
            &device("b"),
            hour("2026-06-01T00"),
            &[event("claude", "opus", hour("2026-06-10T09"), 90, Some(3))],
            1,
        );

        store.absorb(&Contribution {
            schema_version: SCHEMA_VERSION,
            device: device("b"),
            written_at_ms: 5,
            tz_offset_minutes: 0,
            covers_from: hour("2026-08-01T00"),
            providers: vec!["claude".into()],
            buckets: bucketize(&[event("claude", "opus", hour("2026-08-09T09"), 10, Some(4))]),
            days: Vec::new(),
            adopted: Vec::new(),
            windows: Default::default(),
            session_prints: Default::default(),
        });

        assert_eq!(
            tokens_for(&store, "b"),
            100,
            "June is older than the wire cap"
        );
    }

    #[test]
    fn the_same_tree_read_twice_is_reported_and_counted_once() {
        let at = hour("2026-08-25T14");
        let shared = [event("claude", "opus", at, 60, Some(0xabc))];
        let mut store = FleetStore::new();
        store.upsert_local(&device("a"), hour("2026-08-01T00"), &shared, 1);
        store.upsert_local(&device("z"), hour("2026-08-01T00"), &shared, 1);

        let overlaps = store.overlaps();
        assert_eq!(overlaps.len(), 1);
        assert_eq!(
            overlaps[0].kept, "a",
            "smallest id, agreed without coordinating"
        );

        let events = store.synthetic_events("nobody", hour("2099-01-01T00"), &[]);
        assert_eq!(events.iter().map(|e| e.tokens.output).sum::<u64>(), 60);
    }

    #[test]
    fn two_devices_that_merely_spent_the_same_are_not_an_overlap() {
        let at = hour("2026-08-25T14");
        let mut store = FleetStore::new();
        let local = [event("claude", "opus", at, 60, Some(1))];
        store.upsert_local(&device("a"), hour("2026-08-01T00"), &local, 1);
        store.upsert_local(
            &device("z"),
            hour("2026-08-01T00"),
            &[event("claude", "opus", at, 60, Some(2))],
            1,
        );

        assert!(store.overlaps().is_empty());
        let events = store.synthetic_events("nobody", hour("2099-01-01T00"), &[]);
        assert_eq!(events.iter().map(|e| e.tokens.output).sum::<u64>(), 120);
    }

    #[test]
    fn synthetic_events_leave_the_local_window_to_the_transcripts() {
        let at = hour("2026-08-25T14");
        let mut store = FleetStore::new();
        let local = [event("claude", "opus", at, 60, Some(1))];
        store.upsert_local(&device("a"), hour("2026-08-01T00"), &local, 1);

        assert!(store.synthetic_events("a", at, &local).is_empty());
        assert_eq!(
            store
                .synthetic_events("a", hour("2026-08-25T15"), &local)
                .len(),
            1
        );
        assert_eq!(store.synthetic_events("other", at, &local).len(), 1);
    }

    #[test]
    fn content_hash_ignores_the_write_time() {
        let mut store = FleetStore::new();
        store.upsert_local(
            &device("a"),
            hour("2026-08-01T00"),
            &[event("claude", "opus", hour("2026-08-25T14"), 60, Some(1))],
            1,
        );
        let now = hour("2026-08-25T15").start();
        let providers = vec!["claude".to_string()];

        let first = store
            .contribution("a", now, &providers, WIRE_RETENTION_DAYS)
            .expect("slice");
        let mut later = first.clone();
        later.written_at_ms += 60_000;
        assert_eq!(content_hash(&first), content_hash(&later));

        later.buckets[0].tokens.output += 1;
        assert_ne!(content_hash(&first), content_hash(&later));
    }

    /// The knob was declared, documented, defaulted and never read: a user
    /// setting 90 silently got 35.
    #[test]
    fn the_configured_retention_is_what_reaches_the_wire() {
        let now = hour("2026-08-25T12").start();
        let mut store = FleetStore::new();
        store.upsert_local(
            &device("a"),
            hour("2026-01-01T00"),
            &[
                event("claude", "opus", hour("2026-08-25T11"), 10, Some(1)),
                event("claude", "opus", hour("2026-08-24T09"), 20, Some(2)),
                event("claude", "opus", hour("2026-07-01T09"), 30, Some(3)),
            ],
            1,
        );
        let providers = vec!["claude".to_string()];
        let published = |days: i64| {
            store
                .contribution("a", now, &providers, days)
                .expect("slice")
                .buckets
                .len()
        };

        assert_eq!(published(1), 1, "an hour ago only");
        assert_eq!(published(2), 2, "yesterday too");
        assert_eq!(published(90), 3, "a long retention reaches July");
        assert_eq!(
            published(0),
            published(1),
            "a nonsense retention clamps to a day rather than publishing nothing"
        );
    }

    #[test]
    /// A provider with no transcript reader behind it has a `CostInfo` and no
    /// events under it, so publishing it would report a machine that had gone
    /// quiet. Every provider with a reader is on the wire; GLM is the one
    /// without one of its own.
    fn a_ccusage_only_provider_never_reaches_the_wire() {
        assert!(syncable("claude"));
        assert!(syncable("kimi"));
        assert!(!syncable("glm"));

        let mut store = FleetStore::new();
        store.upsert_local(
            &device("a"),
            hour("2026-08-01T00"),
            &[
                event("claude", "opus", hour("2026-08-25T14"), 60, Some(1)),
                event("glm", "glm-4.6", hour("2026-08-25T14"), 99, Some(2)),
            ],
            1,
        );

        let published = store
            .contribution(
                "a",
                hour("2026-08-25T15").start(),
                &["claude".to_string(), "glm".to_string()],
                WIRE_RETENTION_DAYS,
            )
            .expect("slice");

        assert_eq!(published.providers, vec!["claude".to_string()]);
        assert_eq!(published.buckets.len(), 1);
        assert_eq!(published.buckets[0].provider, "claude");
    }

    #[test]
    fn local_gaps_leave_cloud_requests_available_for_rating() {
        let root = std::env::temp_dir().join(format!("tg-local-gap-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let config = crate::TokenGaugeConfig {
            cache_file: root.join("cache.json"),
            ..Default::default()
        };
        let now = chrono::Utc::now();
        let at = Hour::containing(now);
        let mut cloud = event("claude", "opus", at, 200, Some(1));
        cloud.one_request = true;
        let local = event("local", "gpt", at, 100, Some(2));
        let outcome = crate::sync::refresh_scoped(
            &config,
            &[cloud, local],
            now.date_naive().pred_opt().unwrap(),
            &[root.join("pi")],
            crate::cost::GapScope::Local,
        );
        assert_eq!(outcome.held, ["local"]);
        assert_eq!(outcome.events.len(), 1);
        assert_eq!(outcome.events[0].provider, "local");
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn concurrent_local_and_openbot_gaps_leave_ordinary_calls_live() {
        let root = crate::statefiles::tests::cache_test_dir("local-openbot-gap");
        let config = crate::TokenGaugeConfig {
            cache_file: root.join("cache.json"),
            ..Default::default()
        };
        let at = Hour::containing(Utc::now());
        let ordinary = event("codex", "gpt-5", at, 40, Some(1));
        let local = event("local", "gpt", at, 20, Some(2));
        let mut background = event("codex", "gpt-5", at, 7, Some(3));
        background.openbot = true;
        let events = [ordinary, local, background];
        let outcome = crate::sync::refresh_scoped(
            &config,
            &events,
            at.utc_date().pred_opt().unwrap(),
            &[root.join("pi"), root.join("openbot.jsonl")],
            crate::cost::GapScope::LocalAndOpenBot,
        );
        assert!(!events[0].held_by(&outcome.held));
        assert!(events[1].held_by(&outcome.held));
        assert!(events[2].held_by(&outcome.held));
        assert_eq!(
            outcome.events.iter().map(|e| e.tokens.total()).sum::<u64>(),
            27
        );
        let all = crate::sync::refresh(
            &config,
            &events,
            at.utc_date().pred_opt().unwrap(),
            &[root.join("sessions")],
        );
        assert!(events.iter().all(|e| e.held_by(&all.held)));
        assert_eq!(all.events.iter().map(|e| e.tokens.total()).sum::<u64>(), 67);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn excluded_providers_leave_no_daily_fingerprint() {
        let mut store = FleetStore::new();
        store.upsert_local(
            &device("a"),
            hour("2026-08-01T00"),
            &[
                event("claude", "opus", hour("2026-08-24T11"), 10, Some(1)),
                event("local", "gpt", hour("2026-08-24T11"), 10, Some(2)),
                event("local", "gpt", hour("2026-08-23T11"), 10, Some(3)),
                event("claude", "opus", hour("2026-08-22T11"), 10, Some(4)),
            ],
            1,
        );
        let published = store
            .contribution(
                "a",
                hour("2026-08-25T15").start(),
                &["claude".into()],
                WIRE_RETENTION_DAYS,
            )
            .unwrap();
        assert_eq!(published.buckets.len(), 2);
        assert!(published.buckets.iter().all(|b| b.provider == "claude"));
        assert_eq!(published.days.len(), 1);
        assert_eq!(published.days[0].date.to_string(), "2026-08-22");
    }

    #[test]
    fn prune_keeps_the_retention_window() {
        let now = hour("2026-08-25T00").start();
        let mut store = FleetStore::new();
        store.upsert_local(
            &device("a"),
            hour("2020-01-01T00"),
            &[
                event(
                    "claude",
                    "opus",
                    Hour::containing(now).minus_days(500),
                    10,
                    Some(1),
                ),
                event(
                    "claude",
                    "opus",
                    Hour::containing(now).minus_days(10),
                    20,
                    Some(2),
                ),
            ],
            1,
        );

        store.prune(now);
        assert_eq!(tokens_for(&store, "a"), 20);
        assert!(store.devices["a"].covers_from.expect("floor") > hour("2020-01-01T00"));
    }

    #[test]
    fn device_cache_reads_follow_the_same_filters_as_tokens() {
        let at = hour("2026-08-04T09");
        let mut store = FleetStore::new();
        let mut call = event("codex", "gpt-5.5", at, 4, Some(1));
        call.tokens.cache_read = 25;
        call.tokens.cache_write_5m = 3;
        let mut other = call.clone();
        other.model = "another".into();
        other.key = Some(2);
        store.upsert_local(&device("a"), at, &[call, other], 1);
        let rows = store.device_totals(
            "codex",
            (at.utc_date(), at.utc_date()),
            FixedOffset::east_opt(0).unwrap(),
            &PriceTable::default(),
            "a",
            Some("gpt-5.5"),
        );
        assert_eq!(rows[0].tokens, 32);
        assert_eq!(rows[0].cache_read_tokens, Some(25));
        let mut old = serde_json::to_value(&rows[0]).unwrap();
        assert_eq!(
            old.as_object_mut().unwrap().remove("cacheReadTokens"),
            Some(25.into())
        );
        assert!(
            serde_json::from_value::<DeviceCost>(old)
                .unwrap()
                .cache_read_tokens
                .is_none()
        );
    }

    #[test]
    fn device_totals_rank_and_flag_partial_coverage() {
        let utc = FixedOffset::east_opt(0).expect("offset");
        let mut store = FleetStore::new();
        store.upsert_local(
            &device("a"),
            hour("2026-08-01T00"),
            &[event("claude", "opus", hour("2026-08-04T09"), 10, Some(1))],
            1,
        );
        store.upsert_local(
            &device("z"),
            hour("2026-08-20T00"),
            &[event("claude", "opus", hour("2026-08-21T09"), 50, Some(2))],
            2,
        );

        let rows = store.device_totals(
            "claude",
            (
                hour("2026-08-01T00").utc_date(),
                hour("2026-08-25T00").utc_date(),
            ),
            utc,
            &PriceTable::default(),
            "a",
            None,
        );

        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].device_id, "z", "ranked by tokens");
        assert!(rows[0].partial, "joined mid-month");
        assert!(!rows[1].partial);
        assert!(rows[1].is_local);
    }

    /// Two machines that sync the same transcript tree report the same day
    /// twice. The row total keeps one copy, so a split that counted both would
    /// out-run the row it splits - the one thing the split must never do.
    #[test]
    fn device_totals_drop_the_copy_of_a_day_the_row_total_drops() {
        let utc = FixedOffset::east_opt(0).expect("offset");
        let events = [event("claude", "opus", hour("2026-08-04T09"), 10, Some(1))];
        let mut store = FleetStore::new();
        store.upsert_local(&device("a"), hour("2026-08-01T00"), &events, 1);
        store.upsert_local(&device("b"), hour("2026-08-01T00"), &events, 2);
        assert_eq!(store.overlaps().len(), 1, "the same day, read twice");

        let rows = store.device_totals(
            "claude",
            (
                hour("2026-08-01T00").utc_date(),
                hour("2026-08-25T00").utc_date(),
            ),
            utc,
            &PriceTable::default(),
            "a",
            None,
        );

        // `synthetic_events` with a local id the store does not hold is what
        // `build_report` sums the row total out of.
        let row_total: u64 = store
            .synthetic_events("neither", hour("2026-09-01T00"), &[])
            .iter()
            .map(|e| e.tokens.total())
            .sum();
        let split: u64 = rows.iter().map(|r| r.tokens).sum();

        assert_eq!(rows.len(), 1, "one machine is credited, not both");
        assert_eq!(split, row_total);
    }

    fn in_session(mut event: UsageEvent, session: &str) -> UsageEvent {
        event.session = Some(session.into());
        event
    }

    /// What `sync::refresh` does with one device's read: leave out what a
    /// peer counted first, fold the rest in, and hand the report what is
    /// kept.
    fn read_on(
        store: &mut FleetStore,
        id: &str,
        from: Hour,
        read: &[UsageEvent],
    ) -> Vec<UsageEvent> {
        let now = from.start() + chrono::Duration::days(10);
        let left_out = store.left_out(id, read, now);
        store.upsert_local_leaving(&device(id), from, read, &left_out, 2);
        let mut kept = read.to_vec();
        left_out.drop_from(&mut kept);
        kept
    }

    fn report_total(
        store: &FleetStore,
        id: &str,
        from: Hour,
        read: &[UsageEvent],
        kept: &[UsageEvent],
    ) -> u64 {
        kept.iter()
            .chain(&store.synthetic_events(id, from, read))
            .map(|e| e.tokens.total())
            .sum()
    }

    /// A session moved from `z` to `b` (t3cc `send`) keeps every call's
    /// dedup key. `z` counted the moved call before the move, `b` reads it
    /// again, and the two days differ by each side's other usage, so the
    /// whole-day fold does not catch it. Every fleet view has to count it once.
    #[test]
    fn a_call_counted_on_one_device_and_read_on_another_counts_once() {
        let utc = FixedOffset::east_opt(0).expect("offset");
        let from = hour("2026-08-01T00");
        let moved = in_session(
            event("claude", "opus", hour("2026-08-04T09"), 100, Some(1)),
            "moved",
        );
        let mut store = FleetStore::new();
        read_on(
            &mut store,
            "z",
            from,
            &[
                moved.clone(),
                in_session(
                    event("claude", "opus", hour("2026-08-04T10"), 7, Some(2)),
                    "z-own",
                ),
            ],
        );
        let read = [
            moved,
            in_session(
                event("claude", "opus", hour("2026-08-04T11"), 5, Some(3)),
                "b-own",
            ),
        ];
        let kept = read_on(&mut store, "b", from, &read);
        assert!(store.overlaps().is_empty(), "the days differ");

        let expected = 100 + 7 + 5;
        assert_eq!(
            report_total(&store, "b", from, &read, &kept),
            expected,
            "the report total"
        );

        let range = (from.utc_date(), hour("2026-08-25T00").utc_date());
        let prices = PriceTable::default();
        let split: u64 = store
            .device_totals("claude", range, utc, &prices, "b", None)
            .iter()
            .map(|row| row.tokens)
            .sum();
        assert_eq!(split, expected, "the per-device split");

        let archive = PriceArchive::default();
        let exported: u64 = store
            .export_rows(None, utc, &prices, &archive)
            .iter()
            .map(|row| row.total_tokens)
            .sum();
        assert_eq!(exported, expected, "--export");

        let usage: u64 = store
            .usage_export(None, utc, &prices, &archive, 3, false)
            .rows
            .iter()
            .map(|row| row.tokens.total())
            .sum();
        assert_eq!(usage, expected, "--usage-json");

        let history: u64 = store
            .totals_by_step("claude", range, utc, Step::Day, &prices, &archive)
            .steps
            .values()
            .map(|(tokens, _)| tokens)
            .sum();
        assert_eq!(history, expected, "the day rows");
    }

    fn fleet_total(store: &FleetStore) -> u64 {
        store
            .synthetic_events("nobody", hour("2099-01-01T00"), &[])
            .iter()
            .map(|e| e.tokens.total())
            .sum()
    }

    /// Two devices that counted the same session-hour before either saw the
    /// other's print: the smaller id keeps it, and further reads on either
    /// side leave it where it is instead of handing it back and forth.
    #[test]
    fn a_tie_is_kept_by_the_smaller_id_and_stays_there() {
        let from = hour("2026-08-01T00");
        let copied = [in_session(
            event("claude", "opus", hour("2026-08-04T09"), 100, Some(1)),
            "s",
        )];
        let mut store = FleetStore::new();
        store.upsert_local(&device("a"), from, &copied, 1);
        store.upsert_local(&device("b"), from, &copied, 1);
        assert_eq!(fleet_total(&store), 100, "the whole-day fold, meanwhile");

        for _ in 0..3 {
            read_on(&mut store, "b", from, &copied);
            read_on(&mut store, "a", from, &copied);
            assert_eq!(tokens_for(&store, "a"), 100);
            assert_eq!(tokens_for(&store, "b"), 0);
            assert_eq!(fleet_total(&store), 100);
        }
        assert!(store.overlaps().is_empty(), "nothing left to fold by day");
    }

    /// The source re-reads after the move deleted its copy: its buckets lose
    /// the session, and the target takes it back on its next read.
    #[test]
    fn a_session_the_source_dropped_comes_back_to_the_target() {
        let from = hour("2026-08-01T00");
        let own = in_session(
            event("claude", "opus", hour("2026-08-02T08"), 3, Some(9)),
            "a",
        );
        let moved = in_session(
            event("claude", "opus", hour("2026-08-04T09"), 100, Some(1)),
            "s",
        );
        let mut store = FleetStore::new();
        read_on(&mut store, "z", from, &[own.clone(), moved.clone()]);
        read_on(&mut store, "b", from, std::slice::from_ref(&moved));
        assert_eq!(fleet_total(&store), 103);

        read_on(&mut store, "z", from, std::slice::from_ref(&own));
        assert_eq!(fleet_total(&store), 3, "for the one read in between");
        read_on(&mut store, "b", from, std::slice::from_ref(&moved));
        assert_eq!(tokens_for(&store, "b"), 100);
        assert_eq!(fleet_total(&store), 103);
    }

    /// `--copy`, and both machines carry on in the session afterwards: the
    /// copied hours count once, each side's later calls count on that side.
    #[test]
    fn a_copied_session_both_sides_continue_counts_each_call_once() {
        let from = hour("2026-08-01T00");
        let call =
            |at: &str, out, key| in_session(event("claude", "opus", hour(at), out, Some(key)), "s");
        let copied = [call("2026-08-04T09", 100, 1), call("2026-08-04T10", 50, 2)];
        let mut store = FleetStore::new();
        read_on(&mut store, "z", from, &copied);

        let on_z = [copied.as_slice(), &[call("2026-08-05T09", 7, 3)]].concat();
        let on_b = [copied.as_slice(), &[call("2026-08-05T11", 5, 4)]].concat();
        read_on(&mut store, "b", from, &on_b);
        read_on(&mut store, "z", from, &on_z);
        read_on(&mut store, "b", from, &on_b);

        assert_eq!(tokens_for(&store, "z"), 157);
        assert_eq!(tokens_for(&store, "b"), 5);
        assert_eq!(fleet_total(&store), 162);
    }

    /// A peer on an older build publishes no prints, so nothing is left out
    /// for it: the fleet behaves exactly as before, whole-day fold included.
    #[test]
    fn a_peer_without_prints_changes_nothing() {
        let from = hour("2026-08-01T00");
        let shared = [in_session(
            event("claude", "opus", hour("2026-08-04T09"), 60, Some(1)),
            "s",
        )];
        let mut store = FleetStore::new();
        store.upsert_local(&device("a"), from, &shared, 1);
        store
            .devices
            .get_mut("a")
            .expect("a")
            .session_prints
            .clear();

        let kept = read_on(&mut store, "b", from, &shared);
        assert_eq!(kept.len(), 1);
        assert_eq!(store.overlaps().len(), 1, "the same day, folded as before");
        assert_eq!(fleet_total(&store), 60);
    }

    /// A peer this device left calls out for leaves the store: what was left
    /// out for it is released, so the next read counts it here.
    #[test]
    fn a_peer_that_leaves_hands_back_what_was_left_out_for_it() {
        let from = hour("2026-08-01T00");
        let moved = [in_session(
            event("claude", "opus", hour("2026-08-04T09"), 100, Some(1)),
            "s",
        )];
        let mut store = FleetStore::new();
        read_on(&mut store, "z", from, &moved);
        read_on(&mut store, "b", from, &moved);
        assert!(!store.release_left_out("b"), "z is still here");

        store.devices.remove("z");
        assert!(store.release_left_out("b"));
        assert!(store.devices["b"].left_out.is_empty());
        read_on(&mut store, "b", from, &moved);
        assert_eq!(tokens_for(&store, "b"), 100);
    }

    /// A session moved here long after its calls were made is read only by a
    /// deep read, past the hours any contribution carries. The peer's prints
    /// outlive their hourly buckets, so the read still leaves them out.
    #[test]
    fn a_deep_read_leaves_out_what_a_peer_printed_before_the_hourly_window() {
        let from = hour("2026-08-01T00");
        let moved = [in_session(
            event("claude", "opus", hour("2026-08-04T09"), 100, Some(1)),
            "s",
        )];
        let mut store = FleetStore::new();
        read_on(&mut store, "z", from, &moved);
        read_on(&mut store, "b", from, &[]);

        let later = from.start() + chrono::Duration::days(HOURLY_RETENTION_DAYS + 20);
        store.compact(later, HOURLY_RETENTION_DAYS);
        assert!(!store.devices["z"].session_prints.is_empty());
        let left_out = store.left_out("b", &moved, later);
        assert_eq!(left_out.count(), 1);
        store.backfill_local_leaving(&device("b"), from, &moved, &left_out, later);
        assert_eq!(fleet_total(&store), 100);

        store.prune(later + chrono::Duration::days(STORE_RETENTION_DAYS));
        assert!(
            store.devices["z"].session_prints.is_empty(),
            "pruned with the buckets"
        );
    }

    /// Where the peer's prints are gone from this store, a deep read finds
    /// what this device left out in its own record, and leaves it out again.
    #[test]
    fn a_deep_read_leaves_out_again_what_it_left_out_before() {
        let from = hour("2026-08-01T00");
        let moved = [in_session(
            event("claude", "opus", hour("2026-08-04T09"), 100, Some(1)),
            "s",
        )];
        let mut store = FleetStore::new();
        read_on(&mut store, "z", from, &moved);
        read_on(&mut store, "b", from, &moved);

        let later = from.start() + chrono::Duration::days(HOURLY_RETENTION_DAYS + 20);
        store.compact(later, HOURLY_RETENTION_DAYS);
        store
            .devices
            .get_mut("z")
            .expect("z")
            .session_prints
            .clear();
        let left_out = store.left_out("b", &moved, later);
        assert_eq!(left_out.count(), 1);
        store.backfill_local_leaving(&device("b"), from, &moved, &left_out, later);
        assert_eq!(fleet_total(&store), 100);
    }

    /// Adopting the device calls were left out for moves the record to the
    /// adopter for what moves with it, so nothing comes back as uncounted.
    #[test]
    fn an_adoption_moves_what_was_left_out_for_the_retired_device() {
        let from = hour("2026-08-01T00");
        let moved = [in_session(
            event("claude", "opus", hour("2026-08-04T09"), 100, Some(1)),
            "s",
        )];
        let mut store = FleetStore::new();
        read_on(&mut store, "r", from, &moved);
        read_on(&mut store, "b", from, &moved);
        store.upsert_local(
            &device("n"),
            from,
            &[event("claude", "opus", hour("2026-08-20T09"), 1, Some(7))],
            3,
        );

        store.adopt("r", "n", 4).expect("adopted");
        assert!(!store.release_left_out("b"), "now left out for n");
        assert_eq!(fleet_total(&store), 101);
    }

    /// A read with gaps leaves the session out too, and records its keys, so
    /// a retry of the same read does not add it either.
    #[test]
    fn a_read_with_gaps_leaves_out_what_a_peer_counted_first() {
        let from = hour("2026-08-01T00");
        let own = in_session(
            event("claude", "opus", hour("2026-08-02T08"), 3, Some(9)),
            "b",
        );
        let moved = in_session(
            event("claude", "opus", hour("2026-08-04T09"), 100, Some(1)),
            "s",
        );
        let mut store = FleetStore::new();
        read_on(&mut store, "z", from, std::slice::from_ref(&moved));
        read_on(&mut store, "b", from, std::slice::from_ref(&own));

        let partial = [own, moved];
        let now = from.start() + chrono::Duration::days(10);
        for _ in 0..2 {
            let left_out = store.left_out("b", &partial, now);
            assert_eq!(left_out.count(), 1);
            store.merge_local_leaving(&device("b"), from, &partial, &left_out, 3);
            assert_eq!(tokens_for(&store, "b"), 3);
        }
        assert_eq!(fleet_total(&store), 103);
    }

    #[test]
    fn session_prints_round_trip_through_the_wire() {
        let mut store = FleetStore::new();
        let from = hour("2026-08-01T00");
        let events = [
            in_session(
                event("claude", "opus", hour("2026-08-04T09"), 1, Some(1)),
                "s",
            ),
            in_session(
                event("claude", "opus", hour("2026-08-04T09"), 1, Some(2)),
                "s",
            ),
            event("claude", "opus", hour("2026-08-04T09"), 1, Some(3)),
        ];
        store.upsert_local(&device("a"), from, &events, 1);
        let now = from.start() + chrono::Duration::days(10);
        let contribution = store
            .contribution("a", now, &["claude".into()], WIRE_RETENTION_DAYS)
            .expect("contribution");
        let prints = &contribution.session_prints["claude"][&hour("2026-08-04T09")];
        assert_eq!(prints.0.len(), 1, "a call with no session has no print");

        let json = serde_json::to_string(&contribution).expect("json");
        let back: Contribution = serde_json::from_str(&json).expect("parse");
        assert_eq!(back.session_prints, contribution.session_prints);

        let mut bare: serde_json::Value = serde_json::from_str(&json).expect("value");
        bare.as_object_mut()
            .expect("object")
            .remove("sessionPrints");
        let older: Contribution = serde_json::from_value(bare).expect("an older peer's");
        assert!(older.session_prints.is_empty());
    }

    /// The narrowed total is what a model row's tooltip attributes, so it has
    /// to come out of the same buckets the unnarrowed one adds up.
    #[test]
    fn device_totals_narrow_to_one_model() {
        let utc = FixedOffset::east_opt(0).expect("offset");
        let mut store = FleetStore::new();
        store.upsert_local(
            &device("a"),
            hour("2026-08-01T00"),
            &[
                event("claude", "opus", hour("2026-08-04T09"), 10, Some(1)),
                event("claude", "haiku", hour("2026-08-04T10"), 90, Some(2)),
            ],
            1,
        );

        let range = (
            hour("2026-08-01T00").utc_date(),
            hour("2026-08-25T00").utc_date(),
        );
        let prices = PriceTable::default();
        let all = store.device_totals("claude", range, utc, &prices, "a", None);
        let opus = store.device_totals("claude", range, utc, &prices, "a", Some("opus"));
        let haiku = store.device_totals("claude", range, utc, &prices, "a", Some("haiku"));

        assert_eq!(all[0].tokens, 100);
        assert_eq!(opus[0].tokens, 10);
        assert_eq!(haiku[0].tokens, 90);
        assert_eq!(
            opus[0].tokens + haiku[0].tokens,
            all[0].tokens,
            "a split that does not add up to its row is worse than none"
        );
    }

    #[test]
    fn a_fleet_of_one_matches_reading_the_transcripts_directly() {
        let now = Utc::now();
        let base = Hour::containing(now);
        let events: Vec<UsageEvent> = (1..=4)
            .map(|n| {
                event(
                    "claude",
                    "opus",
                    base.minus_hours(n * 5),
                    10 * n as u64,
                    Some(n as u64),
                )
            })
            .collect();
        let today = now.with_timezone(&Local).date_naive();
        let prices = PriceTable::default();

        let mut store = FleetStore::new();
        store.upsert_local(&device("a"), base.minus_days(30), &events, 1);
        let synthetic = store.synthetic_events("nobody", base, &[]);

        let direct = build_report(&events, &prices, today);
        let round_tripped = build_report(&synthetic, &prices, today);

        assert_eq!(
            direct.costs["claude"]
                .weekly_history
                .iter()
                .map(|d| d.tokens)
                .sum::<u64>(),
            round_tripped.costs["claude"]
                .weekly_history
                .iter()
                .map(|d| d.tokens)
                .sum::<u64>(),
        );
        assert_eq!(
            direct.costs["claude"].monthly_tokens,
            round_tripped.costs["claude"].monthly_tokens,
        );
    }

    #[test]
    fn compacting_rolls_old_hours_into_days_and_keeps_recent_ones() {
        let now = hour("2026-08-25T12").start();
        let old = hour("2026-01-14T03");
        let mut store = FleetStore::default();
        store.upsert_local(
            &device("a"),
            old,
            &[
                event("claude", "m", old, 100, Some(1)),
                event("claude", "m", hour("2026-01-14T09"), 200, Some(2)),
                event("claude", "m", hour("2026-01-15T09"), 400, Some(3)),
                event("claude", "m", hour("2026-08-24T09"), 800, Some(4)),
            ],
            0,
        );
        assert_eq!(store.devices["a"].buckets.len(), 4);

        store.compact(now, WIRE_RETENTION_DAYS);

        let buckets = &store.devices["a"].buckets;
        assert_eq!(buckets.len(), 3, "the two January hours became one day");
        assert_eq!(
            tokens_for(&store, "a"),
            1500,
            "rolling up moves tokens, it does not lose them"
        );
        let january: Vec<&Bucket> = buckets
            .iter()
            .filter(|b| b.granularity == Granularity::Day)
            .collect();
        assert_eq!(january.len(), 2, "both January days rolled up");
        assert_eq!(
            january[0].tokens.total(),
            300,
            "the 14th's two hours summed"
        );
        assert!(
            buckets
                .iter()
                .any(|b| b.granularity == Granularity::Hour && b.tokens.total() == 800),
            "yesterday is still an hour"
        );
    }

    fn attributed(at: Hour, out: u64, key: u64, login: Option<&str>, starts: bool) -> UsageEvent {
        UsageEvent {
            login: login.map(str::to_owned),
            starts_session: starts,
            ..event("claude", "m", at, out, Some(key))
        }
    }

    #[test]
    fn each_login_keeps_its_own_buckets_through_the_roll_up() {
        let now = hour("2026-08-25T12").start();
        let old = hour("2026-01-14T03");
        let mut store = FleetStore::default();
        let mut proxy = attributed(hour("2026-01-14T05"), 7, 4, Some("aa"), false);
        proxy.source = Source::Proxy;
        store.upsert_local(
            &device("a"),
            old,
            &[
                attributed(old, 100, 1, Some("aa"), true),
                attributed(hour("2026-01-14T04"), 200, 2, Some("bb"), true),
                attributed(hour("2026-01-14T09"), 400, 3, Some("aa"), false),
                proxy,
            ],
            0,
        );
        assert_eq!(store.devices["a"].buckets.len(), 4);

        store.compact(now, WIRE_RETENTION_DAYS);

        let days: Vec<(Option<&str>, Source, u64, u64)> = store.devices["a"]
            .buckets
            .iter()
            .map(|b| (b.login.as_deref(), b.source, b.tokens.total(), b.sessions))
            .collect();
        assert_eq!(
            days,
            [
                (Some("aa"), Source::Cli, 500, 1),
                (Some("aa"), Source::Proxy, 7, 0),
                (Some("bb"), Source::Cli, 200, 1),
            ]
        );
    }

    #[test]
    fn a_bucket_with_no_login_reads_writes_and_hashes_as_before() {
        let plain = r#"{"h":"2026-08-25T14","p":"claude","m":"opus","o":60}"#;
        let bucket: Bucket = serde_json::from_str(plain).unwrap();
        assert_eq!((bucket.login.as_deref(), bucket.sessions), (None, 0));
        assert_eq!(bucket.source, Source::Cli);
        assert_eq!(serde_json::to_string(&bucket).unwrap(), plain);

        let mut store = FleetStore::new();
        store.upsert_local(
            &device("a"),
            hour("2026-08-01T00"),
            &[event("claude", "opus", hour("2026-08-25T14"), 60, Some(1))],
            1,
        );
        let now = hour("2026-08-25T15").start();
        let providers = vec!["claude".to_string()];
        let first = store
            .contribution("a", now, &providers, WIRE_RETENTION_DAYS)
            .expect("slice");
        let mut attributed = first.clone();
        attributed.buckets[0].login = Some("aa".into());
        assert_ne!(content_hash(&first), content_hash(&attributed));
        assert_eq!(
            serde_json::to_string(&attributed.buckets[0]).unwrap(),
            r#"{"h":"2026-08-25T14","p":"claude","m":"opus","l":"aa","o":60}"#
        );
    }

    #[test]
    fn compacting_twice_changes_nothing_the_second_time() {
        let now = hour("2026-08-25T12").start();
        let old = hour("2026-01-14T03");
        let mut store = FleetStore::default();
        store.upsert_local(
            &device("a"),
            old,
            &[
                event("claude", "m", old, 100, Some(1)),
                event("claude", "m", hour("2026-01-14T09"), 200, Some(2)),
            ],
            0,
        );

        store.compact(now, WIRE_RETENTION_DAYS);
        let once = store.devices["a"].buckets.clone();
        store.compact(now, WIRE_RETENTION_DAYS);
        assert_eq!(
            once, store.devices["a"].buckets,
            "a day bucket rolls up to itself"
        );
    }

    #[test]
    fn a_rolled_up_day_keeps_its_date_past_the_dateline() {
        // Midday placement fixes every offset inside +/-12, and UTC+14 is
        // outside it: 2026-01-14T12:00Z is already the 15th in Kiritimati. A
        // day bucket *is* a UTC day and has no hour left to localise, so the
        // readers take its UTC date rather than converting.
        let now = hour("2026-08-25T12").start();
        let mut store = FleetStore::default();
        store.upsert_local(
            &device("a"),
            hour("2026-01-14T03"),
            &[event("claude", "m", hour("2026-01-14T03"), 100, Some(1))],
            0,
        );
        store.compact(now, WIRE_RETENTION_DAYS);
        let bucket = &store.devices["a"].buckets[0];
        assert_eq!(bucket.granularity, Granularity::Day);

        let kiritimati = FixedOffset::east_opt(14 * 3600).expect("offset");
        assert_eq!(
            bucket.hour.date_at(kiritimati).to_string(),
            "2026-01-15",
            "the raw conversion is what would have gone wrong"
        );
        assert_eq!(
            super::bucket_date(bucket, kiritimati).to_string(),
            "2026-01-14",
            "the reader keeps the day it was rolled up from"
        );

        // And the totals agree with it, which is the part a user sees.
        let totals = store.totals_by_step(
            "claude",
            ("2026-01-01".parse().expect("date"), now.date_naive()),
            kiritimati,
            Step::Day,
            &PriceTable::vendored(),
            &PriceArchive::vendored(),
        );
        assert!(totals.steps.contains_key("2026-01-14"), "{totals:?}");
    }

    #[test]
    fn two_devices_sharing_a_label_stay_two_rows() {
        // `display()` falls back to the hostname and neither is unique, so
        // folding an export on it merges two machines into one row.
        let at = hour("2026-08-24T09");
        let mut store = FleetStore::default();
        // Distinct dedup keys, or the two devices read as one transcript tree
        // seen twice and `dropped_days` folds them on purpose.
        for (id, key) in [("a", 1u64), ("b", 2)] {
            let mut record = device(id);
            record.label = "laptop".into();
            store.upsert_local(&record, at, &[event("claude", "m", at, 100, Some(key))], 0);
        }
        let rows = store.export_rows(
            None,
            FixedOffset::east_opt(0).expect("offset"),
            &PriceTable::vendored(),
            &PriceArchive::vendored(),
        );
        assert_eq!(rows.len(), 2, "one row per device: {rows:?}");
        assert_eq!(rows[0].device, "laptop");
        assert_eq!(rows[1].device, "laptop");
        assert_ne!(rows[0].device_id, rows[1].device_id);
    }

    #[test]
    fn the_usage_export_splits_by_login_and_source_across_devices() {
        let at = hour("2026-08-24T09");
        let mut store = FleetStore::default();
        let mut proxied = event("claude", "claude-sonnet-4-5", at, 50, Some(3));
        proxied.login = Some("aa".into());
        proxied.source = Source::Proxy;
        let mut started = event("claude", "claude-sonnet-4-5", at, 100, Some(1));
        started.login = Some("aa".into());
        started.starts_session = true;
        store.upsert_local(&device("a"), at, &[started, proxied], 0);
        let mut other = event("claude", "claude-sonnet-4-5", at, 100, Some(2));
        other.login = Some("aa".into());
        store.upsert_local(&device("b"), at, &[other], 0);
        store.upsert_local(
            &device("c"),
            at,
            &[event("claude", "not-a-model-anyone-prices", at, 9, Some(4))],
            0,
        );

        let export = store.usage_export(
            None,
            FixedOffset::east_opt(0).expect("offset"),
            &PriceTable::vendored(),
            &PriceArchive::vendored(),
            7,
            false,
        );

        assert_eq!(export.schema_version, usage_export::SCHEMA_VERSION);
        assert_eq!(export.covers_from.as_deref(), Some("2026-08-24"));
        type Seen<'a> = (&'a str, Option<&'a str>, Source, u64, u64, bool);
        let rows: Vec<Seen> = export
            .rows
            .iter()
            .map(|r| {
                (
                    r.model.as_str(),
                    r.login.as_deref(),
                    r.source,
                    r.tokens.output,
                    r.sessions,
                    r.usd.is_some(),
                )
            })
            .collect();
        assert_eq!(
            rows,
            [
                ("claude-sonnet-4-5", Some("aa"), Source::Cli, 200, 1, true),
                ("claude-sonnet-4-5", Some("aa"), Source::Proxy, 50, 0, true),
                ("not-a-model-anyone-prices", None, Source::Cli, 9, 0, false),
            ]
        );
        let usd = export.rows[0].usd.expect("priced");
        assert!(usd.output > 0.0 && usd.input == 0.0);

        let later = store.usage_export(
            Some("2026-08-25".parse().expect("date")),
            FixedOffset::east_opt(0).expect("offset"),
            &PriceTable::vendored(),
            &PriceArchive::vendored(),
            7,
            false,
        );
        assert!(later.rows.is_empty());
        assert_eq!(later.covers_from.as_deref(), Some("2026-08-24"));
    }

    #[test]
    fn the_usage_export_says_when_each_device_last_reported() {
        let at = hour("2026-08-24T09");
        let spent = event("claude", "claude-sonnet-4-5", at, 100, None);
        let mut store = FleetStore::default();
        store.upsert_local(&device("a"), at, std::slice::from_ref(&spent), 9_000);
        store.upsert_local(&device("b"), at, &[], 4_000);
        store.upsert_local(&device("c"), at, &[spent], 7_000);

        for (since, by_hour) in [(None, false), (Some("2026-09-01"), true)] {
            let export = store.usage_export(
                since.map(|date: &str| date.parse().expect("date")),
                FixedOffset::east_opt(0).expect("offset"),
                &PriceTable::vendored(),
                &PriceArchive::vendored(),
                10_000,
                by_hour,
            );
            let reported: Vec<i64> = export.devices.iter().map(|d| d.reported_at).collect();
            assert_eq!(reported, [4_000, 7_000, 9_000]);
        }
    }

    #[test]
    fn the_usage_export_by_the_hour_says_when_each_stretch_ran() {
        let mut store = FleetStore::default();
        let me = device("a");
        let at = hour("2026-08-24T22");
        store.upsert_local(
            &me,
            at,
            &[
                event("claude", "claude-sonnet-4-5", at, 10, Some(1)),
                event(
                    "claude",
                    "claude-sonnet-4-5",
                    hour("2026-08-24T23"),
                    20,
                    Some(2),
                ),
            ],
            0,
        );
        store
            .devices
            .get_mut(&me.id)
            .expect("slice")
            .buckets
            .push(Bucket {
                hour: Hour::midday("2026-03-01".parse().expect("date")),
                provider: "claude".into(),
                model: "claude-sonnet-4-5".into(),
                attribution: Default::default(),
                openbot: false,
                granularity: Granularity::Day,
                login: None,
                sessions: 0,
                source: Source::Cli,
                tokens: TokenCounts {
                    output: 5,
                    ..Default::default()
                },
            });

        let export = store.usage_export(
            None,
            FixedOffset::east_opt(2 * 3600).expect("offset"),
            &PriceTable::vendored(),
            &PriceArchive::vendored(),
            7,
            true,
        );

        let ms = |text: &str| hour(text).start().timestamp_millis();
        let rows: Vec<(&str, Option<i64>, Option<i64>, u64)> = export
            .rows
            .iter()
            .map(|r| (r.date.as_str(), r.from, r.until, r.tokens.output))
            .collect();
        assert_eq!(
            rows,
            [
                (
                    "2026-03-01",
                    Some(ms("2026-03-01T00")),
                    Some(ms("2026-03-02T00")),
                    5
                ),
                (
                    "2026-08-25",
                    Some(ms("2026-08-24T22")),
                    Some(ms("2026-08-24T23")),
                    10
                ),
                (
                    "2026-08-25",
                    Some(ms("2026-08-24T23")),
                    Some(ms("2026-08-25T00")),
                    20
                ),
            ]
        );
        assert!(export.rows.iter().all(|r| r.usd.is_some()));
    }

    #[test]
    fn an_unpriced_model_exports_no_money_rather_than_none_spent() {
        let at = hour("2026-08-24T09");
        let mut store = FleetStore::default();
        store.upsert_local(
            &device("a"),
            at,
            &[event(
                "claude",
                "not-a-model-anyone-prices",
                at,
                100,
                Some(1),
            )],
            0,
        );
        let rows = store.export_rows(
            None,
            FixedOffset::east_opt(0).expect("offset"),
            &PriceTable::vendored(),
            &PriceArchive::vendored(),
        );
        assert_eq!(rows.len(), 1);
        assert!(rows[0].total_tokens > 0, "the tokens are still counted");
        assert_eq!(rows[0].usd, None, "an unpriced model is a gap, not a zero");
    }

    #[test]
    fn a_rolled_up_day_reads_as_the_same_date_either_side_of_utc() {
        // A day bucket has no hour left to place it by, so it sits at midday.
        // At midnight it would have read as the previous date for every reader
        // west of UTC, moving a year of history one day left in Montreal.
        let now = hour("2026-08-25T12").start();
        let mut store = FleetStore::default();
        store.upsert_local(
            &device("a"),
            hour("2026-01-14T03"),
            &[event("claude", "m", hour("2026-01-14T03"), 100, Some(1))],
            0,
        );
        store.compact(now, WIRE_RETENTION_DAYS);

        let bucket = &store.devices["a"].buckets[0];
        let paris = FixedOffset::east_opt(2 * 3600).expect("offset");
        let montreal = FixedOffset::west_opt(5 * 3600).expect("offset");
        assert_eq!(bucket.hour.date_at(paris).to_string(), "2026-01-14");
        assert_eq!(bucket.hour.date_at(montreal).to_string(), "2026-01-14");
    }

    #[test]
    fn a_peers_windows_are_held_until_their_reset_and_move_the_hash() {
        use crate::window_history::Trail;
        let now = hour("2026-08-25T12").start();
        let trail = |resets_at: DateTime<Utc>| Trail {
            plans: Vec::new(),
            provider: "claude".into(),
            credential: None,
            account_digest: Some("acct".into()),
            window: "secondary".into(),
            window_minutes: 10080,
            resets_at,
            samples: vec![(now.timestamp_millis(), 10)],
            opened_at: None,
        };
        let mut store = FleetStore::new();
        store.upsert_local(&device("a"), hour("2026-08-01T00"), &[], 1);
        let mut contribution = Contribution {
            schema_version: SCHEMA_VERSION,
            device: device("b"),
            written_at_ms: 5,
            tz_offset_minutes: 0,
            covers_from: hour("2026-08-01T00"),
            providers: vec!["claude".into()],
            buckets: Vec::new(),
            days: Vec::new(),
            adopted: Vec::new(),
            windows: Default::default(),
            session_prints: Default::default(),
        };
        let bare = content_hash(&contribution);
        contribution.windows.trails = vec![
            trail(now + chrono::Duration::days(2)),
            trail(now + chrono::Duration::hours(1)),
        ];
        assert_ne!(content_hash(&contribution), bare);

        store.absorb(&contribution);
        let held = store.peer_windows("a");
        assert_eq!(held.len(), 1);
        assert_eq!(held[0].trails.len(), 2);
        assert!(
            store.peer_windows("b").is_empty(),
            "a device's own are never folded back"
        );

        store.prune(now + chrono::Duration::hours(2));
        assert_eq!(store.peer_windows("a")[0].trails.len(), 1);

        let text = serde_json::to_string(&store).unwrap();
        let reread: FleetStore = serde_json::from_str(&text).unwrap();
        assert_eq!(
            reread.peer_windows("a")[0].trails.len(),
            1,
            "the store keeps them across runs"
        );
    }
    #[test]
    fn a_remote_proxy_receipt_removes_only_the_matching_call_from_a_mixed_session() {
        use crate::cost::remuda::{Attribution, Receipt};
        let from = hour("2026-08-01T00");
        let at = hour("2026-08-02T10");
        let mut proxy = event("codex", "gpt-5", at, 42, Some(99));
        proxy.source = Source::Proxy;
        proxy.attribution = Attribution::client("OCR");
        proxy.attribution.origin.alias = Some("review".into());
        proxy.attribution.receipts.push(Receipt {
            id: Some(99),
            usage: None,
            start: 0,
            end: 1,
        });
        let mut server = FleetStore::new();
        read_on(&mut server, "server", from, &[proxy]);
        let wire = server
            .contribution("server", at.start(), &["codex".to_owned()], 35)
            .unwrap();
        let json = serde_json::to_string(&wire).unwrap();
        let mut client = FleetStore::new();
        client.absorb(&serde_json::from_str(&json).unwrap());
        let mut transcript =
            in_session(event("claude", "claude-front", at, 42, Some(99)), "private");
        transcript.attribution = Attribution::client("Claude Code");
        let mut direct = transcript.clone();
        direct.key = Some(100);
        let read = [transcript, direct];
        let kept = read_on(&mut client, "client", from, &read);
        assert_eq!(kept.len(), 1);
        assert_eq!(kept[0].key, Some(100));
        assert_eq!(report_total(&client, "client", from, &read, &kept), 84);
        assert_eq!(tokens_for(&client, "client"), 42);
        assert_eq!(tokens_for(&client, "server"), 42);
        let later = at.start() + chrono::Duration::days(50);
        client.compact(later, 35);
        let bucket = &client.devices["server"].buckets[0];
        assert_eq!(bucket.attribution.origin.alias.as_deref(), Some("review"));
        assert_eq!(bucket.attribution.origin.application, "OCR");
        assert_eq!(bucket.attribution.receipts.len(), 1);
        let mut client: FleetStore =
            serde_json::from_slice(&serde_json::to_vec(&client).unwrap()).unwrap();
        let mut history = vec![event("claude", "opus", from, 7, Some(13))];
        history.extend(read);
        let excluded = client.left_out("client", &history, later);
        client.backfill_local_leaving(&device("client"), from, &history, &excluded, later);
        assert_eq!(
            tokens_for(&client, "client") + tokens_for(&client, "server"),
            91
        );
        client.devices.remove("server");
        assert_eq!(client.left_out("client", &history, later).count(), 0);
    }
    fn routed_call(at: Hour, provider: &'static str) -> (UsageEvent, UsageEvent) {
        use crate::cost::remuda::{Attribution, Receipt, Transcript};
        let mut bare = in_session(event("claude", "claude-front", at, 42, Some(99)), "shared");
        bare.attribution = Attribution::client("Claude Code");
        let mut routed = bare.clone();
        if provider != bare.provider {
            routed.attribution.transcript = Some(Box::new(Transcript {
                provider: bare.provider,
                model: bare.model.clone(),
            }));
        }
        routed.provider = provider;
        routed.model = "target".into();
        routed.attribution.receipts.push(Receipt {
            id: bare.key,
            usage: None,
            start: at.start().timestamp_millis(),
            end: at.start().timestamp_millis() + 1,
        });
        (bare, routed)
    }

    #[test]
    fn partial_reads_keep_one_copy_across_proxy_provider_changes() {
        let at = Hour::containing(Utc::now());
        let since = at.utc_date().pred_opt().unwrap();
        let (bare, routed) = routed_call(at, "codex");
        for (initial, changed) in [(&bare, &routed), (&routed, &bare)] {
            let root = crate::statefiles::tests::cache_test_dir(initial.provider);
            let config = crate::TokenGaugeConfig {
                cache_file: root.join("cache.json"),
                ..Default::default()
            };
            let id = DeviceRecord::new(&crate::device_identity(&config.cache_file), "").id;
            crate::sync::refresh(&config, std::slice::from_ref(initial), since, &[]);
            for _ in 0..2 {
                let read = std::slice::from_ref(changed);
                let result = crate::sync::refresh(&config, read, since, &[root.join("gap")]);
                assert_eq!(tokens_for(&result.store, &id), 42);
                let mut live = read.to_vec();
                result.left_out.drop_from(&mut live);
                live.retain(|e| !e.held_by(&result.held));
                live.extend(result.events);
                assert_eq!(live.iter().map(|e| e.tokens.total()).sum::<u64>(), 42);
                assert_eq!(live[0].provider, initial.provider);
            }
            let complete = crate::sync::refresh(&config, std::slice::from_ref(changed), since, &[]);
            assert_eq!(tokens_for(&complete.store, &id), 42);
            assert_eq!(complete.store.devices[&id].buckets[0].provider, "codex");
            std::fs::remove_dir_all(root).unwrap();
        }
    }

    #[test]
    fn journal_rotation_refreshes_only_the_growing_call_on_its_resolved_route() {
        let at = hour("2026-08-03T10");
        for partial in [false, true] {
            let (mut bare, mut routed) = routed_call(at, "codex");
            routed.tokens.output = 5;
            routed.login = Some("seat".into());
            routed.attribution.origin.application = "OCR".into();
            routed.attribution.origin.alias = Some("review".into());
            let mut other = routed.clone();
            other.key = Some(100);
            other.attribution.receipts[0].id = other.key;
            other.tokens.output = 100;
            let mut store = FleetStore::new();
            read_on(&mut store, "client", at, &[routed, other]);
            for (output, expected) in [(50, 160), (50, 160), (65, 175), (2, 175)] {
                store = serde_json::from_slice(&serde_json::to_vec(&store).unwrap()).unwrap();
                bare.tokens.input = 10;
                bare.tokens.output = output;
                let read = std::slice::from_ref(&bare);
                if partial {
                    store.merge_local(&device("client"), at, read, 3);
                } else {
                    let kept = read_on(&mut store, "client", at, read);
                    assert!(kept.is_empty());
                    assert_eq!(report_total(&store, "client", at, read, &kept), expected);
                }
                let buckets = &store.devices["client"].buckets;
                assert_eq!(buckets.len(), 1);
                let bucket = &buckets[0];
                assert_eq!(bucket.tokens.total(), expected);
                assert_eq!(bucket.tokens.input, 10);
                assert_eq!(bucket.provider, "codex");
                assert_eq!(bucket.login.as_deref(), Some("seat"));
                assert_eq!(bucket.attribution.origin.alias.as_deref(), Some("review"));
                assert_eq!(bucket.attribution.receipts.len(), 2);
            }
        }
    }

    #[test]
    fn a_partial_index_does_not_hide_an_older_call_in_the_same_hour() {
        let at = hour("2026-08-03T10");
        let (mut original, routed) = routed_call(at, "codex");
        original.tokens.output = 5;
        let mut other = original.clone();
        other.key = Some(100);
        other.tokens.output = 100;
        let mut store = FleetStore::new();
        read_on(&mut store, "client", at, &[original]);
        store.devices.get_mut("client").unwrap().transcripts.clear();
        store = serde_json::from_slice(&serde_json::to_vec(&store).unwrap()).unwrap();
        store.merge_local(&device("client"), at, std::slice::from_ref(&other), 3);
        assert!(
            store.devices["client"]
                .recorded_call("claude", at, 100)
                .is_some()
        );
        let read = std::slice::from_ref(&routed);
        for _ in 0..2 {
            let kept = read_on(&mut store, "client", at, read);
            assert_eq!(tokens_for(&store, "client"), 105);
            assert_eq!(report_total(&store, "client", at, read, &kept), 105);
        }
        let covered = [routed, other];
        let kept = read_on(&mut store, "client", at, &covered);
        assert_eq!(report_total(&store, "client", at, &covered, &kept), 142);
    }

    #[test]
    fn rotation_requires_one_receipt_and_a_known_previous_amount() {
        let at = hour("2026-08-03T10");
        let (mut bare, routed) = routed_call(at, "codex");
        bare.tokens.output = 60;
        for duplicate in [false, true] {
            let mut store = FleetStore::new();
            read_on(&mut store, "client", at, std::slice::from_ref(&routed));
            let slice = store.devices.get_mut("client").unwrap();
            if duplicate {
                let receipts = &mut slice.buckets[0].attribution.receipts;
                receipts.push(receipts[0].clone());
            } else {
                slice.transcripts.clear();
            }
            read_on(&mut store, "client", at, std::slice::from_ref(&bare));
            assert_eq!(tokens_for(&store, "client"), 42);
        }
    }

    #[test]
    fn a_key_previously_excluded_for_a_peer_does_not_block_a_new_route() {
        let at = hour("2026-08-03T10");
        let (bare, routed) = routed_call(at, "codex");
        let mut other = bare.clone();
        other.key = Some(100);
        other.tokens.output = 100;
        let mut store = FleetStore::new();
        let excluded = LeftOut {
            calls: vec![true, false],
            ..Default::default()
        };
        store.upsert_local_leaving(&device("client"), at, &[bare, other], &excluded, 1);
        assert!(store.devices["client"].counted["claude"][&at].contains(99));
        let read = [routed];
        let kept = read_on(&mut store, "client", at, &read);
        assert_eq!(tokens_for(&store, "client"), 142);
        assert_eq!(report_total(&store, "client", at, &read, &kept), 142);
    }

    #[test]
    fn journal_rotation_counts_only_retained_proxy_calls() {
        let from = hour("2026-08-03T10");
        let (bare, routed) = routed_call(from, "codex");
        for covering in [false, true] {
            let mut store = FleetStore::new();
            read_on(&mut store, "a", from, std::slice::from_ref(&routed));
            let mut read = vec![bare.clone()];
            if covering {
                read.push(event("codex", "other", from, 7, Some(10)));
            }
            for _ in 0..2 {
                let kept = read_on(&mut store, "a", from, &read);
                let expected = if covering { 49 } else { 42 };
                assert_eq!(tokens_for(&store, "a"), expected);
                assert_eq!(report_total(&store, "a", from, &read, &kept), expected);
            }
        }
    }

    #[test]
    fn concurrent_publications_keep_the_receipted_copy() {
        let from = hour("2026-08-03T10");
        let (bare, routed) = routed_call(from, "claude");
        for (client, proxy) in [("a", "b"), ("b", "a")] {
            let mut a = FleetStore::new();
            let mut b = FleetStore::new();
            let plain = std::slice::from_ref(&bare);
            let matched = std::slice::from_ref(&routed);
            read_on(&mut a, client, from, plain);
            read_on(&mut b, proxy, from, matched);
            let publish = |store: &FleetStore, id: &str| {
                store
                    .contribution(id, from.start(), &["claude".into()], 35)
                    .unwrap()
            };
            let first = publish(&a, client);
            let second = publish(&b, proxy);
            a.absorb(&second);
            b.absorb(&first);
            read_on(&mut a, client, from, plain);
            read_on(&mut b, proxy, from, matched);
            assert_eq!(tokens_for(&a, client), 0);
            assert_eq!(tokens_for(&b, proxy), 42);
            a.absorb(&publish(&b, proxy));
            read_on(&mut a, client, from, matched);
            assert_eq!(tokens_for(&a, client), 0);
        }
    }

    #[test]
    fn resolving_an_alias_replaces_its_old_provider_without_erasing_earlier_usage() {
        let from = hour("2026-08-01T00");
        let at = hour("2026-08-03T10");
        let mut store = FleetStore::new();
        let earlier = event("claude", "opus", from, 5, Some(1));
        let alias = event("claude", "claude-front", at, 42, Some(2));
        read_on(&mut store, "client", from, &[earlier, alias]);
        let mut resolved = event("codex", "gpt-5", at, 42, Some(2));
        resolved.attribution.transcript = Some(Box::new(crate::cost::remuda::Transcript {
            provider: "claude",
            model: "claude-front".into(),
        }));
        read_on(&mut store, "client", from, &[resolved]);
        assert_eq!(tokens_for(&store, "client"), 47);
        assert!(
            store.devices["client"]
                .buckets
                .iter()
                .all(|b| b.model != "claude-front")
        );
    }

    #[test]
    fn receipt_exclusions_precede_moved_session_comparison() {
        use crate::cost::remuda::{Attribution, Receipt};
        let from = hour("2026-08-01T00");
        let mut store = FleetStore::new();
        let mut proxy = event("codex", "gpt-5", from, 42, Some(99));
        proxy.source = Source::Proxy;
        proxy.attribution.receipts.push(Receipt {
            id: Some(99),
            usage: None,
            start: 0,
            end: 1,
        });
        read_on(&mut store, "server", from, &[proxy]);
        let mut a = in_session(event("claude", "alias", from, 42, Some(99)), "mixed");
        a.attribution = Attribution::client("Claude Code");
        let mut b = a.clone();
        b.key = Some(100);
        for (client, key) in [("first", 1), ("second", 2)] {
            let other = event("claude", "own", from, key, Some(key));
            read_on(&mut store, client, from, &[a.clone(), b.clone(), other]);
        }
        assert_eq!(tokens_for(&store, "first"), 43);
        assert_eq!(tokens_for(&store, "second"), 2);
    }

    fn check_stream_reattribution(neighbor: Option<u64>, partial: bool) {
        let at = hour("2026-08-03T10");
        let (mut initial, mut routed) = routed_call(at, "codex");
        initial.tokens.input = 10;
        initial.tokens.output = 5;
        initial.starts_session = true;
        routed.tokens.input = 10;
        routed.tokens.output = 50;
        let mut first = vec![initial.clone()];
        if let Some(output) = neighbor {
            let mut other = initial.clone();
            other.key = Some(100);
            other.starts_session = false;
            other.tokens.output = output;
            first.push(other);
        }
        let mut store = FleetStore::new();
        if partial {
            store.merge_local(&device("client"), at, &first, 1);
        } else {
            read_on(&mut store, "client", at, &first);
        }
        let mut store: FleetStore =
            serde_json::from_slice(&serde_json::to_vec(&store).unwrap()).unwrap();
        let read = [routed];
        if partial {
            store.merge_local(&device("client"), at, &read, 2);
            assert_eq!(
                tokens_for(&store, "client"),
                first.iter().map(|e| e.tokens.total()).sum::<u64>()
            );
        }
        for _ in 0..2 {
            let kept = read_on(&mut store, "client", at, &read);
            let expected = 60 + neighbor.map_or(0, |n| n + 10);
            assert_eq!(tokens_for(&store, "client"), expected);
            assert_eq!(report_total(&store, "client", at, &read, &kept), expected);
            let saved = store.held_events("client", &["claude"]);
            assert_eq!(saved.len(), first.len() - 1);
            if let Some(other) = first.get(1) {
                assert_eq!(saved[0].tokens, other.tokens);
                assert_eq!(
                    store.devices["client"]
                        .buckets
                        .iter()
                        .map(|b| b.sessions)
                        .sum::<u64>(),
                    0
                );
            }
        }
    }

    #[test]
    fn stream_reattribution_retires_the_previous_amount() {
        check_stream_reattribution(None, false);
    }

    #[test]
    fn stream_reattribution_preserves_other_calls_in_the_bucket() {
        check_stream_reattribution(Some(80), false);
    }

    #[test]
    fn stream_reattribution_after_an_initial_partial_read() {
        check_stream_reattribution(Some(25), true);
    }

    #[test]
    fn stream_reattribution_uses_the_stored_login_and_last_complete_read() {
        let at = hour("2026-08-03T10");
        let (mut original, mut routed) = routed_call(at, "codex");
        original.login = Some("old".into());
        let mut unrelated = original.clone();
        unrelated.login = Some("other".into());
        unrelated.key = Some(3);
        unrelated.tokens.output = 80;
        let mut store = FleetStore::new();
        for output in [5, 15] {
            original.tokens.output = output;
            read_on(
                &mut store,
                "client",
                at,
                &[original.clone(), unrelated.clone()],
            );
        }
        routed.tokens.output = 50;
        read_on(&mut store, "client", at, &[routed]);
        let saved = store.held_events("client", &["claude"]);
        assert_eq!(saved.len(), 1);
        assert_eq!(saved[0].login, unrelated.login);
        assert_eq!(saved[0].tokens, unrelated.tokens);
        assert_eq!(tokens_for(&store, "client"), 130);
    }

    #[test]
    fn stream_reattribution_index_is_local_and_expires_with_hourly_buckets() {
        let at = hour("2026-08-03T10");
        let (bare, _) = routed_call(at, "codex");
        let mut store = FleetStore::new();
        read_on(&mut store, "client", at, &[bare]);
        assert_eq!(store.devices["client"].transcripts[&at].len(), 1);
        let wire = store
            .contribution("client", at.start(), &["claude".into()], 35)
            .unwrap();
        let json = serde_json::to_string(&wire).unwrap();
        assert!(!json.contains("transcripts"));
        assert!(!json.contains("shared"));
        store.compact(at.start() + chrono::Duration::days(40), 35);
        assert!(store.devices["client"].transcripts.is_empty());
        assert_eq!(tokens_for(&store, "client"), 42);
    }

    #[test]
    fn ambiguous_legacy_stream_waits_for_a_covering_read() {
        let at = hour("2026-08-03T10");
        let (mut bare, routed) = routed_call(at, "codex");
        bare.tokens.output = 5;
        let mut other = bare.clone();
        other.key = Some(3);
        other.tokens.output = 100;
        let mut store = FleetStore::new();
        read_on(&mut store, "client", at, &[bare, other.clone()]);
        store.devices.get_mut("client").unwrap().transcripts.clear();
        let read = std::slice::from_ref(&routed);
        for _ in 0..2 {
            let kept = read_on(&mut store, "client", at, read);
            assert_eq!(tokens_for(&store, "client"), 105);
            assert_eq!(report_total(&store, "client", at, read, &kept), 105);
        }
        let covered = [routed, other];
        let kept = read_on(&mut store, "client", at, &covered);
        assert_eq!(tokens_for(&store, "client"), 142);
        assert_eq!(report_total(&store, "client", at, &covered, &kept), 142);
    }

    #[test]
    fn stream_reattribution_accepts_a_single_verified_legacy_call() {
        let at = hour("2026-08-03T10");
        let (mut bare, routed) = routed_call(at, "codex");
        bare.tokens.output = 5;
        let mut store = FleetStore::new();
        read_on(&mut store, "client", at, &[bare]);
        let mut json = serde_json::to_value(&store).unwrap();
        json["devices"]["client"]
            .as_object_mut()
            .unwrap()
            .remove("transcripts")
            .unwrap();
        let mut store: FleetStore = serde_json::from_value(json).unwrap();
        read_on(&mut store, "client", at, &[routed]);
        assert_eq!(tokens_for(&store, "client"), 42);
    }

    fn adopted_transcript(at: Hour, originals: &[UsageEvent]) -> FleetStore {
        let mut old = FleetStore::new();
        read_on(&mut old, "old", at, originals);
        let wire = old
            .contribution("old", at.start(), &["claude".into()], 35)
            .unwrap();
        let mut store = FleetStore::new();
        store.absorb(&serde_json::from_slice(&serde_json::to_vec(&wire).unwrap()).unwrap());
        read_on(&mut store, "new", at, &[]);
        assert_eq!(store.adopt("old", "new", 3).unwrap().buckets, 1);
        assert!(store.devices["new"].counted.is_empty());
        assert!(store.devices["new"].transcripts.is_empty());
        store
    }

    fn same_session_calls(at: Hour) -> ([UsageEvent; 2], [UsageEvent; 2]) {
        let (first, routed) = routed_call(at, "codex");
        let (mut second, mut other) = (first.clone(), routed.clone());
        for call in [&mut second, &mut other] {
            call.key = Some(100);
            call.tokens.output = 7;
        }
        other.attribution.receipts[0].id = other.key;
        ([first, second], [routed, other])
    }

    #[test]
    fn adopted_multi_call_routes_wait_for_a_covering_read() {
        let at = hour("2026-08-03T10");
        let (originals, routed) = same_session_calls(at);
        let mut store = adopted_transcript(at, &originals);
        for read in [&routed[..1], &routed[..], &routed[..]] {
            let kept = read_on(&mut store, "new", at, read);
            assert_eq!(tokens_for(&store, "new"), 49);
            assert_eq!(report_total(&store, "new", at, read, &kept), 49);
        }
        let mut covered = routed.to_vec();
        covered.push(event("claude", "opus", at, 3, Some(101)));
        let kept = read_on(&mut store, "new", at, &covered);
        assert_eq!(report_total(&store, "new", at, &covered, &kept), 52);
        assert_eq!(store.held_events("new", &["codex"])[0].tokens.total(), 49);
    }

    #[test]
    fn adopted_multi_call_routes_do_not_duplicate_on_partial_reads() {
        let at = hour("2026-08-03T10");
        let (originals, routed) = same_session_calls(at);
        let mut store = adopted_transcript(at, &originals);
        store.merge_local(&device("new"), at, &routed, 4);
        assert_eq!(tokens_for(&store, "new"), 49);
    }

    #[test]
    fn indexed_multi_call_session_still_accepts_a_new_route() {
        let at = hour("2026-08-03T10");
        let (originals, [mut new, _]) = same_session_calls(at);
        new.key = Some(101);
        new.attribution.receipts[0].id = new.key;
        for partial in [true, false] {
            let mut store = FleetStore::new();
            read_on(&mut store, "new", at, &originals);
            let read = std::slice::from_ref(&new);
            if partial {
                store.merge_local(&device("new"), at, read, 4);
            } else {
                read_on(&mut store, "new", at, read);
            }
            assert_eq!(tokens_for(&store, "new"), 91);
        }
    }

    #[test]
    fn restored_route_counts_once_after_adopting_a_published_transcript() {
        let at = hour("2026-08-03T10");
        let (original, routed) = routed_call(at, "codex");
        let mut store = adopted_transcript(at, std::slice::from_ref(&original));
        let read = std::slice::from_ref(&routed);
        for _ in 0..2 {
            let kept = read_on(&mut store, "new", at, read);
            assert_eq!(tokens_for(&store, "new"), 42);
            assert_eq!(report_total(&store, "new", at, read, &kept), 42);
        }
        let mut other = original;
        other.key = Some(100);
        other.tokens.output = 7;
        let covered = [routed, other];
        let kept = read_on(&mut store, "new", at, &covered);
        assert_eq!(report_total(&store, "new", at, &covered, &kept), 49);
        assert_eq!(store.held_events("new", &["codex"])[0].tokens.total(), 42);
    }

    #[test]
    fn adopted_print_keeps_a_compacted_call_from_counting_twice_on_backfill() {
        let at = hour("2026-08-03T10");
        let (original, routed) = routed_call(at, "codex");
        let mut store = adopted_transcript(at, &[original]);
        let later = at.start() + chrono::Duration::days(50);
        store.compact(later, 35);
        assert_eq!(
            store.devices["new"].buckets[0].granularity,
            Granularity::Day
        );
        let read = [routed];
        let excluded = store.left_out("new", &read, later);
        store.backfill_local_leaving(&device("new"), at, &read, &excluded, later);
        assert_eq!(tokens_for(&store, "new"), 42);
    }

    #[test]
    fn a_partial_read_does_not_duplicate_a_restored_route_after_adoption() {
        let at = hour("2026-08-03T10");
        let (original, routed) = routed_call(at, "codex");
        let mut store = adopted_transcript(at, &[original]);
        store.merge_local(&device("new"), at, &[routed], 4);
        assert_eq!(tokens_for(&store, "new"), 42);
    }

    #[test]
    fn an_adopted_session_does_not_hide_a_different_key() {
        let at = hour("2026-08-03T10");
        let (mut original, routed) = routed_call(at, "codex");
        original.key = Some(100);
        let mut store = adopted_transcript(at, &[original]);
        read_on(&mut store, "new", at, &[routed]);
        assert_eq!(tokens_for(&store, "new"), 84);
    }

    #[test]
    fn reattribution_preserves_a_zero_token_session_in_the_usage_export() {
        let at = hour("2026-08-03T10");
        let (mut original, mut routed) = routed_call(at, "codex");
        original.starts_session = true;
        routed.starts_session = true;
        let mut other = in_session(original.clone(), "other");
        other.key = Some(100);
        other.tokens = TokenCounts::default();
        let mut store = FleetStore::new();
        read_on(&mut store, "client", at, &[original, other]);
        read_on(&mut store, "client", at, &[routed]);
        let export = store.usage_export(
            None,
            FixedOffset::east_opt(0).unwrap(),
            &PriceTable::vendored(),
            &PriceArchive::vendored(),
            7,
            false,
        );
        let rows: Vec<_> = export
            .rows
            .iter()
            .map(|r| (r.provider.as_str(), r.tokens.total(), r.sessions))
            .collect();
        assert_eq!(rows, [("claude", 0, 1), ("codex", 42, 1)]);
    }

    #[test]
    fn reattribution_preserves_unread_calls_in_the_same_and_later_hours() {
        let from = hour("2026-08-03T10");
        let later = hour("2026-08-03T11");
        let mut store = FleetStore::new();
        let mut alias = in_session(event("claude", "claude-front", from, 42, Some(2)), "s");
        alias.starts_session = true;
        let other = in_session(event("claude", "claude-front", from, 7, Some(3)), "s");
        let archived = event("claude", "opus", later, 9, Some(4));
        read_on(
            &mut store,
            "client",
            from,
            &[alias.clone(), other.clone(), archived],
        );
        let mut resolved = alias;
        resolved.provider = "codex";
        resolved.model = "gpt-5".into();
        resolved.attribution.transcript = Some(Box::new(crate::cost::remuda::Transcript {
            provider: "claude",
            model: "claude-front".into(),
        }));
        for _ in 0..2 {
            read_on(&mut store, "client", from, std::slice::from_ref(&resolved));
            let slice = &store.devices["client"];
            assert_eq!(tokens_for(&store, "client"), 58);
            assert!(slice.counted["claude"][&later].contains(4));
            assert!(slice.counted["claude"][&from].contains(3));
            assert!(!slice.counted["claude"][&from].contains(2));
            assert_eq!(slice.buckets.iter().map(|b| b.sessions).sum::<u64>(), 1);
            let (g, p) = session_prints([&other]).into_iter().next().unwrap();
            assert_eq!(slice.print(g.0, g.1, g.2), Some(p));
        }
    }
}
