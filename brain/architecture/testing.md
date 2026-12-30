# Testing

Rust unit and integration tests, harnesses that drive the frontends against
one recording of `--json`, and the source-grepping guards that hold the frontends
to the panel spec. The gate itself is in [../operations.md](../operations.md).

The [TUI tests](../../crates/tokengauge-tui/src/ui.rs) render synthetic provider rows and errors in memory. They check that the overview requires multiple providers and that raw errors stay out of the panel.

## Frontend harnesses

`qmllint` and `tsc` only read the frontends; these run them, each against the
same recording, so a frontend and the binary cannot quietly disagree:

| Harness | What it loads | What it covers |
| ------- | ------------- | -------------- |
| `crates/tokengauge-waybar/tests/e2e.rs` | the shipped binary | config, cache, staleness, `panel_spec`, the JSON |
| `tests/qml/run.sh` | `Usage.qml`, `Service.qml` | bindings, the snapshot read back, the next command |
| `tests/qml/views/run.sh` | Omarchy Panel and Plasma FullRep in Qt Quick | pointer hover, pin layout, Local launch, navigation and settings |
| `tests/gnome/run.sh` | the compiled `extension.js` | all of that, plus the widget tree it draws |
| `tests/gnome/shell/run.sh` | the compiled extension in a real headless GNOME Shell | GJS errors, sizing, scrolling; screenshots the popup |

- None touches a network, a credential or a daemon. The binary's tests seed a
  fresh snapshot so `cache_is_stale()` says serve; the one test that wants a fetch
  backdates the write and lands in the credential walk. The stubs answer a command
  by its command line.
- `scripts/make-panel-fixture.sh` records `tests/qml/fixtures/panel.json` off the
  same seeded snapshot the binary's tests use. Its machine has no fleet store on
  purpose: history comes out empty, the state a frontend most easily draws wrong.
  The fixture and the e2e harness point `XDG_RUNTIME_DIR` at a temp directory and
  set `[credentials] store = ""`.
- [CI](../../.github/workflows/ci.yml) also runs the QML view tests with
  PySide6 Essentials, Xvfb and Mesa OpenGL. From a desktop session run
  `QML=pyside6 bash tests/qml/views/run.sh`. Locally
  a Qt 6 runtime with QtTest, Quick Effects and Controls also works. The
  harness stubs Kirigami, Plasma shell services and Quickshell. It drives
  real Qt controls and hover events. It checks each amount and suffix
  within its own section and row. Opposite half-filled SVG fixtures let
  the test identify each provider in the rendered pixels. Quickshell uses
  a shader to draw the mark, so the test needs a shader-capable backend.
- Run `cargo test -p tokengauge-tray` on Windows or macOS to exercise tray
  selection. Windows adds egui arrow tests. macOS adds Swift decoding and
  action tests. Linux builds a stub.
- The GNOME harness runs the compiled JavaScript, so it needs `scripts/build.sh`
  first and says so rather than passing vacuously.
- The shell harness is local and opt-in (it pulls a Fedora image). Run it after a
  GNOME popup layout change, with `--live` and at `--gnome 45` as well as the
  default 51: their scroll views differ. The St stub throws on an `undefined`
  initializer property, as GJS does, after a crash cut the GNOME panel off at
  COST from 0.30.0 to 0.39.0.
- In a logged-in Mac session run the [AppKit check](../../tests/macos/TrayCheck.swift)
  from the project root. It opens a temporary menu-bar item with synthetic
  data and checks the anchor on launch, click, resize, dismissal and reopen.

```sh
dir=$(mktemp -d)
TG_TEST_PANEL="$dir/tray.json" cargo test -p tokengauge-tray recorded_panel
xcrun swiftc -target "$(uname -m)-apple-macosx11.0" -parse-as-library crates/tokengauge-tray/mac/*.swift tests/macos/TrayCheck.swift -o "$dir/check"
"$dir/check" "$dir/tray.json"
"$dir/check" "$dir/tray.json" --hidden
```

## Shared renderer walkthrough

[DEC-20261229-2d3c44](../decisions/DEC-20261229-2d3c44-renderer-parity.md)
covers the common walkthrough. [One seed and recording](../../tests/panel_recording.rs)
drive the Waybar executable, [TUI keyboard test](../../crates/tokengauge-tui/src/app.rs)
and [tray test](../../crates/tokengauge-tray/src/main.rs). GNOME and the
[QML views](../../tests/qml/views/PanelCheck.qml) replay the recorded JSON.
Start in Overview, open Codex, then go back to Claude. Check the provider
marks or glyphs, limits, detail labels, values, suffixes and stable pin.
Windows drives egui with pointer events. The Mac test opens the actual
popover and changes individual fields to verify that they affect the
rendered pixels, including readings below the fold. A status item stays
on the same screen and above the panel through each resize and reopen.

The recording has two providers, three panel section kinds, multiple
credentials and empty history. It cannot establish parity for every
provider, history range or error. Clock-dependent resets and projections
vary across runs. Keep testing those separately in core and in the
toolkit-specific suites. The GNOME shell and multi-monitor behavior
require their own environments.

## Source-grepping guards

