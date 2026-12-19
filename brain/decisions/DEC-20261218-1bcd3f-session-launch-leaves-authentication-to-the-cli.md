# DEC-20261218-1bcd3f Session launch leaves authentication to the CLI

**Kind** Rule

**Status** active

**Who** The maintainer, in #113.

**When** 2026-12-14

**What** Starting a session runs the provider's CLI with its current login. On Omarchy the terminal helper supplies the window class, and TokenGauge uses it directly.

**Why** Using the CLI and the helper directly keeps account selection and command permissions under the user's control.

**Where** `crates/tokengauge-core/src/launch.rs#AgentCommand` `crates/tokengauge-core/src/launch.rs#LaunchConfig` `crates/tokengauge-core/src/launch.rs#LaunchWindow`

**Tests** `crates/tokengauge-core/src/launch.rs#an_explicit_launcher_is_used_verbatim_and_gains_the_flag` `crates/tokengauge-core/src/launch.rs#each_terminal_is_handed_the_command_the_way_it_takes_one` prove the command is passed through unchanged.

**Evidence** Bullet under "Panel and frontends" in the retired register, added in 8f84a66 (#113, 2026-12-14). See [session launch](../features/session-launch.md).

**Revisit** If a provider CLI needs TokenGauge to pass a login explicitly.
