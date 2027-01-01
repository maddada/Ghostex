//! What gxserver writes in front of the user's words when they answer a card (Reply, Queue it,
//! Approve, a question's answer, a usage limit card's button), read so every chat shows the words
//! alone with a small chip saying what they answered:
//!
//! ```text
//! The user replied to the status "Mic fix is ready" (S12, W34, from thread "Mic fix"): ship it
//! The user replied to your suggestion "The list is cut off" (Bug): later
//! The user said Do it to a thread's suggestion "Clean up old logs": <detail>
//! The user queued a suggestion for you to do.\n\n"Clean up old logs" (Bug, S14)\n\n<detail>[\n\nThe user's comment on this suggestion:\n<words>]
//! The user approved S12 "Mic fix is ready" (W34). Go ahead: …[\n\nThey added: "words"]
//! The user said Not yet to merging S12 "Mic fix is ready" (https://…/pull/412). Don't merge it. …
//! The user did not say to merge S12 "Mic fix is ready" (https://…/pull/412). They answered: "words". …
//! The user picked Merge, with words of their own, for S12 "Mic fix is ready" (https://…/pull/412). They wrote: "words". …
//! W34 Q56: Option B
//! The user replied about "Remove the helper?" (Q56, from thread "Clean up", their answer was "Yes"): why
//! The user changed their answer to "Remove the helper?" (Q56, it was "Yes"): No
//! ```
//!
//! [`read`] gives them as a [`PageChange`], so each surface that shows a page's change request as
//! the user's words shows these the same way (`page_change.rs`). A question's answer names only
//! its tag: its chip takes the question's title from the document's `replyCards`
//! (`extras/reply_cards.rs`), which also says what a click opens.
//!
//! CDXC:SessionChat 2026-12-26 DECISION:
//! User, of a Reply whose bubble started with `The user replied to the status "…" (S749, W1151,
//! from thread "…"): `: "i want better looking ui in this chat message that i sent for this part
//! underlined since that part is added by ghostex", then picked "small chip" on the designs page
//! (Q3100): the bubble shows only the user's words, with a small chip (an icon and the title of
//! what they answered) above them, which opens that card, page or thread. No ticket numbers. The
//! agent still gets the full text, and older messages get the chip too.
//! SEE-ALSO: server/src/session_needs_you/suggestion_answers.rs, session_needs_you/review.rs,
//! session_needs_you/suggestion_queue.rs and
//! coordinators/relay.rs write the words; a change there needs its reader here.

use ghostex_gx_protocol::suggestion_types;

use crate::transcript::jsstr::js_trim;
use crate::transcript::page_change::{is_page_id, PageChange};

/// What a chip stands for beside its title.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CardReply {
    /// `status`, `suggestion`, `question`, `todo`, `thread`, `page` or `several`.
    pub icon: &'static str,
    /// The key of its card in the document's `replyCards`: `S12`, `Q56`, `W34`,
    /// `suggestion:<title>` or `thread:<ref>`; empty for a page and for several.
    pub reference: String,
    /// The work item a status belongs to (`W34`), opened once the status itself is gone; or empty.
    pub item: String,
    /// Approved or queued together: each one, with a chip of its own.
    pub items: Vec<PageChange>,
    /// The words are the button the user pressed ("Do it", "Approved"), not typed.
    pub pressed: bool,
}

const APPROVED: &str = "The user approved ";
const GO_AHEAD: &str = "Go ahead: merge what is still waiting to be merged.";
const NOT_YET: &str = "The user said Not yet to merging ";
const NOT_MERGED: &str = "The user did not say to merge ";
const WITH_A_CONDITION: &str = "The user picked Merge, with words of their own, for ";
const THEY_ADDED: &str = "\n\nThey added: \"";
const STATUS: &str = "The user replied to the status \"";
const REPLIED: &str = "The user replied to ";
const DO_IT: &str = "The user said Do it to ";
const QUEUED_ONE: &str = "The user queued a suggestion for you to do.";
const QUEUED: &str = "The user queued ";
const QUEUED_SEVERAL: &str = " suggestions for you to do. ";
const ABOUT: &str = "The user replied about \"";
const CHANGED: &str = "The user changed their answer to \"";
const PICKED: &str = "The user picked \"Switch to ";

