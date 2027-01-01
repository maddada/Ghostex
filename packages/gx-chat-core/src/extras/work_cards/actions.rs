use super::*;
use ghostex_gx_protocol::snooze;

/// The chips under an item card: the threads on it, its steps, what it asks of the user, its
/// links. Never "You" or "Coordinator": the card's status already says whose turn it is.
///
/// CDXC:Coordinators 2026-11-10 DECISION:
/// User (Q2205 "A. Quiet links with the agent's logo"): each part of the bottom line is its own
/// quiet link at the chat's text size, the thread with its agent's logo, a GitHub PR or issue with
/// its state, a file, the steps, wrapping to a second line and never cut. "make sure fonts in the
/// card are all same as font of chat, use other stuff to differentiate not font size".
///
/// CDXC:Coordinators 2026-11-10 DECISION:
/// User (Q2167), of the first cards: "i don't like the tags u have shown at the bottom pls remove
/// the border and make them look better also i don't know wtf is You there, just remove it". The
/// chips are an icon and muted words with no outline or fill (the renderers), and an owner shows
/// only where it says something the card does not: which thread has the work.
pub fn item_chips(item: &Value, now_ms: i64) -> Vec<Value> {
    let mut chips = Vec::new();
    if !matches!(text(item, "status"), "finished" | "dropped") {
        if let Some(thread) = usage_limit_thread(item) {
            let (label, tone, tip) = usage_limit_pill(thread, now_ms);
            chips.push(json!({
                "kind": "usageLimit",
                "label": label,
                "tone": tone,
                "title": tip,
                "command": {
                    "type": "openCoordinatorThread",
                    "serverId": text(thread, "serverId"),
                    "projectId": text(thread, "projectId"),
                    "sessionId": text(thread, "sessionId"),
                },
            }));
        }
    }
    for thread in item["threads"].as_array().into_iter().flatten() {
        let title = text(thread, "title");
        if title.is_empty() {
            continue;
        }
        chips.push(json!({
            "kind": "thread",
            "label": title,
            // Its agent's logo (Q2205 A).
            "agentIcon": crate::transcript::agent_message_card::agent_icon(text(thread, "agent"), ""),
            "command": {
                "type": "openCoordinatorThread",
                "serverId": text(thread, "serverId"),
                "projectId": text(thread, "projectId"),
                "sessionId": text(thread, "sessionId"),
            },
        }));
    }
    let total = item["steps"]["total"].as_u64().unwrap_or(0);
    if total > 0 {
        chips.push(json!({
            "kind": "steps",
            "label": format!(
                "{} of {}",
                item["steps"]["done"].as_u64().unwrap_or(0),
                ghostex_gx_protocol::plural(total, "step", "steps")
            ),
        }));
    }
    let open = item["asks"]
        .as_array()
        .into_iter()
        .flatten()
        // A snoozed ask waits in Later until its snooze ends, so it is not "for you" meanwhile.
        .filter(|ask| {
            ask["open"] == true
                && !at_ms(text(ask, "snoozedUntil")).is_some_and(|until| until > now_ms)
        })
        .count();
    if open > 0 && !matches!(text(item, "status"), "needs" | "blocked") {
        chips.push(json!({ "kind": "question", "label": format!("{open} for you") }));
    }
    for link in item["links"].as_array().into_iter().flatten() {
        let url = text(link, "url");
        let kind = text(link, "kind");
        // A GitHub PR or issue: GitHub's mark, its number and its state in the state's colour
        // (the board chips' `link_tone`), whichever way the link came (Q2205 A).
        let mut chip = if matches!(kind, "pr" | "issue") {
            json!({
                "kind": "github",
                "label": text(link, "label"),
                "state": text(link, "state"),
                "tone": crate::extras::coordinator_board::link_tone(link),
            })
        } else {
            let raw_label = text(link, "label");
            let label = match visual_page_id_of(url) {
                Some(page_id)
                    if raw_label.trim().is_empty()
                        || raw_label.trim().eq_ignore_ascii_case(&page_id) =>
                {
                    "Live page"
                }
                _ => raw_label,
            };
            json!({ "kind": if kind == "link" { "file" } else { "link" }, "label": label })
        };
        if !url.is_empty() {
            chip["command"] = json!({ "type": "openMarkdownLink", "href": url });
        }
        chips.push(chip);
    }
    chips
}

