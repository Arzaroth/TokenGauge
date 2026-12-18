# DEC-20261218-af5386 Source-grepping tests stand in for a compiler

**Kind** Rule

**Status** active

**Who** The maintainer, in #17.

**When** 2026-08-23

**What** Rust tests read every frontend's QML and TypeScript sources and fail when a frontend does not handle a section kind or a shared behaviour.

**Why** `SectionKind` is a Rust enum, a QML string and a TypeScript union; nothing else fails when a frontend never handles one.

**Where** `crates/tokengauge-core/src/panel.rs#SECTION_IDS`

**Tests** `crates/tokengauge-core/src/panel.rs#every_panel_frontend_handles_every_section_kind` `crates/tokengauge-core/src/panel.rs#every_panel_frontend_draws_the_section_note` `crates/tokengauge-core/src/panel.rs#every_frontend_says_when_it_last_refreshed` `crates/tokengauge-core/src/i18n.rs#every_sentence_has_a_translation` are the source checks.

**Evidence** Bullet under "Panel and frontends" in the retired register. The first such check arrived with the panel spec in 6eba999 (#17, 2026-08-23).

**Revisit** If the frontends share a typed schema generated from the core.
