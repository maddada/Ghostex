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
//! shows it. Nothing is shown when it cannot start, fails, is still running at its time limit or
//! prints nothing.
//!
//! CDXC:AgentHooks 2026-12-05 WHY:
//! The review of PR #1108: the command ran before the status was stored, on every refresh, with
//! nothing stopping two runs for one chat from overlapping, so a slow command held up the chat's
//! own status and an older result could replace a newer one. Now the helper stores Claude's status
//! first (keeping the last line the command printed), then runs the command at most once per
//! [`STATUS_COMMAND_INTERVAL`] per Claude session and never while another run for it is going (a
//! lock file per session, which the system frees if the helper dies), and stores the new line only
//! when no newer run's line is stored yet, under a second lock every write of that session's file
//! takes. On Windows the command runs in a job that ends with the helper, so a helper Claude Code
//! cancels takes the command down with it.
//! SEE-ALSO: server/src/session_chat_options/selection_sources.rs (`statusCommand`),
//! packages/gx-chat-core/src/menus/context/rows.rs (the `statusCommand` row),
//! packages/settings-catalog/src/help/mod.rs (who may turn it on).

use std::fs;
use std::io::{Read as _, Seek as _, Write as _};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde_json::{Map, Value};

use crate::platform::process::{Keep, RunLimits};

/// The key the command's line is stored under in the saved payload.
pub(crate) const STATUS_COMMAND_PAYLOAD_KEY: &str = "ghostex_status_command";
/// When the run that printed the stored line began (milliseconds since 1970), so an older run's
/// line never replaces a newer one's.
const STATUS_COMMAND_AT_KEY: &str = "ghostex_status_command_at";

const STATUS_COMMAND_SETTING: &str =
    ghostex_settings_catalog::help::CHAT_STATUS_LINE_COMMAND_SETTING;
const STATUS_COMMAND_RUN_SETTING: &str =
    ghostex_settings_catalog::help::CHAT_STATUS_LINE_COMMAND_RUN_SETTING;
const CHAT_STATUS_LINE_SETTING: &str = "chatStatusLineEnabled";
const STATUS_COMMAND_TIME_LIMIT: Duration = Duration::from_millis(1500);
/// How often one Claude session runs the command at most. Claude refreshes its status line after
/// every message, and an account or a badge changes far less often.
const STATUS_COMMAND_INTERVAL: Duration = Duration::from_secs(5);
const STATUS_COMMAND_MAX_CHARS: usize = 120;
/// How much of what the command prints is read; only the first line is used.
const STATUS_COMMAND_STDOUT_LIMIT: usize = 16 * 1024;

/// The command Settings > Agents > Claude Code > Chat > Status line command holds, `None` while it
/// is empty, its switch is off or the Chat Status Line extension is off. Unit tests read no
/// settings file, so they never run a developer's own command.
pub(crate) fn configured_status_command() -> Option<String> {
    if cfg!(test) {
        return None;
    }
    let settings =
        crate::shared_settings_file::read_shared_settings(&crate::paths::get_gxserver_paths(None))?;
    let on = |key: &str| settings.get(key) == Some(&Value::Bool(true));
    // Both off by default; only the user turns the command's switch on (help/mod.rs).
    if !on(CHAT_STATUS_LINE_SETTING) || !on(STATUS_COMMAND_RUN_SETTING) {
        return None;
    }
    let command = settings.get(STATUS_COMMAND_SETTING)?.as_str()?.trim();
    (!command.is_empty()).then(|| command.to_string())
}

/// Drops the keys this file owns from a payload Claude sent, so a status JSON that carries them
/// never shows as the command's line.
pub(crate) fn clear_reserved_keys(payload: &mut Map<String, Value>) {
    payload.remove(STATUS_COMMAND_PAYLOAD_KEY);
    payload.remove(STATUS_COMMAND_AT_KEY);
}

/// Copies the last stored line (and when its run began) into a new payload, so storing Claude's
/// status never blanks the row between two runs of the command.
pub(crate) fn keep_stored_line(previous: &Map<String, Value>, payload: &mut Map<String, Value>) {
    for key in [STATUS_COMMAND_PAYLOAD_KEY, STATUS_COMMAND_AT_KEY] {
        if let Some(value) = previous.get(key) {
            payload.insert(key.to_string(), value.clone());
        }
    }
}

/// Holds the session's write lock (`<session>.write.lock`) while its payload file is read and
/// replaced; every writer of the file takes it, so a store never overwrites one that happened
/// between its read and its rename. `None` when the lock file cannot be opened: the write goes ahead
/// without it, as before this lock existed.
pub(crate) fn lock_payload_writes(payload_path: &Path) -> Option<fs::File> {
    let file = open_lock_file(&sibling(payload_path, "write.lock"))?;
    file.lock().ok()?;
    Some(file)
}

