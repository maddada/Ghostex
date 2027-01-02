//! Starts the shared `agy` inside the sharing program.

use serde_json::Value;

use super::identity::login_of_this_program;
use super::router::AgyRouter;
use super::shells::Shells;
use crate::acp::child_lifetime::force_kill_child;
use crate::acp::codex_share::connect::{NotShared, ShareFiles};
use crate::acp::codex_share::serve::{initialize, same_login, start_agent, Agent};

/// The first `agy` that may be shared.
///
/// CDXC:AgentProviders 2027-01-01 WHY: what sharing relies on was checked with 1.6.7: folder, model, mode and tool servers per conversation, `sessionId` on every message about one, `session/close` that stops its turn and its commands, and the conversation's id in the environment of each command and hook.
const FIRST_SHARED_VERSION: [u64; 3] = [1, 6, 7];

pub(super) fn start(order: &Value, files: &ShareFiles) -> Result<(Agent, AgyRouter), NotShared> {
    let path = std::env::var("PATH").unwrap_or_default();
    let key = files
        .socket
        .file_stem()
        .map(|key| key.to_string_lossy().into_owned())
        .unwrap_or_default();
    let shells = Shells::prepare(&key, &path).map_err(NotShared::because)?;
    let (mut agy, mut stdin) = start_agent(order, files, &login_of_this_program, |command| {
        command
            .env("PATH", shells.path(&path))
            .env(super::CHATS_ENV, &shells.chats);
    })?;
    let params = crate::acp::host::acp_initialize_params("antigravity");
    let begun = initialize(&mut stdin, &agy.lines, &params)
        .map_err(NotShared::because)
        .and_then(|begun| same_login(order, &login_of_this_program).map(|()| begun))
        .and_then(|begun| {
            fit_to_share(&begun).map(|()| begun).map_err(|unfit| {
                // The key names this very agy, so the next chat need not try again.
                let _ = std::fs::write(&files.unfit, &unfit);
                NotShared::because(unfit)
            })
        });
    match begun {
        Ok(begun) => {
            let pid = agy.child.id();
            let router = AgyRouter::new(Box::new(stdin), begun, shells, move |mark| {
                super::tool_servers::end(pid, mark);
            });
            Ok((agy, router))
        }
        Err(error) => {
            force_kill_child(&mut agy.child);
            let _ = std::fs::remove_file(&files.record);
            Err(error)
        }
    }
}

/// `agentInfo.version`, and what each chat needs to come and go.
fn fit_to_share(begun: &Value) -> Result<(), String> {
    let version: Vec<u64> = begun["agentInfo"]["version"]
        .as_str()
        .unwrap_or_default()
        .split('.')
        .map_while(|part| part.parse().ok())
        .collect();
    let can = |what: &str| {
        let has = &begun["agentCapabilities"]["sessionCapabilities"][what];
        !has.is_null() && *has != false
    };
    if version.as_slice() < FIRST_SHARED_VERSION.as_slice() || !can("close") || !can("resume") {
        return Err("this Antigravity is too old to share".to_string());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::fit_to_share;
    use serde_json::json;

    #[test]
    fn an_antigravity_that_cannot_close_one_chat_is_not_shared() {
        let begun = |version: &str, capabilities: serde_json::Value| {
            fit_to_share(&json!({
                "agentInfo": { "name": "agy", "version": version },
                "agentCapabilities": { "sessionCapabilities": capabilities },
            }))
            .is_ok()
        };
        let both = json!({ "close": {}, "resume": {} });
        assert!(begun("1.6.7", both.clone()) && begun("1.10.0", both.clone()));
        assert!(!begun("1.6.6", both.clone()) && !begun("", both));
        assert!(!begun("1.6.7", json!({ "resume": {} })));
    }
}