`panel::tests` reads each frontend's source to enforce the parity rules no
compiler can; the list is in [panel-spec.md](panel-spec.md#the-source-grepping-guards).

## Cost and sync tests

- `crates/tokengauge-core/tests/cost_fixture.rs`: readers vs a checked-in
  ccusage golden. See [cost.md](cost.md).
- `crates/tokengauge-core/tests/fleet_sync.rs`: the sync round trip and merge.
  See [sync.md](sync.md).
- `crates/tokengauge-core/tests/state_files.rs`: every state file derives from
  the snapshot's parent.
- Contract pins: `payload::tests::the_credential_keys_remuda_reads_are_spelled_as_decision_0003_says`,
  `payload::tests::the_banked_reset_keys_remuda_reads_are_spelled_as_decision_0003_says`,
  `remuda::tests::the_serve_keys_are_spelled_as_decision_0004_says`,
  `remuda::tests::a_start_time_is_the_twenty_second_stat_field`.

## Coverage

`scripts/coverage.sh` runs `cargo llvm-cov` and ranks files by uncovered lines
(`--html` for the browsable report). The Linux CI floor is 88% of Rust lines. Process surfaces
(event loops, `main`, the daemon accept loop) stay uncovered on purpose; a logic
file drifting down the list is the signal.

## Branch checks

Run `mise run check` during development. Run `mise run gate` on committed
changes after fetching the target branch. If `origin/HEAD` is missing or points to the wrong target,
set `BASE_REF` to the remote-tracking ref for the PR target branch. For a PR
that targets `master` on `origin`, run
`BASE_REF=origin/master mise run gate`. Run `pnpm install --frozen-lockfile` first. On Linux the gate builds and drives the GNOME and QML frontends. On Windows, the local Clippy and coverage commands exclude the Unix-only
`tokengauge-waybar` crate. Windows and macOS tray checks stay in CI.
CI and release builds use [the workspace toolchain](../../rust-toolchain.toml).
Keep the local mise pin in sync with its channel. Linux CI enforces at least 88% Rust line coverage across the workspace. Raise the floor toward 98% as coverage improves.

The gate fails if the branch has no commits beyond the comparison base.
It also fails if the branch exceeds a file limit in
[reviewers.json](../../.repo/reviewers.json). See
[DEC-20261222-80e67e](../decisions/DEC-20261222-80e67e-reviewer-file-limits.md).
On a fork, fetch the upstream target and set `BASE_REF` to that ref.
For a full scan without a branch diff, use `mise run audit`.

PRs check mapped contracts and compare security findings with the merge base.
`mise run audit` checks the full history for secrets and the current tree for
security issues. It also lists source changes since each mapped page was edited.
Review those candidates against the tests before changing the documentation.

## CI caches

[CI](../../.github/workflows/ci.yml) restores compiled third-party crates and
always compiles the workspace crates. Only `master` saves the cache, when a
manifest, the lockfile, the toolchain or the workflow changes and on a schedule
twice a week. A pull request that changes dependencies restores the closest
`master` cache and compiles the difference on each push. A new Rust version starts
cold until it merges. To rebuild a suspect cache, delete it with
`gh cache delete` and run the CI workflow on `master`.
See [DEC-20261222-cea3da](../decisions/DEC-20261222-cea3da-ci-shared-dependency-cache.md).

## PR comparison

The read-only evidence job runs on relevant changes, including drafts.
The workload is **GNOME extension panel tests including Node startup**.
The visual fixture is **GNOME popup with the recorded panel**. The report compares equal viewports and highlights changed pixels.
Rust-only changes use the offline test named in the scenario instead.
The driver compares the unique merge base with the PR head. The artifact keeps
the original base and head IDs and records the merge base as `measured_base`.
Each timed sample has 60 seconds before the driver stops its process group.
CI selects Node 22.23.3 from the project tool configuration.

Both revisions run with the same driver. After warm-up, eleven alternating
runs per revision give median and p95 elapsed time and peak resident memory.
Use the CI summary and the bot's `ci-comparison` artifact for investigation.
These measurements neither approve changes nor trigger OCR.

## Sources

- [Workflow](../../.github/workflows/evidence.yml), [paired measurements](../../.repo/evidence.py) and [workload](../../.repo/scenario.py)

[Gate](../../mise-tasks/gate), [project tests](../../.repo/test),
[coverage](../../.repo/coverage), [security workflow](../../.github/workflows/baseline.yml),
[documentation checks](../../.repo/brain.py)

- [`crates/tokengauge-waybar/tests/e2e.rs`](../../crates/tokengauge-waybar/tests/e2e.rs), [`crates/tokengauge-waybar/tests/fixtures/snapshot.json`](../../crates/tokengauge-waybar/tests/fixtures/snapshot.json)
- `tests/qml/{run.sh,plasma.qml,omarchy.qml,plasma-contract.qml,Check.qml}`, [`tests/qml/fixtures/panel.json`](../../tests/qml/fixtures/panel.json)
- `tests/gnome/{run.sh,extension.test.mjs,widgets.test.mjs}`, [`tests/gnome/shell/run.sh`](../../tests/gnome/shell/run.sh)
- `crates/tokengauge-core/tests/{cost_fixture,fleet_sync,state_files}.rs`
- [`crates/tokengauge-core/src/panel.rs`](../../crates/tokengauge-core/src/panel.rs) (`tests`), [`scripts/make-panel-fixture.sh`](../../scripts/make-panel-fixture.sh), [`scripts/coverage.sh`](../../scripts/coverage.sh)
