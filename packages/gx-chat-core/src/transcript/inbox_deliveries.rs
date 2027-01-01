//! What a coordinator's threads sent to the Inbox, as rows of the coordinator's chat once the user
//! dealt with it: a bubble beside the thread's agent icon with its title and a check mark that says
//! what happened.
//!
//! gxserver keeps them with the chat (`inboxDeliveries`); a thread's Live page has its own card from
//! the resource index (`published_pages.rs`), under the same line ([`DELIVERED`]).
//!
//! CDXC:Coordinators 2026-12-30 DECISION:
//! User, of a coordinator's chat that showed only "Compacted" cards: "somehow we need to say
//! something about work being delivered to the inbox because that's basically the thing that's
//! separating the different turns". From the pages that followed:
//! - Each delivery is a card of its own, after the line of the work that led to it, and ends that
//!   line (`quiet_view.rs`). What was answered stands where it was answered.
//! - "i dont see a point seeing the descirption for each one": the title alone.
//! - "copy same thing exactly" of the line over a message between agents, with "From " before it and
//!   the time at its end.
//! - "the colors are too strong in the transcript now maybe we don't do colors": a gray icon in
//!   front, no Inbox colors.
//! - "i feel looks weird it's all full width cards": no box around the icon and title, which shows
//!   under the pointer (on a phone, while pressed). A Live page that waits keeps its window card, at
//!   about 60% of the chat's width.
//! - "make hoveron the icon show tooltip of what each one is": the icon alone, its section and kind
//!   in the tooltip. A phone has no hover, so there the section's name stands beside the icon and
//!   the title gets two lines under it.
//! - "answered can just be a check mark in a cricle filled hover to say what happened", in the green
//!   of the Answered pill, and "remove the empty circle on the riht for ones that aren't done".
//! Finished work asks nothing, so it has no check mark.
//!
//! CDXC:Coordinators 2027-01-01 DECISION:
//! User, of the same thing standing in the chat and in the Inbox, picked "One place at a time" (Q4070): what they should look at or answer stands only in the Inbox while it waits, and its row comes into the chat once they dealt with it. Supersedes "Each delivery is a card of its own" of 2026-12-30 for what still waits. Then, of the chat's rows in many looks, "i want it to look different maybe put it in bubbles and also the name of the chat should only show on hover of the agent icon", and picked "Bubbles with pictures" (Q4118): every row a thread caused is a bubble with a small tail beside its agent's icon, a Live page with a small picture of itself, the check mark on the bubble's corner. Supersedes "copy same thing exactly" (the "From <thread>" line) and "no box around the icon and title" above. The coordinator's own work between two replies is one small line however many bubbles stand in it (`QuietStretch::kept`), and says no counts.
//!
//! CDXC:Coordinators 2027-01-01 DECISION:
//! User, of these bubbles: "time has to be below the message here like we do for our own messages" and "this doesn't look like it's clickable". From the pages that followed they picked "Arrow at the end" (Q4158: a slightly raised bubble with a small arrow that points right when something opens in Ghostex and up when the pull request does; flat, without arrow or reaction, when there is nothing to open), "To the pull request" (Q4159: that is what a click on a pull request's bubble opens, in place of the chat) and, after "i don't like the checkmark on the top right corner", "Small check beside the time" (Q4160: what they did is its tooltip). Supersedes the check mark on the bubble's corner and the time in the bubble, above.
//! SEE-ALSO: server/src/inbox_deliveries.rs (what is kept), apps/desktop/src/app/native_chat/inbox_delivery_card.rs
//! and apps/mobile/app/src/chat/native/transcript/InboxDelivery.tsx (the card).

use std::collections::HashSet;
use std::sync::Arc;

use ghostex_gx_protocol::{
    ChatBlock, ChatMessage, ChatRole, ChatSource, CustomMessage, InboxDelivery,
};
use serde_json::{json, Value};

use crate::event::KnownSession;
use crate::state::{ChatContext, ChatRow, ChatState};
use crate::transcript::published_pages::PublishedPagesKey;

const ID_PREFIX: &str = "inbox-delivery:";
const CUSTOM_TYPE: &str = "ghostex-inbox-delivery";
/// The system card's `kind`.
pub const CARD_KIND: &str = "inbox-delivery";

/// The projected row's "From <thread>" line: `{reference, title, agent, time, card}`.
pub const DELIVERED: &str = "delivered";

