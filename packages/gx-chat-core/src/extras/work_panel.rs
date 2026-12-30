//! The Work panel: a coordinator's work items (`coordinatorThreads.work`, server/src/coordinators/
//! work.rs) laid out for the panel the Board pill opened, which it replaces. One row per line of
//! work, grouped by who has the ball in the six statuses, Needs you first; what the user is asked
//! is a row of its own under Needs you (Blocked when it holds the work up), naming the work it
//! belongs to, with its answer buttons or Done; threads on no item keep a row of their own.
//!
//! The rows are written in the shape gxserver sends the board's rows, so `coordinator_board`
//! words, caps, folds, counts and menus them exactly as it did the board, and every renderer draws
//! them with the board's own panel, columns, drag and menus.
//!
//! CDXC:Coordinators 2026-11-10 DECISION:
//! User, on the work items design page (Q2092 "B", Q2093 six statuses, Q2096 "replace"): the Board
//! pill becomes Work, "one row per line of work, grouped by who has the ball", Needs you first.
//! The groups are Needs you, Blocked, Moving, Waiting, Later and Finished today; Waiting, Later and
//! Finished stay folded. Needs you lists what the user can do, each naming the work it belongs to
//! and whether it holds it up; a row in Moving says who is on it, its steps and how many things
//! it asks of the user. Chores never show (Q2094). Rows keep the board's group ids (`hold` is
//! Waiting, `done` Finished) so the renderers' glyphs and colours carry over.
//! SEE-ALSO: packages/gx-chat-core/src/extras/coordinator_board/ (the wording, folds and menus),
//! packages/gx-chat-core/src/extras/work_cards/cards.rs (the same items as cards in the chat).

use ghostex_gx_protocol::snooze;
use serde_json::{json, Map, Value};

use crate::extras::work_cards::{owner_words, waits_line_in};
use crate::transcript::reference_words::{pieces_value, reference_pieces, words_of};

/// One constant for the group name of items waiting on the user.
pub const ASKS_GROUP_NAME: &str = "Pings";
pub const ASKS_GROUP_SINGULAR: &str = "ping";
pub const ASKS_GROUP_PLURAL: &str = "pings";
/// Dock header label and full name for tooltips and notifications.
pub const INBOX_NAME: &str = "Inbox";
pub const INBOX_FULL_NAME: &str = "Session Inbox";

/// The one fold at the panel's bottom that holds the groups the user has no part in, by the id its
/// open state is kept under (`toggleCoordinatorBoardGroup`).
///
/// CDXC:Coordinators 2026-12-30 DECISION:
/// User, of the Work panel beside the chat: "please let's show eveyrting in the inbox inside this
/// work panel and collapse to hide the stuff at the bottom like not being worked on waiting later
/// those are more for the agent". The docked panel's top is the whole Inbox (`in_inbox` says which
/// groups it already lists; apps/desktop/src/app/native_chat/work_cards/panel_inbox.rs draws it),
/// and these groups sit under it in one line, folded until clicked, each still folded inside.
/// Supersedes 2026-12-09, which left the asks and blocked work to the panel's own cards and the
/// rest of the Inbox on the chat box.
pub const AGENT_FOLD: &str = "agent";
pub const AGENT_FOLD_LABEL: &str = "For the agent";

/// Whether `group` sits inside the bottom fold ([`AGENT_FOLD`]).
pub fn in_agent_fold(group: &str) -> bool {
    matches!(group, "idle" | "hold" | "later" | "done")
}

/// Whether the Inbox lists everything `group` holds, so a panel that shows the Inbox leaves the
/// group out: what waits on the user and blocked work are pings. What is in progress is there only
/// when gxserver sends it (`beingBuilt`), which it does for a coordinator, not for an ordinary
/// session's own items.
pub fn in_inbox(group: &str, work: &Value) -> bool {
    match group {
        "needs" | "blocked" => true,
        "moving" => work["beingBuilt"]
            .as_array()
            .is_some_and(|entries| !entries.is_empty()),
        _ => false,
    }
}

