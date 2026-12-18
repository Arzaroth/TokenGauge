# DEC-20261218-364023 A sync cycle is put into words in one place

**Kind** Rule

**Status** active

**Who** The maintainer, on the fleet sync branch.

**When** 2026-08-26

**What** What a sync cycle did becomes a `SyncReport` with findings, and every surface (CLI, TUI, doctor, panel note) reads the same findings and wording.

**Why** Three hand-rolled renderings of the report had already drifted apart, and the wording is what every surface shows.

**Where** `crates/tokengauge-core/src/sync/report.rs#SyncReport` `crates/tokengauge-core/src/sync/report.rs#Finding` `crates/tokengauge-core/src/sync/report.rs#findings`

**Tests** `crates/tokengauge-core/src/sync/report.rs#every_surface_reads_the_same_findings` `crates/tokengauge-core/src/sync/report.rs#one_report_carries_everything_each_surface_used_to_re_derive` prove it.

**Evidence** The module documentation states the reason. Introduced in 66e2eda (2026-08-26) "sync CLI out of main.rs, reporting".

**Revisit** If a surface needs wording the others must not show.