/// Composition memo key: empty for every chat but a coordinator's.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct InboxDeliveriesKey {
    pub deliveries: Arc<Vec<InboxDelivery>>,
    /// The Live pages the deliveries link that this chat can open: (id, title, address).
    pub pages: Vec<(String, String, String)>,
    /// Those whose Live page was taken back, whose card went with it.
    pub retired: Vec<String>,
}

impl InboxDeliveriesKey {
    pub fn of(state: &ChatState) -> Self {
        let deliveries = &state.session.inbox_deliveries;
        if deliveries.is_empty()
            || !crate::extras::coordinator_threads::is_coordinator(
                state.session.coordinator_threads.as_deref(),
            )
        {
            return Self::default();
        }
        let retired = &state.session.retired_page_ids;
        let retired = deliveries
            .iter()
            .filter(|it| !it.page_id.is_empty())
            .filter(|it| {
                retired
                    .iter()
                    .any(|id| id.eq_ignore_ascii_case(&it.page_id))
            })
            .map(|it| it.id.clone())
            .collect();
        let view = state.session.resource_index.view();
        let pages = deliveries
            .iter()
            .filter(|it| !it.page_id.is_empty())
            .filter_map(|it| {
                let page = view.page_by_id_ignore_ascii_case(&it.page_id)?;
                let url = page.url.as_deref().map(str::trim)?;
                (!url.is_empty()).then(|| (it.page_id.clone(), page.title.clone(), url.to_string()))
            })
            .collect();
        Self {
            deliveries: Arc::clone(deliveries),
            pages,
            retired,
        }
    }

    /// When the last of them stands, for a transcript that only grew at its end.
    pub fn last_at(&self) -> Option<i64> {
        self.deliveries
            .iter()
            .filter(|it| is_over(it))
            .map(stands_at)
            .max()
    }
}

/// Whether the user dealt with it, or it went away by itself. Until then only the Inbox has it.
fn is_over(delivery: &InboxDelivery) -> bool {
    !delivery.outcome.is_empty()
}

/// Where a delivery stands: what the user answered, where they answered it, like an answered Live
/// page.
fn stands_at(delivery: &InboxDelivery) -> i64 {
    let moves = matches!(delivery.place.as_str(), "pings" | "blocked")
        && matches!(delivery.outcome.as_str(), "answered" | "picked");
    delivery
        .settled_at_ms
        .filter(|_| moves)
        .unwrap_or(delivery.at_ms)
}

/// `transcript` with a row for each delivery after the last row written before it. A delivery older
/// than the first row belongs to history that is not loaded or was cleared, and one whose Live page
/// has a card of its own (`published`) is that card.
pub fn with_inbox_delivery_rows(
    transcript: Vec<ChatRow>,
    key: &InboxDeliveriesKey,
    published: &PublishedPagesKey,
) -> Vec<ChatRow> {
    if key.deliveries.is_empty() {
        return transcript;
    }
    let Some(first_at) = transcript.iter().find_map(|row| row.timestamp) else {
        return transcript;
    };
    let mut pages: HashSet<String> = HashSet::new();
    let mut tags: HashSet<&str> = HashSet::new();
    for mark in &published.marks {
        pages.insert(mark.id.to_ascii_lowercase());
        tags.extend(mark.tags.iter().map(String::as_str));
    }
    for mark in &published.answered {
        pages.insert(mark.id.to_ascii_lowercase());
        tags.extend(mark.tags.iter().map(String::as_str));
    }
    let mut placed: Vec<(i64, &InboxDelivery)> = key
        .deliveries
        .iter()
        .filter(|it| is_over(it))
        .map(|it| (stands_at(it), it))
        .filter(|(at, it)| {
            *at >= first_at
                && !it.title.trim().is_empty()
                && !tags.contains(it.id.as_str())
                && !key.retired.contains(&it.id)
                && (it.page_id.is_empty() || !pages.contains(&it.page_id.to_ascii_lowercase()))
        })
        .collect();
    if placed.is_empty() {
        return transcript;
    }
    placed.sort_by(|(a_at, a), (b_at, b)| a_at.cmp(b_at).then_with(|| a.id.cmp(&b.id)));
    let mut out = Vec::with_capacity(transcript.len() + placed.len());
    let mut next = placed.into_iter().peekable();
    for row in transcript {
        if let Some(time) = row.timestamp {
            while let Some((at, it)) = next.next_if(|(at, _)| *at < time) {
                out.push(delivery_row(it, at, key));
            }
        }
        out.push(row);
    }
    out.extend(next.map(|(at, it)| delivery_row(it, at, key)));
    out
}