/// A file or link an ask's steps are in, as a chip that opens it.
fn steps_chip(steps: &str) -> Value {
    let name = steps
        .trim_end_matches('/')
        .rsplit('/')
        .next()
        .filter(|name| !name.is_empty())
        .unwrap_or(steps);
    json!({
        "kind": "file",
        "label": name,
        "command": { "type": "openMarkdownLink", "href": steps },
    })
}

/// The clock time of an ISO moment, as the transcript words its stamps ("1:48 AM").
pub(super) fn clock(at: i64, context: &ChatContext) -> String {
    crate::transcript::message_time::message_time(Some(at), context)["label"]
        .as_str()
        .unwrap_or_default()
        .to_string()
}

/// Whether an ask with no answers is a question the user answers in words, not a step they do.
///
/// CDXC:Coordinators 2026-12-25 DECISION:
/// User, of Inbox cards that asked something with only a Done button ("again another card that
/// starts weird.. i dont get this issue"): Done is only for something the user does by hand, never
/// the only answer to a question. A question with no choices (`--free-text`) has Reply alone.
pub(crate) fn asks_a_question(title: &str) -> bool {
    title
        .trim()
        .trim_end_matches(['"', '\'', ')', '*', '_', '`', ' '])
        .ends_with(['?', '\u{ff1f}'])
}

/// An open ask's buttons: its one-click answers, or Done for a step the user does. Each records the answer
/// with gxserver once and then tells the coordinator ("W3 Q2: Now"), as a board card's answer
/// does (`coordinator_board::answer`).
///
/// A pick-several ask's (`item ask --multiple`) buttons each say `multiple`: the clients fold them
/// into one Choices menu with a box per answer and a Send that answers with every ticked one
/// (`picks` on [`coordinator_board::answer`](crate::extras::coordinator_board::answer)), and each ticked
/// one sent from here reads picked.
fn ask_buttons(item: &Value, ask: &Value, key: &str, picked: Option<&str>) -> Vec<Value> {
    let reference = text(item, "ref");
    let tag = text(ask, "tag");
    let multiple = ask["multiple"] == true;
    let sent_here = |label: &str| {
        picked == Some(label)
            || (multiple
                && picked.is_some_and(|picked| several_picks(picked).any(|one| one == label)))
    };
    let button = |label: &str, recommended: bool| {
        json!({
            "label": label,
            "recommended": recommended,
            "multiple": multiple,
            "picked": sent_here(label),
            "command": {
                "type": "coordinatorBoardAnswer",
                "key": key,
                "item": reference,
                "ask": tag,
                "label": label,
                "text": format!("{reference} {tag}: {label}"),
            },
        })
    };
    let answers = ask["answers"].as_array().cloned().unwrap_or_default();
    if answers.is_empty() {
        if asks_a_question(text(ask, "text")) {
            return Vec::new();
        }
        return vec![button("Done", false)];
    }
    answers
        .iter()
        .map(|choice| {
            let mut answer = button(text(choice, "label"), choice["recommended"] == true);
            // `item ask --answer-detail`: the answer's short description, behind an "i" on its
            // button (CDXC:Coordinators 2026-12-12 in server/src/session_needs_you/answer_details.rs).
            if let Some(description) = choice["detail"]
                .as_str()
                .filter(|description| !description.trim().is_empty())
            {
                answer["description"] = json!(description);
            }
            answer
        })
        .collect()
}

/// The key that locks a Needs you item's Done (its one answer when it asks no open question), or
/// `None` when it asks one or does not need the user. It names the item's last change, so once the
/// coordinator changes the item its Done is offered afresh.
///
/// CDXC:Coordinators 2026-11-10 DECISION:
/// User, of a Needs you item with no question whose card had only Show in chat and Mention: "why
/// don't i see a button to say All good on this task???? please fix for always". Every Needs you
/// item with no open question has Done, in the answers' look, on its Work panel card, Columns card
/// and dock row; a click tells the coordinator "W7: Done", and Reply stays for anything else.
pub(crate) fn done_answer_key(item: &Value) -> Option<String> {
    let asks_open = item["asks"]
        .as_array()
        .into_iter()
        .flatten()
        .any(|ask| ask["open"] == true);
    // A Needs you item promoted because an attached thread genuinely needs the user never gets a
    // bare Done button: it renders its thread-wait row with a direct Open action instead (Q4477).
    let thread_waiting = waiting_user_thread(item).is_some();
    // Once Done is recorded (`saidDone`), the row clears from Needs you even against an older
    // remote gxserver that kept status as `needs`.
    let already_done = item["saidDone"] == true;
    (text(item, "kind") == "item"
        && text(item, "status") == "needs"
        && !asks_open
        && !thread_waiting
        && !already_done
        // An older gxserver's 24 hour reminder of a question: the question's own card reminds
        // (server/src/coordinators/question_waits.rs).
        && text(item, "escalatedAsk").is_empty())
    .then(|| format!("work-done:{}", text(item, "ref")))
}

