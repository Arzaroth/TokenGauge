# DEC-20261218-888d4b Packages are made from the release archive

**Kind** ADR

**Status** active

**Who** The maintainer adopted it in #73. The commit is co-authored by Claude.

**When** 2026-10-22

**What** The `.deb`, the `.rpm` and `tokengauge-bin` repackage the per-arch `linux-<arch>` archive: its binaries, its built payloads and its unit, installed under `/usr`. The Omarchy widget is left out, and a packaged binary is never replaced by `--update`. The source `tokengauge` PKGBUILD ships beside them, built once in CI to prove it.

**Why** The archive is what `--update` installs, so a package cannot carry different bytes. TailGauge made the same call (its decision 0007). Omarchy reads third-party plugins from the user's config and nowhere else, and a package must not write into a home.

**Where** `scripts/package.sh` `scripts/arch.sh` `packaging/nfpm.yaml` `packaging/arch/tokengauge-bin/PKGBUILD` `packaging/arch/tokengauge/PKGBUILD` `crates/tokengauge-core/src/project.rs#TOKENGAUGE`

**Tests** `crates/tokengauge-core/src/project.rs#the_packages_are_built_from_the_release_archive` `crates/tokengauge-core/src/project.rs#every_package_puts_the_desktop_payloads_where_the_desktop_looks` `crates/tokengauge-core/src/project.rs#every_package_points_the_daemon_unit_at_usr_bin` `crates/tokengauge-core/src/panel.rs#every_frontend_with_an_update_button_hides_it_for_a_packaged_install` check the sources. `scripts/check-package.sh` runs against an installed package, and `.github/workflows/release.yml` builds the source PKGBUILD and installs each package.

**Evidence** Listed as decision 0005 in the retired register, a number also used by "Adopting a reinstalled machine" (DEC-0005), which kept it. Added in 03f90e0 (#73, 2026-10-22). See [distribution](../architecture/distribution.md).

**Revisit** When a distribution needs a native build, or the archive stops running on the oldest supported Debian and Ubuntu releases.

**Alternatives** Building each package from source in its distribution needs a toolchain per distribution in CI and gives packages whose bytes differ from the archive's. A static musl binary, as TailGauge ships, was needed there because its native build asked for glibc 2.38; TokenGauge's `cross` build already runs on Debian 12 and Ubuntu 22.04, and musl's allocator is slow on the transcript parsing the daemon does all day. Installing the schema XML into `/usr/share/glib-2.0/schemas` for the distribution to compile fails because the shell reads an extension's own `schemas/` first and fails when it holds no compiled blob.

**Consequences** Package contents follow the archive layout, so a change to the archive is a change to every package. No package carries the Omarchy widget.
