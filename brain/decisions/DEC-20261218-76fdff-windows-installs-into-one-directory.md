# DEC-20261218-76fdff Windows installs into one directory

**Kind** Rule

**Status** active

**Who** The maintainer, on the Windows tray and MSI branch.

**When** 2026-09-01

**What** Windows installs go into `%LOCALAPPDATA%\TokenGauge\bin`, and an MSI install upgrades through `msiexec`. The MSI is named `win64`.

**Why** A stray binary elsewhere is how a July build survived twenty releases. Replacing binaries underneath the MSI would leave Windows describing a version that is not on disk. The `win64` name keeps old updaters' substring match from picking the MSI instead of the archive.

**Where** `scripts/install.ps1` `packaging/windows/tokengauge.wxs`

**Tests** `crates/tokengauge-core/src/project.rs#no_msi_is_named_so_an_old_updater_could_mistake_it_for_the_archive` proves the name. `.github/workflows/ci.yml` builds the MSI on Windows.

**Evidence** Bullet under "Distribution" in the retired register. The MSI and the msiexec upgrade arrived in 4406d62 (2026-09-01), and 0dd49f9 the same day recorded the twenty-release incident.

**Revisit** If Windows installs move to a package manager.
