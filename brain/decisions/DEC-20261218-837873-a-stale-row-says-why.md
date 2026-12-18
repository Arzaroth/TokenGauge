# DEC-20261218-837873 A stale row says why, as a status section

**Kind** Rule

**Status** active

**Who** The maintainer, on the Windows tray and MSI branch.

**When** 2026-09-01

**What** A provider row whose snapshot is stale leads with a status section saying why it is frozen. A fresh row has none.

**Why** A bare `stale` chip reads the same for a blip and a weeks-old expiry.

**Where** `crates/tokengauge-core/src/panel.rs#panel_spec` `crates/tokengauge-core/src/panel.rs#SectionKind`

**Tests** `crates/tokengauge-core/src/panel.rs#a_stale_row_leads_with_why_and_a_fresh_one_has_no_status_section` proves it.

**Evidence** Bullet under "Panel and frontends" in the retired register. Introduced in 1674efe (2026-09-01) "a STATUS section says why a stale panel is frozen".

**Revisit** If staleness gains more causes than one sentence can name.
