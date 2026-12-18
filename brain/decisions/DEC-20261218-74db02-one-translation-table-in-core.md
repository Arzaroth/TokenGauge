# DEC-20261218-74db02 One translation table, in core, keyed by the English

**Kind** ADR

**Status** active

**Who** The maintainer adopted it on the i18n branch. The commits are co-authored by Claude.

**When** 2026-11-06

**What** `i18n.rs` holds the only translation table, keyed by the English sentence, and `--json` hands it to the frontends that cannot call it. English needs no table, and a missing entry reads in English rather than breaking.

**Why** Five frontends in three languages each had a route to translation: KDE catalogues, GNOME gettext, Rust crates. Taking them would mean one set of files per toolkit and the same sentence translated up to five times.

**Where** `crates/tokengauge-core/src/i18n.rs#tr` `crates/tokengauge-core/src/i18n.rs#strings` `crates/tokengauge-core/src/i18n.rs#Language` `crates/tokengauge-waybar/src/snapshot.rs#json_snapshot` `crates/tokengauge-core/src/config.rs#PanelConfig`

**Tests** `crates/tokengauge-core/src/i18n.rs#every_sentence_has_a_translation` scans every frontend's source for sentences. `crates/tokengauge-core/src/i18n.rs#a_translation_keeps_every_placeholder_and_no_english_is_listed_twice` checks the table. `crates/tokengauge-waybar/tests/e2e.rs#the_panel_and_its_table_follow_the_language_setting` proves the language setting end to end.

**Evidence** Listed as decision 0007 in the retired register, a number also used by "Window history is kept beside the snapshot" (DEC-0007), which kept it. Added in 77fbb12 (2026-11-06). See [i18n](../features/i18n.md).

**Revisit** When a language needs plural rules beyond one key per form, or a reviewer is available for another language.

**Alternatives** Each toolkit's own route (KDE catalogues, GNOME gettext, Rust crates) means one set of files per toolkit and the same sentence translated up to five times.

**Consequences** No plural rules beyond one key per form. GNOME's preferences and Plasma's configuration dialog stay English because they are built before any snapshot is read. French is reviewed by hand, so more languages are added when someone can review them, not machine-translated in bulk.