fn reply(
    icon: &'static str,
    reference: String,
    title: &str,
    words: &str,
    pressed: bool,
) -> PageChange {
    PageChange {
        page_id: String::new(),
        title: js_trim(title).to_string(),
        note: js_trim(words).to_string(),
        picked_count: 0,
        cards: None,
        reply: Some(CardReply {
            icon,
            reference,
            item: String::new(),
            items: Vec::new(),
            pressed,
        }),
    }
}

/// The card answer `text` is, with the user's own words as its note; `None` for any other text.
pub fn read(text: &str) -> Option<PageChange> {
    let text = js_trim(text);
    if text.starts_with("The user ") {
        return read_recent(text)
            .or_else(|| read_status(text))
            .or_else(|| read_suggestion(text))
            .or_else(|| read_queued(text))
            .or_else(|| read_approval(text))
            .or_else(|| read_no_merge(text))
            .or_else(|| read_switch(text));
    }
    read_status_pill(text).or_else(|| read_tagged(text))
}

/// `[title](regarding:S12) words`: a reply to a status that was edited while it waited
/// (`extras/reply_cards.rs` `for_editing`).
fn read_status_pill(text: &str) -> Option<PageChange> {
    let (title, rest) = text.strip_prefix('[')?.split_once("](regarding:")?;
    let (id, rest) = numbered(rest, 'S')?;
    let words = rest.strip_prefix(')')?;
    if title.contains(['[', ']', '\n']) || js_trim(words).is_empty() {
        return None;
    }
    Some(reply("status", id.to_string(), title, words, false))
}

/// `S12`, `W34`: the letter and its digits at the start of `text`, and what follows.
fn numbered(text: &str, letter: char) -> Option<(&str, &str)> {
    let digits = text
        .strip_prefix(letter)?
        .bytes()
        .take_while(u8::is_ascii_digit)
        .count();
    (digits > 0).then(|| text.split_at(1 + digits))
}

/// `(S12[, W34][, from thread "…"]): ` after the title, and the words after it.
fn status_tail(text: &str) -> Option<(String, String, &str)> {
    let (id, rest) = numbered(text.strip_prefix(" (")?, 'S')?;
    let (item, rest) = rest
        .strip_prefix(", ")
        .and_then(|rest| numbered(rest, 'W'))
        .unwrap_or(("", rest));
    let words = match rest.strip_prefix(", from thread \"") {
        Some(thread) => &thread[thread.find("\"): ")? + 4..],
        None => rest.strip_prefix("): ")?,
    };
    Some((id.to_string(), item.to_string(), words))
}

fn read_status(text: &str) -> Option<PageChange> {
    let rest = text.strip_prefix(STATUS)?;
    // The title may hold quotes itself: it ends where the card's number starts.
    rest.match_indices('"').find_map(|(end, _)| {
        let (id, item, words) = status_tail(&rest[end + 1..])?;
        let mut change = reply("status", id, &rest[..end], words, false);
        if let Some(reply) = change.reply.as_mut() {
            reply.item = item;
        }
        Some(change)
    })
}

