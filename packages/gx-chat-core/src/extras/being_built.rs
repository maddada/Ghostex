//! "In progress" in a coordinator's Inbox (called "Being built" in the code and on the wire): the
//! running tasks and the Live pages the user asked for that are not shown yet, from gxserver's `work.beingBuilt` (server/src/coordinators/coming_pages.rs). The dock gets
//! one row with its count beside Snoozed and Recent (`dock_value`); a click opens (`open`: the
//! group folds open in place on the desktop, a sheet on the phone) the list with
//! each page's state dot, title and short age, the worker's latest progress line, and Restart and
//! Drop on a stopped one. A click on a row opens the user's whole message the page was asked in
//! (gxserver's `request`) in the Inbox's floating panel (being_built_reading.rs).
//!
//! CDXC:Coordinators 2026-12-06 SEE-ALSO: the user's decision lives in
//! server/src/coordinators/coming_pages.rs. Drawn by apps/desktop/src/app/native_chat/being_built.rs
//! (the GPUI web build too) and apps/mobile/app/src/chat/native/cards/BeingBuilt.tsx, which only
//! lay out what this gives.

use crate::session::sends;
use serde_json::{json, Value};

use crate::state::{ChatContext, ChatState};
use crate::transcript::reference_words::reference_words;

/// What this chat did to the list before gxserver's next frame says so.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct BeingBuiltState {
    /// The list is open: folded open under its row (a sheet on the phone).
    pub open: bool,
    /// The page whose request the floating panel shows ("Read message"; a sheet on the phone).
    pub reading: Option<String>,
    /// Pages dropped here: gone at once.
    pub dropped: std::collections::BTreeSet<String>,
    /// Pages whose Restart was sent to the coordinator: the row says so until the page moves on.
    pub restarted: std::collections::BTreeSet<String>,
    /// Restart messages in flight, by RPC id, with their page.
    pub restart_sends: std::collections::BTreeMap<u64, String>,
    /// Mention messages in flight, by RPC id.
    pub mention_sends: std::collections::BTreeSet<u64>,
}

fn text<'a>(value: &'a Value, key: &str) -> &'a str {
    value.get(key).and_then(Value::as_str).unwrap_or_default()
}

/// The pages gxserver says are being built, without those dropped here.
/// Without the work of a thread whose card waits on the user: that is a row of Pings, and one thing
/// shows once. It comes back here when the card is answered or dismissed.
fn pages(state: &ChatState) -> Vec<&Value> {
    let dropped = &state.extras.panels.being_built.dropped;
    let cards = crate::extras::relayed_approvals::waiting_cards(state);
    let asks = |page: &Value| {
        text(page, "kind") == "work"
            && cards.iter().any(|card| {
                text(card, "sessionId") == text(&page["builder"], "sessionId")
                    && text(card, "projectId") == text(&page["builder"], "projectId")
            })
    };
    crate::extras::work_source::work_of(state)
        .and_then(|work| work["beingBuilt"].as_array())
        .into_iter()
        .flatten()
        .filter(|page| !dropped.contains(text(page, "id")) && !asks(page))
        .collect()
}

fn command(op: &str, id: &str) -> Value {
    json!({ "type": "beingBuilt", "op": op, "id": id })
}

/// "asked 40m ago" / "started 40m ago", "... just now".
fn age_words(verb: &str, now_ms: i64, at_ms: i64) -> String {
    match crate::transcript::message_time::age_label(now_ms, at_ms).as_str() {
        "now" => format!("{verb} just now"),
        age => format!("{verb} {age} ago"),
    }
}

/// The short age at a row's title line: "now", "33m", "23h", "3d".
fn short_age(now_ms: i64, at_ms: i64) -> String {
    crate::transcript::message_time::age_label(now_ms, at_ms)
}

