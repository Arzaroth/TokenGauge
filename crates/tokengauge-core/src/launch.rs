//! Opening the TUI in a terminal, a URL in a browser, remuda's page, and a
//! notification on the desktop, from a frontend that only knows how to run the
//! binary.
//!
//! Terminal discovery lives here rather than in the waybar crate so every
//! frontend's "open" button is a spawn of a command it already knows how to
//! run. No frontend needs to know what a terminal is.

use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use crate::TokenGaugeConfig;

/// The PATH walk is selvedge's, which answers only for a file that is
/// actually executable. This copy stopped at `is_file`, so a regular file
/// named `kitty` and never chmod'd answered for the terminal.
pub use selvedge::proc::which;

#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct LaunchConfig {
    pub directory: Option<PathBuf>,
    pub window: LaunchWindow,
    #[serde(flatten)]
    pub commands: std::collections::HashMap<String, AgentCommand>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LaunchWindow {
    #[default]
    Agent,
    Terminal,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(untagged)]
pub enum AgentCommand {
    Program(String),
    Args(Vec<String>),
}

impl LaunchConfig {
    pub fn command(&self, provider: &str) -> Option<Command> {
        let id = crate::provider_meta(provider)?.id;
        #[cfg(target_os = "linux")]
        let local_args;
        let (program, args): (&str, &[String]) = match self.commands.get(id) {
            Some(AgentCommand::Program(s)) => (s, &[]),
            Some(AgentCommand::Args(words)) => {
                let (program, args) = words.split_first()?;
                (program, args)
            }
            #[cfg(target_os = "linux")]
            None if id == "local" => {
                local_args = ["--inline".into(), "--agent".into(), "local".into()];
                ("omarchy-agent", &local_args)
            }
            None => (
                match id {
                    "codex" | "claude" | "kimi" | "grok" | "copilot" => id,
                    "cursor" => "cursor-agent",
                    "antigravity" => "agy",
                    _ => return None,
                },
                &[],
            ),
        };
        if program.trim().is_empty() {
            return None;
        }
        let exe = selvedge::proc::installed(program).or_else(|| which(program));
        #[cfg(windows)]
        let exe = exe.or_else(|| which(&format!("{program}.cmd")))?;
        #[cfg(not(windows))]
        let exe = exe?;
        #[cfg(windows)]
        let mut cmd = {
            use std::os::windows::process::CommandExt;
            let mut cmd = Command::new(exe);
            cmd.creation_flags(0x00000010).args(args);
            cmd
        };
        #[cfg(not(windows))]
        let mut cmd = {
            #[cfg(target_os = "macos")]
            if std::env::var("TERMINAL").is_err() {
                let mut script = shell_quote(exe.to_str()?);
                for arg in args {
                    script.push(' ');
                    script.push_str(&shell_quote(arg));
                }
                if let Some(dir) = &self.directory {
                    script = format!("cd {} && {script}", shell_quote(dir.to_str()?));
                }
                let mut cmd = Command::new("sh");
                cmd.args(["-c", &terminal_app_command(&script)]);
                return Some(cmd);
            }
            let mut cmd = self.session_terminal()?;
            cmd.arg(exe).args(args);
            cmd
        };
        if let Some(dir) = &self.directory {
            cmd.current_dir(dir);
        }
        Some(cmd)
    }

    #[cfg(not(windows))]
    fn session_terminal(&self) -> Option<Command> {
        #[cfg(target_os = "linux")]
        if self.window == LaunchWindow::Agent
            && std::env::var_os("OMARCHY_PATH").is_some_and(|path| !path.is_empty())
            && let Some(helper) = which("omarchy-launch-tui")
        {
            let mut cmd = Command::new(helper);
            cmd.arg("--app-id=org.omarchy.agent");
            return Some(cmd);
        }
        let term = terminal()?;
        let mut cmd = Command::new(&term);
        cmd.args(run_flag(&term).split_whitespace());
        Some(cmd)
    }

    pub fn start(&self, provider: &str) -> anyhow::Result<()> {
        let mut cmd = self
            .command(provider)
            .ok_or_else(|| anyhow::anyhow!("no usable launcher for {provider}"))?;
        #[cfg(target_os = "macos")]
        if std::env::var("TERMINAL").is_err() {
            let output = cmd.output()?;
            anyhow::ensure!(
                output.status.success(),
                "Terminal ({}): {}",
                output.status,
                String::from_utf8_lossy(&output.stderr).trim()
            );
            return Ok(());
        }
        #[cfg(not(windows))]
        cmd.stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        let mut child = cmd.spawn()?;
        std::thread::spawn(move || {
            let _ = child.wait();
        });
        Ok(())
    }
}

