---
name: feature-treatment
description: Prepare a finished feature branch for review and carry out the requested delivery steps.
---

# Feature treatment

Use the project's AGENTS.md for contracts, checks and delivery policy. Work against
the actual PR base. Preserve reviewed history and keep fixes in green layers.
Check the branch limit with `git diff --name-only <base>..HEAD | wc -l` (maximum 149).

Update affected brain pages, tests and user-facing docs on the branch. Run
`BASE_REF=<base> mise run gate` on committed changes and check the relevant platform
jobs. For an unfinished workspace use `mise run check`.

Review the branch with OpenCodeReview before opening a PR on an auto-reviewed
repo, marking it ready or pushing a review round. Elsewhere run it before merge.
Use an approved provider for this repository. Supply the relevant invariant or
specification as background when useful.

```sh
ocr review --from <base> --to HEAD --preview
ocr review --from <base> --to HEAD --format json --audience agent
```

Check scope, failed and skipped groups, including budget exhaustion. Partial output
is an incomplete review even on exit zero. Verify findings against the code.
Prioritize concrete regressions, missed tests and simpler designs that eliminate
a failure mode. Recheck affected paths after fixes. Report unresolved risks.

On GitHub repos enrolled in automatic OCR, check the review artifact and inline
threads for the current head after publication. A successful OCR status means
the scan completed. Inspect exclusions, changes to mapped brain pages and
previous findings that disappeared. Verify fixes against the diff and tests.
Use the PR summary if artifacts are unavailable. Never apply suggestions blindly.

For authorized delivery, respect the shared review slot before consuming it.
Hand PR checks and feedback to babysit-pr. Batch fixes into one push per round.
Follow the project's merge policy. Use release only when a release is requested.