/// One page of the list as the renderers draw it.
///
/// CDXC:Coordinators 2026-12-08 DECISION: User picked A on "Being built row options": "name of the thread doing the work isn't important in most cases so let's hide it" and "the minutes since asked can be moved". A row's grey line (thread name · "asked 33m ago") is gone; a short age ("33m", "2h") sits at the right end of the title line with the agent's icon beside it on task rows. The desktop shows the thread's name, the full "asked 33m ago" and why a stopped page stopped in the age's tooltip (`ageTooltip`); the phone shows neither. `who` and `asked` stay in the JSON for phones from before `age`.
fn entry(state: &ChatState, page: &Value, now_ms: i64) -> Value {
    let id = text(page, "id");
    let restarted = state.extras.panels.being_built.restarted.contains(id);
    let page_state = text(page, "state");
    let stopped = page_state == "stopped" && !restarted;
    let (label, icon) = match page_state {
        "almost" => ("Almost ready", "half"),
        "stopped" if restarted => ("Restart sent", "loader"),
        "stopped" => ("Stopped", "stop"),
        _ => ("In progress", "loader"),
    };
    let builder = &page["builder"];
    let by_coordinator = text(builder, "kind") == "coordinator";
    let who = if by_coordinator {
        match state.core.title.as_deref().map(str::trim) {
            Some(title) if !title.is_empty() => format!("{title} (your coordinator)"),
            _ => "Your coordinator".to_string(),
        }
    } else {
        match text(builder, "title").trim() {
            "" => "Its thread".to_string(),
            title => title.to_string(),
        }
    };
    let is_work = text(page, "kind") == "work";
    let asked_at = crate::extras::work_cards::at_ms(text(page, "askedAt"));
    let asked = asked_at
        .map(|at| age_words(if is_work { "started" } else { "asked" }, now_ms, at))
        .unwrap_or_default();
    let age = asked_at.map(|at| short_age(now_ms, at)).unwrap_or_default();
    let ask = text(page, "ask").trim();
    // gxserver's `now` (absent from an older one, which gets the quoted words as before); on a
    // stopped page it is why it stopped, which a page whose Restart went no longer says.
    let line = match page.get("now").and_then(Value::as_str) {
        Some(now) if restarted && now.trim() == text(page, "why").trim() => String::new(),
        Some(now) => now.trim().to_string(),
        None if ask.is_empty() => String::new(),
        None if is_work => ask.to_string(),
        None => format!("\u{201c}{ask}\u{201d}"),
    };
    // Why a page stopped, in the age's tooltip unless the row's line already says it.
    let why = if stopped && line != text(page, "why").trim() {
        text(page, "why")
    } else {
        ""
    };
    // Your coordinator's own work says nothing extra: no name, only when.
    let named = if by_coordinator { "" } else { who.as_str() };
    let age_tooltip = [
        [named, asked.as_str()]
            .into_iter()
            .filter(|part| !part.is_empty())
            .collect::<Vec<_>>()
            .join(" \u{b7} "),
        why.to_string(),
    ]
    .into_iter()
    .filter(|line| !line.is_empty())
    .collect::<Vec<_>>()
    .join("\n");
    // The user's whole message, when gxserver found it (`request`; absent from an older one).
    let read = page["request"]["blocks"]
        .as_array()
        .is_some_and(|blocks| !blocks.is_empty())
        .then(|| json!({ "label": "Read message", "command": command("read", id) }));
    let (dot, dot_label) = if stopped {
        ("stopped", "Stopped")
    } else if page["waitsOnYou"] == true {
        ("waiting", "Waiting on your answer")
    } else {
        ("running", "Running")
    };
    let buttons = if stopped {
        json!([
            { "label": "Restart", "command": command("restart", id) },
            { "label": "Drop", "command": command("drop", id) },
        ])
    } else {
        json!([])
    };
    json!({
        "id": id,
        "kind": if is_work { "work" } else { "page" },
        "itemRef": text(page, "itemRef"),
        "title": text(page, "title"),
        // A coming Live page's small tag after its title, so it reads apart from the tasks around
        // it (null on a task row).
        "tag": if is_work { Value::Null } else { json!("Page") },
        // The row's second line: the worker's latest progress line (gxserver's `now`), or, from a
        // gxserver before `now`, the brief's quoted words for pages.
        "ask": reference_words(&line),
        "state": if restarted && page_state == "stopped" { "building" } else { page_state },
        "stateLabel": label,
        "stateIcon": icon,
        "stateShown": label != "In progress",
        // CDXC:Coordinators 2026-12-08 DECISION: User picked A "Light touch" + C "State dot" on "Better Being built cards" and "Being built row icon" (Q5, Q6): "A small dot: green while it works, amber when it waits on you (grey when stopped)", knowing it shows a state on rows that are simply being built; then, for the waiting colour, "Pink like other questions": the #f472b6 (#be185d on light) every question waiting on the user takes, not amber. Supersedes the 2026-12-07 "remove this please" for the dot only: a row still shows no "Being built" words. The dot starts the row in place of its icon, the second line is the worker's progress line (pink while it waits on the user), and the row itself opens the message ("Read message" is no longer a button). On the computer that second line is in the title's tooltip since 2026-12-27, as every Inbox row is one line (row_asks.rs); the phone still draws it.
        "dot": dot,
        "dotLabel": dot_label,
        // A click anywhere on the row: the user's message the page was asked in (null when not found).
        "open": read.as_ref().map(|read| read["command"].clone()).unwrap_or(Value::Null),
        // A click on the row when a thread does the work: that thread opens (op `thread`); the
        // renderers fall back to `open` when this is null (no thread, or the coordinator itself).
        "thread": if text(builder, "kind") == "thread"
            && !text(builder, "projectId").is_empty()
            && !text(builder, "sessionId").is_empty()
        {
            command("thread", id)
        } else {
            Value::Null
        },
        "who": who,
        "agent": if by_coordinator { Value::Null } else { builder.get("agent").cloned().unwrap_or(Value::Null) },
        // CDXC:ClaudeCloud 2026-12-30 DECISION: user picked "icon" for how work with a Claude cloud subworker looks: the same orange cloud a cloud row has, beside the worker's own icon, and no words.
        "claudeCloud": builder["claudeCloud"] == true,
        "byCoordinator": by_coordinator,
        // `who` and `asked` are the old grey line; phones from before `age` still draw them.
        "asked": asked,
        "age": age,
        "ageTooltip": age_tooltip,
        "why": why,
        "buttons": buttons,
        "read": read.unwrap_or(Value::Null),
    })
}

