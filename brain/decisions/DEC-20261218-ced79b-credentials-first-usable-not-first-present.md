# DEC-20261218-ced79b Credentials are read where the tool put them, first usable not first present

**Kind** Rule

**Status** active

**Who** The maintainer, on the TUI doctor branch.

**When** 2026-08-31

**What** A provider's credential comes from whichever source first yields a usable token (environment override, file, OS credential store), not from the first source that exists.

**Why** Claude Code 2.1.x and the Windows desktop app leave a stub file, and on macOS the token lives in the keychain while the file is a stub. A hollow file must not shadow a good keyring entry.

**Where** `crates/tokengauge-core/src/claude.rs#first_usable` `crates/tokengauge-core/src/claude.rs#credential_status` `crates/tokengauge-core/src/claude.rs#credentials_path`

**Tests** `crates/tokengauge-core/src/claude.rs#a_hollow_credential_file_says_not_signed_in_not_expired` `crates/tokengauge-core/src/claude.rs#a_free_credential_behind_a_hollow_file_still_says_no_plan` prove a stub file does not count as a credential.

**Evidence** Bullet under "Credentials" in the retired register. The keychain and environment sources arrived in 2e4d46d (2026-08-31); c0959cd (2026-11-14) gathered the choice into one function. See [live credential sources](../architecture/credentials.md#live-credential-sources).

**Revisit** When a CLI changes where it stores its token.