/// A Needs you item's Done button (`done_answer_key`), as an ask's answer buttons are built.
pub(super) fn done_button(item: &Value, key: &str) -> Value {
    let reference = text(item, "ref");
    json!({
        "label": "Done",
        "recommended": false,
        "picked": false,
        "command": {
            "type": "coordinatorBoardAnswer",
            "key": key,
            "item": reference,
            "label": "Done",
            "text": format!("{reference}: Done"),
        },
    })
}

/// The answers a pick-several ask's Send gave ("macOS, Windows"), one at a time.
fn several_picks(picked: &str) -> impl Iterator<Item = &str> {
    picked.split(", ").map(str::trim)
}

/// The words a Reply sent for an ask from here: this client's pick when it is none of the ask's
/// own answers (nor, on a pick-several ask, a list of them), "" otherwise.
pub(super) fn replied_words(ask: &Value, picked: Option<&str>) -> String {
    let Some(picked) = picked else {
        return String::new();
    };
    let offered = |label: &str| {
        ask["answers"]
            .as_array()
            .into_iter()
            .flatten()
            .any(|answer| text(answer, "label") == label)
    };
    let preset = offered(picked)
        || (ask["multiple"] == true && several_picks(picked).all(|one| offered(one)));
    if preset || (picked == "Done" && ask["answers"].as_array().is_none_or(Vec::is_empty)) {
        String::new()
    } else {
        picked.to_string()
    }
}

