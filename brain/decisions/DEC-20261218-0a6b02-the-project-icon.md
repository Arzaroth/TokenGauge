# DEC-20261218-0a6b02 One project icon, rendered for each platform

**Kind** Rule

**Status** active

**Who** The maintainer, in #52 and later.

**When** 2026-09-29

**What** `assets/tokengauge.svg` is the project icon. The release renders the macOS app icon from it, and `icon.svg` at the root links to it.

**Why** unknown: neither commit gives a reason. The release renders the app icon from the SVG at build time, and the root link's commit has a subject and no message.

**Where** `assets/tokengauge.svg` `icon.*` `scripts/package-macos.sh`

**Tests** `.github/workflows/release.yml` renders the icon with rsvg-convert when it builds the app. No test checks the root link.

**Evidence** 475a323 (#52, 2026-09-29) "TokenGauge.app and its DMG" added the SVG. e9d6186 (2026-11-07) "link the project icon at the root".

**Revisit** If a platform needs an icon drawn for its size rather than rendered.