/// Count label for the Pings group: "1 ping", "2 pings".
pub fn asks_count_label(count: usize) -> String {
    if count == 1 {
        format!("1 {ASKS_GROUP_SINGULAR}")
    } else {
        format!("{count} {ASKS_GROUP_PLURAL}")
    }
}

/// Overflow count label for hidden rows needing the user: "1 more ping", "2 more pings".
pub fn asks_more_label(count: usize) -> String {
    if count == 1 {
        format!("1 more {ASKS_GROUP_SINGULAR}")
    } else {
        format!("{count} more {ASKS_GROUP_PLURAL}")
    }
}

/// The groups, in the order the panel lists them: the board's ids, the Work panel's titles.
pub const WORK_GROUPS: [(&str, &str); 7] = [
    ("needs", ASKS_GROUP_NAME),
    ("blocked", "Blocked"),
    // CDXC:Coordinators 2026-11-10 DECISION:
    // User: "Please don't say Moving say In Progress. Moving isn't clear to me" (and on 2026-11-07, of
    // the board: "rename to in progress please"). Wherever the user reads it, the `moving` status is
    // "In progress"; the stored value stays `moving` and `--status` takes `moving` or `in-progress`.
    ("moving", "In progress"),
    // CDXC:Coordinators 2026-11-11 DECISION:
    // User: "the user should have accurate statuses in the work board/list always!" An item the
    // coordinator calls In progress that nobody is on (no thread working, waiting on the user or
    // owing work, and not changed by the coordinator in its current or last turn) is gxserver's
    // `idle` (server/src/coordinators/turns.rs): listed here under In progress, folded, with its
    // last line, and left out of every "in progress" count. A core from before reads `idle` as
    // Later.
    ("idle", "Not being worked on"),
    ("hold", "Waiting"),
    ("later", "Later"),
    ("done", "Finished today"),
];

/// Groups folded until the reader opens them.
pub fn folded_by_default(group: &str) -> bool {
    matches!(group, "idle" | "hold" | "later" | "done")
}

fn text<'a>(value: &'a Value, key: &str) -> &'a str {
    value.get(key).and_then(Value::as_str).unwrap_or_default()
}

/// The board group a status is listed under.
fn group_of(status: &str) -> &'static str {
    match status {
        "needs" => "needs",
        "blocked" => "blocked",
        "moving" => "moving",
        "idle" => "idle",
        "waiting" => "hold",
        "finished" => "done",
        _ => "later",
    }
}

