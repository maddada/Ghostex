//! Side chat: a message sent with the Side Chat pill (`/btw ` at its start) starts a side chat, a
//! fork of this session that answers it beside the main conversation (server/src/side_chats/,
//! extras/side_chats.rs), instead of reaching the agent CLI as its own `/btw`.
//!
//! CDXC:SessionChat 2026-09-30 DECISION:
//! User: a "Side chat" button in the chat composer's More actions puts a "Side Chat" pill in the chat box, and the user can delete the pill. The pill is the `/btw ` prefix itself, drawn as a reference pill, so drafts and other devices need nothing new. Sending a side chat switches Side chat off: the pill leaves with the message (supersedes the 2026-09-27 choice to keep it after a send).
//!
//! CDXC:SideChats 2026-11-02 DECISION:
//! User: replace the agent CLI's `/btw` everywhere with side chats. What is sent with the Side Chat pill, or typed as `/btw <question>`, forks the session into a side chat that starts with that question and opens beside the chat; it never reaches the main agent. Supersedes Side chat sending `/btw` to Claude (its answer card above the chat box) and switching Codex chats to the terminal (2026-09-30). Offered for every agent Ghostex can fork, and not in a side chat itself.
//! SEE-ALSO: apps/desktop/src/app/native_chat/actions.rs, apps/mobile/app/src/chat/native/composer/menus.ts, server/src/side_chats/mod.rs.

use crate::menus::option_menus::DraftAgent;
use crate::state::ChatState;

/// What Side chat puts at the start of the chat box.
pub const SIDE_CHAT_PREFIX: &str = "/btw ";

/// The other way to type it: `/side <question>` starts a side chat exactly like `/btw <question>`.
pub const SIDE_CHAT_ALIAS_PREFIX: &str = "/side ";

/// CDXC:SideChats 2026-12-09 DECISION:
/// User: "let's please implement /side or /btw" for Native chats too. `/side ` is the same Side Chat pill as `/btw `: typed at the start of the chat box it shows the pill, sends as a side chat, and Side chat off takes it away. Picking either from the `/` list puts the `/btw ` pill in.
/// SEE-ALSO: composer/reference_pills.rs (the pill), composer/slash_catalogs.rs (the `/` entries), apps/mobile/app/src/chat/native/composer/menus.ts (the phone's check mark).
pub fn side_chat_prefix_len(text: &str) -> Option<usize> {
    [SIDE_CHAT_PREFIX, SIDE_CHAT_ALIAS_PREFIX]
        .into_iter()
        .find(|prefix| text.starts_with(prefix))
        .map(str::len)
}

/// Whether the chat box starts with the Side Chat pill (`/btw ` or `/side `).
pub fn has_side_chat_prefix(text: &str) -> bool {
    side_chat_prefix_len(text).is_some()
}

/// The pill's words in the chat box.
pub const SIDE_CHAT_LABEL: &str = "Side Chat";

/// The CLI behind this session: a custom agent reports its base CLI, the way the account panel
/// resolves it (menus/controls.rs).
pub(crate) fn agent_family(state: &ChatState) -> Option<String> {
    DraftAgent::list(state.session.available_agents.as_ref())
        .and_then(|agents| {
            agents
                .iter()
                .find(|row| {
                    Some(row.agent_id.as_str()) == state.session.session_agent_id.as_deref()
                })
                .and_then(|row| row.base_agent_id.clone())
        })
        .or_else(|| state.session.agent.clone())
}

/// Whether this chat can start a side chat: its agent is one gxserver can fork, and it is not a
/// side chat itself.
pub fn side_chat_available(state: &ChatState) -> bool {
    crate::composer::host_actions::session_supports_fork(state)
        && !crate::extras::side_chats::is_side_chat(state.session.side_chat_of.as_ref())
}

/// The question of a Side chat send: the text after the pill, when there is one.
pub fn side_chat_question(text: &str) -> Option<&str> {
    side_chat_prefix_len(text)
        .map(|len| text[len..].trim())
        .filter(|question| !question.is_empty())
}

/// Whether a send starts a side chat instead of reaching the agent.
pub fn starts_side_chat(state: &ChatState, text: &str) -> bool {
    side_chat_question(text).is_some() && side_chat_available(state)
}

/// The Side chat prefix, when Side chat is available.
pub fn side_chat_prefix(state: &ChatState) -> Option<String> {
    side_chat_available(state).then(|| SIDE_CHAT_PREFIX.to_string())
}

/// The chat box with Side chat switched on (prefix added) or off (prefix removed).
pub fn toggle_side_chat(text: &str) -> String {
    match side_chat_prefix_len(text) {
        Some(len) => text[len..].to_string(),
        None => format!("{SIDE_CHAT_PREFIX}{}", text.trim_start()),
    }
}