fn delivery_row(delivery: &InboxDelivery, at: i64, key: &InboxDeliveriesKey) -> ChatRow {
    let page = key
        .pages
        .iter()
        .find(|(id, _, _)| !delivery.page_id.is_empty() && *id == delivery.page_id)
        .map(|(id, title, url)| json!({ "id": id, "title": title, "url": url }));
    let mut details = serde_json::to_value(delivery).unwrap_or_default();
    details["page"] = page.unwrap_or_default();
    Arc::new(ChatMessage {
        id: format!("{ID_PREFIX}{}", delivery.id),
        role: ChatRole::System,
        blocks: vec![ChatBlock::Text {
            text: delivery.title.trim().to_string(),
        }],
        async_questions: None,
        timestamp: Some(at),
        source: ChatSource::Transcript,
        turn_id: None,
        byte_offset: None,
        queued: false,
        deferred_work: None,
        startup_delivery: None,
        api_error: None,
        mention_paths: None,
        custom_message: Some(CustomMessage {
            custom_type: CUSTOM_TYPE.to_string(),
            details: Some(details),
        }),
        message_number: None,
        message_ref: None,
        held_notes: None,
        user_wrote: false,
        compaction: None,
    })
}

fn details(message: &ChatMessage) -> Option<&Value> {
    if message.role != ChatRole::System || !message.id.starts_with(ID_PREFIX) {
        return None;
    }
    let custom = message.custom_message.as_ref()?;
    (custom.custom_type == CUSTOM_TYPE)
        .then_some(custom.details.as_ref())
        .flatten()
}

/// Whether `message` is a delivery's row.
pub fn is_inbox_delivery_row(message: &ChatMessage) -> bool {
    details(message).is_some()
}

/// Whether the projected row `id` was placed into the chat by Ghostex: a delivery, a thread's Live
/// page or a line of news (`step_lines::is_placed_row`).
pub(crate) fn is_placed_row_id(id: &str) -> bool {
    id.starts_with(ID_PREFIX)
        || id.starts_with(crate::transcript::published_pages::PUBLISHED_PAGE_ID_PREFIX)
        || crate::transcript::step_lines::is_step_line_id(id)
}

/// Whether `message` is a row placed among the agent's own by its time: a thread's delivery or its
/// Live page. It says nothing about the turn it landed in.
pub fn is_delivered_row(message: &ChatMessage) -> bool {
    is_inbox_delivery_row(message)
        || crate::transcript::published_pages::is_published_page_row(message)
}

/// The Inbox section's name, and what kind of thing went there with its icon (the Inbox's own).
fn names(place: &str, kind: &str) -> (&'static str, &'static str, &'static str) {
    let (what, icon) = match kind {
        "question" => ("Question", "circle-dot"),
        "task" => ("Something for you to do", "checklist"),
        "approval" => ("Approval", "shield-alert"),
        "pullRequest" => ("Pull request", "git-pull-request"),
        "page" => ("Live page", "file"),
        "suggestion" => ("Suggestion", "bulb"),
        "check" => ("Something to check", "eye"),
        _ => ("Finished work", "checkbox"),
    };
    match place {
        "pings" => ("Pings", what, icon),
        "blocked" => ("Blocked", what, "circle-minus-filled"),
        "review" => ("Review", what, icon),
        "suggestions" => ("Suggestions", what, icon),
        _ => ("Finished", what, icon),
    }
}

