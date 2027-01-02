//! Keeps the agent of one chat from writing into another chat of the same `agy`.

use std::path::Path;

use serde_json::Value;

use super::CHATS_ENV;

pub(in crate::acp) fn ready() -> bool {
    installed(
        &crate::paths::get_gxserver_paths(None),
        &crate::resume_lookup::home_dir(),
    )
}

pub(super) fn installed(paths: &crate::paths::GxserverPaths, home: &Path) -> bool {
    use crate::agent_hooks::{config, install, plugin_sources};
    let hooks = config::HookPaths::from_paths(paths);
    let Some(definition) = config::HOOK_DEFINITIONS
        .iter()
        .find(|it| it.agent_id == "antigravity")
    else {
        return false;
    };
    let Ok(script) = std::fs::read_to_string(&hooks.notify_hook_path) else {
        return false;
    };
    if !install::is_notify_hook_current(&hooks, &script) || !script.contains("--check-agy-chat") {
        return false;
    }
    let command = plugin_sources::command_for_agent(definition, &hooks.notify_hook_path);
    let Some(config) = std::fs::read(home.join(".gemini/config/hooks.json"))
        .ok()
        .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
    else {
        return false;
    };
    let hook = &config["ghostex"];
    hook["enabled"] != false
        && hook["PreToolUse"].as_array().is_some_and(|entries| {
            entries.iter().any(|item| {
                item["matcher"] == "*"
                    && item["hooks"].as_array().is_some_and(|hooks| {
                        hooks.iter().any(|it| {
                            it["type"] == "command"
                                && it["command"] == command
                                && it["timeout"].as_u64().is_some_and(|secs| secs >= 10)
                                && it["enabled"] != false
                        })
                    })
            })
        })
}

pub(crate) fn checked_root(input: &str) -> Option<String> {
    let chats = std::env::var_os(CHATS_ENV).filter(|folder| !folder.is_empty())?;
    let payload = serde_json::from_str::<Value>(input).ok()?;
    check(&payload, Path::new(&chats)).map(str::to_owned)
}

fn chat_id(id: &Value) -> Option<&str> {
    id.as_str()
        .filter(|s| !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '-'))
}

fn check<'a>(payload: &'a Value, chats: &Path) -> Option<&'a str> {
    let root = chat_id(&payload["rootConversationId"])?;
    let from = chat_id(&payload["conversationId"])?;
    if !chats.join(root).is_file() {
        return None;
    }
    let parent = |id: &str| chats.join(format!("{id}.parent"));
    if from != root {
        if chats.join(from).exists() {
            return None;
        }
        let file = parent(from);
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&file)
        {
            Ok(mut out) => {
                use std::io::Write;
                out.write_all(root.as_bytes()).ok()?;
            }
            Err(_) if std::fs::read_to_string(file).ok().as_deref() == Some(root) => {}
            Err(_) => return None,
        }
    }
    if let Some(call) = payload.get("toolCall") {
        let name = call["name"].as_str()?;
        if name.trim().eq_ignore_ascii_case("send_message") {
            let to = chat_id(&call["args"]["Recipient"])?;
            if to != root
                && (chats.join(to).exists()
                    || std::fs::read_to_string(parent(to)).ok()?.as_str() != root)
            {
                return None;
            }
        }
    }
    Some(root)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    #[cfg(unix)]
    #[test]
    fn shared_hook_requires_a_clear_answer() {
        use crate::agent_hooks::plugin_sources::build_notify_hook_script;
        use std::process::Command;

        let dir = std::env::temp_dir().join(format!("ghostex-agy-hook-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("one"), "export GHOSTEX_AGENT=antigravity").unwrap();
        let payload = json!({"conversationId": "one", "rootConversationId": "one",
            "toolCall": {"name": "send_message", "args": {"Recipient": "two"}}});
        use std::os::unix::fs::PermissionsExt;
        let slow = dir.join("slow");
        std::fs::write(&slow, "#!/bin/sh\nexec sleep 20\n").unwrap();
        std::fs::set_permissions(&slow, std::fs::Permissions::from_mode(0o700)).unwrap();
        for helper in [
            "/bin/false",
            "/bin/true",
            "/bin/echo",
            slow.to_str().unwrap(),
        ] {
            let script = build_notify_hook_script(helper, &dir);
            let start = std::time::Instant::now();
            let got = Command::new("/bin/bash")
                .args(["-c", &script, "hook", &payload.to_string()])
                .env_clear()
                .env("GHOSTEX_AGENT", "antigravity")
                .env(super::CHATS_ENV, &dir)
                .output()
                .unwrap();
            assert!(start.elapsed().as_secs() < 10);
            assert!(got.status.success());
            let answer: serde_json::Value = serde_json::from_slice(&got.stdout).unwrap();
            assert_eq!(answer["decision"], "deny");
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_chat_cannot_message_another_one_but_its_own_subagents() {
        let chats = std::env::temp_dir().join(format!("ghostex-agy-chats-{}", std::process::id()));
        std::fs::create_dir_all(&chats).unwrap();
        for chat in ["chat-a", "chat-b"] {
            std::fs::write(chats.join(chat), "").unwrap();
        }
        let sends = |from: &str, root: &str, to: &str, tool: &str| {
            let payload = json!({
                "conversationId": from,
                "rootConversationId": root,
                "toolCall": { "name": tool, "args": { "Recipient": to, "Message": "x" } },
            });
            super::check(&payload, &chats).is_none()
        };
        assert!(sends("chat-a", "chat-a", "chat-b", "send_message"));
        assert!(sends("helper", "chat-a", "chat-b", "send_message"));
        assert!(!sends("other", "chat-b", "chat-b", "send_message"));
        for recipient in ["other", "missing", "", "../chat-b", "chat-b ", "💬"] {
            assert!(sends("chat-a", "chat-a", recipient, "send_message"));
        }
        assert!(sends("helper", "chat-b", "chat-b", "send_message"));
        assert!(sends("chat-b", "chat-a", "chat-a", "send_message"));
        assert!(sends("chat-a", "", "chat-a", "send_message"));
        let nested = json!({"conversationId": "helper", "toolCall": {"args": {"rootConversationId": "chat-b"}}});
        assert!(super::check(&nested, &chats).is_none());
        assert!(!sends("chat-a", "chat-a", "helper", "send_message"));
        assert!(!sends("helper", "chat-a", "chat-a", "send_message"));
        assert!(!sends("chat-a", "chat-a", "chat-b", "read_file"));
        std::fs::remove_dir_all(&chats).unwrap();
    }
}
