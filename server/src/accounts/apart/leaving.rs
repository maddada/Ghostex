//! A chat whose account keeps its chats apart stays with its agent and on its computer: with
//! another agent, or on another computer, it would go on under another account.
//!
//! Asked before anything stops, by every way there: Change agent (joined_chat/switch.rs), a chat
//! or a coordinator that moves to another computer (joined_chat/computer.rs,
//! coordinator_move/leaving.rs) and Switch to Claude on a limit card
//! (session_chat_send/answer_http.rs). One account for another is `Moves`' to refuse.

use rusqlite::Connection;
use serde_json::Value;

use super::super::{model::SavedAccount, store};
use super::{refused, Moves};
use crate::domain::DomainStateError;

/// Refuses to let `session` go where its account isn't, unless nothing was said in it yet.
pub(crate) fn refuse(db: &Connection, session: &Value) -> Result<(), DomainStateError> {
    let registry = store::read(db)?;
    let moves = Moves::of(db, &registry, session)?;
    if moves.ids.is_empty() {
        return Ok(());
    }
    // The account whose own history alone has the conversation counts too, as in `Moves::refusal`.
    let owner = moves.owner.as_deref().filter(|id| moves.ids.contains(*id));
    let Some(id) = owner.or_else(|| moves.holder()) else {
        return Ok(());
    };
    if super::has_no_conversation(db, &registry, session)? {
        return Ok(());
    }
    let account = registry.accounts.iter().find(|account| account.id == id);
    let name = account.map_or("This account".to_string(), SavedAccount::display_name);
    Err(refused(format!(
        "{name} keeps its chats apart, so this chat stays with its agent and on this computer. Start a new chat to go on elsewhere."
    )))
}
