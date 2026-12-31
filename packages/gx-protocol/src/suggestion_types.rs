//! What a suggestion in the Inbox is about, in one or two words: the one list gxserver checks an
//! agent's `--type` against, the command help prints, and the chat core puts in front of the title.
//!
//! CDXC:Coordinators 2026-12-26 DECISION:
//! User: "Let's add some sort of word in front of each suggestion when the agent is suggesting
//! something", then on the page with the choices picked these six, "Own icon and word", "Dismiss
//! and Later", and "No, only when I press Do it" for a nightly run. "Rule" was offered and left
//! out: a wrong instruction is a Save time.
//!
//! The stored title carries the word too ("Save time: The notice test fails"), as an untyped one
//! carries "Suggestion:", so a phone from before the types still shows it; [`plain_title`] takes
//! it off where the word is drawn on its own.

/// One type of suggestion.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SuggestionType {
    /// What is stored and sent (`suggestionType`).
    pub id: &'static str,
    /// The word in front of the title.
    pub word: &'static str,
    /// Its mark: the name of a Tabler icon both apps have.
    pub icon: &'static str,
}

pub const SUGGESTION_TYPES: [SuggestionType; 6] = [
    SuggestionType {
        id: "save-time",
        word: "Save time",
        icon: "clock",
    },
    SuggestionType {
        id: "bug",
        word: "Bug",
        icon: "bug",
    },
    SuggestionType {
        id: "risk",
        word: "Risk",
        icon: "alert-triangle",
    },
    SuggestionType {
        id: "save-usage",
        word: "Save usage",
        icon: "bolt",
    },
    SuggestionType {
        id: "clean-up",
        word: "Clean up",
        icon: "eraser",
    },
    SuggestionType {
        id: "idea",
        word: "Idea",
        icon: "bulb",
    },
];

/// The words on a suggestion's two buttons that put it in the queue. Handle it took Do it's place
/// (CDXC:Coordinators 2026-12-27 in server/src/session_needs_you/suggestion_queue.rs), which stays
/// for a gxserver from before the queue.
///
/// CDXC:Inbox 2026-12-31 DECISION:
/// User, of Catch up's "Comment + queue" and "Queue it": "I don't like comment + queue / Call it just Reply / and call queue it \"Handle it\"". Both do what they did, so notes from before this day still say Queue it and Comment + queue.
pub const HANDLE_IT: &str = "Handle it";
/// [`HANDLE_IT`], but its row waits paused until the user sends or resumes it.
///
/// CDXC:Inbox 2027-01-01 DECISION:
/// User: "i want to be able to click to queue & pause on these suggestions so they don't get sent but they get put in queue so i can send them later / And handle it for these shouldn't send it should put in last place in the queue please (unpaused)". So a suggestion has both, on its row and its card, and Handle it goes behind every message that is not paused. Both Catch ups keep the answers they had, so no number key means something else.
pub const QUEUE_PAUSED: &str = "Queue and pause";
/// Handle it with the user's words about it, both in one message
/// (CDXC:Coordinators 2026-12-28 in packages/gx-chat-core/src/extras/suggestion_queue.rs).
pub const REPLY: &str = "Reply";
/// Puts the suggestion into its chat's box as a pill, to write about it there. Nothing is sent and it
/// stays in the Inbox.
///
/// CDXC:Inbox 2026-12-31 DECISION:
/// User, asked which Reply a suggestion keeps now that it had two (the one with the arrow, and [`REPLY`]): "Call the one where it moved it to chat Add to Chat". Both stay. The arrow one does what its name says whatever Settings' Inbox reply arrow is set to; that setting stays for everything else in the Inbox.
pub const ADD_TO_CHAT: &str = "Add to Chat";
/// What its box asks.
pub const COMMENT_HINT: &str = "Your comment goes to the agent with this suggestion\u{2026}";
/// How the queue's message starts the user's comment, on a line of its own after the suggestion.
pub const COMMENT_LINE: &str = "The user's comment on this suggestion:";

/// What the draft rows of a suggestion's own words end in: a comment that goes with it, and why it
/// is dismissed.
pub const COMMENT_DRAFT: &str = ":comment";
pub const WHY_DRAFT: &str = ":why";

/// Whether the Reply draft row `row` is one suggestion's own, which never becomes the session's one
/// Reply draft. gxserver keeps and answers these apart (`ownDrafts`, session_reply_drafts.rs).
pub fn is_own_draft(row: &str) -> bool {
    row.ends_with(COMMENT_DRAFT) || row.ends_with(WHY_DRAFT)
}
/// What was done with one after [`HANDLE_IT`], and its way out of the queue at the chat box.
pub const QUEUED: &str = "Queued";
pub const TAKE_BACK: &str = "Take back";
/// The two rows of the ⋯ on Suggestions (CDXC:Coordinators 2026-12-26 in
/// packages/gx-chat-core/src/extras/suggestion_queue.rs).
pub const QUEUE_ALL: &str = "Queue all";
pub const DISMISS_ALL: &str = "Discard all";
pub const DISMISS: &str = "Discard";
/// What the box of "Discard and say why…" asks.
pub const WHY_NOT: &str = "Why not? The next agent that finds this reads it…";
/// Away until this time tomorrow (gx-chat-core `row_snooze::later`).
pub const TOMORROW: &str = "Tomorrow";
pub const DO_IT: &str = "Do it";

/// The type an agent named, however it wrote it ("save time", "Save-Time", "saveTime").
pub fn parse(words: &str) -> Option<&'static SuggestionType> {
    let letters = |text: &str| -> String {
        text.chars()
            .filter(|c| c.is_alphanumeric())
            .flat_map(char::to_lowercase)
            .collect()
    };
    let wanted = letters(words);
    SUGGESTION_TYPES
        .iter()
        .find(|kind| letters(kind.id) == wanted)
}

/// The type whose word a stored title starts with ("Bug: The list is cut off").
pub fn of_title(title: &str) -> Option<&'static SuggestionType> {
    let (word, _) = title.trim().split_once(':')?;
    SUGGESTION_TYPES
        .iter()
        .find(|kind| kind.word.eq_ignore_ascii_case(word))
}

/// `save time, bug, risk, save usage, clean up or idea`, for a refusal and the help.
pub fn names() -> String {
    let words: Vec<String> = SUGGESTION_TYPES
        .iter()
        .map(|kind| kind.word.to_lowercase())
        .collect();
    let (last, first) = words.split_last().expect("there are types");
    format!("{} or {last}", first.join(", "))
}

/// A suggestion's title without the word stored in front of it: its type's, or "Suggestion:".
pub fn plain_title<'a>(title: &'a str, type_id: &str) -> &'a str {
    let title = title.trim();
    let word = parse(type_id).map_or("Suggestion", |kind| kind.word);
    title
        .get(..word.len())
        .filter(|head| head.eq_ignore_ascii_case(word))
        .and_then(|_| title[word.len()..].strip_prefix(':'))
        .map_or(title, str::trim)
}
