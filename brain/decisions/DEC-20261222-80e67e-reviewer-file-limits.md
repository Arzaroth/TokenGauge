# DEC-20261222-80e67e Reviewer file limits

**Kind** Rule

**Status** active

**Who** The maintainer asked for a separate OCR limit and for each project to record its reviewers.

**When** 2026-12-22

**What** Record each automated reviewer and the most files it accepts in `.repo/reviewers.json`. This project uses hosted OCR, limited to 30 reviewable files, and CodeRabbit, limited to 149 changed files. The gate rejects a branch over a limit. Count OCR files with its preview, which calls no model.

**Why** The old limit of 149 files was CodeRabbit's, written as a rule for every branch. Hosted OCR declines a larger change without reviewing it, so the branch must be split before the PR opens.

**Where** `.repo/reviewers.json`, `AGENTS.md`, `mise-tasks/gate`

**Tests** `.repo/reviewers.py` validates the file from `mise-tasks/check` and compares the branch from `mise-tasks/gate`. Its unit tests live with the shared new-repo template.

**Evidence** On 2026-12-23 the maintainer confirmed that 149 was CodeRabbit's limit. CodeRabbit reviewed pull requests here in December 2026.

**Revisit** When a reviewer is added or removed, or changes its limit.