/// Live pages currently in the "Updating" state after a user "Ask for changes…" request,
/// shown under In progress on both coordinators and standalone chats (with Open still clickable).
/// Returns `(entries, lowercased_raw_titles)` so `dock_value` can suppress duplicate coming-page
/// rows for the same updating page.
fn updating_page_entries(
    state: &ChatState,
    now_ms: i64,
) -> (Vec<Value>, std::collections::HashSet<String>) {
    let mut out = Vec::new();
    let mut seen_lower = std::collections::BTreeSet::new();
    let mut raw_titles = std::collections::HashSet::new();

    let build_row = |id: &str,
                     title: &str,
                     note: &str,
                     target_title: &str,
                     target_state: &str,
                     computer_name: Option<&str>,
                     at_ms: i64,
                     url: Option<String>|
     -> Value {
        let open_cmd = match url {
            Some(url) => json!({
                "type": "openResource",
                "id": id,
                "page": { "url": url, "title": title, "pageId": id },
            }),
            None => json!({ "type": "openResource", "id": id }),
        };
        let clean_note = crate::transcript::page_change::plain_text(note.trim());
        let subtitle = if target_state == "waiting_computer" {
            match computer_name {
                Some(name) if !name.is_empty() => format!("Waiting for {name}"),
                _ => "Waiting for computer to reconnect".to_string(),
            }
        } else if !clean_note.is_empty() {
            clean_note
        } else if !target_title.is_empty() {
            target_title.to_string()
        } else {
            "Agent revising page".to_string()
        };
        let age = if at_ms > 0 {
            short_age(now_ms, at_ms)
        } else {
            "now".to_string()
        };
        let asked = if at_ms > 0 {
            age_words("requested", now_ms, at_ms)
        } else {
            String::new()
        };
        let age_tooltip = [target_title, asked.as_str()]
            .into_iter()
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join(" \u{b7} ");
        json!({
            "id": format!("updating-page:{id}"),
            "kind": "page",
            "pageId": id,
            "itemRef": "",
            "title": format!("Updating \u{b7} {title}"),
            "tag": "Updating",
            "ask": reference_words(&subtitle),
            "state": "building",
            "stateLabel": "Updating",
            "stateIcon": "loader",
            "stateShown": false,
            "dot": "running",
            "dotLabel": "Updating",
            "open": open_cmd,
            "thread": Value::Null,
            "who": target_title,
            "agent": Value::Null,
            "byCoordinator": false,
            "asked": asked,
            "age": age,
            "ageTooltip": age_tooltip,
            "why": "",
            "buttons": [],
            "read": Value::Null,
        })
    };

    // 1. Optimistic local pending updates first.
    for (lower, pending) in &state.extras.panels.pending_page_updates {
        if state
            .extras
            .panels
            .pending_page_withdrawals
            .contains_key(lower)
        {
            continue;
        }
        let known = state
            .session
            .resource_index
            .view()
            .page_by_id_ignore_ascii_case(&pending.id);
        if pending.from_page && known.is_none() {
            continue;
        }
        seen_lower.insert(lower.clone());
        let trimmed = pending.title.trim().to_ascii_lowercase();
        if !trimmed.is_empty() {
            raw_titles.insert(trimmed);
        }
        let url = crate::questions::open_questions::page_url(state, &pending.id)
            .or_else(|| known.and_then(|e| e.url.clone()));
        out.push(build_row(
            &pending.id,
            &pending.title,
            &pending.note,
            &pending.target_title,
            &pending.target_state,
            pending.computer_name.as_deref(),
            pending.requested_at_ms,
            url,
        ));
    }

    // 2. Server-confirmed updating pages from resource_index.
    let view = state.session.resource_index.view();
    let records = view.records();
    for &idx in view.updating_page_indices() {
        let rec = &records[idx];
        let lower = rec.id.to_ascii_lowercase();
        if !seen_lower.insert(lower.clone())
            || state
                .extras
                .panels
                .pending_page_withdrawals
                .contains_key(&lower)
        {
            continue;
        }
        let Some(upd) = &rec.updating else {
            continue;
        };
        let trimmed = rec.title.trim().to_ascii_lowercase();
        if !trimmed.is_empty() {
            raw_titles.insert(trimmed);
        }
        let url =
            crate::questions::open_questions::page_url(state, &rec.id).or_else(|| rec.url.clone());
        out.push(build_row(
            &rec.id,
            &rec.title,
            &upd.note,
            &upd.target_title,
            &upd.target_state,
            upd.computer_name.as_deref(),
            upd.requested_at_ms,
            url,
        ));
    }
    (out, raw_titles)
}

