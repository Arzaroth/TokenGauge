# DEC-20261218-27aeaf Project skills are linked into .agents/skills

**Kind** Rule

**Status** active

**Who** The maintainer's shared repository template requires it. Codex applied it here in #115.

**When** 2026-12-16

**What** The brain, release and upstream-check skills live once under `.claude/skills/` and are exposed under `.agents/skills/` as relative symlinks.

**Why** unknown as written: the template commit adds the rule without a reason. The layout keeps a single copy of each skill for agent hosts that look in `.agents/skills/`.

**Where** `.agents/skills/*`

**Tests** `.repo/brain.py` treats a symlinked skill directory as an alias of the checkout when it validates links. No check requires the links.

**Evidence** The new-repo template gained "Link brain and release into `.agents/skills/` with relative symlinks" in its commit 4df4ff0 (2026-12-16). This repository added the links in 65276e9 (#115, 2026-12-18).

**Revisit** If an agent host forbids symlinks; the template then asks for short Markdown entry points instead.
