//! The words of a message sent from a card of the Inbox (a status, a suggestion, an item of
//! Recent): gxserver sends them, and a chat draws them at the press, so both write the same ones.
//!
//! CDXC:Inbox 2026-12-28 DECISION:
//! User, of a Reply on a Recent item: "i got this appeared after 5 seconds pls do optimistic updates
//! and speed this kind of stuff up!!!!" The message stands in the chat on the press. It is matched
//! with the recorded one by its words, so they are put together here only.
//! SEE-ALSO: server/src/session_needs_you/recent_reply.rs and suggestion_answers.rs, and
//! packages/gx-chat-core/src/extras/recent_menu.rs and inbox_statuses.rs (draw it) and
//! transcript/card_reply.rs (reads it back).

use crate::suggestion_types;

const MAX_ABOUT: usize = 300;

/// On one line and without the quotes that would end it in the message.
fn quoted(words: &str) -> String {
    let words = words.split_whitespace().collect::<Vec<_>>().join(" ");
    let words = words.replace('"', "'");
    if words.chars().count() <= MAX_ABOUT {
        return words;
    }
    let cut: String = words.chars().take(MAX_ABOUT - 1).collect();
    format!("{}\u{2026}", cut.trim_end())
}

/// What stands in brackets after the title: `parts` that say something, or nothing at all.
fn bracketed(parts: [Option<String>; 3]) -> String {
    let parts: Vec<String> = parts.into_iter().flatten().collect();
    if parts.is_empty() {
        return String::new();
    }
    format!(" ({})", parts.join(", "))
}

/// `from_thread` is the thread that sent the card, for a message another chat reads.
fn from(from_thread: &str) -> Option<String> {
    let thread = quoted(from_thread);
    (!thread.is_empty()).then(|| format!("from thread \"{thread}\""))
}

/// A reply to the status `id`, which may be about the work item `item` and from a thread.
pub fn status(title: &str, id: &str, item: &str, from_thread: &str, words: &str) -> String {
    let mut about = vec![id.to_string()];
    if !item.is_empty() {
        about.push(item.to_string());
    }
    if !from_thread.is_empty() {
        about.push(format!("from thread \"{from_thread}\""));
    }
    format!(
        "The user replied to the status \"{title}\" ({}): {words}",
        about.join(", ")
    )
}

/// A reply to a suggestion: the agent's own, or one a thread sent it did not see.
pub fn suggestion(title: &str, type_id: &str, from_thread: &str, words: &str) -> String {
    let whose = if from_thread.is_empty() {
        "your"
    } else {
        "a thread's"
    };
    let kind = suggestion_types::parse(type_id)
        .map(|kind| format!(" ({})", kind.word))
        .unwrap_or_default();
    format!("The user replied to {whose} suggestion \"{title}\"{kind}: {words}")
}

/// More words about the card called `title`. `reference` is what an agent finds it by (`Q56`,
/// `/visual/<id>`) and `answer` what the user had answered; either may be empty.
pub fn recent(
    title: &str,
    reference: &str,
    from_thread: &str,
    answer: &str,
    words: &str,
) -> String {
    let (reference, answer) = (quoted(reference), quoted(answer));
    let about = bracketed([
        Some(reference).filter(|name| !name.is_empty()),
        from(from_thread),
        (!answer.is_empty()).then(|| format!("their answer was \"{answer}\"")),
    ]);
    format!(
        "The user replied about \"{}\"{about}: {words}",
        quoted(title)
    )
}

/// Another answer to the question `tag`, which was answered `was`.
pub fn recent_change(title: &str, tag: &str, from_thread: &str, was: &str, words: &str) -> String {
    let about = bracketed([
        Some(tag.to_string()),
        from(from_thread),
        Some(format!("it was \"{}\"", quoted(was))),
    ]);
    format!(
        "The user changed their answer to \"{}\"{about}: {words}",
        quoted(title)
    )
}