/// The other lines of work that wait on an ask's answer (`item wait W8 --on Q12`), as
/// `[{title, ref, command}]` where the command shows that item in the Work panel.
pub(super) fn waited_by(items: &[&Value], own: &Value, tag: &str) -> Value {
    if tag.is_empty() {
        return json!([]);
    }
    Value::Array(
        items
            .iter()
            .filter(|other| text(other, "ref") != text(own, "ref"))
            .filter(|other| !matches!(text(other, "status"), "finished" | "dropped"))
            .filter(|other| {
                other["waits"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .any(|wait| text(wait, "on").eq_ignore_ascii_case(tag) && wait["open"] != false)
            })
            .map(|other| {
                json!({
                    "title": text(other, "title"),
                    "ref": text(other, "ref"),
                    "command": { "type": "jumpToWorkCard", "key": text(other, "key") },
                })
            })
            .collect(),
    )
}

/// The work items an ask belongs to or holds up, as the small pills that lead an opened row's
/// answers: its own item in its own state, then each item that waits on its answer in the blocked
/// state (`waited_by`). Each pill shows a dot in its state's colour and a short id (the `#579` an
/// item's title starts with, else its `W7`); `tip` is what hovering (a long press on the phone)
/// reads, and `command` opens the item in the Work panel.
///
/// CDXC:Coordinators 2026-11-12 DECISION:
/// User, picking "B. At the start of the answers" for the line under an opened row's title: "has
/// to be pills looking, and small, only show id (hover to read which work item), and show dot
/// color for each one before the id in the pill. for example red dot for waiting on answer (like
/// it's blocked on it)".
pub(crate) fn item_pills(items: &[&Value], item: &Value, tag: &str) -> Value {
    let pill = |other: &Value, state: &str, tip: String| {
        json!({
            "id": short_item_id(other),
            "title": text(other, "title"),
            "state": state,
            "tip": tip,
            "command": { "type": "jumpToWorkCard", "key": text(other, "key") },
        })
    };
    let own_state = text(item, "status");
    let own_words = if own_state == "waiting" {
        let waits = waits_line_in(item, items);
        if waits.is_empty() {
            status_label(own_state).to_string()
        } else {
            waits
        }
    } else {
        status_label(own_state).to_string()
    };
    let mut pills = vec![pill(
        item,
        own_state,
        if own_words.is_empty() {
            text(item, "title").to_string()
        } else {
            format!("{} \u{b7} {own_words}", text(item, "title"))
        },
    )];
    for other in waited_by(items, item, tag).as_array().into_iter().flatten() {
        let Some(found) = items
            .iter()
            .find(|candidate| text(candidate, "ref") == text(other, "ref"))
        else {
            continue;
        };
        pills.push(pill(
            found,
            "blocked",
            format!("{} \u{b7} Waits on this answer", text(found, "title")),
        ));
    }
    Value::Array(pills)
}

/// An item's id as its pill shows it: the `#579` its title starts with, else its `W7`.
fn short_item_id(item: &Value) -> String {
    let title = text(item, "title");
    let digits: String = title
        .strip_prefix('#')
        .map(|rest| rest.chars().take_while(char::is_ascii_digit).collect())
        .unwrap_or_default();
    if digits.is_empty() {
        text(item, "ref").to_string()
    } else {
        format!("#{digits}")
    }
}

/// Looks up `(version, server_snoozed_until)` for a work ask (`work-ask:<ref>:<tag>`) or to-do
/// (`needs-you:<tag>`), so optimistic Snooze / Unsnooze entries bind to that exact ask version and
/// hold Unsnooze until the server clears or replaces `snoozedUntil`.
pub(crate) fn ask_snooze_meta(state: &ChatState, key: &str) -> (String, Option<String>) {
    if let Some(tag) = key.strip_prefix("needs-you:") {
        if let Some(item) = state
            .session
            .needs_you
            .as_ref()
            .and_then(|value| value["items"].as_array())
            .and_then(|items| items.iter().find(|item| text(item, "tag") == tag))
        {
            let until = text(item, "snoozedUntil");
            return (
                text(item, "askedAt").to_string(),
                (!until.is_empty()).then(|| until.to_string()),
            );
        }
        return (String::new(), None);
    }
    if let Some(rest) = key.strip_prefix("work-ask:") {
        if let Some((reference, tag)) = rest.split_once(':') {
            if let Some(ask) = work_of(state)
                .and_then(|work| work["items"].as_array())
                .and_then(|items| items.iter().find(|item| text(item, "ref") == reference))
                .and_then(|item| item["asks"].as_array())
                .and_then(|asks| {
                    asks.iter()
                        .find(|ask| text(ask, "tag") == tag && ask["open"] == true)
                })
            {
                let until = text(ask, "snoozedUntil");
                return (
                    text(ask, "askedAt").to_string(),
                    (!until.is_empty()).then(|| until.to_string()),
                );
            }
        }
    }
    (String::new(), None)
}

/// Delivery salt for a `work-done:<ref>` completion: combines the item's current `at` timestamp
/// with the client's monotonic completion generation so reopening an item and pressing Done again
/// produces a distinct `sendRequestId` while retries of the same completion reuse the captured id.
pub(crate) fn done_delivery_salt(state: &ChatState, key: &str, generation: u64) -> String {
    let Some(reference) = key.strip_prefix("work-done:") else {
        return String::new();
    };
    let at = work_of(state)
        .and_then(|work| work["items"].as_array())
        .and_then(|items| items.iter().find(|item| text(item, "ref") == reference))
        .map(|item| text(item, "at"))
        .unwrap_or_default();
    if at.is_empty() {
        format!("g{generation}")
    } else {
        format!("{at}-g{generation}")
    }
}

/// Looks up the current version fingerprint (`askedAt` / `sentAt` / `at`) for any board/Inbox
/// answer key so optimistic entries bind to that exact item version.
pub(crate) fn item_version_for_key(state: &ChatState, key: &str) -> String {
    if let Some(tag) = key.strip_prefix("needs-you:") {
        return state
            .session
            .needs_you
            .as_ref()
            .and_then(|value| value["items"].as_array())
            .and_then(|items| items.iter().find(|item| text(item, "tag") == tag))
            .map(|item| text(item, "askedAt").to_string())
            .unwrap_or_default();
    }
    if let Some(id) = key.strip_prefix("status-note:") {
        return state
            .session
            .needs_you
            .as_ref()
            .and_then(|value| value["statuses"].as_array())
            .and_then(|rows| {
                rows.iter()
                    .find(|note| text(note, "id").eq_ignore_ascii_case(id))
            })
            .map(|note| text(note, "sentAt").to_string())
            .unwrap_or_default();
    }
    if let Some(rest) = key.strip_prefix("work-ask:") {
        if rest.contains(':') {
            return open_ask(state, key)
                .map(|ask| text(ask, "askedAt").to_string())
                .unwrap_or_default();
        }
    }
    String::new()
}

/// The open ask a `work-ask:W3:Q2` card key names.
pub(crate) fn open_ask<'a>(state: &'a ChatState, key: &str) -> Option<&'a Value> {
    let (reference, tag) = key.strip_prefix("work-ask:")?.split_once(':')?;
    work_of(state)?["items"]
        .as_array()?
        .iter()
        .find(|item| text(item, "ref") == reference)?["asks"]
        .as_array()?
        .iter()
        .find(|ask| text(ask, "tag") == tag && ask["open"] == true)
}

