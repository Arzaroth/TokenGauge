# DEC-20261218-f14d9d One panel spec, resolved in core

**Kind** ADR

**Status** active

**Who** The maintainer, in #17.

**When** 2026-08-23

**What** The core resolves the whole panel (sections, thresholds, labels, formatted figures) into one spec. Frontends own chrome only.

**Why** Five toolkits each growing their own thresholds, labels and formatters drifted every time; the TUI's copies of `Tone::for_pace`, `for_trend`, labels and the money formatter all had.

**Where** `crates/tokengauge-core/src/panel.rs#panel_spec` `crates/tokengauge-core/src/panel.rs#Tone` `crates/tokengauge-core/src/panel.rs#Section` `crates/tokengauge-core/src/panel.rs#SectionKind` `crates/tokengauge-core/src/rows.rs#ProviderRow` `crates/tokengauge-core/src/fmt.rs` `crates/tokengauge-waybar/src/snapshot.rs#json_snapshot`

**Tests** `crates/tokengauge-core/src/panel.rs#every_panel_frontend_handles_every_section_kind` checks every frontend's source. `crates/tokengauge-waybar/tests/e2e.rs#the_panel_a_frontend_draws_comes_out_of_the_binary` proves the spec comes from the binary.

**Evidence** Bullet under "Panel and frontends" in the retired register. Introduced in 6eba999 (#17, 2026-08-23) "resolve the panel once in core, render it on every frontend". See [the panel spec](../architecture/panel-spec.md).

**Revisit** If a frontend needs a layout the spec cannot express.

**Alternatives** Each frontend computing its own thresholds, labels and formatters, which is what drifted.

**Consequences** A panel change lands in the core and reaches all six frontends. A frontend that never handles a section kind fails a source check, not a compiler.