/// The dock's Being built row and the list it opens: `{label, count, countLabel, open, toggle,
/// panel: {title, subtitle, close, entries}}`, `Null` when nothing is being built (or the server
/// is older and sends no list).
pub fn dock_value(state: &ChatState, context: &ChatContext) -> Value {
    let now_ms = context.now_millis();
    let (updating_entries, updating_titles) = updating_page_entries(state, now_ms);
    let pages: Vec<&Value> = pages(state)
        .into_iter()
        .filter(|p| {
            if text(p, "kind") == "work" {
                return true;
            }
            if text(p, "source") == "updating" && !updating_entries.is_empty() {
                let norm = text(p, "title").trim().to_ascii_lowercase();
                if updating_titles.contains(&norm) {
                    return false;
                }
            }
            true
        })
        .collect();
    if pages.is_empty() && updating_entries.is_empty() {
        return Value::Null;
    }
    let count = pages.len() + updating_entries.len();
    let words = if pages.is_empty() {
        if count == 1 {
            "1 page".to_string()
        } else {
            format!("{count} pages")
        }
    } else if pages.iter().any(|p| text(p, "kind") == "work") {
        if count == 1 {
            "1 item".to_string()
        } else {
            format!("{count} items")
        }
    } else if count == 1 {
        "1 page".to_string()
    } else {
        format!("{count} pages")
    };
    let has_work = pages.iter().any(|p| text(p, "kind") == "work");
    let mut entries: Vec<Value> = updating_entries;
    entries.extend(pages.iter().map(|page| entry(state, page, now_ms)));
    let open = state.extras.panels.being_built.open;
    let reading = state
        .extras
        .panels
        .being_built
        .reading
        .as_deref()
        .and_then(|id| pages.iter().find(|page| text(page, "id") == id))
        .and_then(|page| {
            let asked = crate::extras::work_cards::at_ms(text(page, "askedAt"))
                .map(|at| age_words("asked", now_ms, at))
                .unwrap_or_default();
            crate::extras::being_built_reading::reading_value(state, context, page, asked)
        });
    json!({
        // CDXC:Coordinators 2026-12-08 DECISION: User picked A "Use \"In progress\" in both" on "Inbox \"Being built\" vs Work items \"In progress\"": the Inbox fold is called "In progress", the same name as the Work items panel's section for those running tasks. Coming Live pages stay inside it with a "Page" tag after their title, and a click on a row still opens the message it was asked in. Only the words changed: `beingBuilt` and every other wire name stay, so older phones keep working.
        "label": "In progress",
        "count": count,
        // What a screen reader says for the row.
        "countLabel": format!("{words} in progress"),
        "open": open,
        "toggle": { "type": "beingBuilt", "op": if open { "close" } else { "open" } },
        "panel": {
            "title": "In progress",
            "subtitle": words,
            "note": if has_work {
                "Active tasks and Live pages appear here while running, then move to Statuses when done."
            } else {
                "A page here can't be opened yet; it shows in your Inbox once it is ready."
            },
            "close": { "type": "beingBuilt", "op": "close" },
            "entries": entries,
            // The request "Read message" opened, for the floating panel (a sheet on the phone);
            // null while none is open.
            "reading": reading.unwrap_or(Value::Null),
        },
    })
}

