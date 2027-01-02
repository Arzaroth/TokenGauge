# Operations

How TokenGauge is built, tested, installed, released and run.

## The gate

Install the frontend dependencies with `pnpm install --frozen-lockfile`.
Use `mise run check` while editing. Run `BASE_REF=origin/master mise run gate`
on committed work with full Git history. It runs the checks, Rust tests with
coverage, documentation checks and security scans against the merge base.
Linux also runs the desktop build and frontend harnesses and enforces the
coverage floor. Run `mise run audit` for the full security and documentation audit.

The [workspace manifest](../Cargo.toml) pins Inferfolio by commit and
Selvedge by release tag. Keep the resolved commits in `Cargo.lock` when
updating either library.

The Linux build and frontend jobs include these commands.

```bash
cargo build --workspace
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --all-features -- -D warnings
cargo test --workspace --all-features
pnpm install --frozen-lockfile && pnpm typecheck && scripts/build.sh
python3 tests/qml/lint.py
tests/qml/run.sh
tests/gnome/run.sh
```

The QML check runs Qt 6's `/usr/lib/qt6/bin/qmllint` with a 30-second
timeout per file. The unqualified `qmllint` on PATH can be a different
version. Keep the Omarchy root type qualified as `Ui.Panel` so the linter
can distinguish it from the plugin's own `Panel.qml` without Omarchy installed.

CI also runs `node --check` on the compiled GNOME JavaScript and parses
the frontend manifests as JSON.

- `build-windows` and `build-macos` jobs build, test and clippy what Linux cannot
  compile (the tray, the keychain path, `cfg(windows)` / `cfg(target_os = "macos")`
  code), validate the MSI and package the app unsigned. To clippy the tray on
  Linux, temporarily lift its target-gated dependency header and swap the three
  `cfg` attributes in `main.rs` for `#[cfg(all())]` / `#[cfg(any())]`, then revert
  (recipe in `GUIDE.md`, Conventions).
- Not enforced: `tests/gnome/shell/run.sh --live` at `--gnome 45` and 51 after a
  GNOME popup layout change; `cargo test -- --ignored agrees_with_ccusage_on_real_transcripts`
  after a reader change; `scripts/coverage.sh`. See
  [architecture/testing.md](architecture/testing.md).

## Generators

| Script | Writes |
| --- | --- |
| `scripts/build.sh` | `build/frontends/<payload>`: compiled GNOME extension + Plasma + Omarchy payloads |
| `scripts/make-panel-fixture.sh` | `tests/qml/fixtures/panel.json` from the e2e seeded snapshot |
| `scripts/make-cost-fixture.py` | the ccusage golden under `crates/tokengauge-core/tests/fixtures/` |
| `scripts/make-prices.py` | `cost/prices.json` and `cost/price-archive.json` (mirror `attribute_price_key` changes) |
| `scripts/coverage.sh` | `cargo llvm-cov` ranking, `--html` report |

## Install and run

- Linux / macOS: `scripts/install.sh` (`--no-daemon`, `--placement=left|right`,
  `--version vX.Y.Z`, `--no-tray` on macOS), or on Linux the release's `.deb`,
  `.rpm` or `tokengauge-bin` package; Windows: `scripts/install.ps1` or the MSI. Desktop
  payloads: `scripts/install-{plasma,gnome,omarchy}.sh` or
  `tokengauge --install-frontend plasma|gnome|omarchy|all`. Details in
  [architecture/distribution.md](architecture/distribution.md).
- Daemon: `scripts/tokengauge-daemon.service` (systemd user unit) or the
  `org.tokengauge.daemon` LaunchAgent. Reload config with
  `pkill -HUP -f 'tokengauge(-waybar)? --daemon'`.
- Config: `~/.config/tokengauge/config.toml` (keys in `README.md` and
  `crates/tokengauge-core/config.example.toml`). State: beside `cache_file`
  ([architecture/snapshot.md](architecture/snapshot.md)).
- Dev trap: a built binary run with no flags or `--json` proxies to the installed
  daemon; use a `--config` whose `cache_file` lives elsewhere.

## Release

The `release` skill (`.claude/skills/release/SKILL.md`) is the procedure: docs
sweep, version bump in the four crate `Cargo.toml`s, `Cargo.lock`, the GNOME
(`version-name`), Omarchy and Plasma manifests and `tests/qml/fixtures/panel.json`,
and pre-commit build checks. Commit the bump on a release branch, run
`BASE_REF=origin/master mise run gate` and merge the verified PR on GitHub.
Check the integrated version and changelog, then push the annotated
`vx.y.z` tag on that exact squash commit to origin. Watch `release.yml` until the GitHub release has its assets (seven archives and
installers, six Linux packages, the PKGBUILD bundle, `SHA256SUMS`, and once the
key is committed the signatures and the public key). A pull request touching the
release or the packaging rehearses all of it without publishing. `CHANGELOG.md`
is the source of the release notes: the workflow extracts the `## [x.y.z]`
section. Pre-1.0: minor for a user-facing change, patch for fixes.

Prepare branches with `babysit-pr`. Update the brain, run the committed gate
and follow hosted OCR on ready PRs. Verify the current head before merging.
`gh` always needs `-R Arzaroth/TokenGauge` (an `upstream` fork remote exists).

## Upstream watching

The `upstream-check` skill reviews CodexBar, omarchy and ai-usagebar against
`.claude/skills/upstream-check/BASELINES.md`.

## Sources

- `.github/workflows/ci.yml`, `.github/workflows/release.yml`
- `scripts/`, `packaging/windows/tokengauge.wxs`, `package.json`
- `.claude/skills/{release,upstream-check}/SKILL.md`
