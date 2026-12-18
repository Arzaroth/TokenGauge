# DEC-20261218-67784a The doctor lives in the core and validates rather than stats

**Kind** Rule

**Status** active

**Who** The maintainer, on the TUI doctor branch.

**When** 2026-08-31

**What** `--doctor` is built in the core and runs from `tokengauge` and `tokengauge-tui` on every platform. Credentials are validated by running each fetcher's source walk offline, not by checking that a file exists. Exit 0 only when every check passes.

**Why** The report is the same question on every platform, and the binary that used to own it is Linux-only, so the users most likely to need a diagnostic, on the OS with no waybar, no daemon and no `--json`, could not run one. A present but hollow credential file would pass a stat.

**Where** `crates/tokengauge-core/src/doctor.rs#handle_doctor` `crates/tokengauge-core/src/doctor.rs#doctor_lines` `crates/tokengauge-core/src/providers.rs#provider_auth_status` `crates/tokengauge-waybar/src/doctor.rs#handle_doctor`

**Tests** `crates/tokengauge-core/src/doctor.rs#the_exit_code_says_only_whether_anything_failed` `crates/tokengauge-core/src/doctor.rs#a_config_that_will_not_parse_is_reported_and_not_replaced` `crates/tokengauge-core/src/providers.rs#a_failed_claude_credential_probe_still_names_its_fix` prove the report.

**Evidence** The module documentation states the reason. Introduced in 031b1ab (2026-08-31) "run --doctor on every platform". See [the doctor](../features/doctor.md).

**Revisit** If a platform cannot run the offline source walk.
