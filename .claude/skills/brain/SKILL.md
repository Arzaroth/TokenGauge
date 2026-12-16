---
name: brain
description: Locate, update or audit project knowledge, source links and decision history.
---

Start at brain/BRAIN.md and follow the relevant question or topic. Check the
linked implementation and regression tests before relying on a claim.

Update changed contracts, operating procedures and architectural decisions on
the same branch. Link new pages from an index. End feature and architecture
leaves with a Sources section linking implementation and tests. Cite the
decision, original requirement or upstream source where it matters. Preserve
historical context and mark plans explicitly. If a capability has an OpenSpec
specification, link it instead of copying its requirements.

Map sensitive contracts to their paths in brain/impact.json. Run
`python3 .repo/brain.py --base <base>`. If mapped code changes without affecting
a page, record `Brain-unchanged: brain/path.md | specific reason` in the commit
body. Renew the explanation or update the page if mapped files differ at the final revision.
Verify each affected page independently.

For a drift audit, run `python3 .repo/brain.py --audit`. Compare each candidate
with the listed commits, current implementation and tests. Also check for new
unmapped features. Report contradictions with evidence, distinguish outdated
docs from regressions, and correct confirmed drift within scope.
