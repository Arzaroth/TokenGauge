# Session launch

The terminal button in [Overview or Details](provider-overview.md) and
`x` in the TUI start a session with the CLI's current login. On Omarchy
`x` also works in the panel. Use `tokengauge --launch=codex` to name a
provider. Bare `--launch` follows the bar favorite or highest usage.

On Linux, Local looks for `omarchy-agent` and passes `--inline --agent local`
to open Pi with the configured model. A custom `[launch] local` command
takes precedence and works on other platforms too.

Under `[launch]`, set a provider ID to an executable name, an array of
literal arguments starting with the executable, or an empty string to disable
it. The optional `directory` applies to every launch. JSON frontends get
`can_launch` and pass the provider ID back to the binary.

On Omarchy, `window = "agent"` uses the Agents window class for placement.
Set `window = "terminal"` to use the regular terminal. The
[frontend notes](../architecture/frontends.md) cover helper detection.

## Sources

- [`crates/tokengauge-core/src/launch.rs`](../../crates/tokengauge-core/src/launch.rs), [`crates/tokengauge-core/src/config.rs`](../../crates/tokengauge-core/src/config.rs)
- [`crates/tokengauge-waybar/src/main.rs`](../../crates/tokengauge-waybar/src/main.rs), [`crates/tokengauge-waybar/tests/e2e.rs`](../../crates/tokengauge-waybar/tests/e2e.rs)