/// Whether an open ask or to-do is snoozed now: gxserver's `snoozedUntil`, or a snooze/unsnooze
/// sent from here (version-bound, held until server confirms — no fixed-duration timer).
pub(crate) fn snoozed(ask: &Value, key: &str, state: &ChatState, now_ms: i64) -> bool {
    let ask_version = text(ask, "askedAt");
    let server_until = text(ask, "snoozedUntil");
    if let Some(entry) = state.extras.panels.work_snoozed.get(key) {
        let same_version =
            entry.version.is_empty() || ask_version.is_empty() || entry.version == ask_version;
        if same_version {
            match entry.until_ms {
                Some(until) => return until > now_ms,
                None => {
                    // Optimistic Unsnooze: hold while RPC is in flight or while the server still
                    // reports the exact `snoozedUntil` we unsnoozed (or any value if we had none).
                    if entry.in_flight
                        || entry.replaced_server_until.is_none()
                        || entry.replaced_server_until.as_deref() == Some(server_until)
                    {
                        return false;
                    }
                }
            }
        }
    }
    at_ms(server_until).is_some_and(|until| until > now_ms)
}

/// Whether an open work ask or to-do is only a reminder: gxserver marked it `reminder: true`
/// (Ghostex re-filed it, or its snooze ended), or a snooze on it ended by the clock before
/// gxserver's next frame. Its row carries `reminder: true` and every Inbox draws a clock in place
/// of its question or page mark (desktop work_cards/look.rs `row_mark`, phone WorkCards.tsx).
/// An Unsnooze sent from here brings a row back as it was, not as a reminder.
///
/// CDXC:Coordinators 2026-12-07 DECISION:
/// User: "please in the inbox if a ping comes in that's just a reminder give it a clock icon not a
/// page/question icon please". The reminder is decided from what gxserver sends
/// (server/src/session_needs_you/store.rs `REMINDER_KIND`); no client guesses from the words.
pub(crate) fn reminder_of(ask: &Value, key: &str, state: &ChatState, now_ms: i64) -> bool {
    if ask["reminder"] == true {
        return true;
    }
    if snoozed(ask, key, state, now_ms) {
        return false;
    }
    let ask_version = text(ask, "askedAt");
    if let Some(entry) = state.extras.panels.work_snoozed.get(key) {
        let same_version =
            entry.version.is_empty() || ask_version.is_empty() || entry.version == ask_version;
        if same_version {
            return match entry.until_ms {
                None => false,
                Some(until) => until > 0 && until <= now_ms,
            };
        }
    }
    at_ms(text(ask, "snoozedUntil")).is_some_and(|until| until <= now_ms)
}

/// Whether a waiting form or page is back from a snooze that ended (gxserver's
/// `remindedQuestionIds`, or its `laterQuestionUntil` end passing before the next frame): a
/// reminder, as [`reminder_of`] says of an ask.
pub(crate) fn question_reminded(state: &ChatState, id: &str, now_ms: i64) -> bool {
    state
        .session
        .reminded_question_ids
        .iter()
        .any(|known| known == id)
        || crate::questions::later::later_until(state, id).is_some_and(|until| until <= now_ms)
}

/// When a snoozed ask, to-do, form or page comes back, as its dock row says it: "back in 40m",
/// "back in 5h", "back in 2d", or "Indefinitely" for one with no end.
pub(crate) fn back_in(until: i64, now_ms: i64) -> String {
    match time_left(until, now_ms) {
        Some(left) => format!("back in {left}"),
        None => snooze::INDEFINITE_ROW_LABEL.to_string(),
    }
}

/// How long a snooze still runs ("40m", "5h", "2d"); `None` for one with no end.
pub(crate) fn time_left(until: i64, now_ms: i64) -> Option<String> {
    if snooze::is_indefinite(until) {
        return None;
    }
    let minutes = ((until - now_ms).max(0) + 59_999) / 60_000;
    Some(if minutes < 60 {
        format!("{}m", minutes.max(1))
    } else if minutes < 48 * 60 {
        format!("{}h", (minutes + 30) / 60)
    } else {
        format!("{}d", (minutes + 720) / 1440)
    })
}

