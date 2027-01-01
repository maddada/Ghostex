//! Keeps the agent of one chat from writing into another chat of the same `agy`.

use super::CHATS_ENV;

/// Another chat's conversation `payload` is about to write to with agy's own `send_message`: the
/// reason it is refused with. `payload` is a `PreToolUse` hook's.
///
/// CDXC:AgentProviders 2027-01-01 WHY: inside one `agy` such a message starts a turn in the other chat, which the user sees with no sender; with an `agy` each it went nowhere. Ghostex's own tools write to another chat under the sender's name. agy lets a call through when a hook fails, so this keeps chats apart but is no fence; the fence is that only chats with the same permissions share (`mod.rs`).
pub(crate) fn message_to_another_chat(payload: &serde_json::Value) -> Option<&'static str> {
    let chats = std::env::var_os(CHATS_ENV).filter(|folder| !folder.is_empty())?;
    writes_to_another_chat(payload, std::path::Path::new(&chats))
        .then_some("That conversation is another Ghostex chat. Write to it with Ghostex's own tools (agents_send), or to your own subagents only.")
}

fn writes_to_another_chat(payload: &serde_json::Value, chats: &std::path::Path) -> bool {
    let call = &payload["toolCall"];
    let to = call["args"]["Recipient"].as_str().unwrap_or_default();
    call["name"] == "send_message"
        && payload["rootConversationId"] != to
        && !to.is_empty()
        && to.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
        && chats.join(to).is_file()
}

#[cfg(test)]
mod tests {
    use serde_json::json;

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
            super::writes_to_another_chat(&payload, &chats)
        };
        assert!(sends("chat-a", "chat-a", "chat-b", "send_message"));
        assert!(sends("helper", "chat-a", "chat-b", "send_message"));
        // To its own subagent, and from that one back.
        assert!(!sends("chat-a", "chat-a", "helper", "send_message"));
        assert!(!sends("helper", "chat-a", "chat-a", "send_message"));
        assert!(!sends("chat-a", "chat-a", "../chat-b", "send_message"));
        assert!(!sends("chat-a", "chat-a", "chat-b", "read_file"));
        std::fs::remove_dir_all(&chats).unwrap();
    }
}