/// Said from the Inbox's Recent (server/src/session_needs_you/recent_reply.rs, which leaves no
/// double quote inside the quoted words).
fn read_recent(text: &str) -> Option<PageChange> {
    let (rest, changed) = match text.strip_prefix(CHANGED) {
        Some(rest) => (rest, true),
        None => (text.strip_prefix(ABOUT)?, false),
    };
    let (title, rest) = rest.split_once('"')?;
    let (about, words) = match rest.strip_prefix(" (") {
        Some(rest) => {
            let mut quoted = false;
            let end = rest.find(|c| {
                quoted ^= c == '"';
                c == ')' && !quoted
            })?;
            (&rest[..end], rest[end + 1..].strip_prefix(": ")?)
        }
        None => ("", rest.strip_prefix(": ")?),
    };
    let named = about.split(", ").next().unwrap_or_default();
    let page = named
        .strip_prefix("/visual/")
        .filter(|page| is_page_id(page));
    let whole = |letter| numbered(named, letter).is_some_and(|(_, rest)| rest.is_empty());
    let icon = if page.is_some() {
        "page"
    } else if whole('S') {
        "status"
    } else {
        "question"
    };
    let reference = if whole('S') || whole('Q') || whole('W') {
        named
    } else {
        ""
    };
    let mut change = reply(icon, reference.to_string(), title, words, changed);
    change.page_id = page.unwrap_or_default().to_string();
    Some(change)
}

/// The suggestion's title, and what follows it and its kind's word.
fn suggestion_title(text: &str) -> Option<(&str, &str)> {
    let rest = text
        .strip_prefix("your suggestion \"")
        .or_else(|| text.strip_prefix("a thread's suggestion \""))?;
    rest.match_indices('"').find_map(|(end, _)| {
        let after = &rest[end + 1..];
        let after = after
            .strip_prefix(" (")
            .and_then(|kind| kind.split_once(')'))
            .filter(|(kind, _)| suggestion_types::parse(kind).is_some())
            .map_or(after, |(_, after)| after);
        after
            .starts_with([':', '.'])
            .then_some((&rest[..end], after))
    })
}

/// Without the last paragraph naming the threads that found it, which Ghostex adds.
fn without_found_by(words: &str) -> &str {
    match words.rfind("\n\nFound by ") {
        Some(at)
            if words[at + 11..].starts_with("thread \"")
                || words[at + 11..].starts_with(|c: char| c.is_ascii_digit()) =>
        {
            &words[..at]
        }
        _ => words,
    }
}

fn read_suggestion(text: &str) -> Option<PageChange> {
    let reference = |title: &str| format!("suggestion:{}", js_trim(title));
    if let Some((title, _)) = text.strip_prefix(DO_IT).and_then(suggestion_title) {
        return Some(reply("suggestion", reference(title), title, "Do it", true));
    }
    let (title, after) = suggestion_title(text.strip_prefix(REPLIED)?)?;
    let words = without_found_by(after.strip_prefix(": ")?);
    Some(reply("suggestion", reference(title), title, words, false))
}

/// `"title" ([Bug, ]S12)`: the line that names a queued suggestion.
fn queued_item(line: &str) -> Option<PageChange> {
    let (title, about) = line
        .strip_prefix('"')?
        .strip_suffix(')')?
        .rsplit_once("\" (")?;
    let id = about.rsplit(", ").next()?;
    let (id, rest) = numbered(id, 'S')?;
    rest.is_empty()
        .then(|| reply("suggestion", id.to_string(), title, "Queued", true))
}

/// The user's comment on a queued suggestion, after everything else `about` it says.
fn queued_comment(about: &str) -> &str {
    let start = format!("\n\n{}\n", suggestion_types::COMMENT_LINE);
    about
        .split_once(&start)
        .map_or("", |(_, words)| js_trim(words))
}

/// Whether `text` hands the agent queued suggestions: their words are not the user's, and the agent
/// needs them, so a message like this is edited whole.
pub(crate) fn is_queued(text: &str) -> bool {
    read_queued(js_trim(text)).is_some()
}