/// When a snoozed work ask or to-do comes back: a snooze sent from here, else gxserver's `snoozedUntil`.
pub(crate) fn snooze_end(ask: &Value, key: &str, state: &ChatState) -> i64 {
    state
        .extras
        .panels
        .work_snoozed
        .get(key)
        .and_then(|entry| entry.until_ms)
        .filter(|until| *until > 0)
        .into_iter()
        .chain(at_ms(text(ask, "snoozedUntil")))
        .max()
        .unwrap_or(0)
}

/// A Snooze's lengths for `command` (gx-protocol snooze.rs, the one list every menu shows).
pub(crate) fn snooze_choices(command: Value) -> Value {
    snooze::menu_rows(&command)
}

/// An ask's card: its question, what waits on it, the work it belongs to, and its buttons while
/// open; folded once settled (its answer whole in `foldOutcome`).
pub(super) fn ask_card(
    item: &Value,
    ask: &Value,
    picked: Option<&str>,
    at: i64,
    now_ms: i64,
    context: &ChatContext,
) -> Value {
    let reference = text(item, "ref");
    let tag = text(ask, "tag");
    let key = format!("work-ask:{reference}:{tag}");
    let open = ask["open"] == true && picked.is_none();
    let answered: String = text(ask, "answered").chars().take(200).collect();
    let line = if ask["holds"] == true {
        format!("{} waits on this", text(item, "title"))
    } else {
        "Nothing waits on it".to_string()
    };
    let mut ask_chips = vec![json!({ "kind": "item", "label": text(item, "title") })];
    if !text(ask, "steps").is_empty() {
        ask_chips.push(steps_chip(text(ask, "steps")));
    }
    let ask_status = if ask["holds"] == true {
        "blocked"
    } else {
        "needs"
    };
    let buttons = if open || (picked.is_some() && ask["open"] == true) {
        ask_buttons(item, ask, &key, picked)
    } else {
        Vec::new()
    };
    let snooze = snooze_choices(
        json!({ "type": "snoozeWorkAsk", "key": key, "item": reference, "ask": tag }),
    );
    // Dismiss, one word for taking it off for good (the user's "Dismiss is the same thing as
    // Cancel"). It sends the coordinator nothing: gxserver tells it with its next message
    // (server/src/session_chat_dismissed.rs, where the decision lives).
    let cancel = json!({
        "type": "coordinatorBoardAnswer",
        "op": "cancel",
        "key": key,
        "item": reference,
        "ask": tag,
        "label": "Discarded",
    });
    // Mark answered in its ⋯ menu: answered in the chat box already, so it closes as a Reply
    // does, with words that say where (the CDXC:Coordinators 2026-11-16 DECISION on
    // `questions::later::mark_answered`).
    let mark_answered = json!({
        "type": "coordinatorBoardAnswer",
        "op": "reply",
        "key": key,
        "item": reference,
        "ask": tag,
        "label": "Answered in chat",
        "text": format!("{reference} {tag}: I answered this in the chat."),
    });
    json!({
        "snooze": if open { snooze } else { Value::Null },
        "cancel": if open { cancel } else { Value::Null },
        "markAnswered": if open { mark_answered } else { Value::Null },
        "key": key,
        "kind": "ask",
        "folded": ask["open"] != true,
        "ref": reference,
        "title": text(ask, "text"),
        // Its longer explanation under the short title (`item ask --detail`), "" for none.
        "body": crate::transcript::native_markdown::ask_markdown(&super::without_live_page_line(text(ask, "detail"))),
        "status": ask_status,
        "statusLabel": status_label(ask_status),
        "tag": tag,
        "holds": ask["holds"] == true,
        "line": line,
        "chips": ask_chips,
        "buttons": buttons,
        "multiple": ask["multiple"] == true,
        "busy": picked.is_some() && ask["open"] == true,
        // A settled ask's line: a check once answered or done.
        "foldStatus": if ask["open"] == true { ask_status } else { "finished" },
        "answered": answered,
        "foldText": format!("{tag} \u{b7} {}", text(ask, "text")),
        "foldOutcome": if answered.is_empty() { "Answered".to_string() } else { answered.clone() },
        "age": crate::transcript::message_time::age_label(now_ms, at),
        "time": clock(at, context),
    })
}
