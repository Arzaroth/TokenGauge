# DEC-0104 Keep project tools reproducible

**Kind** Rule

**Status** active

**Who** Codex inventoried existing versions. The original selectors of individual versions are unknown.

**When** 2026-12-18

**What** Compare the project tool declarations with the fleet inventory. Build from the committed lockfiles: `.repo/lint` passes `--locked` to Cargo and CI installs with `pnpm install --frozen-lockfile`. At adoption the pins were cargo:cargo-llvm-cov 0.9.1, node 22.23.3, pnpm 10.33.0, rust 1.100.1.

**Why** Projects share validators but have different build environments. Reviewing version changes explicitly keeps an incidental machine upgrade from changing the build. The reasons for individual historical versions are unknown.

**Where** `.mise.toml` `rust-toolchain.toml` `.github/workflows/release.yml` `Cargo.lock` `pnpm-lock.yaml`

**Tests** `.repo/lint` `.github/workflows/ci.yml`

**Evidence** The [mise configuration](../../.mise.toml) declares tools. The fleet check in the skills repository compares the declared versions without running project code.

**Revisit** When a compiler or package manager changes, update the fleet inventory and verify the project lockfiles and CI.