/// A suggestion the user queued, or the several an older gxserver sent in one message. A comment is the user's
/// own words, which stand where "Queued" does without one.
fn read_queued(text: &str) -> Option<PageChange> {
    if let Some(rest) = text.strip_prefix(QUEUED_ONE) {
        let about = rest.split_once("\n\n")?.1;
        let mut item = queued_item(about.lines().next()?)?;
        say(&mut item, queued_comment(about));
        return Some(item);
    }
    let (count, rest) = text.strip_prefix(QUEUED)?.split_once(QUEUED_SEVERAL)?;
    let count: usize = count.parse().ok()?;
    // A suggestion's own words can have headings too, so only the next number counts.
    let mut items: Vec<PageChange> = Vec::new();
    let mut starts: Vec<usize> = Vec::new();
    let mut at = 0;
    for line in rest.split_inclusive('\n') {
        let next = format!("## {}. ", items.len() + 1);
        let item = line.trim_end().strip_prefix(&next).and_then(queued_item);
        if let Some(item) = item {
            items.push(item);
            starts.push(at);
        }
        at += line.len();
    }
    if items.is_empty() || items.len() != count {
        return None;
    }
    let comments: Vec<String> = (items.iter().enumerate())
        .filter_map(|(index, item)| {
            let end = starts.get(index + 1).copied().unwrap_or(rest.len());
            let words = queued_comment(&rest[starts[index]..end]);
            (!words.is_empty()).then(|| format!("{}: {words}", item.title))
        })
        .collect();
    let title = format!("{count} suggestions");
    let mut several = reply("several", String::new(), &title, "Queued", true);
    say(&mut several, &comments.join("\n\n"));
    if let Some(reply) = several.reply.as_mut() {
        reply.items = items;
    }
    Some(several)
}

/// Puts what the user wrote in place of the button they pressed, when they wrote anything.
fn say(change: &mut PageChange, words: &str) {
    if words.is_empty() {
        return;
    }
    change.note = words.to_string();
    if let Some(reply) = change.reply.as_mut() {
        reply.pressed = false;
    }
}

/// One approved item as the message names it: `S12 "title"[ (…)]` or `the Live page "title" (…)`.
fn approved_item(text: &str) -> Option<PageChange> {
    if let Some(rest) = text.strip_prefix("the Live page \"") {
        let (head, id) = rest.strip_suffix(')')?.rsplit_once("/visual/")?;
        if !is_page_id(id) {
            return None;
        }
        let title = head
            .strip_suffix("\" (")
            .or_else(|| head.rfind("\" (from thread \"").map(|end| &head[..end]))?;
        let mut page = reply("page", String::new(), title, "Approved", true);
        page.page_id = id.to_string();
        return Some(page);
    }
    let (id, rest) = numbered(text, 'S')?;
    let rest = rest.strip_prefix(" \"")?;
    let title = match rest.strip_suffix('"') {
        Some(title) => title,
        None => {
            let end = rest
                .strip_suffix(')')?
                .match_indices("\" (")
                .find(|(at, _)| {
                    let about = &rest[at + 3..];
                    numbered(about, 'W').is_some()
                        || about.starts_with("from thread \"")
                        || about.starts_with("http")
                })?;
            &rest[..end.0]
        }
    };
    Some(reply("status", id.to_string(), title, "Approved", true))
}

/// `item` with what the user wrote beside their answer, in place of the button's word.
fn with_added(mut item: PageChange, text: &str) -> PageChange {
    let added = (text.split_once(THEY_ADDED)).and_then(|(_, words)| words.strip_suffix('"'));
    say(&mut item, added.map(js_trim).unwrap_or_default());
    item
}