/// An item's own chips after the board's: usage-limit reset pill (when paused on a limit), who
/// has the ball, its steps, what it asks of the user (its open asks not snoozed at `now_ms`: a
/// snoozed one waits in Later, so it is not "for you").
fn item_chips(
    all_items: &[&Value],
    item: &Value,
    status: &str,
    open_unsnoozed_asks: usize,
    now_ms: i64,
) -> Vec<Value> {
    let mut chips = Vec::new();
    if !matches!(status, "finished" | "dropped") {
        if let Some(thread) = crate::extras::work_cards::usage_limit_thread(item) {
            if status != "needs" || !crate::extras::work_cards::thread_wait_needs_user(thread) {
                let (label, tone, tip) =
                    crate::extras::work_cards::usage_limit_pill(thread, now_ms);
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
    }
    let owner = owner_words(item);
    let waiting_says = status == "waiting" && !waits_line_in(item, all_items).is_empty();
    // Only a thread is worth naming: "You" and "Coordinator" are what the group already says
    // (Q2167).
    if !owner.is_empty()
        && !waiting_says
        && !matches!(status, "needs" | "blocked")
        && text(&item["owner"], "kind") == "thread"
    {
        chips.push(json!({ "kind": "owner", "label": owner, "tone": "" }));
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
            "tone": "",
        }));
    }
    if open_unsnoozed_asks > 0 {
        chips.push(json!({
            "kind": "question",
            "label": format!("{open_unsnoozed_asks} for you"),
            "tone": "question",
        }));
    }
    // Q634 Option A (neutral pills): wait target, due/overdue age, repeat cadence, and stale recheck.
    if status == "waiting" {
        let overdue_raw = text(item, "overdue");
        if !overdue_raw.is_empty() {
            let short = overdue_raw.split(" (").next().unwrap_or(overdue_raw).trim();
            chips.push(json!({
                "kind": "overdue",
                "label": short,
                "tone": "",
                "title": overdue_raw,
            }));
        }
        let waits = item["waits"].as_array().map(Vec::as_slice).unwrap_or(&[]);
        let mut seen_repeat = false;
        for wait in waits {
            let every = text(wait, "every");
            if !every.is_empty() && !seen_repeat {
                seen_repeat = true;
                chips.push(json!({
                    "kind": "repeat",
                    "label": format!("Every {every}"),
                    "tone": "",
                    "title": format!("Repeats every {every}"),
                }));
            }
            if wait["open"] != true {
                continue;
            }
            let target_label = match text(wait, "kind") {
                "event" => match text(wait, "event") {
                    "release" => "Next release".to_string(),
                    "ota" => "Phone update".to_string(),
                    "rebuild" => "Next rebuild".to_string(),
                    _ => text(wait, "label").to_string(),
                },
                "ask" => {
                    let on = text(wait, "on");
                    if on.is_empty() {
                        "Your answer".to_string()
                    } else {
                        format!("Answer {on}")
                    }
                }
                "item" => text(wait, "label").to_string(),
                "date" if !overdue_raw.is_empty() => String::new(),
                "date" => {
                    let until = text(wait, "until");
                    if until.is_empty() {
                        String::new()
                    } else {
                        format!("Due {until}")
                    }
                }
                _ => text(wait, "label").to_string(),
            };
            if !target_label.is_empty() {
                chips.push(json!({
                    "kind": "waitTarget",
                    "label": target_label,
                    "tone": "",
                }));
            }
        }
        let recheck = text(item, "recheck");
        if !recheck.is_empty() && overdue_raw.is_empty() {
            let short = recheck
                .strip_suffix(" with no recheck")
                .unwrap_or(recheck)
                .trim();
            chips.push(json!({
                "kind": "recheck",
                "label": short,
                "tone": "",
                "title": recheck,
            }));
        }
    }
    // Q636 Option A (compact card): earlier-ask note & linked request progress pills.
    let asked_before = text(item, "askedBefore");
    if !asked_before.is_empty() && !matches!(status, "finished" | "dropped") {
        let short = asked_before
            .split(" (")
            .next()
            .unwrap_or(asked_before)
            .trim();
        chips.push(json!({
            "kind": "askedBefore",
            "label": format!("Asked before: {short}"),
            "tone": "",
            "title": format!("Asked before: {asked_before}"),
        }));
    }
    let req_total = item["requests"]["total"].as_u64().unwrap_or(0);
    if req_total > 0 && !matches!(status, "finished" | "dropped") {
        chips.push(json!({
            "kind": "asks",
            "label": format!(
                "{} of {}",
                item["requests"]["done"].as_u64().unwrap_or(0),
                ghostex_gx_protocol::plural(req_total, "ask", "asks")
            ),
            "tone": "",
        }));
    }
    // Q638 Option A (parent grouping): child progress pill on parent items.
    let child_total = item["children"]["total"].as_u64().unwrap_or(0);
    if child_total > 0 {
        chips.push(json!({
            "kind": "children",
            "label": format!(
                "{} of {} done",
                item["children"]["done"].as_u64().unwrap_or(0),
                ghostex_gx_protocol::plural(child_total, "item", "items")
            ),
            "tone": "",
        }));
    }
    chips
}

/// Capitalizes the first character of a landed label (`"in your app"` -> `"In your app"`).
fn sentence_case(text: &str) -> String {
    let mut chars = text.chars();
    match chars.next() {
        Some(first) => format!("{}{}", first.to_uppercase(), chars.as_str()),
        None => String::new(),
    }
}

