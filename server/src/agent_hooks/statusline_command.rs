//! Settings > Agents > Claude Code > Chat > Status line command: one line of the user's own for
//! the Chat Status Line.
//!
//! CDXC:AgentHooks 2026-12-03 WHY:
//! GitHub #1047: the terminal shows whatever the user's own Claude Code `statusLine` prints
//! (account, badges), and chat view had no way to show any of it. The status line helper is the
//! one place that runs inside the agent's own process tree, so the command runs here: it gets the
//! session's environment (`CLAUDE_CONFIG_DIR`, a profile switcher's variables), which gxserver's
//! daemon never sees, and Claude's payload on stdin, as a `statusLine` command does. Its first
//! line is stored with the payload (`ghostex_status_command`), and the chat's Status command row
//! shows it. The helper runs before the user's own status line draws, so the command gets a
//! short time limit, after which it is ended with every process it started; nothing is stored
//! when it cannot start, times out or prints nothing.
//! SEE-ALSO: server/src/session_chat_options/selection_sources.rs (`statusCommand`),
//! packages/gx-chat-core/src/menus/context/rows.rs (the `statusCommand` row).

use std::time::Duration;

use crate::platform::process::{run_bounded, Keep, RunLimits};

/// The key the command's line is stored under in the saved payload.
pub(crate) const STATUS_COMMAND_PAYLOAD_KEY: &str = "ghostex_status_command";

const STATUS_COMMAND_SETTING: &str = "chatStatusLineCommand";
const CHAT_STATUS_LINE_SETTING: &str = "chatStatusLineEnabled";
const STATUS_COMMAND_TIME_LIMIT: Duration = Duration::from_millis(1500);
const STATUS_COMMAND_MAX_CHARS: usize = 120;

/// The command Settings > Agents > Claude Code > Chat > Status line command holds, `None` while it
/// is empty or the Chat Status Line extension is off. Unit tests read no settings file, so they
/// never run a developer's own command.
pub(crate) fn configured_status_command() -> Option<String> {
    if cfg!(test) {
        return None;
    }
    let settings =
        crate::shared_settings_file::read_shared_settings(&crate::paths::get_gxserver_paths(None))?;
    // Off by default; while the Chat Status Line is off its Settings row is hidden too.
    if settings.get(CHAT_STATUS_LINE_SETTING) != Some(&serde_json::Value::Bool(true)) {
        return None;
    }
    let command = settings.get(STATUS_COMMAND_SETTING)?.as_str()?.trim();
    (!command.is_empty()).then(|| command.to_string())
}

/// The first line `command` prints with `input` on stdin, or `None` when it cannot start, exits
/// non-zero, runs past the time limit or prints nothing. `run_bounded` ends it with every process
/// it started.
pub(crate) fn run_status_command(command: &str, input: &str) -> Option<String> {
    #[cfg(windows)]
    let process = {
        let mut process = super::statusline_launch_windows::wrapped_command(command);
        crate::platform::process::NoConsoleWindow::no_console_window(&mut process);
        process
    };
    #[cfg(not(windows))]
    let process = {
        let shell = crate::platform::shell::command_shell();
        let mut process = crate::platform::process::background_command(&shell.executable);
        process.args(shell.script_args(command));
        process
    };
    let output = run_bounded(
        process,
        RunLimits {
            timeout: STATUS_COMMAND_TIME_LIMIT,
            stdin: Some(input.as_bytes().to_vec()),
            stdout: Keep::Head(16 * 1024),
            stderr: Keep::Head(0),
        },
    )
    .ok()?;
    if !output.status.success() {
        return None;
    }
    first_display_line(&String::from_utf8_lossy(&output.stdout))
}

/// The first non-empty line without terminal escapes or control characters, at most
/// [`STATUS_COMMAND_MAX_CHARS`] characters. Escapes are removed from the whole output first, so
/// one that holds a line break (an OSC title) never splits into two lines.
fn first_display_line(output: &str) -> Option<String> {
    strip_escapes(output)
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .map(|line| line.chars().take(STATUS_COMMAND_MAX_CHARS).collect())
}

fn strip_escapes(output: &str) -> String {
    let mut text = String::with_capacity(output.len());
    let mut chars = output.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\u{1b}' => match chars.next() {
                // CSI: parameters up to a final byte in @..~.
                Some('[') => {
                    for c in chars.by_ref() {
                        if ('@'..='~').contains(&c) {
                            break;
                        }
                    }
                }
                // OSC ends at BEL or ESC \; DCS, SOS, PM and APC only at ESC \.
                Some(kind @ (']' | 'P' | 'X' | '^' | '_')) => {
                    while let Some(c) = chars.next() {
                        if c == '\u{7}' && kind == ']' {
                            break;
                        }
                        if c == '\u{1b}' && chars.peek() == Some(&'\\') {
                            chars.next();
                            break;
                        }
                    }
                }
                // `ESC ( B` and the like: intermediate bytes, then one final byte.
                Some(' '..='/') => {
                    for c in chars.by_ref() {
                        if !(' '..='/').contains(&c) {
                            break;
                        }
                    }
                }
                _ => {}
            },
            '\n' => text.push('\n'),
            '\t' => text.push(' '),
            c if !c.is_control() => text.push(c),
            _ => {}
        }
    }
    text
}
