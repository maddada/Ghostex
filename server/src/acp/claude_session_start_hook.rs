//! Native Claude Code `SessionStart` hook (`acp-claude-session-start`).
//!
//! CDXC:StandingRole 2026-12-07 WHY (GitHub #1358):
//! In Native mode (the default), Claude Code runs via `ghostex acp-host` (`stream-json`),
//! `agent-hooks status` reports global hooks as not needed, and `~/.claude/settings.json` hooks
//! drop Native Claude via `is_headless_claude_entrypoint` so `acp-host` stays the sole activity
//! reporter. Without a `SessionStart` hook, Native Claude never received its standing role line
//! (`ghostex agents create claude --role ...` / `ghostex agents role set`), coordinator
//! post-clear/post-compaction role reminders, or multi-repo notes on startup, `/compact`, or
//! `/clear`.
//!
//! Probed against Claude Code `stream-json` (v2.1.337): SDK `initialize` `hookCallbackIds` miss
//! `SessionStart:startup` (firing only after `/clear`), whereas `--settings '{"hooks":{"SessionStart":[...]}}'`
//! merges with any hooks in `~/.claude/settings.json` and fires on `startup`, `/clear`, and
//! compaction, injecting `hookSpecificOutput.additionalContext` directly into the conversation.
//! This helper reads the `SessionStart` payload from stdin, asks gxserver's read-only
//! `/api/readSessionStartContext` (without mutating activity or session state owned by
//! `acp-host`), and returns the `hookSpecificOutput` JSON.

use std::{env, io::Read, path::Path, sync::mpsc, time::Duration};

use serde_json::{json, Value};

use crate::constants::{GXSERVER_PROTOCOL_HEADER, GXSERVER_PROTOCOL_VERSION};

pub const NATIVE_CLAUDE_SESSION_START_COMMAND: &str = "acp-claude-session-start";
pub const READ_SESSION_START_CONTEXT_ENDPOINT: &str = "/api/readSessionStartContext";

/// What a coordinator's compaction is told to keep: Claude Code adds a `PreCompact` hook's output
/// to its instructions for the summary, its automatic compactions and Quick Compact's prepared
/// ones included.
///
/// CDXC:Coordinators 2026-12-24 DECISION:
/// User (Q2585 "Yes, automatic"): "When it compacts, Ghostex tells it to keep your instructions in your words, with the reason." A coordinator's "Codex on one computer only, because Neon isn't signed in there" had lost its reason over four summaries and come out as "use Codex". Its rules and memory notes come back by themselves (coordinators/playbook/guide_reads.rs `rules_after_compaction`), so the summary leaves them out. Codex takes no instructions for a compaction.
/// CDXC:Coordinators 2026-12-27 DECISION:
/// User (Q1139 RT-3 "keep-and-fix-leaks"): keep forced post-compaction injection intact, and tell
/// `PreCompact` to drop decisions/quotes for already-finished, merged, or Memory-saved work (and
/// standing rules, which also come back via `rules_after_compaction`) so long-running summaries do
/// not snowball by ~700 tokens per compaction.
pub(crate) const COORDINATOR_COMPACT_INSTRUCTIONS: &str = "This chat is a Ghostex coordinator. Keep every active instruction and decision the user gave that still holds, in the user's own words, with its date and its reason; an exception stays an exception, with the reason it was made. Drop decisions and quotes for work that is already finished, merged, or saved in Memory, and when the user changed their mind, keep only the newest. Keep every safety or security limit that is not a memory note. Leave out the coordinator playbook, how to use Ghostex's commands, and memory notes (and on Coordinator v2, standing rules): Ghostex shows the current ones again right after this.";

/// Earlier wordings kept only so `without_compact_receipt` keeps stripping older transcripts cleanly.
const LEGACY_COORDINATOR_COMPACT_INSTRUCTIONS: &[&str] = &[
    "This chat is a Ghostex coordinator. Keep every active instruction and decision the user gave that still holds, in the user's own words, with its date and its reason; an exception stays an exception, with the reason it was made. Drop decisions and quotes for work that is already finished, merged, or saved in Memory, and when the user changed their mind, keep only the newest. Keep every safety or security limit that is not a memory note. Leave out the coordinator playbook, how to use Ghostex's commands, standing rules, and memory notes: Ghostex shows the current ones again right after this.",
    "This chat is a Ghostex coordinator. Keep every instruction and decision the user gave that still holds, in the user's own words, with its date and its reason; an exception stays an exception, with the reason it was made. When the user changed their mind, keep only the newest. Keep every safety or security limit that is not a memory note. Leave out the coordinator playbook, how to use Ghostex's commands, and the memory notes: Ghostex shows the current ones again right after this.",
];

