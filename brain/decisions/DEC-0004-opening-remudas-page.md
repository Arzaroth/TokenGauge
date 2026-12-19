# DEC-0004 Opening remuda's page

**Kind** ADR

**Status** active

**Who** The maintainer adopted it as ADR 0004 in #55. The original ADR was still marked proposed although it shipped.

**When** 2026-10-03

**What** Show a remuda button only while a page is served, detect that from a status file remuda writes, and open the page only by running `remuda open`. TokenGauge never sees the page's URL or token.

**Why** The panel is where a user notices a plan is close to its limit, so it is where they want remuda's page. The page token exists so only the person who started the page can drive it.

**Where** `crates/tokengauge-core/src/remuda.rs#STATUS_FILE` `crates/tokengauge-core/src/remuda.rs#status` `crates/tokengauge-core/src/remuda.rs#serving_in` `crates/tokengauge-core/src/launch.rs#remuda_open_command` `crates/tokengauge-core/src/launch.rs#open_remuda`

**Tests** `crates/tokengauge-core/src/remuda.rs#the_serve_keys_are_spelled_as_decision_0004_says` pins the status keys. `crates/tokengauge-core/src/panel.rs#every_frontend_with_a_header_offers_remuda_while_it_serves` checks every frontend's source. `crates/tokengauge-waybar/tests/e2e.rs#opening_remuda_runs_remuda_open_and_fails_with_it` proves the binary only runs remuda's own open command.

**Evidence** Original ADR `docs/adr/0004-opening-remudas-page.md`, added in 1b6d5f3 (#55, 2026-10-03) and moved into the retired register as entry 0004 by #67. See [remuda's page](../features/remuda-page.md).

**Revisit** When remuda changes its status file, or a button whenever remuda is installed becomes useful.

**Alternatives** Detecting an open port fails because a listener on 7429 says nothing about whose it is, and the page refuses every request without the token. Reading `serve.url` and running `xdg-open` puts the page credential in TokenGauge's process, on a command line every local process can read, and in reach of every frontend. Showing the button whenever remuda is installed makes a button that fails for anyone without `remuda-serve.service`, which reads as broken; it can come later.

**Consequences** Needs remuda after 0.4.2. Status is resolved per render, never stored, so a page started after the last fetch shows on the next render, and the check never spawns `remuda`. Tests never read the developer's runtime directory.
