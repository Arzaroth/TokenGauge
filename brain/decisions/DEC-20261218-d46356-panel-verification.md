# DEC-20261218-d46356 Exercise provider interactions across frontends

**Kind** Rule

**Status** active

**Who** The maintainer required evidence for all frontends. Codex chose offscreen pointer tests and added tray tests to the existing Windows test job.

**When** 2026-12-18

**What** Drive the Qt panels with a recorded snapshot, injected pointer movement and stub shell controls. Run egui navigation and tray selection tests on Windows and macOS.

**Why** Parsing QML and testing a data service alone cannot detect a hover handler changing the bar or the final pin falling outside its panel. Linux builds a stub for the native tray.

**Where** `.github/workflows/ci.yml` `tests/qml/views/run.sh` `tests/qml/views/PanelCheck.qml` `tests/qml/views/qs/Commons/Color.qml` `tests/qml/views/qs/Commons/Style.qml` `tests/qml/views/qs/Commons/qmldir` `tests/qml/views/qs/Ui/Button.qml` `tests/qml/views/qs/Ui/ButtonGroup.qml` `tests/qml/views/qs/Ui/KeyboardPanel.qml` `tests/qml/views/qs/Ui/Panel.qml` `tests/qml/views/qs/Ui/PanelActionButton.qml` `tests/qml/views/qs/Ui/PanelHero.qml` `tests/qml/views/qs/Ui/PanelKeyCatcher.qml` `tests/qml/views/qs/Ui/PanelSectionHeader.qml` `tests/qml/views/qs/Ui/PanelToolTip.qml` `tests/qml/views/qs/Ui/ToggleSwitch.qml` `tests/qml/views/qs/Ui/WidgetButton.qml` `tests/qml/views/qs/Ui/qmldir`

**Tests** `tests/qml/views/omarchy.qml` `tests/qml/views/plasma.qml` `crates/tokengauge-tray/src/main.rs`

**Evidence** The [testing guide](../architecture/testing.md) lists the dependencies and limits of each harness.

**Revisit** When the shell controls change or the CI runners support the desktop Qt modules directly.
