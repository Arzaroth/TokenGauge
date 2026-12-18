# DEC-20261218-0bff91 No upstream-polling timer in the product

**Kind** Rule

**Status** active

**Who** The maintainer.

**When** 2026-08-21

**What** The product does not poll upstream projects. Watching upstream is the `upstream-check` agent skill.

**Why** unknown. A monthly Omarchy check was added because the widget rides on Omarchy shell internals with no stability promise, and was removed in the same branch without a stated reason. The `upstream-check` skill now does that watching.

**Where** `.claude/skills/upstream-check/SKILL.md`

**Tests** No automated check enforces the absence of a timer. `CHANGELOG.md` records the 0.17.0 release.

**Evidence** Bullet under "Distribution" in the retired register, which says the check shipped in 0.17.0 and was removed in the same branch. 9672bd4 (#14, 2026-08-21) added a monthly systemd user timer and explains the watch; a5a62ad on the same branch deleted it with no reason in its message. The skill arrived in d4fc0fd (2026-08-24).

**Revisit** If users need notice of upstream changes that a release cannot carry.
