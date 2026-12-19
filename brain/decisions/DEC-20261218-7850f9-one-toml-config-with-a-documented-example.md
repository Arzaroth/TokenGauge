# DEC-20261218-7850f9 One TOML config, with a documented example

**Kind** Rule

**Status** active

**Who** The upstream project created the TOML config and its example. The maintainer added warnings for unknown and removed keys in #7.

**When** 2026-01-17

**What** Configuration is one `config.toml`, written with defaults on first run and edited in place preserving comments. `config.example.toml` documents the keys. Unknown or removed keys are reported by the daemon log and `--doctor` rather than ignored.

**Why** unknown for the original format; the upstream commit gives no reason. Removed keys are reported because old configs keep loading after a key is dropped (#7 removed `codexbar_bin`).

**Where** `crates/tokengauge-core/config.example.toml` `crates/tokengauge-core/src/config.rs#load_config` `crates/tokengauge-core/src/config.rs#write_default_config` `crates/tokengauge-core/src/config.rs#unknown_config_keys` `crates/tokengauge-core/src/config.rs#edit_config_file`

**Tests** `crates/tokengauge-core/src/config.rs#unknown_config_keys_flags_removed_providers_and_keys` `crates/tokengauge-core/src/config.rs#config_edits_preserve_comments_and_toggle_values` `crates/tokengauge-core/src/doctor.rs#a_removed_config_key_is_reported_rather_than_ignored` prove it. No test checks that the example lists every key.

**Evidence** Upstream commit 05c1b92 (2026-01-17) added `config.example.toml`. 6614461 (#7, 2026-07-16) "migrate off codexbar_bin, warn on removed keys".

**Revisit** If the example and the defaults written by `write_default_config` drift apart.
