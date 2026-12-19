# DEC-20261218-636a81 Create decision records independently on parallel branches

**Kind** ADR

**Status** active

**Who** The maintainer identified the risk of concurrent branches claiming the next number and approved the format. Codex proposed the random suffix and read-only listing.

**When** 2026-12-18

**What** Generate IDs with the UTC creation date and six random lowercase hex digits. Keep the ID and filename stable. Record the actual decision date in When. Keep existing numbered records and citations.

**Why** Two branches can choose the same next number, even with different titles. Editing a shared list would still make independent decisions conflict.

**Where** `.repo/decisions.py` `mise-tasks/decision` `.repo/brain.py` `brain/decisions/README.md` `.repo/baseline.json` `.claude/skills/brain/SKILL.md` `AGENTS.md`

**Tests** `mise-tasks/check` verifies the register and links. `.github/workflows/baseline.yml` checks new IDs and historical records against the target.

**Evidence** The [shared tests](https://github.com/Arzaroth/skills/blob/3fe13ffbf35a19b990fe093b677b87545d075ab0/skills/new-repo/scripts/test_decisions.py) merge two branches using the same slug and check duplicate rejection, backfills and legacy citations.

**Revisit** If same-day collisions become frequent or a consumer needs a published catalog.

**Alternatives** Dates alone still collide. Assigning numbers at merge time requires rewriting citations. A central allocator would prevent offline creation.

**Consequences** Run `mise run decision index` to list records by decision date. A rare ID collision requires regenerating the incoming record and updating its citations before merging.
