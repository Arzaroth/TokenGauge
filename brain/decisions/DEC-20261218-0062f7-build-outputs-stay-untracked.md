# DEC-20261218-0062f7 Build outputs stay untracked

**Kind** Rule

**Status** active

**Who** The upstream project created the ignore file. The maintainer added entries as builds grew.

**When** 2026-01-17

**What** Cargo's `target`, the frontend `build/` and `dist/` trees, `node_modules`, packed GNOME extensions, Python caches and coverage profiles are ignored.

**Why** Each is produced by a build or tool from tracked sources (`cargo`, `scripts/build.sh`, `pnpm`, Python, coverage, packaging). The commits that added entries give no further reason.

**Where** `.gitignore`

**Tests** No automated check. A stray output would show in git status and in the decision audit (`.repo/decisions.py`), which requires a record for every tracked file.

**Evidence** Upstream commit 05c1b92 (2026-01-17) created the file; c1d0388, a5900cb, 475a323 and 65276e9 added entries.

**Revisit** When a build writes somewhere new.