/// The shell command that opens the TUI, honouring `[waybar] tui_command`.
pub fn tui_command(config: &TokenGaugeConfig) -> String {
    tui_command_with(config, &[])
}

/// The same, opened on the sync screen.
pub fn tui_sync_command(config: &TokenGaugeConfig) -> String {
    tui_command_with(config, &["--sync"])
}

/// One launcher, because the two differed only by arguments and the difference
/// had a trap in it.
///
/// The omarchy wrapper focuses an existing TUI rather than starting one, so it
/// silently ignores arguments: focusing a window that is not on the sync screen
/// is not what was asked for. It is used only when there are none - including
/// when the user's own `tui_command` *is* that wrapper, which the previous
/// version appended to regardless.
pub fn tui_command_with(config: &TokenGaugeConfig, args: &[&str]) -> String {
    let extra = if args.is_empty() {
        String::new()
    } else {
        format!(" {}", args.join(" "))
    };

    let explicit = config.waybar.tui_command.trim();
    if !explicit.is_empty() && !(args.is_empty() || is_focus_wrapper(explicit)) {
        return format!("{explicit}{extra}");
    }
    if !explicit.is_empty() && args.is_empty() {
        return explicit.to_string();
    }
    if args.is_empty() && which(FOCUS_WRAPPER).is_some() {
        return format!("{FOCUS_WRAPPER} tokengauge-tui");
    }
    #[cfg(target_os = "macos")]
    if std::env::var("TERMINAL").is_err() {
        return terminal_app_command(&format!("{}{extra}", shell_quote(&tui_path())));
    }
    match terminal() {
        Some(term) => terminal_command(&term, &extra),
        None => String::new(),
    }
}

/// The TUI installed beside this binary. A GUI launched from Finder or launchd
/// does not have the shell's `PATH`, and neither does the Terminal window it
/// opens until the login shell has run, so a bare name finds nothing there.
#[cfg(target_os = "macos")]
fn tui_path() -> String {
    std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(|dir| dir.join("tokengauge-tui")))
        .filter(|tui| tui.is_file())
        .map(|tui| tui.display().to_string())
        .unwrap_or_else(|| "tokengauge-tui".to_string())
}

/// Terminal.app takes no command on its command line, only through AppleScript.
/// The command travels as an argument to the script rather than inside its
/// source, so nothing in it has to be escaped for AppleScript.
#[cfg(any(target_os = "macos", all(test, unix)))]
fn terminal_app_command(command: &str) -> String {
    format!(
        "osascript -e 'on run argv' \
         -e 'tell application \"Terminal\" to do script (item 1 of argv)' \
         -e 'tell application \"Terminal\" to activate' \
         -e 'end run' {}",
        shell_quote(command)
    )
}

#[cfg(any(target_os = "macos", all(test, unix)))]
fn shell_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', r"'\''"))
}

const FOCUS_WRAPPER: &str = "omarchy-launch-or-focus-tui";

fn is_focus_wrapper(command: &str) -> bool {
    command.split_whitespace().next() == Some(FOCUS_WRAPPER)
}

/// The terminals tried when `$TERMINAL` is unset or missing, and what each
/// wants in front of the command it runs. GNOME's take `--`: stock GNOME ships
/// none of the others, so the GNOME panel's fleet sync button found nothing.
/// Ptyxis is told `--new-window` because without it the command lands as a
/// tab in whichever window is already open.
const TERMINALS: &[(&str, &str)] = &[
    ("ghostty", "-e"),
    ("alacritty", "-e"),
    ("kitty", "-e"),
    ("wezterm", "-e"),
    ("foot", "-e"),
    ("ptyxis", "--new-window --"),
    ("kgx", "--"),
    ("gnome-terminal", "--"),
    ("konsole", "-e"),
    ("xterm", "-e"),
];

fn terminal_command(term: &str, extra: &str) -> String {
    format!("{term} {} tokengauge-tui{extra}", run_flag(term))
}

/// `-e` for a terminal this does not know, which is the convention
/// `$TERMINAL` is held to.
fn run_flag(term: &str) -> &'static str {
    let name = Path::new(term)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or(term);
    TERMINALS
        .iter()
        .find(|(known, _)| *known == name)
        .map_or("-e", |(_, flag)| flag)
}

