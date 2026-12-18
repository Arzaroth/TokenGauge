# DEC-20261218-61bcb8 Three frontends are driven, not just read

**Kind** Rule

**Status** active

**Who** The maintainer, in #41.

**When** 2026-09-16

**What** The Plasma and Omarchy data layers and the compiled GNOME extension run in harnesses with their shells stubbed, against one recording of what `--json` prints. That recording is made by `scripts/make-panel-fixture.sh` off the same seeded snapshot the binary's end-to-end tests use. An opt-in suite runs the GNOME extension in a real headless shell.

**Why** `qmllint` and `tsc` only read these files. Driving them against the binary's own output means a frontend and the binary can never quietly disagree about it; a hand-written fixture a frontend agrees with and the binary does not is worse than none.

**Where** `scripts/make-panel-fixture.sh` `tests/qml/fixtures/panel.json` `crates/tokengauge-waybar/tests/fixtures/snapshot.json`

**Tests** `tests/qml/**` drives the QML data layers and lints every QML file. `tests/gnome/**` drives the compiled extension against stubs, and `tests/gnome/shell/run.sh` runs it in a container (local and opt-in, not in CI).

**Evidence** Introduced in a5900cb (#41, 2026-09-16) "The GNOME extension in TypeScript, and three frontends driven by tests". `tests/qml/lint.py` arrived in 16e7e0c (#113, 2026-12-14). See [testing](../architecture/testing.md).

**Revisit** If a shell's own test runner becomes usable in CI.