/// Not yet, or an answer in the user's own words, to a question whether to merge.
fn read_no_merge(text: &str) -> Option<PageChange> {
    if let Some(rest) = text.strip_prefix(NOT_YET) {
        let (about, _) = rest.split_once(". Don't merge it. ")?;
        let mut item = approved_item(about)?;
        item.note = "Not yet".to_string();
        return Some(with_added(item, text));
    }
    if let Some(rest) = text.strip_prefix(WITH_A_CONDITION) {
        let (about, wrote) = rest.split_once(". They wrote: \"")?;
        let (words, _) = wrote.rsplit_once("\". Merge only when those words allow it")?;
        let mut item = approved_item(about)?;
        say(&mut item, words);
        return Some(item);
    }
    let rest = text.strip_prefix(NOT_MERGED)?;
    let (about, answer) = rest.split_once(". They answered: \"")?;
    let (words, _) = answer.rsplit_once("\". Merge it only if those words say so.")?;
    let mut item = approved_item(about)?;
    say(&mut item, words);
    Some(item)
}

fn read_approval(text: &str) -> Option<PageChange> {
    let rest = text.strip_prefix(APPROVED)?;
    let about = &rest[..rest.rfind(GO_AHEAD)?];
    if let Some(one) = about.strip_suffix(". ") {
        return approved_item(one).map(|item| with_added(item, text));
    }
    let list = about
        .strip_prefix("these ")
        .and_then(|rest| rest.split_once(" items from Review:\n"))
        .map(|(_, list)| list)?;
    let items: Vec<PageChange> = list
        .lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| approved_item(line.strip_prefix("- ")?))
        .collect::<Option<_>>()?;
    if items.is_empty() {
        return None;
    }
    let title = format!("{} items", items.len());
    let mut several = reply("several", String::new(), &title, "Approved", true);
    if let Some(reply) = several.reply.as_mut() {
        reply.items = items;
    }
    Some(several)
}

fn read_switch(text: &str) -> Option<PageChange> {
    let (agent, rest) = text
        .strip_prefix(PICKED)?
        .split_once("\" on the usage limit card of ")?;
    let rest = rest
        .strip_prefix("thread ")
        .or_else(|| rest.strip_prefix("worker "))?;
    let (reference, rest) = rest.split_once(" (\"")?;
    let title = &rest[..rest.find("\"): its accounts ")?];
    Some(reply(
        "thread",
        format!("thread:{reference}"),
        title,
        &format!("Switch to {agent}"),
        true,
    ))
}

/// A question's answer (`W34 Q56: words`, `Q56: words`) or a ticked to-do (`W34: Done`).
///
/// A bare `Q1:` to `Q4:` reads as quarters or a list the user typed, so it stays, and a message
/// answering several questions stays whole: its tags say which answer is whose.
fn read_tagged(text: &str) -> Option<PageChange> {
    let (item, rest) = match numbered(text, 'W') {
        Some((item, rest)) => (Some(item), rest),
        None => (None, text),
    };
    let after_item = match item {
        Some(_) => rest.strip_prefix(' '),
        None => Some(rest),
    };
    if let Some((tag, words)) = after_item
        .and_then(|rest| numbered(rest, 'Q'))
        .and_then(|(tag, rest)| Some((tag, rest.strip_prefix(": ")?)))
    {
        let clear = item.is_some() || tag[1..].parse::<u64>().is_ok_and(|number| number >= 5);
        let one = crate::transcript::open_questions::tags_answered_in_words(text).len() == 1;
        if !clear || !one || js_trim(words).is_empty() {
            return None;
        }
        let done = js_trim(words) == "Done";
        let icon = if done { "todo" } else { "question" };
        return Some(reply(icon, tag.to_string(), "", words, done));
    }
    let item = item?;
    (rest == ": Done").then(|| reply("todo", item.to_string(), "", "Done", true))
}

/// The keys in `replyCards` the chip of `change` and its items look up, each with the work item to
/// fall back on.
pub fn references(change: &PageChange) -> Vec<(&str, &str)> {
    let Some(reply) = &change.reply else {
        return Vec::new();
    };
    std::iter::once((reply.reference.as_str(), reply.item.as_str()))
        .chain(reply.items.iter().flat_map(references))
        .filter(|(reference, _)| !reference.is_empty())
        .collect()
}
