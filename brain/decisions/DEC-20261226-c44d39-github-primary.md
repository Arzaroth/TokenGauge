# DEC-20261226-c44d39 Github primary

**Kind** ADR

**Status** active

**Supersedes** DEC-20261220-d92706

**Who** The maintainer chose GitHub as primary and retained Arzaroth ownership.

**When** 2026-12-26

**What** Open a ready PR for each topic branch and merge through GitHub after verification. Publish release tags on GitHub from the verified integration. Forgejo pulls a read-only copy every eight hours. Use hosted OCR alone, with an initial review and at most one delta. Verify the publisher report, current baseline and CI. Deliver version bumps through the same PR process and tag the verified integration. Count OCR attempts, including failures, separately from fixes and incidental third-party bot reactions. Continue fixing verified defects, especially High and Critical findings. Verify corrections against the last reviewed commit and retain required checks and approvals.

**Why** Keeping reviews and merges on GitHub prevents a push mirror from overwriting merged changes. A delayed backup can sync independently of CI and release publication.

**Where** `AGENTS.md`, `.claude/skills/release/SKILL.md`

**Tests** `mise-tasks/gate` validates the committed branch. Verify the merged commit on GitHub and compare the refs after Forgejo syncs.

**Evidence** On 2026-12-26 the branch and tag refs matched at cutover and the Forgejo push mirror was retired.

**Revisit** If repository ownership or the review host changes.

**Alternatives** Keeping Forgejo writable requires coordinating merges on two hosts.

**Consequences** Push topic branches and authorized release tags to GitHub origin. Keep Forgejo Actions off.