/// A command run due for this session, started after Claude's status is stored.
pub(crate) struct PendingStatusCommand {
    payload_path: PathBuf,
    command: String,
    input: String,
}

impl PendingStatusCommand {
    pub(crate) fn new(payload_path: PathBuf, command: String, input: &str) -> Self {
        Self {
            payload_path,
            command,
            input: input.to_string(),
        }
    }

    /// Runs the command unless another run for this session is going or one began less than
    /// [`STATUS_COMMAND_INTERVAL`] ago, then stores its line in the session's payload unless a run
    /// that began later stored one first.
    pub(crate) fn run(self) {
        let Some(mut run_lock) = open_lock_file(&sibling(&self.payload_path, "command.lock"))
        else {
            return;
        };
        // Another helper is running it for this session: that run's line is the one to show.
        if run_lock.try_lock().is_err() {
            return;
        }
        let started = now_millis();
        let mut last = String::new();
        let _ = run_lock.read_to_string(&mut last);
        if last.trim().parse::<u64>().is_ok_and(|last| {
            started.saturating_sub(last) < STATUS_COMMAND_INTERVAL.as_millis() as u64
        }) {
            return;
        }
        let stamped = run_lock.set_len(0).is_ok()
            && run_lock.rewind().is_ok()
            && run_lock.write_all(started.to_string().as_bytes()).is_ok();
        if !stamped {
            return;
        }
        let line = run_status_command(&self.command, &self.input);
        publish_line(&self.payload_path, line, started);
        // `run_lock` closes here, which frees it.
    }
}

/// Stores `line` (or no line) as the run begun at `started` printed it, when the payload file
/// still exists and holds no line from a run that began later.
fn publish_line(payload_path: &Path, line: Option<String>, started: u64) {
    let _write_lock = lock_payload_writes(payload_path);
    let Some(stored) = super::statusline::read_statusline_payload_file(payload_path) else {
        return;
    };
    let stored_at = stored
        .payload
        .get(STATUS_COMMAND_AT_KEY)
        .and_then(Value::as_u64)
        .unwrap_or(0);
    if stored_at >= started {
        return;
    }
    let mut payload = stored.payload;
    match line {
        Some(line) => payload.insert(STATUS_COMMAND_PAYLOAD_KEY.to_string(), Value::String(line)),
        None => payload.remove(STATUS_COMMAND_PAYLOAD_KEY),
    };
    payload.insert(STATUS_COMMAND_AT_KEY.to_string(), Value::from(started));
    // Dated just after the stored status, not now: the line is not a newer status, so a late
    // status helper (`store_and_render_statusline`) still stores the one it read. The time still
    // changes, so the chat's change watch fires.
    let dated = fs::metadata(payload_path)
        .and_then(|meta| meta.modified())
        .ok()
        .map(|modified| modified + Duration::from_millis(1));
    let _ = super::statusline::store_statusline_payload(payload_path, &payload, dated);
}

/// The first line `command` prints with `input` on stdin, or `None` when it cannot start, exits
/// non-zero, runs past the time limit or prints nothing. It is ended with every process it started
/// at the time limit, and on Windows also when this helper ends first.
fn run_status_command(command: &str, input: &str) -> Option<String> {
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
    let output = crate::platform::process::run_bounded_ending_with_this_process(
        process,
        RunLimits {
            timeout: STATUS_COMMAND_TIME_LIMIT,
            stdin: Some(input.as_bytes().to_vec()),
            stdout: Keep::Head(STATUS_COMMAND_STDOUT_LIMIT),
            stderr: Keep::Head(0),
        },
    )
    .ok()?;
    if !output.status.success() {
        return None;
    }
    first_display_line(&String::from_utf8_lossy(&output.stdout))
}

fn sibling(payload_path: &Path, extension: &str) -> PathBuf {
    payload_path.with_extension(extension)
}

fn open_lock_file(path: &Path) -> Option<fs::File> {
    fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(path)
        .ok()
}

fn now_millis() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_millis() as u64)
}

/// The first non-empty line without terminal escapes or control characters, at most
/// [`STATUS_COMMAND_MAX_CHARS`] characters. Escapes are removed from the whole output first, so
/// one that holds a line break (an OSC title) never splits into two lines. gxserver applies it
/// again to the stored value before the chat gets it.
pub(crate) fn first_display_line(output: &str) -> Option<String> {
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
