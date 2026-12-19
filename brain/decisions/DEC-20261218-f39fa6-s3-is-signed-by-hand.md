# DEC-20261218-f39fa6 S3 is signed by hand with SigV4

**Kind** Rule

**Status** active

**Who** The maintainer, with the fleet sync feature. The commit is co-authored by Claude.

**When** 2026-08-25

**What** The S3 transport signs requests with SigV4 over the HTTP client already linked, not with `aws-sdk-s3`.

**Why** The SDK pulls tokio and dozens of crates into a binary with no async runtime, to sign three verbs.

**Where** `crates/tokengauge-core/src/sync/s3.rs#S3Transport` `crates/tokengauge-core/src/sync/s3.rs#canonical_request` `crates/tokengauge-core/src/sync/s3.rs#signing_key` `crates/tokengauge-core/src/sync/s3.rs#authorization`

**Tests** `crates/tokengauge-core/src/sync/s3.rs#signing_matches_the_published_aws_example` `crates/tokengauge-core/src/sync/s3.rs#the_canonical_request_has_the_shape_the_spec_asks_for` prove the signature against AWS's published example.

**Evidence** Bullet under "Other sync decisions" in the retired register. The fleet sync commit f2c66d7 (2026-08-25) states the reason.

**Revisit** If the transport needs more than list, get, put and delete, or the binary gains an async runtime.
