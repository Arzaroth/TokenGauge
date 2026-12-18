# DEC-20261218-37d39d Plain tokengauge prints a table, Waybar asks for --waybar

**Kind** Rule

**Status** active

**Who** The maintainer, on the status table branch. The commit is co-authored by Claude.

**When** 2026-11-02

**What** Running `tokengauge` with no flags prints a status table: a line per window and stored login with a bar, percent and reset, then the window running out soonest and the month's cost across the fleet. It is coloured on a terminal unless `NO_COLOR` is set. The Waybar payload moved to `--waybar`, and stays the default when the binary runs under its old name. The shipped Waybar snippet uses `--waybar`.

**Why** A person running the binary in a shell wants readable status, not a JSON payload. Configs from before 0.23 still call `tokengauge-waybar`, so that name keeps the old output.

**Where** `crates/tokengauge-waybar/src/table.rs#render` `crates/tokengauge-waybar/src/main.rs#Args` `crates/tokengauge-core/src/term.rs#Ink` `scripts/waybar-snippet.jsonc`

**Tests** `crates/tokengauge-waybar/src/table.rs#each_window_is_a_line_with_a_bar_and_its_reset` `crates/tokengauge-waybar/src/table.rs#the_soonest_run_out_leads_then_a_spent_window` `crates/tokengauge-waybar/src/table.rs#nothing_to_show_says_where_to_look` prove the table.

**Evidence** Introduced in 528d872 (2026-11-02) "plain tokengauge prints a table", with terminal colour in 2df230d. The upstream project first shipped `scripts/waybar-snippet.jsonc` (05c1b92, 2026-01-17). See [frontends](../architecture/frontends.md).

**Revisit** When no supported config still calls the old binary name.
