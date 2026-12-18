# DEC-20261218-b446bd The instant is the payload's, never the process's

**Kind** Rule

**Status** active

**Who** The maintainer.

**When** 2026-09-02

**What** "Updated" text and freshness are computed from the instant recorded in the payload, never from when the reading process started.

**Why** The TUI once said "updated just now" over a ten-minute-old snapshot.

**Where** `crates/tokengauge-core/src/panel.rs#refresh_hint` `crates/tokengauge-core/src/fmt.rs#format_updated_relative`

**Tests** `crates/tokengauge-core/src/panel.rs#every_frontend_says_when_it_last_refreshed` checks every frontend's source. `crates/tokengauge-core/src/fmt.rs` tests the formatting.

**Evidence** Bullet under "Snapshot and fetching" in the retired register. The refresh hint arrived in 7247890 (#36, 2026-09-02) "a refresh control says when it last refreshed".

**Revisit** No planned trigger.
