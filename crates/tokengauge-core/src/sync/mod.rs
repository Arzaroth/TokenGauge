//! Fleet sync: one panel covering every machine the user codes on.
//!
//! Limits are account-scoped and already read the same everywhere, so only cost
//! crosses machines. The unit that crosses is a [`model::Bucket`] - tokens for
//! one provider and model within one UTC hour - and never a dollar figure,
//! because money is tokens times the reader's own price table.
//!
//! See `brain/architecture/sync.md` for the design and decision DEC-0001 in
//! `brain/decisions/` for why it is shaped this way.

pub mod bundle;
pub mod config;
pub mod contribution;
pub mod crypto;
pub mod fleet;
pub mod hour;
pub mod report;
pub mod run;
pub mod s3;
pub mod store;
pub mod transport;

pub use bundle::{BUNDLE_FORMAT, BundleS3, Joined, SyncBundle};
pub use contribution::{
    Adopted, Bucket, BucketKey, Contribution, DayDigest, DeviceRecord, Granularity, SCHEMA_VERSION,
    WIRE_RETENTION_DAYS, bucketize, content_hash, day_digests, syncable,
};
pub use crypto::{FleetKey, OpenError, key_path, load_key, store_key};
pub use fleet::{
    Adoption, DeviceCost, DeviceSlice, ExportRow, FleetStore, HOURLY_RETENTION_DAYS, KeyChange,
    LeftOut, ObjectState, Overlap, STORE_RETENTION_DAYS, Step,
};
pub use hour::Hour;
pub use report::{
    DeviceLine, DeviceStatus, Finding, OverlapNote, SkippedObject, SyncReport, SyncStatus,
    describe, findings, note,
};
pub(crate) use run::refresh_scoped;
pub use run::{
    BackfillOutcome, SyncOutcome, adopt, backfill, forget, local_device_id, refresh,
    test_round_trip,
};
pub use s3::{
    S3Credentials, credentials_path as s3_credentials_path,
    load_credentials as load_s3_credentials, store_credentials as store_s3_credentials,
};
pub use transport::{PeerEntry, Transport};
