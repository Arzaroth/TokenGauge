# DEC-20261218-4b9d2b The updater is selvedge, shared with TailGauge

**Kind** Rule

**Status** active

**Who** The maintainer, who also publishes selvedge and inferfolio under the same account.

**When** 2026-09-16

**What** Self-update is the selvedge crate, shared with TailGauge; this repository only declares what selvedge cannot know (binaries, repository, aliases, frontends). Gaps are fixed in selvedge, not worked around here. `inferfolio::plans` holds the ALL PLANS arithmetic and the Team seat rule.

**Why** Both projects had the same 1,500 lines and fixed the same bug twice. Sharing the plan arithmetic with remuda means remuda's page cannot print different figures.

**Where** `Cargo.toml` `crates/tokengauge-core/Cargo.toml` `crates/tokengauge-core/src/project.rs#TOKENGAUGE` `crates/tokengauge-core/src/project.rs#FRONTENDS`

**Tests** `crates/tokengauge-core/src/project.rs#every_payload_exists_in_the_repository` `crates/tokengauge-core/src/project.rs#the_workflow_publishes_the_asset_this_build_asks_for` check this repository against the contract selvedge relies on.

**Evidence** Bullet under "Distribution" in the retired register. selvedge replaced the in-tree updater in 6b6688e (#46, 2026-09-16). inferfolio became a dependency in 19fd569 (2026-12-13). See [the updater](../features/updates.md).

**Revisit** If TailGauge and TokenGauge need incompatible update behaviour.