/// `beingBuilt {op, id?}`: open or close the list, Drop a page, or Restart a stopped one (a
/// message to the coordinator asking it to start the page again on the same brief); `read`,
/// `back`, `mention {text}` and `jump` for the message one page was asked in.
pub fn handle(
    state: &mut ChatState,
    context: &ChatContext,
    params: &serde_json::Map<String, Value>,
    mut next_request_id: impl FnMut() -> u64,
) -> Vec<crate::effect::Effect> {
    let field = |name: &str| {
        params
            .get(name)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string()
    };
    let id = field("id");
    prune(state);
    match field("op").as_str() {
        "open" => {
            state.extras.panels.being_built.open = true;
            state.extras.panels.being_built.reading = None;
            state.core.request_publish();
            Vec::new()
        }
        "close" => {
            state.extras.panels.being_built.open = false;
            state.extras.panels.being_built.reading = None;
            state.core.request_publish();
            Vec::new()
        }
        "read" if !id.is_empty() => {
            state.extras.panels.being_built.open = true;
            state.extras.panels.being_built.reading = Some(id);
            state.core.request_publish();
            Vec::new()
        }
        "thread" if !id.is_empty() => {
            let Some(page) = pages(state)
                .into_iter()
                .find(|page| text(page, "id") == id)
                .cloned()
            else {
                return Vec::new();
            };
            let builder = &page["builder"];
            crate::extras::coordinator_threads::open_thread(
                &mut state.extras.panels,
                text(builder, "serverId"),
                text(builder, "projectId"),
                text(builder, "sessionId"),
                next_request_id(),
            )
            .into_iter()
            .collect()
        }
        "back" => {
            state.extras.panels.being_built.reading = None;
            state.core.request_publish();
            Vec::new()
        }
        // Mention's send from the Reply box: the message's reference and the words, to this chat.
        "mention" if !id.is_empty() => {
            let Some(page) = pages(state)
                .into_iter()
                .find(|page| text(page, "id") == id)
                .cloned()
            else {
                return Vec::new();
            };
            let words = field("text");
            let Some(message) =
                crate::extras::being_built_reading::mention(state, context, &page, &words)
            else {
                return Vec::new();
            };
            state.extras.panels.being_built.reading = None;
            let request_id = next_request_id();
            state
                .extras
                .panels
                .being_built
                .mention_sends
                .insert(request_id);
            sends::begin_press_message(state, context, request_id, &message);
            state.core.request_publish();
            vec![crate::effect::Effect::SendRpc {
                request_id,
                method: crate::wire::ChatRpcMethod::SendSessionChatMessage,
                params: Box::new(json!({
                    "text": message,
                    "sendRequestId": format!(
                        "being-built-mention:{}:{id}:{request_id}",
                        state.identity.session_id
                    ),
                })),
            }]
        }
        "jump" if !id.is_empty() => {
            let Some(page) = pages(state)
                .into_iter()
                .find(|page| text(page, "id") == id)
                .cloned()
            else {
                return Vec::new();
            };
            state.extras.panels.being_built.reading = None;
            state.core.request_publish();
            crate::extras::being_built_reading::jump(state, context, &page)
        }
        "drop" if !id.is_empty() => {
            if state.extras.panels.being_built.dropped.contains(&id) {
                return Vec::new();
            }
            let request_id = next_request_id();
            state.extras.panels.board_change_requests.insert(
                request_id,
                crate::state::PendingBoardChange::BeingBuiltDrop { id: id.clone() },
            );
            state.extras.panels.being_built.dropped.insert(id.clone());
            if pages(state).is_empty() {
                state.extras.panels.being_built.open = false;
            }
            state.core.request_publish();
            vec![crate::effect::Effect::SendRpc {
                request_id,
                method: crate::wire::ChatRpcMethod::CoordinatorBoard,
                params: Box::new(json!({
                    "projectId": state.identity.project_id,
                    "sessionId": state.identity.session_id,
                    "op": "beingBuiltDrop",
                    "id": id,
                })),
            }]
        }
        "restart" if !id.is_empty() => {
            let Some(page) = pages(state)
                .into_iter()
                .find(|page| text(page, "id") == id)
                .cloned()
            else {
                return Vec::new();
            };
            if !state.extras.panels.being_built.restarted.insert(id.clone()) {
                return Vec::new();
            }
            let thread = match text(&page["builder"], "globalRef") {
                "" => String::new(),
                reference => format!(" ({reference})"),
            };
            let message = format!(
                "Restart the Live page \u{201c}{}\u{201d} from In progress: its thread{thread} stopped before the page was done. Start it again on the same brief.",
                text(&page, "title")
            );
            let request_id = next_request_id();
            state
                .extras
                .panels
                .being_built
                .restart_sends
                .insert(request_id, id.clone());
            sends::begin_press_message(state, context, request_id, &message);
            state.core.request_publish();
            vec![crate::effect::Effect::SendRpc {
                request_id,
                method: crate::wire::ChatRpcMethod::SendSessionChatMessage,
                params: Box::new(json!({
                    "text": message,
                    "sendRequestId": format!("being-built-restart:{}:{id}", state.identity.session_id),
                })),
            }]
        }
        _ => Vec::new(),
    }
}

