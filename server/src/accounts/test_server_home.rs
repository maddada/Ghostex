use super::model::Provider;
use crate::paths::GxserverPaths;
use serde_json::Value;
use std::path::{Path, PathBuf};

/// Why a saved session can't start or resume here: a test server's provider-folder refusal
/// ([`test_server_home_refusal`]) first, then the hub's Google login refusal
/// (`hub::session_hub_refusal`). Every resume, wake, fork and native switch asks this one.
pub(crate) fn session_start_refusal(paths: &GxserverPaths, session: &Value) -> Option<String> {
    test_server_home_refusal(session).or_else(|| super::hub::session_hub_refusal(paths, session))
}

/*
CDXC:Build 2026-11-29 WHY:
A test server's own HOME keeps its agents off the user's real logins only while nothing names a real folder. A test server started on a copy of the real database (the 08:41 incident on 2026-11-29) resumed saved Claude and Codex sessions with the `CLAUDE_CONFIG_DIR` or `CODEX_HOME` their records carry (a detected conversation's `externalAgentHome`, the folder their transcript lives under, or the one their command sets), all inside the real home, so its agents ran on the user's real logins anyway. A gxserver started as a test server (`GHOSTEX_OWNER_KEYS_STORE=file` with its own absolute `GHOSTEX_HOME`, `ghostex_owner_keys::opted_in_to_file_store`) now refuses to resume a session whose provider folder is outside its HOME. A real install's gxserver has no GHOSTEX_HOME and is never refused.
*/
/// Why this test server won't resume `session`: its provider folder is outside the server's own
/// HOME. `None` for a real install, for an agent other than Claude or Codex, and for a session on
/// the CLI's default folder (which follows HOME).
pub(crate) fn test_server_home_refusal(session: &Value) -> Option<String> {
    if !ghostex_owner_keys::opted_in_to_file_store() {
        return None;
    }
    home_refusal(session, &ghostex_paths::user_home_dir())
}

/*
CDXC:ChatImport 2026-12-17 WHY:
A test copy (the 13.6.0 Windows smoke) offered the user's real Codex chats to import. Its launcher moved HOME, USERPROFILE, CODEX_HOME and GHOSTEX_HOME, but the scan also reads folders found through other variables: Codex Swap's accounts and the Claude desktop app under `%LOCALAPPDATA%` and `%APPDATA%`, which stayed real (on macOS and Linux, an inherited `XDG_DATA_HOME`, `XDG_CONFIG_HOME` or `T3CODE_HOME` does the same). So a test copy checks every folder it is about to read against its own homes instead of trusting each launcher to move every variable. A test server given the real HOME on purpose (`cargo xtask test-server start --real-home`) still reads the real chats.
*/
/// Whether a scan for outside chats must skip `folder`: this gxserver is a test copy, and the
/// folder is in neither its HOME nor its `GHOSTEX_HOME`. Always false for a real install.
pub(crate) fn outside_test_copy(folder: &Path) -> bool {
    if !ghostex_owner_keys::opted_in_to_file_store() {
        return false;
    }
    let folder = resolved(folder);
    let own_homes = [
        Some(ghostex_paths::user_home_dir()),
        std::env::var_os("GHOSTEX_HOME").map(PathBuf::from),
    ];
    !own_homes
        .into_iter()
        .flatten()
        .any(|home| folder.starts_with(resolved(&home)))
}

fn home_refusal(session: &Value, home: &Path) -> Option<String> {
    let provider = match session.get("agentId").and_then(Value::as_str)? {
        "claude" => Provider::Claude,
        "codex" => Provider::Codex,
        "grok" => Provider::Grok,
        _ => return None,
    };
    let folder = super::session_identity::session_home(session, provider)?;
    if resolved(&folder).starts_with(resolved(home)) {
        return None;
    }
    let variable = match provider {
        Provider::Claude => "CLAUDE_CONFIG_DIR",
        Provider::Codex => "CODEX_HOME",
        Provider::Grok => "GROK_HOME",
    };
    Some(format!(
        "This test server only runs agents inside its own home folder ({}), and this one uses {variable}={}. Start a new agent here instead.",
        home.display(),
        folder.display()
    ))
}

/// The folder with symlinks and `..` resolved when it exists, else as written.
fn resolved(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}
