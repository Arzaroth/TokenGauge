# Decisions

Each file in [this directory](./) is one decision. Numbered records came from
the original register. Dated records list in creation order. Run
`mise run decision index` to sort them by decision date, or
`mise run why -- <path-or-term>` to find the reason for a rule.

Run `mise run decision new <slug>` for a rule or add `--adr` for an architecture decision.
Complete the new file and leave this page unchanged. The ID contains the UTC creation
date and six random hex digits. Keep that ID even if you correct **When** or document
an earlier decision. Existing numbered IDs remain valid.

Every tracked file outside narrative Markdown must be cited by an active record,
directly or through a pattern such as `tests/**`. Write `path#symbol` to name the
code carrying a rule. The check fails when that symbol disappears.
