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

## Why a rule exists

Use `mise run why -- <file, symbol, ID or phrase>`. Keep older decisions and
their IDs. Record defaults, limits, exceptions, failure handling and permissions
when decided. Group rules only if the same evidence explains them. Use a Rule
for local choices. Use an ADR when reversal requires a migration or coordinated
change, or the choice affects boundaries, trust, public contracts, storage or
deployment. The ADR is the decision record. Link OpenSpec for observable behavior.

Run `mise run decision new <slug>` for a Rule or add `--adr` for an ADR.
Keep the generated `DEC-YYYYMMDD-xxxxxx` ID in the filename and heading.
The date is UTC creation time. The suffix is six random lowercase hex digits.
Set When to the actual decision date, even for an older decision.
Follow an existing record. Use one line per bold field. Include Kind, Status,
Who, When (ISO date), What, Why, Where, Tests, Evidence and Revisit. Cite exact
files in backticks under Where and Tests. Write `path#symbol` for the code that
carries the rule, so a rename fails the check. Use a pattern such as
`tests/fixtures/**` only for files that share one rule. Give an ADR Alternatives and
Consequences. Separate the requester from the person or agent choosing a
default. Preserve the reason here. Record missing historical facts as unknown
with evidence. Keep private details out. To replace a rule mark the old entry
superseded and add Supersedes with its ID to the new record.

List records with `mise run decision index`. Leave its README.md unchanged.
On committed work run
`python3 .repo/decisions.py check --base <target>`. For code implementing
a recorded choice use a commit body line `Decision: DEC-20261218-a3f8c2` matching its
files. For a non-policy edit use `Decision-unchanged: path | specific reason`
per file. Renew after later edits. Every tracked file outside narrative Markdown
must be cited by an active record. A new file needs a record that names it.
Run `python3 .repo/decisions.py audit` for unattributed choices.

A project that still keeps decisions in one legacy Markdown file under brain/
must retire it. Move its numbered entries into records named
`DEC-<number>-<slug>.md` and other entries into new records, update every
citation, then delete it.
