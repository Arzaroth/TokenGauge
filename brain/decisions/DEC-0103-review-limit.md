# DEC-0103 Limit automated follow-up reviews

**Kind** Rule

**Status** active

**Who** The maintainer requested a hard cap. Codex selected two attempts and one batch of fixes.

**When** 2026-12-16

**What** Use hosted OCR only. Allow at most two attempts per PR, including failures. The final review covers only new blockers since the previous reviewed commit.

**Why** Repeated pushes caused review bots to propose more unrelated changes, consuming subscription quota across several repositories.

**Where** `.claude/skills/feature-treatment/SKILL.md` `AGENTS.md`

**Tests** `.repo/stack.py`

**Evidence** The local check verifies the delivery skill against the manifest. The [delivery procedure](../../.claude/skills/feature-treatment/SKILL.md) defines the stopping point. The private OCR controller test test_cap_across_pushes_and_dispatches verifies the cap. No local test can enforce a hosted quota.

**Revisit** If a missed regression demonstrates a gap in the bounded review process.