/// Q635 Option A: plain subtitle line for a finished item (`"In your app after the next rebuild"`,
/// `"In your app · PR #1250"`, `"In release v12.11.0"`, `"On the phone"`).
fn format_landed_line(item: &Value) -> String {
    let raw = text(item, "landedLabel").trim();
    if raw.is_empty() {
        return String::new();
    }
    let base = sentence_case(raw);
    let pr_label = item["links"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|link| text(link, "kind") == "pr")
        .map(|link| text(link, "label"))
        .filter(|label| !label.is_empty());
    match pr_label {
        Some(label) if item["awaitingRebuild"] != true => format!("{base} · PR {label}"),
        _ => base,
    }
}

/// An item's row, in the shape of a board item row.
fn item_row(
    all_items: &[&Value],
    item: &Value,
    group: &str,
    status: &str,
    open_unsnoozed_asks: usize,
    now_ms: i64,
) -> Value {
    let reference = text(item, "ref");
    let waiting_thread = crate::extras::work_cards::waiting_user_thread(item);
    let mut title = text(item, "title").to_string();
    let mut line = text(item, "now").to_string();
    if status == "waiting" {
        let waits = crate::extras::work_cards::waits_targets_line_in(item, all_items);
        if !waits.is_empty() {
            line = waits;
        } else if !line.is_empty() {
            line = crate::extras::work_cards::strip_waiting_prefix_cap(&line);
        }
    }
    let landed_line = if status == "finished" {
        format_landed_line(item)
    } else {
        String::new()
    };
    let thread_wait = status == "needs" && waiting_thread.is_some();
    let mut open_label = String::new();
    let mut wait_kind_str = String::new();
    if let Some(thread) = waiting_thread.filter(|_| thread_wait) {
        let (wait_title, wait_subtitle, wait_kind, action_label) =
            crate::extras::work_cards::thread_wait_copy(Some(item), thread, now_ms);
        title = wait_title;
        line = wait_subtitle;
        wait_kind_str = wait_kind.to_string();
        open_label = action_label.to_string();
    }
    let mut row = json!({
        "key": text(item, "key"),
        "kind": "item",
        "ref": reference,
        "group": group,
        "title": title,
        "detail": line,
        // A row with nothing to say yet says who has it, never repeating its group header
        // (Q4784 A: no "Finished" under Finished today, no "Nobody is on it" under Not being
        // worked on, no "Waiting on " prefix under Waiting).
        "note": if line.is_empty() {
            match status {
                "later" => "Nobody is on it yet".to_string(),
                "idle" | "finished" => String::new(),
                "waiting" => crate::extras::work_cards::strip_waiting_prefix_cap(&owner_words(item)),
                _ => owner_words(item),
            }
        } else {
            line.clone()
        },
        "at": text(item, "at"),
        "workChips": item_chips(all_items, item, status, open_unsnoozed_asks, now_ms),
    });
    if thread_wait {
        row["threadWait"] = json!(true);
        row["waitKind"] = json!(wait_kind_str);
        row["openLabel"] = json!(open_label);
        row["waitThread"] = json!(waiting_thread);
    }
    for key in [
        "reason",
        "release",
        "link",
        "tag",
        "tagLook",
        "links",
        "pr",
        "requests",
        "askedBefore",
        "parent",
        "parentTitle",
        "children",
        "landed",
        "awaitingRebuild",
    ] {
        if let Some(value) = item.get(key).filter(|value| !value.is_null()) {
            row[key] = value.clone();
        }
    }
    // The user's words as they read; gxserver's stored rows keep each link's address for agents.
    for request in row
        .pointer_mut("/requests/rows")
        .and_then(Value::as_array_mut)
        .into_iter()
        .flatten()
    {
        let words = reference_pieces(text(request, "text"));
        request["text"] = json!(words_of(&words));
        let pieces = pieces_value(&words);
        if !pieces.is_null() {
            request["pieces"] = pieces;
        }
    }
    if !landed_line.is_empty() {
        row["landedLabel"] = json!(landed_line);
    }
    if group != "later" {
        if let Some(row) = row.as_object_mut() {
            row.remove("reason");
        }
    }
    if item["untested"] == true {
        row["untested"] = json!(true);
    }
    // Under Needs you with no open question: Done, its one answer ("W7: Done"), given until the
    // coordinator next changes the item (`saidDone`); `answerKey` locks it here and on its dock
    // row alike (work_cards/actions.rs `done_answer_key`). Thread-wait rows never get a bare Done button.
    if let Some(answer_key) = crate::extras::work_cards::done_answer_key(item) {
        row["answers"] = json!([{ "label": "Done", "recommended": false }]);
        row["answerKey"] = json!(answer_key);
        if item["saidDone"] == true {
            row["answered"] = json!("Done");
        }
    }
    // A thread on it genuinely waiting on the user: the board's chip that opens it. Usage-limit
    // pauses and quiet threads do not get approval/question chips here (Q4476-Q4478).
    if let Some(thread) = waiting_thread {
        for key in ["projectId", "sessionId", "serverId"] {
            row[key] = thread.get(key).cloned().unwrap_or(json!(""));
        }
        let kind = match text(thread, "waitKind") {
            "secret" => "secret",
            "approval" => "approval",
            "signIn" => "signIn",
            "usageLimit" => "usageLimit",
            _ if thread["needsApproval"] == true => "approval",
            _ => "question",
        };
        row["waiting"] = json!(kind);
        row["needsApproval"] = json!(kind == "approval");
    }
    // No links of its own: its first thread's.
    if row.get("links").is_none() {
        if let Some(links) = item["threads"]
            .as_array()
            .into_iter()
            .flatten()
            .find_map(|thread| thread.get("links").filter(|links| links.is_array()))
        {
            row["links"] = links.clone();
        }
    }
    row
}

