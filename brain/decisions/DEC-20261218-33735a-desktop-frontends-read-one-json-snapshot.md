# DEC-20261218-33735a Desktop frontends read one --json snapshot

**Kind** ADR

**Status** active

**Who** The maintainer, with the Plasma applet (2026-07-14), the GNOME extension (2026-08-19) and the Omarchy plugin (2026-08-21).

**When** 2026-07-14

**What** The Plasma applet, the GNOME extension and the Omarchy shell plugin are native payloads for their shells, installed separately from the binary. They never read a credential, cache file or provider endpoint: they run `tokengauge --json` and render what it returns.

**Why** QML and GJS cannot link the Rust core, so the frontends talk to it over a process seam. With one snapshot as the seam, credentials, endpoints, ccusage and the cache never enter the shell process.

**Where** `plasma/**` `gnome/**` `omarchy/**` `scripts/install-plasma.sh` `scripts/install-gnome.sh` `scripts/install-omarchy.sh` `crates/tokengauge-waybar/src/snapshot.rs#json_snapshot`

**Tests** `crates/tokengauge-waybar/src/snapshot.rs#the_json_snapshot_keeps_the_keys_every_frontend_reads` pins the contract. `crates/tokengauge-core/src/panel.rs#every_panel_frontend_handles_every_section_kind` checks each frontend's source.

**Evidence** d384413 (2026-07-14) "add native KDE Plasma 6 applet" describes the process seam; b79c576 (2026-08-19) added the GNOME extension; 4bf51d7 (2026-08-21) added the Omarchy plugin because Omarchy 4 replaced Waybar and states that credentials, endpoints, ccusage and the cache never enter the shell process. The Omarchy plugin adapts Omarchy's own MIT-licensed agents plugin, credited in its `NOTICE`. See [frontends](../architecture/frontends.md).

**Revisit** If a shell gains a way to call the core directly.

**Alternatives** A frontend reading the cache file or provider APIs itself, which would bring credentials and endpoints into the shell process.

**Consequences** A gap in a desktop frontend is invisible from the crate that grew a feature, which is why the source checks and frontend harnesses exist. GNOME's preferences and Plasma's configuration dialog are built before any snapshot is read.