/// `text` without the receipt Claude Code prints for that hook under `/compact`'s output, which
/// would show the instructions in the chat as a raw command row.
pub(crate) fn without_compact_receipt(text: &str) -> Option<String> {
    for needle in std::iter::once(&COORDINATOR_COMPACT_INSTRUCTIONS)
        .chain(LEGACY_COORDINATOR_COMPACT_INSTRUCTIONS.iter())
    {
        if let Some(end) = text.find(needle) {
            if let Some(start) = text[..end].rfind("PreCompact [") {
                let rest = &text[end + needle.len()..];
                return Some(format!("{}{rest}", &text[..start]));
            }
        }
    }
    None
}

const STDIN_READ_TIMEOUT: Duration = Duration::from_millis(1000);
const HTTP_TIMEOUT: Duration = Duration::from_secs(3);

/// Build the `"hooks"` object embedded into Ghostex's server-generated Native Claude `--settings`
/// JSON (`acp/spec.rs`). Always invokes Ghostex's own running executable with
/// [`NATIVE_CLAUDE_SESSION_START_COMMAND`]; never takes commands from caller input.
pub(crate) fn hook_settings_value() -> Option<Value> {
    let exe = env::current_exe().ok()?;
    // The CLI, not a chat's own small program: an older version, gone back to while the chat runs, has none.
    let exe = super::small_program::out_of_folder(&exe).map_or(exe, |bin| bin.join("ghostex"));
    let command = hook_command_for_executable(&exe);
    let timeout = if cfg!(windows) { 30 } else { 5 };
    let hook = json!([{
        "hooks": [{ "type": "command", "command": command, "timeout": timeout }]
    }]);
    Some(json!({ "SessionStart": hook, "PreCompact": hook }))
}

#[cfg(not(windows))]
fn hook_command_for_executable(executable: &Path) -> String {
    let quoted = executable.to_string_lossy().replace('\'', "'\\''");
    format!("'{quoted}' {NATIVE_CLAUDE_SESSION_START_COMMAND}")
}

#[cfg(windows)]
fn hook_command_for_executable(executable: &Path) -> String {
    let plain = ghostex_paths::chat_link::plain_windows_path(executable.to_path_buf());
    let short = crate::agent_hooks::windows::bare_command_path(&plain);
    format_windows_hook_command(&plain, short.as_deref())
}

/// Formats the Windows `SessionStart`/`PreCompact` hook command.
///
/// CDXC:AgentHooks 2026-12-28 WHY (GitHub #2800):
/// On Windows, `env::current_exe()` can carry the verbatim `\\?\` prefix (`\\?\C:\...`). Passing
/// that prefix raw to `GetShortPathNameW` returned `//?/...`, which failed the bare-path check
/// and fell back to `powershell.exe ... -Command "& '\\?\C:\...' acp-claude-session-start"`.
/// Claude Code runs hook commands through Git Bash when installed, whose double quotes collapse
/// `\\` to `\`, leaving PowerShell with `\?\C:\...` (command not recognised). Stripping `\\?\`
/// first lets the fast 8.3 short-path form succeed when available, and encoding the fallback via
/// `-EncodedCommand` (UTF-16LE base64) keeps backslashes, spaces, and quotes untouched in Git
/// Bash, cmd.exe, and PowerShell alike.
#[cfg(any(windows, test))]
fn format_windows_hook_command(executable: &Path, bare_short_path: Option<&str>) -> String {
    if let Some(short) = bare_short_path {
        return format!("{short} {NATIVE_CLAUDE_SESSION_START_COMMAND}");
    }
    let plain = ghostex_paths::chat_link::plain_windows_path(executable.to_path_buf());
    let quoted = crate::platform::shell::powershell_single_quote(&plain.to_string_lossy());
    let script = format!("& {quoted} {NATIVE_CLAUDE_SESSION_START_COMMAND}");
    let encoded = encode_powershell_utf16le_base64(&script);
    format!(
        "powershell.exe -NoLogo -NoProfile -NonInteractive -WindowStyle Hidden -EncodedCommand {encoded}"
    )
}