/// An open ask's row: what the user is asked, under the work it belongs to, with its answers (or
/// Done for a step). Its key is its chat card's, so an answer given in either place locks both.
fn ask_row(items: &[&Value], item: &Value, ask: &Value, is_snoozed: bool) -> Value {
    let reference = text(item, "ref");
    let tag = text(ask, "tag");
    let holds = ask["holds"] == true;
    let answers = match ask["answers"].as_array() {
        Some(answers) if !answers.is_empty() => Value::Array(answers.clone()),
        // Answered in words: only Reply (`asks_a_question`).
        _ if crate::extras::work_cards::asks_a_question(text(ask, "text")) => json!([]),
        _ => json!([{ "label": "Done", "recommended": false }]),
    };
    let mut detail = text(item, "title").to_string();
    let steps = text(ask, "steps");
    // Snoozed: under Later, quietly saying until when (work.rs `snooze`). Uses the effective
    // snooze state so an optimistic Unsnooze moves the row into Pings without stale Snoozed text
    // and an optimistic Snooze places it under Later right away.
    let snoozed_label = if is_snoozed {
        text(ask, "snoozedUntilLabel")
    } else {
        ""
    };
    let snoozed_text = if is_snoozed
        && crate::extras::work_cards::at_ms(text(ask, "snoozedUntil"))
            .is_some_and(snooze::is_indefinite)
    {
        snooze::INDEFINITE_LABEL.to_string()
    } else if !snoozed_label.is_empty() {
        format!("Snoozed until {snoozed_label}")
    } else if is_snoozed {
        "Snoozed".to_string()
    } else {
        String::new()
    };
    if !snoozed_text.is_empty() {
        detail = format!("{detail} \u{b7} {snoozed_text}");
    }
    json!({
        "key": format!("work-ask:{reference}:{tag}"),
        "kind": "item",
        "ref": reference,
        "ask": tag,
        "askRow": true,
        "group": if is_snoozed { "later" } else if holds { "blocked" } else { "needs" },
        "title": text(ask, "text"),
        // Its title's links (`#562`, a Markdown link) as runs the renderers draw, or null.
        "titleRuns": crate::questions::form_links::word_runs(text(ask, "text")),
        // Its longer explanation under the short title (`item ask --detail`).
        "body": crate::transcript::native_markdown::ask_markdown(text(ask, "detail")),
        "detail": detail,
        "note": if steps.is_empty() { detail.clone() } else { format!("{detail} \u{b7} Steps: {steps}") },
        "at": text(ask, "askedAt"),
        "answers": answers,
        "answered": text(ask, "answered"),
        // The item pills that lead the opened card's answers (work_cards/actions.rs `item_pills`), and
        // what the opened card's line says in place of the item's name they carry: only a snooze.
        "itemPills": crate::extras::work_cards::item_pills(items, item, tag),
        "openLine": snoozed_text,
    })
}

