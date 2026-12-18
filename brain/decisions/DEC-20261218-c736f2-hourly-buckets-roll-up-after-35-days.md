# DEC-20261218-c736f2 Hourly buckets roll up to days after 35 days, at midday UTC

**Kind** Rule

**Status** active

**Who** The maintainer, on the usage history branch.

**When** 2026-09-01

**What** The fleet store keeps hourly buckets for `HOURLY_RETENTION_DAYS` (35) and rolls older ones into one bucket per day, stamped at midday UTC.

**Why** An hourly year is a megabyte rewritten per fetch. Midnight would shift readers west of UTC by a day.

**Where** `crates/tokengauge-core/src/sync/fleet.rs#HOURLY_RETENTION_DAYS` `crates/tokengauge-core/src/sync/fleet.rs#FleetStore.compact` `crates/tokengauge-core/src/sync/hour.rs#Hour.midday` `crates/tokengauge-core/src/sync/contribution.rs#Granularity`

**Tests** `crates/tokengauge-core/src/sync/fleet.rs#compacting_rolls_old_hours_into_days_and_keeps_recent_ones` `crates/tokengauge-core/src/sync/fleet.rs#a_rolled_up_day_keeps_its_utc_date_east_of_twelve` prove the roll-up and the date.

**Evidence** Bullet under "Cost and history" in the retired register. Introduced in ffa3ad0 (2026-09-01) "the store rolls up past 35 days".

**Revisit** If a feature needs hourly detail older than five weeks.