#[cfg(any(windows, test))]
fn encode_powershell_utf16le_base64(script: &str) -> String {
    use base64::Engine as _;
    let bytes: Vec<u8> = script.encode_utf16().flat_map(u16::to_le_bytes).collect();
    base64::engine::general_purpose::STANDARD.encode(bytes)
}

/// Entry point for `<ghostex|gxserver> acp-claude-session-start`.
/// Always prints valid Claude Code hook JSON (`{"continue":true}` or with
/// `hookSpecificOutput.additionalContext`) and exits 0 so a transient gxserver hiccup never blocks
/// Claude startup, `/compact`, or `/clear`.
pub fn run() -> anyhow::Result<()> {
    let payload = read_stdin_json();
    if payload
        .as_ref()
        .is_some_and(|payload| payload["hook_event_name"] == "PreCompact")
    {
        let coordinator = env::var(crate::coordinators::COORDINATOR_ROLE_ENV)
            .is_ok_and(|role| role == "coordinator");
        if coordinator {
            println!("{COORDINATOR_COMPACT_INSTRUCTIONS}");
        }
        return Ok(());
    }
    if let Some(context) = fetch_context(payload) {
        let output = json!({
            "continue": true,
            "hookSpecificOutput": {
                "hookEventName": "SessionStart",
                "additionalContext": context,
            },
        });
        println!("{output}");
    } else {
        println!("{{\"continue\":true}}");
    }
    Ok(())
}