/// A thread on no item, in the shape of a board thread row.
fn thread_row(item: &Value, group: &str, now_ms: i64) -> Value {
    let thread = item["threads"].get(0).cloned().unwrap_or(Value::Null);
    let mut title = text(item, "title").to_string();
    let mut detail = text(item, "now").to_string();
    let thread_wait =
        group == "needs" && crate::extras::work_cards::waiting_user_thread(item).is_some();
    let mut open_label = String::new();
    let mut wait_kind_str = String::new();
    if thread_wait {
        let (wait_title, wait_subtitle, wait_kind, action_label) =
            crate::extras::work_cards::thread_wait_copy(Some(item), &thread, now_ms);
        title = wait_title;
        detail = wait_subtitle;
        wait_kind_str = wait_kind.to_string();
        open_label = action_label.to_string();
    }
    let mut row = json!({
        "key": text(item, "key"),
        "kind": "thread",
        "ref": text(item, "ref"),
        "group": group,
        "title": title,
        "detail": detail,
        "at": text(item, "at"),
        "projectId": text(&thread, "projectId"),
        "sessionId": text(&thread, "sessionId"),
    });
    if thread_wait {
        row["threadWait"] = json!(true);
        row["waitKind"] = json!(wait_kind_str);
        row["openLabel"] = json!(open_label);
        row["waitThread"] = thread.clone();
    } else if !matches!(group, "done" | "needs") && text(&thread, "waitKind") == "usageLimit" {
        let (label, tone, tip) = crate::extras::work_cards::usage_limit_pill(&thread, now_ms);
        row["workChips"] = json!([{
            "kind": "usageLimit",
            "label": label,
            "tone": tone,
            "title": tip,
            "command": {
                "type": "openCoordinatorThread",
                "serverId": text(&thread, "serverId"),
                "projectId": text(&thread, "projectId"),
                "sessionId": text(&thread, "sessionId"),
            },
        }]);
    }
    for key in [
        "serverId",
        "globalRef",
        "agent",
        "branch",
        "computer",
        "unfinished",
    ] {
        let value = text(&thread, key);
        if !value.is_empty() {
            row[key] = json!(value);
        }
    }
    for key in ["links", "pr"] {
        if let Some(value) = thread.get(key).filter(|value| !value.is_null()) {
            row[key] = value.clone();
        }
    }
    for key in ["stuck", "needsApproval", "untested"] {
        if thread[key] == true {
            row[key] = json!(true);
        }
    }
    for key in ["flag", "flagTone", "reason", "waiting", "tag", "tagLook"] {
        if let Some(value) = item.get(key).filter(|value| !value.is_null()) {
            row[key] = value.clone();
        }
    }
    row
}

/// The work as a board: `{groups: [{id, total, rows}], items, tagOptions}`, the shape gxserver
/// sends the board in.
pub fn work_board(work: &Value) -> Value {
    work_board_at(work, 0)
}

/// Whether an ask is still snoozed at `now_ms` (0 when the caller has no clock: snoozed while
/// gxserver says so). A snooze that has ended brings the ask back to Needs you at once, as the
/// dock does.
fn snoozed_at(ask: &Value, now_ms: i64) -> bool {
    ask.get("snoozedUntil").is_some_and(|until| {
        crate::extras::work_cards::at_ms(until.as_str().unwrap_or_default())
            .is_some_and(|until| until > now_ms)
    })
}

