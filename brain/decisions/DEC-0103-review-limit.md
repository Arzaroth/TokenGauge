# DEC-0103 Limit automated follow-up reviews

**Kind** Rule

**Status** superseded

**Who** The maintainer requested a hard cap. Codex selected two attempts and one batch of fixes.

**When** 2026-12-16

**What** Use hosted OCR only. Allow at most two attempts per PR, including failures. The final review covers only new blockers since the previous reviewed commit.

**Why** Repeated pushes caused review bots to propose more unrelated changes, consuming subscription quota across several repositories.

**Where** `AGENTS.md`

**Tests** `.repo/stack.py`

**Evidence** On 2026-12-18 the maintainer questioned duplicate delivery skills and requested a bot identity and draft opt-in. Codex consolidated preparation and follow-up in [babysit-pr](https://github.com/Arzaroth/skills/tree/a5de86b/skills/babysit-pr). The [project instructions](../../AGENTS.md) retain the limits. The private publisher tests draft approval, prior identities and the two-attempt cap. Local stack checks cannot enforce hosted quotas.

**Revisit** If a missed regression demonstrates a gap in the bounded review process.
