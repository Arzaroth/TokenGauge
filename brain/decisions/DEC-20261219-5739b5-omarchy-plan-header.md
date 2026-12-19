# DEC-20261219-5739b5 Show the full plan in the Omarchy header

**Kind** Rule

**Status** active

**Who** The maintainer asked to see the full plan name. Codex chose to place the plan below the actions and wrap long labels.

**When** 2026-12-19

**What** In Details and History, align the plan with the provider title and let it use the remaining panel width, including the space below the action buttons.

**Why** Omarchy's PanelHero reserves the action row's width on both lines. With navigation arrows and all seven actions, even Claude Team loses the part that identifies the tier.

**Where** `omarchy/arzaroth.tokengauge/Panel.qml#planName`

**Tests** `tests/qml/views/omarchy.qml#checkPlan`

**Evidence** The maintainer's screenshot showed the Claude plan cut off after the first letter of the tier. The [offscreen test](../../tests/qml/views/omarchy.qml) exercises the header with Remuda running.

**Revisit** If Omarchy's shared header supports wrapping below its actions.