/// [`work_board`] read at `now_ms`, so snoozes that have ended are back where they belong.
pub fn work_board_at(work: &Value, now_ms: i64) -> Value {
    work_board_inner(work, None, now_ms)
}

/// [`work_board_at`] overlaid with the chat's optimistic `board_answers` and `work_snoozed` state
/// so the Work panel, `coordinatorBoard`, and Inbox header `pillCounts` update in the exact same
/// frame as the Inbox rows (`workDock`).
pub fn work_board_for_chat(work: &Value, state: &crate::state::ChatState, now_ms: i64) -> Value {
    work_board_inner(work, Some(state), now_ms)
}

fn work_board_inner(work: &Value, state: Option<&crate::state::ChatState>, now_ms: i64) -> Value {
    let mut groups: Map<String, Value> = WORK_GROUPS
        .iter()
        .map(|(id, _)| (id.to_string(), json!([])))
        .collect();
    let mut push = |group: &str, row: Value| {
        if let Some(rows) = groups.get_mut(group).and_then(Value::as_array_mut) {
            rows.push(row);
        }
    };
    let mut mentions = Map::new();
    let all_items: Vec<&Value> = work["items"].as_array().into_iter().flatten().collect();
    // Q638 Option A: items rendered as a parent card on this board (non-dropped, with children,
    // visible today or still awaiting rebuild). Direct children not needing the user nest inside
    // their parent card instead of duplicating at the top level.
    let visible_parents: std::collections::HashSet<&str> = all_items
        .iter()
        .filter(|item| {
            let st = text(item, "status");
            st != "dropped"
                && item["children"]["total"].as_u64().unwrap_or(0) > 0
                && (st != "finished" || item["today"] != false || item["awaitingRebuild"] == true)
        })
        .map(|item| text(item, "ref"))
        .filter(|r| !r.is_empty())
        .collect();
    for item in work["items"].as_array().into_iter().flatten() {
        let raw_status = text(item, "status");
        if raw_status == "dropped" {
            continue;
        }
        if item["kind"] == "thread" {
            let group = group_of(raw_status);
            push(group, thread_row(item, group, now_ms));
            continue;
        }
        let reference = text(item, "ref");
        mentions.insert(reference.to_string(), json!(text(item, "title")));
        mentions.insert(reference.replacen('W', "B", 1), json!(text(item, "title")));
        let raw_open_asks: Vec<&Value> = item["asks"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|ask| ask["open"] == true)
            .collect();
        let open_asks: Vec<&Value> = raw_open_asks
            .iter()
            .copied()
            .filter(|ask| {
                let Some(chat) = state else { return true };
                let key = format!("work-ask:{reference}:{}", text(ask, "tag"));
                chat.extras
                    .panels
                    .board_answer_for(&key, text(ask, "askedAt"))
                    .is_none()
            })
            .collect();
        let answered_all_asks = !raw_open_asks.is_empty() && open_asks.is_empty();
        let done_here = state.is_some_and(|chat| {
            crate::extras::work_cards::done_answer_key(item)
                .is_some_and(|key| chat.extras.panels.board_answer_for(&key, "").is_some())
        });
        // Against an older remote gxserver that kept `status == "needs"` with `saidDone: true`
        // after the user pressed Done on an item with no open ask or waiting thread, or when the
        // user just pressed Done / answered the open ask(s) optimistically here, update the
        // group in the same frame so Work panel, Inbox bar counts, and dock agree. Matches
        // server `finish_if_only_asking` (`server/src/coordinators/work.rs`): a threadless
        // `needs` item whose asks are all answered finishes rather than moving to In progress.
        let threadless = item["threads"].as_array().is_none_or(Vec::is_empty);
        let status = if raw_status == "needs"
            && open_asks.is_empty()
            && (item["saidDone"] == true || done_here || (answered_all_asks && threadless))
            && crate::extras::work_cards::waiting_user_thread(item).is_none()
        {
            "finished"
        } else if matches!(raw_status, "needs" | "blocked")
            && answered_all_asks
            && crate::extras::work_cards::waiting_user_thread(item).is_none()
        {
            "moving"
        } else {
            raw_status
        };
        let group = group_of(status);
        let mut open_unsnoozed_asks = 0usize;
        for ask in &open_asks {
            let ask_snoozed = match state {
                Some(chat) => {
                    let key = format!("work-ask:{reference}:{}", text(ask, "tag"));
                    crate::extras::work_cards::snoozed(ask, &key, chat, now_ms)
                }
                None => snoozed_at(ask, now_ms),
            };
            if !ask_snoozed {
                open_unsnoozed_asks += 1;
            }
            push(
                if ask_snoozed {
                    "later"
                } else if ask["holds"] == true {
                    "blocked"
                } else {
                    "needs"
                },
                ask_row(&all_items, item, ask, ask_snoozed),
            );
        }
        // Finished before today: off the panel, except tasks left for the user or merged items
        // still waiting on a rebuild (Q635).
        if status == "finished" && item["today"] == false && item["awaitingRebuild"] != true {
            continue;
        }
        // Q638 Option A: a child whose parent is shown on the board renders nested inside the
        // parent's expanded card, except when it needs the user or is blocked (pings stay visible).
        let parent_ref = text(item, "parent");
        if !parent_ref.is_empty()
            && visible_parents.contains(parent_ref)
            && !matches!(status, "needs" | "blocked")
        {
            continue;
        }
        // An item that is with the user only for its asks shows as them, not twice.
        let only_asking = matches!(status, "needs" | "blocked")
            && !open_asks.is_empty()
            && !item["threads"]
                .as_array()
                .into_iter()
                .flatten()
                .any(crate::extras::work_cards::thread_wait_needs_user);
        if !only_asking {
            push(
                group,
                item_row(&all_items, item, group, status, open_unsnoozed_asks, now_ms),
            );
        }
    }
    let groups: Vec<Value> = WORK_GROUPS
        .iter()
        .map(|(id, _)| {
            let mut rows = groups.remove(*id).unwrap_or(json!([]));
            if let Some(rows) = rows.as_array_mut() {
                // Newest first, with awaiting-rebuild items kept first under Finished today (Q635).
                rows.sort_by(|left, right| {
                    let left_rebuild = *id == "done" && left["awaitingRebuild"] == true;
                    let right_rebuild = *id == "done" && right["awaitingRebuild"] == true;
                    right_rebuild
                        .cmp(&left_rebuild)
                        .then_with(|| text(right, "at").cmp(text(left, "at")))
                });
            }
            let total = rows.as_array().map_or(0, Vec::len);
            json!({ "id": id, "total": total, "rows": rows })
        })
        .collect();
    let mut board = json!({ "groups": groups, "items": mentions });
    if let Some(options) = work.get("tagOptions") {
        board["tagOptions"] = options.clone();
    }
    board
}

#[cfg(test)]
mod request_words_tests {
    use serde_json::{json, Value};

    #[test]
    fn a_cards_requests_read_as_words_and_a_card_without_any_gains_none() {
        let item = json!({
            "key": "a", "ref": "W1", "kind": "item", "title": "One", "status": "moving",
            "requests": { "done": 0, "total": 1, "rows": [
                { "id": "R1", "text": "[Image #1](/i/1.png) fix [Pricing](page:0123456789abcdef0123456789abcdef)" }
            ] },
        });
        let plain =
            json!({ "key": "b", "ref": "W2", "kind": "item", "title": "Two", "status": "moving" });
        let row = |item: &Value| super::item_row(&[item], item, "moving", "moving", 0, 0);
        assert_eq!(
            row(&item)["requests"]["rows"][0]["text"],
            "Image #1 fix Pricing"
        );
        assert!(row(&plain).get("requests").is_none());
    }
}
