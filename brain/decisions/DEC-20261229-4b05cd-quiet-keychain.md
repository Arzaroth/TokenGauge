# DEC-20261229-4b05cd Keep macOS Keychain reads noninteractive

**Kind** ADR

**Status** active

**Who** The maintainer reported repeated password requests after Always Allow. Codex chose to suppress dialogs for every provider lookup, including manual refresh and diagnostics.

**When** 2026-12-29

**What** Read Claude, Cursor and Vibe items in process with Keychain interaction disabled. Serialize the guard and lookup, preserve an existing prohibition on interaction and skip the read if the guard cannot be established. For Vibe, retain a failed Keychain lookup until all fallback sources have been considered. Report the access failure if none succeeds.

**Why** Both the daemon and the tray can refresh unattended. A Keychain permission for one executable and item may leave another lookup interactive. Concurrent readers could restore the process setting while another read is still in progress.

**Where** `crates/tokengauge-core/src/mistral.rs#credential` `crates/tokengauge-core/src/mistral/vibe.rs#credential_in` `crates/tokengauge-core/src/credentials.rs#keychain_password` `crates/tokengauge-core/src/claude.rs#load_from_keyring` `crates/tokengauge-core/src/cursor.rs#keychain_login` `crates/tokengauge-core/src/mistral/vibe.rs#keyring_secret` `crates/tokengauge-core/src/i18n.rs#FRENCH` `crates/tokengauge-core/Cargo.toml` `Cargo.lock`

**Tests** `crates/tokengauge-core/src/mistral/vibe.rs#denied_vibe_items_are_reported_only_after_fallbacks` and `crates/tokengauge-core/src/mistral/vibe.rs#a_denied_vibe_key_still_allows_the_browser_login` cover both Vibe items. `crates/tokengauge-core/src/credentials.rs#parallel_keychain_reads_never_enable_dialogs` checks the native flag with parallel synthetic reads. `crates/tokengauge-core/src/claude.rs#a_config_dir_login_is_in_its_own_keychain_item` covers the service names. `crates/tokengauge-core/src/credentials.rs#keychain_denial_is_not_a_missing_login_or_an_interactive_retry` exercises success, absence and denial without a live login. `crates/tokengauge-waybar/tests/e2e.rs#run_in` clears the account selectors so scratch runs never consult the host Claude login.

**Evidence** [The initial PR review](https://github.com/Arzaroth/TokenGauge/pull/151#discussion_r5091299702) identified a Vibe item readable by the former helper that requires approval for TokenGauge itself. The maintainer's report on 2026-12-29, [Apple's Keychain access guidance](https://support.apple.com/guide/keychain-access/kyca1243/mac) and the [interaction guard](https://docs.rs/security-framework/3.7.0/security_framework/os/macos/keychain/struct.SecKeychain.html#method.disable_user_interaction).

**Revisit** When macOS offers a per-query equivalent for the login keychain or TokenGauge adds explicit interactive authorization.

**Alternatives** A cooldown would still interrupt the user. A child process running the security command would have its own interaction setting. Persisting a second copy of the password would add another credential store.

**Consequences** An item that needs approval cannot supply a new reading. Existing fallback sources and stale data rules apply. TokenGauge never grants itself access or changes item permissions.