/// The tag gxserver wraps around a side chat's note to its agent, at the start of its first
/// message. The chat shows that message without the note.
pub const SIDE_CHAT_NOTE_OPEN: &str = "<ghostex-side-chat>";
pub const SIDE_CHAT_NOTE_CLOSE: &str = "</ghostex-side-chat>";

/// What a side chat's agent is told before the user's first question.
const SIDE_CHAT_NOTE: &str = "You are in a side chat beside the main session you were forked from. The main session may still be working in this same folder, and its last turn may be unfinished in what you can see. Answer the user's questions here; do not continue or redo the main session's task, and do not change files unless the user asks you to.";

/// What the main session is, for the side chat's note: a coordinator's side chat and a thread's
/// side chat each inherit a role they must not act in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SideChatParentRole {
    Plain,
    Coordinator,
    Thread,
}

/// CDXC:SideChats 2026-12-13 WHY:
/// A side chat copies its main session's conversation, so a coordinator's side chat read the coordinator's guide and acted as the coordinator: it planned worker threads until the user told it "we're in a side chat, just reply without spinning up worker threads". The role's hooks and environment never reach it (no coordinator record or `GHOSTEX_COORDINATOR_ROLE` for the fork), so the only fix is telling it, in its first message, that it is not the coordinator.
const SIDE_CHAT_OF_COORDINATOR_NOTE: &str = "The main session is a Ghostex coordinator, and you are not it: everything above about being a coordinator was for the main session. Answer the user yourself, here, using what you know from the conversation. Do not start, message or close threads, do not add, change or finish work items, do not ask the user through ask items, Inbox cards or questions, and do not publish Live pages or statuses for the coordinator (no `ghostex coordinator`, `ghostex needs-you` or `ghostex show` commands). If the user wants the coordinator to act, tell them to ask in the main chat or use Bring back.";

/// The same for a coordinator's thread: its brief tells it to report and finish its work item.
const SIDE_CHAT_OF_THREAD_NOTE: &str = "The main session is a thread a Ghostex coordinator started, and you are not it: its brief was for the main session. Answer the user yourself, here, using what you know from the conversation. Do not report to the coordinator, do not update, ask about or finish its work item (no `ghostex coordinator` or `ghostex needs-you` commands), and do not commit, merge or push its work.";

/// A side chat's first message: the note in its tag, then the user's question.
pub fn side_chat_first_message(question: &str) -> String {
    side_chat_first_message_for(question, SideChatParentRole::Plain)
}

/// A side chat's first message for a main session in `parent_role`: the note in its tag, with
/// the role's lines after it, then the user's question.
pub fn side_chat_first_message_for(question: &str, parent_role: SideChatParentRole) -> String {
    format!(
        "{SIDE_CHAT_NOTE_OPEN}{}{SIDE_CHAT_NOTE_CLOSE}\n\n{}",
        side_chat_note(parent_role),
        question.trim()
    )
}

/// The side chat's note for a main session in `parent_role`, without its tag. gxserver also hands
/// it back on SessionStart after a compaction or clear, which may drop the first message.
pub fn side_chat_note(parent_role: SideChatParentRole) -> String {
    match parent_role {
        SideChatParentRole::Plain => SIDE_CHAT_NOTE.to_string(),
        SideChatParentRole::Coordinator => {
            format!("{SIDE_CHAT_NOTE} {SIDE_CHAT_OF_COORDINATOR_NOTE}")
        }
        SideChatParentRole::Thread => format!("{SIDE_CHAT_NOTE} {SIDE_CHAT_OF_THREAD_NOTE}"),
    }
}

/// A message without a side chat's note: what the user wrote.
pub fn without_side_chat_note(text: &str) -> &str {
    let trimmed = text.trim_start();
    trimmed
        .strip_prefix(SIDE_CHAT_NOTE_OPEN)
        .and_then(|rest| rest.split_once(SIDE_CHAT_NOTE_CLOSE))
        .map(|(_, question)| question.trim_start())
        .unwrap_or(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_coordinators_side_chat_is_told_it_is_not_the_coordinator() {
        let message =
            side_chat_first_message_for(" what shipped? ", SideChatParentRole::Coordinator);
        assert!(message.contains("you are not it"));
        assert!(message.contains("Do not start, message or close threads"));
        assert_eq!(without_side_chat_note(&message), "what shipped?");
        let thread = side_chat_first_message_for("why?", SideChatParentRole::Thread);
        assert!(thread.contains("do not update, ask about or finish its work item"));
        assert_eq!(without_side_chat_note(&thread), "why?");
        let plain = side_chat_first_message("why?");
        assert!(!plain.contains("coordinator"));
        assert_eq!(without_side_chat_note(&plain), "why?");
    }
}