fn fetch_context(payload: Option<Value>) -> Option<String> {
    if env::var("GHOSTEX_INTERNAL_PROMPT_GENERATION").as_deref() == Ok("1")
        || env::var("GHOSTEX_INTERNAL_TITLE_GENERATION").as_deref() == Ok("1")
    {
        return None;
    }

    let source = payload
        .as_ref()
        .and_then(|v| v.get("source"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("startup");

    // Resume and fork conversations already carry their prior context.
    if matches!(source, "resume" | "fork") {
        return None;
    }

    let (project_id, session_id) = session_key_from_env()?;
    let base_url = gxserver_base_url();
    let token = gxserver_bearer_token()?;

    if ghostex_paths::loopback_owner::check_url(&base_url).is_err() {
        return None;
    }

    let body = json!({
        "requestId": format!("acp-ss-{}", chrono::Utc::now().timestamp_millis()),
        "params": {
            "projectId": project_id,
            "sessionId": session_id,
            "agentName": "claude",
            "hookSource": source,
        }
    });

    let response = crate::http_agent::answering_agent()
        .post(format!("{base_url}{READ_SESSION_START_CONTEXT_ENDPOINT}"))
        .header("authorization", format!("Bearer {token}"))
        .header("content-type", "application/json")
        .header(
            GXSERVER_PROTOCOL_HEADER,
            GXSERVER_PROTOCOL_VERSION.to_string(),
        )
        .config()
        .timeout_global(Some(HTTP_TIMEOUT))
        .build()
        .send(body.to_string().as_str())
        .ok()?;

    if !response.status().is_success() {
        return None;
    }

    let mut text = String::new();
    response
        .into_body()
        .into_reader()
        .take(1024 * 1024)
        .read_to_string(&mut text)
        .ok()?;
    let parsed: Value = serde_json::from_str(&text).ok()?;
    parsed
        .pointer("/result/additionalContext")
        .or_else(|| parsed.get("additionalContext"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

fn read_stdin_json() -> Option<Value> {
    let (sender, receiver) = mpsc::sync_channel(1);
    std::thread::spawn(move || {
        let mut input = String::new();
        let result = std::io::stdin()
            .take(1024 * 1024)
            .read_to_string(&mut input)
            .map(|_| input);
        let _ = sender.send(result);
    });
    let text = receiver.recv_timeout(STDIN_READ_TIMEOUT).ok()?.ok()?;
    serde_json::from_str::<Value>(text.trim_start_matches('\u{feff}')).ok()
}

fn session_key_from_env() -> Option<(String, String)> {
    if let Ok(global_ref) = env::var("GHOSTEX_GLOBAL_SESSION_REF") {
        let (project_id, session_id) =
            crate::agent_hooks::probing::parse_global_session_ref(global_ref.trim());
        if let (Some(project_id), Some(session_id)) = (project_id, session_id) {
            return Some((project_id, session_id));
        }
    }
    if let Ok(native_id) = env::var("GHOSTEX_NATIVE_SESSION_ID") {
        if let Some((project_id, session_id)) = native_id.trim().split_once(':') {
            let (project_id, session_id) = (project_id.trim(), session_id.trim());
            if !project_id.is_empty() && !session_id.is_empty() {
                return Some((project_id.to_string(), session_id.to_string()));
            }
        }
    }
    None
}

fn gxserver_base_url() -> String {
    env::var("GHOSTEX_GXSERVER_BASE_URL")
        .ok()
        .map(|v| v.trim().trim_end_matches('/').to_string())
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| {
            format!(
                "http://{}:{}",
                crate::constants::GXSERVER_LOCAL_API_HOST,
                crate::ghostex_cli::rpc::local_gxserver_api_port()
            )
        })
}

fn gxserver_bearer_token() -> Option<String> {
    if let Some(token) = env::var(crate::security::SESSION_TOKEN_ENV)
        .ok()
        .map(|v| v.trim().to_string())
        .filter(|v| v.starts_with(crate::security::SESSION_TOKEN_PREFIX))
    {
        return Some(token);
    }
    let token_path = env::var("GHOSTEX_GXSERVER_AUTH_TOKEN_FILE")
        .ok()
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
        .map(std::path::PathBuf::from)
        .unwrap_or_else(crate::ghostex_cli::rpc::gxserver_auth_token_path);
    std::fs::read_to_string(token_path)
        .ok()
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::Engine as _;

    fn decode_encoded_command(command: &str) -> String {
        let encoded = command
            .strip_prefix(
                "powershell.exe -NoLogo -NoProfile -NonInteractive -WindowStyle Hidden -EncodedCommand ",
            )
            .expect("expected powershell -EncodedCommand prefix");
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(encoded)
            .expect("valid base64");
        assert_eq!(bytes.len() % 2, 0, "UTF-16LE byte length must be even");
        let units: Vec<u16> = bytes
            .chunks_exact(2)
            .map(|chunk| u16::from_le_bytes([chunk[0], chunk[1]]))
            .collect();
        String::from_utf16(&units).expect("valid UTF-16LE")
    }

    #[test]
    fn windows_hook_strips_verbatim_prefix_and_avoids_shell_backslash_escaping() {
        let verbatim = Path::new(
            r"\\?\C:\Users\Alice O'Neil\AppData\Local\Ghostex\current\resources\native\ghostex.exe",
        );
        let fallback = format_windows_hook_command(verbatim, None);
        assert!(!fallback.contains(r"\\?\"), "must strip verbatim prefix");
        assert!(!fallback.contains(r"\?\"), "must never emit mangled prefix");
        assert!(
            !fallback.contains('\\'),
            "encoded command must contain no raw backslashes"
        );
        assert!(
            !fallback.contains('"'),
            "encoded command must contain no raw double quotes"
        );
        let decoded = decode_encoded_command(&fallback);
        assert_eq!(
            decoded,
            r"& 'C:\Users\Alice O''Neil\AppData\Local\Ghostex\current\resources\native\ghostex.exe' acp-claude-session-start"
        );

        let unc = Path::new(r"\\?\UNC\fileserver\share\Ghostex\ghostex.exe");
        let unc_fallback = format_windows_hook_command(unc, None);
        assert_eq!(
            decode_encoded_command(&unc_fallback),
            r"& '\\fileserver\share\Ghostex\ghostex.exe' acp-claude-session-start"
        );

        let bare = format_windows_hook_command(verbatim, Some("C:/Users/ALICEO~1/ghostex.exe"));
        assert_eq!(
            bare,
            "C:/Users/ALICEO~1/ghostex.exe acp-claude-session-start"
        );
    }
}