/// What the check mark says: what the user did with it, in their words. Empty while it waits, and
/// for finished work, which asks nothing.
fn happened(place: &str, kind: &str, outcome: &str, answer: &str) -> String {
    if place == "finished" {
        return String::new();
    }
    if kind == "approval" && outcome == "answered" {
        let lower = answer.to_ascii_lowercase();
        let starts = |words: &[&str]| words.iter().any(|word| lower.starts_with(word));
        if starts(&["allow", "yes", "approve"]) {
            return "You allowed it".to_string();
        }
        if starts(&["deny", "no", "reject", "don't", "cancel"]) {
            return "You didn't allow it".to_string();
        }
    }
    if outcome == "answered" {
        // The words a status keeps of what the user did with it (server/src/session_needs_you).
        if let Some(words) = answer.strip_prefix("Replied: ") {
            return format!("You answered \u{201c}{words}\u{201d}");
        }
        match answer {
            "Queued" | "Sent" => return "You sent it to the agent".to_string(),
            "In the chat box" => return "You put it in the chat box".to_string(),
            // "Dismissed" is what Ghostex before 15.1 kept.
            "Discarded" | "Dismissed" => return "You discarded it".to_string(),
            _ => {}
        }
    }
    match outcome {
        "" => "",
        "merged" => "Merged",
        "approved" => "You approved it",
        "seen" => "You looked at it",
        "cleared" => "Taken off Review",
        "withdrawn" => "No longer needed",
        "picked" if !answer.is_empty() => return format!("You picked {answer}"),
        _ if !answer.is_empty() => return format!("You answered \u{201c}{answer}\u{201d}"),
        _ => "You answered",
    }
    .to_string()
}

/// The `inbox-delivery` system card of a delivery's row, or nothing for any other row.
pub fn inbox_delivery_card(message: &ChatMessage) -> Option<Value> {
    let details = details(message)?;
    let field = |key: &str| details[key].as_str().unwrap_or_default();
    let (place, kind) = (field("place"), field("kind"));
    let (word, what, icon) = names(place, kind);
    let happened = happened(place, kind, field("outcome"), field("answer"));
    Some(json!({
        "kind": CARD_KIND,
        "itemId": details["id"],
        "place": place,
        "word": word,
        "icon": icon,
        "tooltip": if word == "Finished" { word.to_string() } else { format!("{word} \u{b7} {what}") },
        "title": field("title").trim(),
        "waits": happened.is_empty() && place != "finished",
        "happened": happened,
        "page": details["page"],
        "link": field("link"),
    }))
}

/// The card with the time the user dealt with it after what they did, "Merged · 10:30 AM", unless
/// it stands at that time: then the line above it says so already.
pub fn with_settled_time(mut card: Value, message: &ChatMessage, context: &ChatContext) -> Value {
    let settled = details(message).and_then(|details| details["settledAtMs"].as_i64());
    let happened = card["happened"].as_str().unwrap_or_default();
    if happened.is_empty() || settled.is_none() || settled == message.timestamp {
        return card;
    }
    let time = crate::transcript::message_time::message_time(settled, context);
    if let Some(label) = time["label"].as_str().filter(|label| !label.is_empty()) {
        card["happened"] = format!("{happened} \u{b7} {label}").into();
    }
    card
}

/// The row's "From <thread>" line, for a delivery, a thread's Live page and its news. The thread is named
/// once the host's list is read ([`name_sender`]).
pub fn delivered(message: &ChatMessage, context: &ChatContext) -> Value {
    let (title, reference, agent) = if let Some(details) = details(message) {
        let field = |key: &str| details[key].as_str().unwrap_or_default().to_string();
        (field("thread"), field("threadRef"), field("agent"))
    } else if let Some(sender) = crate::transcript::published_pages::page_sender(message)
        .or_else(|| crate::transcript::step_lines::news_sender(message))
    {
        sender
    } else {
        return Value::Null;
    };
    if title.trim().is_empty() && reference.is_empty() {
        return Value::Null;
    }
    let mut line = json!({
        "reference": reference,
        "title": title.trim(),
        "agent": agent,
        "time": message
            .timestamp
            .map(|at| crate::transcript::message_time::clock_label(at, context))
            .unwrap_or_default(),
    });
    name_sender(&mut line, None, false);
    line
}

/// Names the thread as the host's list has it now. `loaded` is false until that list is here.
pub fn name_sender(line: &mut Value, session: Option<&KnownSession>, loaded: bool) {
    let time = line["time"].clone();
    let title = session
        .map(|session| session.title.trim())
        .filter(|title| !title.is_empty())
        .or_else(|| line["title"].as_str())
        .unwrap_or_default()
        .to_string();
    let mut card = crate::transcript::agent_message_card::sender_card(
        &title,
        session,
        line["agent"].as_str().unwrap_or_default(),
        loaded && session.is_none(),
    );
    card["time"] = time;
    line["card"] = card;
}