/// Takes the answer to a Restart message: nothing when it went, its row back to Stopped with a
/// toast when it did not; a Mention that did not go says so too. `None` when `request_id` is not
/// one.
pub fn settle(
    state: &mut ChatState,
    request_id: u64,
    answer: Result<&Value, String>,
) -> Option<Vec<crate::effect::Effect>> {
    if state
        .extras
        .panels
        .being_built
        .mention_sends
        .remove(&request_id)
    {
        return Some(match answer {
            Ok(_) => Vec::new(),
            Err(_) => vec![crate::effect::Effect::Toast {
                level: "error".to_string(),
                message: "Couldn't send your message. Try again.".to_string(),
            }],
        });
    }
    let id = state
        .extras
        .panels
        .being_built
        .restart_sends
        .remove(&request_id)?;
    Some(match answer {
        Ok(_) => Vec::new(),
        Err(_) => {
            state.extras.panels.being_built.restarted.remove(&id);
            state.core.request_publish();
            vec![crate::effect::Effect::Toast {
                level: "error".to_string(),
                message: "Couldn't send Restart to the coordinator. Try again.".to_string(),
            }]
        }
    })
}

/// Forgets what this chat did to pages gxserver no longer lists (shown, dropped, moved on).
pub fn prune(state: &mut ChatState) {
    let listed: std::collections::BTreeSet<String> = crate::extras::work_source::work_of(state)
        .and_then(|work| work["beingBuilt"].as_array())
        .into_iter()
        .flatten()
        .filter(|page| text(page, "state") == "stopped")
        .map(|page| text(page, "id").to_string())
        .collect();
    let all: std::collections::BTreeSet<String> = crate::extras::work_source::work_of(state)
        .and_then(|work| work["beingBuilt"].as_array())
        .into_iter()
        .flatten()
        .map(|page| text(page, "id").to_string())
        .collect();
    let panels = &mut state.extras.panels.being_built;
    panels.dropped.retain(|id| all.contains(id));
    if panels.reading.as_ref().is_some_and(|id| !all.contains(id)) {
        panels.reading = None;
    }
    // A restarted page that is no longer stopped has moved on.
    panels.restarted.retain(|id| listed.contains(id));
}