fn terminal() -> Option<String> {
    std::env::var("TERMINAL")
        .ok()
        .into_iter()
        .chain(TERMINALS.iter().map(|(name, _)| name.to_string()))
        .find(|term| which(term).is_some())
}

/// Open a URL in the default browser.
pub fn open_url(url: &str) -> bool {
    let opener = if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    };
    Command::new(opener)
        .arg(url)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .is_ok()
}

/// `remuda`, else `~/.local/bin/remuda`, where its installer puts it: a GUI
/// started outside a login shell often has no `~/.local/bin` on its `PATH`.
pub fn remuda_binary() -> Option<PathBuf> {
    selvedge::proc::installed("remuda")
}

/// `remuda open`, the only way to remuda's page: it reads the page's access
/// token itself, so the token never reaches a command line or this process.
pub fn remuda_open_command() -> Option<Command> {
    let mut cmd = Command::new(remuda_binary()?);
    cmd.arg("open");
    Some(cmd)
}

pub fn open_remuda() -> bool {
    let Some(mut cmd) = remuda_open_command() else {
        return false;
    };
    cmd.stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .is_ok()
}

/// `remuda open --add`, which lands on the add-account sheet. A remuda without
/// the flag exits 2 before it looks for a page, and its plain page is one click
/// from the same sheet. `None` when remuda is not installed.
pub fn run_remuda_open_add() -> Option<std::io::Result<Output>> {
    let run = |args: &[&str]| {
        let mut cmd = remuda_open_command()?;
        Some(cmd.args(args).stdin(Stdio::null()).output())
    };
    match run(&["--add"])? {
        Ok(output) if output.status.code() == Some(2) => run(&[]),
        other => Some(other),
    }
}

/// Waits on a thread, since falling back to the plain page has to outlive the
/// keypress. False when remuda is not installed.
pub fn open_remuda_add() -> bool {
    if remuda_binary().is_none() {
        return false;
    }
    std::thread::spawn(run_remuda_open_add);
    true
}

/// How loudly a notification asks for attention, in libnotify's terms.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Urgency {
    Low,
    Normal,
    Critical,
}

/// Post a desktop notification. `transient` ones skip the notification
/// history where the desktop keeps one.
pub fn notify(title: &str, body: &str, urgency: Urgency, transient: bool) -> bool {
    notify_command(title, body, urgency, transient)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .is_ok()
}

#[cfg(target_os = "macos")]
fn notify_command(title: &str, body: &str, _urgency: Urgency, _transient: bool) -> Command {
    let mut cmd = Command::new("osascript");
    cmd.args([
        "-e",
        "on run argv",
        "-e",
        "display notification (item 2 of argv) with title (item 1 of argv)",
        "-e",
        "end run",
        title,
        body,
    ]);
    cmd
}

#[cfg(not(target_os = "macos"))]
fn notify_command(title: &str, body: &str, urgency: Urgency, transient: bool) -> Command {
    let urgency = match urgency {
        Urgency::Low => "low",
        Urgency::Normal => "normal",
        Urgency::Critical => "critical",
    };
    let mut cmd = Command::new("notify-send");
    cmd.arg("--urgency")
        .arg(urgency)
        .arg("--app-name")
        .arg("tokengauge")
        .arg(format!("--hint=int:transient:{}", u8::from(transient)))
        .arg(title)
        .arg(body);
    cmd
}

pub fn spawn_shell(command: &str) -> bool {
    spawn_shell_inner(command, None)
}

/// The same, with the TUI pointed at the config the caller resolved. The child
/// resolves its own config and would otherwise fall back to the default path,
/// so `--config other.toml --sync-setup` opened the sync screen of a different
/// fleet. It travels in the environment because the command is handed to
/// `sh -c`, where a path would have to be quoted.
pub fn spawn_shell_with_config(command: &str, config_path: &Path) -> bool {
    spawn_shell_inner(command, Some(config_path))
}

