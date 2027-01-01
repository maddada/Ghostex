//! The card of a chat whose account was removed, and the row that waits behind it, in Broadcast mode.
//!
//! CDXC:ScreenshotMode 2026-12-31 WHY: gxserver words both with the account's name. The accounts panel says "Removed account" in Broadcast mode (`AccountsState::unnamed`), but the masked names a host registers never include an account that is gone, and the phone registers none, so the name stayed readable here.
//! SEE-ALSO: server/src/accounts/removed_account.rs (`notice_copy`), server/src/session_chat_queue_runtime/wait_reason.rs (`naming`).

use serde_json::{json, Map, Value};

const BELONGS_TO_AN_ACCOUNT: &str =
    "This conversation belongs to an account that keeps its chats apart.";

/// Takes the accounts' names out of the card.
pub fn unname(notice: &mut Map<String, Value>) {
    if notice.get("kind").and_then(Value::as_str) != Some("loginExpired") {
        return;
    }
    let text = |key: &str| notice.get(key).and_then(Value::as_str).unwrap_or_default();
    let names_removed = text("title").ends_with(" was removed");
    let names_owner = text("detail").starts_with("This conversation belongs to ")
        && text("detail").ends_with(", which keeps its chats apart. Switch to it to go on.");
    if names_removed {
        notice.insert("title".into(), json!("Account removed"));
    }
    if names_owner {
        notice.insert("detail".into(), json!(BELONGS_TO_AN_ACCOUNT));
    }
}

/// The waiting row's sentence without the account's name, or `None` when it names none.
pub fn unnamed_wait_reason(reason: &str) -> Option<&'static str> {
    (reason.starts_with("Switch to ") && reason.ends_with(" to send this."))
        .then_some(BELONGS_TO_AN_ACCOUNT)
}

/// A drawn sentence that names the account a conversation belongs to, without the name: the waiting
/// row's, or one that holds the card's words (a start gxserver refused). `None` when it names none.
pub fn unnamed_sentence(text: &str) -> Option<String> {
    const BEFORE: &str = "This conversation belongs to ";
    const AFTER: &str = ", which keeps its chats apart. Switch to it to go on";
    if let Some(words) = unnamed_wait_reason(text.trim()) {
        return Some(words.to_string());
    }
    let start = text.find(BEFORE)?;
    let end = start + text[start..].find(AFTER)?;
    let rest = text[end + AFTER.len()..].trim_start_matches('.');
    Some(format!("{}{BELONGS_TO_AN_ACCOUNT}{rest}", &text[..start]))
}
