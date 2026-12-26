# DEC-20261220-d92706 Review and delivery

**Kind** Rule

**Status** superseded

**Supersedes** DEC-0103

**Who** The maintainer requested PR delivery and autonomous fixes even when automated review has finished.

**When** 2026-12-20

**What** Require a ready PR on the GitHub mirror before integrating on Forgejo. Use hosted OCR alone, with an initial review and at most one delta. Verify the publisher report, current baseline and CI. Deliver version bumps through the same PR process and tag the verified integration. Count OCR attempts, including failures, separately from fixes and incidental third-party bot reactions. Continue fixing verified defects, especially High and Critical findings. Verify corrections against the last reviewed commit and retain required checks and approvals.

**Why** Direct delivery can bypass the reviewer. Limiting repairs can leave a confirmed blocker in the final change. Checking corrective commits directly avoids another model pass.

**Where** `AGENTS.md`, `.claude/skills/release/SKILL.md`

**Tests** `mise-tasks/gate` checks the committed change against its base. The delivery agent must separately verify review history, the corrective diff and required checks.

**Evidence** On 2026-12-20 the maintainer reported direct pushes and agents stopping after a second review. The shared babysit-pr skill coordinates fixes per head.

**Revisit** When the review provider, branch policy or required checks change.