fn spawn_shell_inner(command: &str, config_path: Option<&Path>) -> bool {
    if command.trim().is_empty() {
        return false;
    }
    let mut cmd = Command::new("sh");
    cmd.arg("-c")
        .arg(command)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    if let Some(path) = config_path {
        cmd.env("TOKENGAUGE_CONFIG", path);
    }
    cmd.spawn().is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config_with(tui_command: &str) -> TokenGaugeConfig {
        let mut config = TokenGaugeConfig::default();
        config.waybar.tui_command = tui_command.to_string();
        config
    }

    #[test]
    fn an_explicit_launcher_is_used_verbatim_and_gains_the_flag() {
        let config = config_with("foot -e tokengauge-tui");
        assert_eq!(tui_command(&config), "foot -e tokengauge-tui");
        assert_eq!(tui_sync_command(&config), "foot -e tokengauge-tui --sync");
    }

    /// The wrapper focuses an existing window and drops arguments, so appending
    /// `--sync` to it opened the TUI on whatever screen it was already showing.
    #[test]
    fn the_focus_wrapper_is_never_handed_a_flag_it_will_ignore() {
        let config = config_with("omarchy-launch-or-focus-tui tokengauge-tui");
        assert_eq!(
            tui_command(&config),
            "omarchy-launch-or-focus-tui tokengauge-tui"
        );

        let sync = tui_sync_command(&config);
        assert!(
            !sync.starts_with("omarchy-launch-or-focus-tui"),
            "the wrapper would swallow --sync: {sync}"
        );
        // Terminal.app on macOS receives the command quoted as one word.
        assert!(
            sync.is_empty()
                || sync.ends_with(" tokengauge-tui --sync")
                || (cfg!(target_os = "macos") && sync.ends_with(" --sync'")),
            "{sync}"
        );
    }

    #[test]
    fn each_terminal_is_handed_the_command_the_way_it_takes_one() {
        assert_eq!(run_flag("ghostty"), "-e");
        assert_eq!(run_flag("ptyxis"), "--new-window --");
        assert_eq!(run_flag("kgx"), "--");
        assert_eq!(run_flag("/usr/bin/gnome-terminal"), "--");
        assert_eq!(run_flag("konsole"), "-e");
        assert_eq!(run_flag("my-own-term"), "-e", "$TERMINAL is held to -e");
        assert_eq!(
            terminal_command("ptyxis", " --sync"),
            "ptyxis --new-window -- tokengauge-tui --sync"
        );
        assert_eq!(terminal_command("xterm", ""), "xterm -e tokengauge-tui");
    }

    /// `which` is the doctor's PATH walk as well as this module's, so it has to
    /// answer for a name that is not there rather than for the directory entry
    /// that happens to share it.
    #[test]
    fn which_finds_a_binary_on_path_and_nothing_else() {
        // `which` joins the name onto each PATH entry verbatim, so only a unix
        // has a name it can be asked about; Windows would need the extension.
        #[cfg(unix)]
        assert!(which("sh").is_some(), "sh is on PATH on every unix");
        assert!(which("tokengauge-no-such-binary").is_none());
    }

    /// A path with a space or a quote in it has to reach Terminal.app as one
    /// word. Running the shell half of the command shows what it hands over.
    #[cfg(unix)]
    #[test]
    fn terminal_app_is_handed_the_command_as_one_argument() {
        let tui = shell_quote("/Users/o'brien/my bin/tokengauge-tui");
        let command = terminal_app_command(&format!("{tui} --sync"));
        let probe = command.replacen("osascript", "printf '%s\\n'", 1);
        let out = Command::new("sh").arg("-c").arg(&probe).output().unwrap();
        let args: Vec<_> = String::from_utf8(out.stdout)
            .unwrap()
            .lines()
            .map(str::to_string)
            .collect();
        assert_eq!(
            args.last().map(String::as_str),
            Some(r"'/Users/o'\''brien/my bin/tokengauge-tui' --sync"),
            "{args:?}"
        );
        let words = Command::new("sh")
            .arg("-c")
            .arg(format!("printf '%s\\n' {}", args.last().unwrap()))
            .output()
            .unwrap();
        assert_eq!(
            String::from_utf8(words.stdout).unwrap(),
            "/Users/o'brien/my bin/tokengauge-tui\n--sync\n"
        );
    }

    /// An empty command is what `tui_command` returns when it found no
    /// terminal at all. Handing that to `sh -c` runs a shell that does nothing
    /// and reports success, which is a click that silently did nothing.
    #[test]
    fn a_command_that_resolved_to_nothing_is_not_spawned() {
        assert!(!spawn_shell(""));
        assert!(!spawn_shell("   "));
        assert!(!spawn_shell_with_config(
            "  ",
            Path::new("/tmp/tokengauge.toml")
        ));
        #[cfg(unix)]
        assert!(spawn_shell("exit 0"), "a real command still spawns");
    }
}
