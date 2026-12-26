# TokenGauge

Start at [brain/BRAIN.md](brain/BRAIN.md) and follow the relevant topic.
Use `mise run why -- <path-or-symbol>` before changing a rule. Record who
decided what, when, where and why in the [register](brain/decisions/README.md).
Distinguish agent defaults from user requirements. Use an ADR for architecture
or costly reversals. Follow the [brain skill](.claude/skills/brain/SKILL.md)
and use `mise run decision new <slug>` for a rule or append `--adr` for an ADR.
Keep existing IDs. List records with `mise run decision index` without editing the index.
Consult the relevant section of [GUIDE.md](GUIDE.md) for detailed constraints.

## Contracts

One Rust core drives Waybar, Plasma, GNOME, Quickshell, tray and TUI.
User-visible behaviour reaches all six. Keep panel layout in the core and
translate user-facing text. Regenerate panel fixtures when the wire shape changes.
Never refresh or mutate provider credentials. The two exceptions are
Codex's locked in-place refresh of the live `auth.json`
([credentials](brain/architecture/credentials.md)) and running `agy usage` so agy
renews its own token ([DEC-20261222-c255d4](brain/decisions/DEC-20261222-c255d4-agy-renews-its-own-token.md)).
Keep login matching compatible with Remuda and Inferfolio. Preserve unknown prices and per-device freshness.
Use a scratch cache and config for daemon tests. Run tray checks on Windows and
macOS and the GNOME shell suite for popup layout changes.

## Completion

- Preserve layered commits with bracketed branch subjects.
  Keep each branch within the [reviewer file limits](.repo/reviewers.json).
- Correct affected brain pages in the same branch. Cite implementation and tests.
  Maintain [contract paths](brain/impact.json). For an unchanged mapped page,
  explain why in a commit body with `Brain-unchanged: path.md | reason`.
- Update [Unreleased](CHANGELOG.md) for user-visible changes.
- Install frontend dependencies with `pnpm install --frozen-lockfile` before local checks.
- Run `mise run check` while editing and `mise run gate` on committed work.
  The Linux Rust coverage floor is 88% on the way to 98%.
  Use `mise run audit` for full history, dependency and documentation checks.
- Use the shared `babysit-pr` skill and a topic branch for every change.
  Open a PR on GitHub and make it ready for hosted OCR.
  Coordinate shared review slots. Never land a draft or push work directly
  to master. Merge the verified PR on GitHub. Forgejo pulls a read-only copy.
- Require the publisher's matching `OCR / review` report on the reviewed
  SHA. Inspect scope, exclusions and findings. Require current CI and
  `OCR / baseline` on the final head. Neither proves model review.
- The two-attempt limit covers OCR across the PR, including failures.
  A corrective push can cause an automatic CodeRabbit reaction. Respect
  its shared slot and push without asking again when delivery is authorized.
  Keep fixing verified defects after the last delta, especially High and
  Critical findings from any reviewer. Coordinate one batch per head,
  add regression evidence, run the gate and push the branch without asking
  for another review. Recheck earlier findings and the full corrective diff
  from the last reviewed SHA. Never waive required checks or approvals.
  After a confirmed final review, verify fix-only commits directly and
  report both SHAs. A missing verdict never proves exhaustion.
  Only push to origin. Use [release](.claude/skills/release/SKILL.md) for releases.

Target Arzaroth/TokenGauge explicitly, never the upstream fork. Preserve the
project's squash policy and check the merged commit before publishing.
