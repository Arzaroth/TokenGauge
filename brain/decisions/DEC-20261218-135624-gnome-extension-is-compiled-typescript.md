# DEC-20261218-135624 The GNOME extension is compiled TypeScript

**Kind** Rule

**Status** active

**Who** The maintainer, in #41.

**When** 2026-09-16

**What** The GNOME extension is written in TypeScript and compiled to JavaScript for the release. Installing from a source checkout is refused rather than installing `.ts` files.

**Why** GNOME Shell loads `.ts` sources as an error, so an extension installed from sources never starts.

**Where** `gnome/tokengauge@arzaroth.github.io/*.ts` `tsconfig.base.json` `tsconfig.gnome.json` `package.json` `pnpm-lock.yaml` `scripts/build.sh` `crates/tokengauge-core/src/project.rs#FRONTENDS`

**Tests** `tests/gnome/run.sh` compiles and runs the extension tests. `.github/workflows/ci.yml` runs the type check.

**Evidence** Bullet under "Panel and frontends" in the retired register. The extension moved to TypeScript in a5900cb (#41, 2026-09-16). The legacy entry names `payload_in` as the refusing function; since #46 that code lives in the selvedge crate, and this repository marks the GNOME payload `compiled: true` in `FRONTENDS`. See [frontends](../architecture/frontends.md).

**Revisit** If GNOME Shell loads TypeScript directly.
