# DEC-20261219-52fbd1 Release bump files

**Kind** Rule

**Status** active

**Who** The maintainer, while rolling out decision coverage.

**When** 2026-12-19

**What** A release bump edits the version in exactly these files: the four crate manifests, the lockfile, the GNOME extension's version-name, the Omarchy manifest, the plasmoid's KPlugin.Version and the panel fixture's version and update.current. The changelog is narrative and needs no record. The release commit ends with a Decision line naming this record. A file that starts carrying the version joins this record and the release skill in the same branch.

**Why** A version bump changes no rule in the files it edits, yet the decision check asks every changed file for a record or a reason. Listing the bumped files once lets the release commit explain all of them with a single Decision line naming this record, and keeps the release skill and the check reading the same list.

**Where** `crates/tokengauge-core/Cargo.toml` `crates/tokengauge-tray/Cargo.toml` `crates/tokengauge-tui/Cargo.toml` `crates/tokengauge-waybar/Cargo.toml` `Cargo.lock` `gnome/tokengauge@arzaroth.github.io/metadata.json` `omarchy/arzaroth.tokengauge/manifest.json` `plasma/org.tokengauge.plasmoid/metadata.json` `tests/qml/fixtures/panel.json` `.claude/skills/release/SKILL.md`

**Tests** No test compares the copies. `.repo/decisions.py` refuses a release commit that edits a file missing here, and `.github/workflows/release.yml` names a dry run after the waybar crate's version.

**Evidence** The 0.67.1 release commit e11afa7 on 2026-12-18 edited these nine files. The decision check asks such a commit for a reason per file, which the release skill did not say, as the session that cut it reported.

**Revisit** If the version comes to live in a single file the others derive from at build time.
