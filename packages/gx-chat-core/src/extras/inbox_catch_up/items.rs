//! One session's part of the Inbox of every project: its pings, finished items and snoozed ones as
//! short rows a list can draw without the chat (gxserver builds them, server/src/inbox_list).
//!
//! They are read from the same dock rows the chat's own Inbox and Catch up draw, so the list, the
//! counts and the chat never disagree; a row's commands are the chat's own, run for it by gxserver
//! (`crate::headless`).
//!
//! CDXC:Inbox 2026-12-23 DECISION:
//! User: "I want to have ability to catch up on a bunch of projects at once from the sidebar (button
//! there to open inbox view which brings everything from all the projects)". On the options page
//! they picked a sidebar row under New session, one project at a time, mute a project, remembered
//! projects and a count of pings only; how the list looks was left open and is grouped by project,
//! as recommended there. Supersedes Q65 "no list across sessions for now"
//! (server/src/session_needs_you/mod.rs).
//! SEE-ALSO: server/src/inbox_list/mod.rs (reads every session), packages/gx-core/src/inbox_list.rs
//! (joins the computers and groups by project), apps/desktop/src/app/native_inbox/ and
//! apps/mobile/app/src/inbox/ (the views).
//!
//! CDXC:Inbox 2026-12-24 DECISION:
//! User, of what comes first in the Inbox of every project: "Stopped agents first", and of the
//! group's name: "I hate "Stopped until you answer" it's too long. just call it Urgent". `urgent`
//! marks the pings an agent has stopped for: an approval, a question it asked in its terminal, a
//! thread that waits, a blocked line of work, and an ask or to-do sent with `--holds`. A question an
//! agent asked and then worked on past is not urgent.

use serde_json::{json, Value};

use crate::extras::{inbox_dismiss_all, inbox_menu, row_snooze, work_cards, work_source};
use crate::questions::approval_text::plain_visible;
use crate::questions::model::{InteractivePrompt, TerminalNotice};
use crate::questions::model_switch::is_model_switch;
use crate::state::{ChatContext, ChatState};

use super::{answers, ask_rows, caught_up_statuses, note_status_id, status_id, text, why};

/// What a client sends with the reader's own words (`text`), ticks (`picks`) or both in it;
/// [`reply_command`] turns it into the row's own command.
pub const REPLY: &str = "inboxReply";

/// The most of an approval's command or an item's details a row carries.
const MAX_CHARS: usize = 4_000;

/// What an approval allows, and the line under it that says what is not shown: `left_out`, what the
/// computer cut already, and what is cut here.
fn cut_saying_so(words: &str, left_out: &str) -> (String, String) {
    let more = words.trim().chars().count().saturating_sub(MAX_CHARS);
    let here = match more {
        0 => String::new(),
        1 => "1 more character isn't shown here. Open the chat to see all of it.".to_string(),
        more => {
            format!("{more} more characters aren't shown here. Open the chat to see all of it.")
        }
    };
    let said = [here.as_str(), left_out]
        .into_iter()
        .filter(|line| !line.is_empty())
        .collect::<Vec<_>>()
        .join("\n");
    (cut(words), said)
}

/// The most of a finished item's own words: they show whole on its card, so only a runaway text is
/// cut (an older one can have more than gxserver takes now).
const MAX_NOTE_CHARS: usize = 20_000;

fn cut(words: &str) -> String {
    cut_at(words, MAX_CHARS)
}

fn cut_at(words: &str, most: usize) -> String {
    let words = words.trim();
    if words.chars().count() <= most {
        return words.to_string();
    }
    let mut out: String = words.chars().take(most).collect();
    out.push('\u{2026}');
    out
}

fn page_of(row: &Value) -> Value {
    let page = &row["open"]["page"];
    if page["url"].as_str().is_some_and(|url| !url.is_empty()) {
        json!({ "url": page["url"], "title": row["title"], "pageId": page["pageId"] })
    } else {
        Value::Null
    }
}

/// The words under a row's title, as Markdown: its details when they say more than `detail` has
/// (`work_cards::details_fields`), or why a line of work is stuck.
fn body_of(row: &Value) -> String {
    if row["note"] == true {
        // One text here, so what joined a suggestion's card is in it.
        let words = row["wholeBody"].as_str().unwrap_or(text(row, "body"));
        return cut_at(words, MAX_NOTE_CHARS);
    }
    if row["details"] == true {
        return cut(text(row, "body"));
    }
    if !text(row, "preview").trim().is_empty() {
        return String::new();
    }
    let lines = row["detail"].as_array().into_iter().flatten();
    let lines: Vec<&str> = match text(row, "kind") {
        "blocked" | "item" => lines.filter_map(Value::as_str).collect(),
        _ => Vec::new(),
    };
    cut(&lines.join("\n"))
}

/// Whether the ask behind a page row holds its line of work up: the page stands in for the ask,
/// whose own row the dock leaves out.
fn page_holds(state: &ChatState, row: &Value) -> bool {
    let id = text(row, "pageId").to_ascii_lowercase();
    if id.is_empty() {
        return false;
    }
    let ids = std::collections::BTreeSet::from([id]);
    let tags = || row["tags"].as_array().into_iter().flatten();
    let tagged = |tag: &str| {
        !tag.is_empty()
            && tags()
                .filter_map(Value::as_str)
                .any(|own| own.eq_ignore_ascii_case(tag))
    };
    work_source::work_of(state)
        .and_then(|work| work["items"].as_array())
        .into_iter()
        .flatten()
        .flat_map(|item| item["asks"].as_array().into_iter().flatten())
        .any(|ask| {
            ask["open"] == true
                && ask["holds"] == true
                && (tagged(text(ask, "tag")) || work_cards::ask_references_any_page(ask, &ids))
        })
}

/// Whether an agent has stopped until the row is answered (CDXC:Inbox 2026-12-24 above).
pub(super) fn is_urgent(state: &ChatState, row: &Value) -> bool {
    matches!(text(row, "kind"), "approval" | "blocked" | "threadWait")
        || row["holds"] == true
        || page_holds(state, row)
}

fn reply_of(id: &str, name: &str, title: &str) -> Value {
    json!({ "name": name, "title": title, "command": { "type": REPLY, "id": id } })
}

fn dismiss_of(row: &Value) -> Value {
    if !row["dismiss"].is_object() {
        return Value::Null;
    }
    let label = match text(row, "dismissLabel") {
        "" => "Discard",
        label => label,
    };
    json!({ "label": label, "command": row["dismiss"] })
}

/// The row's own ⋯ (`menu`) for a list outside the chat, where there is always a way into it: a row
/// without Show in chat gets it here, at its place. For agents stays out: a client that knows it adds
/// the row itself from the item's `forAgents`, and a phone from before it would draw a row that does
/// nothing, as it would "Dismiss and say why…", which the chat's own Inbox has.
fn menu_of(row: &Value) -> Value {
    let Some(rows) = row["menu"].as_array() else {
        return Value::Null;
    };
    let mut rows = rows.clone();
    // The sender's row is made from the item's own `openThread` there, which a phone from before 2026-12-28
    // doesn't know either.
    rows.retain(|entry| {
        let action = &entry["action"];
        action != inbox_menu::FOR_AGENTS
            && action != inbox_menu::DISMISS_WHY
            && action != inbox_menu::RATE
            && action != "openThread"
    });
    if !rows.iter().any(|entry| entry["action"] == "showInChat") {
        let elsewhere = "Use elsewhere";
        let headed = rows.iter().any(|entry| entry["heading"] == true);
        if headed && !rows.iter().any(|entry| entry["label"] == elsewhere) {
            rows.push(json!({ "heading": true, "label": elsewhere }));
        }
        let at = rows
            .iter()
            .position(|entry| entry["action"] == "copyReference" || entry["action"] == "shareLink")
            .unwrap_or(rows.len());
        rows.insert(at, json!({ "action": "openChat", "label": "Show in chat" }));
    }
    Value::Array(rows)
}

/// [`menu_of`] without the rows of its page's own menu (`page_menu.rs`).
///
/// CDXC:Inbox 2026-12-26 WHY:
/// A phone from before 2026-12-26 draws every row of `menu` it is given: it shows a line as an empty heading, and Share link or More as rows that only open the item. So the whole menu of an item about a page goes in `pageRows`, which such a phone does not read.
fn plain_menu(row: &Value) -> Value {
    let Value::Array(rows) = menu_of(row) else {
        return Value::Null;
    };
    let own = |entry: &Value| {
        entry["separator"] != true
            && (entry["action"] == "copyReference"
                || crate::extras::page_menu::PageAction::named(
                    text(entry, "action"),
                    &row["pageMenu"],
                )
                .is_none())
    };
    let rows: Vec<Value> = rows.into_iter().filter(|entry| own(entry)).collect();
    let filled = |at: usize| {
        rows[at]["heading"] != true || rows.get(at + 1).is_some_and(|next| next["heading"] != true)
    };
    (0..rows.len())
        .filter(|at| filled(*at))
        .map(|at| rows[at].clone())
        .collect()
}

/// The whole menu of an item about a page, `null` for any other.
fn page_rows(row: &Value) -> Value {
    if row["pageMenu"].is_object() {
        menu_of(row)
    } else {
        Value::Null
    }
}

/// What Copy reference copies: the item as a link named by its title.
fn reference_of(row: &Value) -> &str {
    match text(row, "reference") {
        "" => text(row, "mention"),
        reference => reference,
    }
}

fn ping(state: &ChatState, context: &ChatContext, row: &Value) -> Value {
    let found = answers::of(state, context, row);
    let approval = &found.approval;
    let page = page_of(row);
    let only_done = found
        .list
        .as_array()
        .is_some_and(|list| matches!(list.as_slice(), [only] if text(only, "label") == "Done"));
    let is_approval = approval.is_object()
        || text(row, "kind") == "approval"
        || text(row, "waitKind") == "approval";
    let secret = secret_of(state, row);
    let kind = if secret.is_object() {
        "secret"
    } else if is_approval {
        "approval"
    } else if page.is_object() {
        "page"
    } else if only_done {
        "todo"
    } else if text(row, "kind") == "blocked" {
        "blocked"
    } else if text(row, "kind") == "threadWait" {
        "wait"
    } else {
        "question"
    };
    // An approval is never shown without what it allows, nor cut without saying so.
    let allows = |value: &Value, code: &str, display: &str, cut_field: &str| {
        let shown = &value[display];
        let words = if shown["hasHidden"] == true {
            text(shown, "fullText")
        } else {
            text(value, code)
        };
        let path = text(value, "path");
        let (code, more) = cut_saying_so(
            if words.trim().is_empty() { path } else { words },
            text(value, cut_field),
        );
        json!({
            "code": code,
            "path": if words.trim().is_empty() { "" } else { path },
            "more": more,
            "why": text(&value[if display == "codeDisplay" { "reason" } else { "note" }], "text"),
        })
    };
    let mut allows = if approval.is_object() {
        allows(approval, "code", "codeDisplay", "codeCut")
    } else if is_approval {
        allows(row, "command", "commandDisplay", "commandCut")
    } else {
        Value::Null
    };
    let held = [&row["autopilot"], &approval["autopilot"]]
        .into_iter()
        .find_map(|line| line["held"].as_str());
    if let (Some(held), true) = (held, allows.is_object()) {
        allows["why"] = json!(held);
    }
    // Which level asked. The window-wide Inbox has no "Stop asking" of its own: gxserver runs its
    // rows, and only the user's own press may loosen a chat (questions/approval_why.rs).
    let level = [&approval["approvalWhy"], &row["approvalWhy"]]
        .into_iter()
        .find_map(|why| why["text"].as_str().map(|line| (line, why)));
    if let (Some((line, why)), true) =
        (level, allows.is_object() && text(&allows, "why").is_empty())
    {
        allows["why"] = json!(match why["stopLabel"].is_string() {
            true => format!("{line} Open the chat to stop the asking."),
            false => line.to_string(),
        });
    }
    let urgent = is_approval || is_urgent(state, row);
    let (asked, rest) = title_and_rest(text(row, "title"));
    // One ticked in a menu: its choices, sent together through its Reply.
    let choices = if row["multiple"] == true {
        row["buttons"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|button| {
                json!({
                    "label": button["label"],
                    "description": button["description"],
                    "recommended": button["recommended"] == true,
                })
            })
            .collect()
    } else {
        Vec::new()
    };
    let mut item = json!({
        "id": text(row, "key"),
        "kind": kind,
        "finished": false,
        "title": if approval.is_object() { text(approval, "title") } else { asked },
        // What a notice asks in a few words, for its row; `title` heads its card (`notice_rows`).
        "notice": row["notice"]["title"],
        "from": why::from(state, row, text(approval, "threadTitle"), if only_done { why::Item::ToDo } else { why::Item::Ask }),
        "at": row["since"],
        "unread": row["unread"] == true,
        "reminder": row["reminder"] == true,
        "detail": if secret.is_object() {
            // Whole: the reader needs all of it to know what to give, and to whom.
            text(&secret, "reason").to_string()
        } else if is_approval {
            String::new()
        } else if text(row, "preview").trim().is_empty() {
            cut(rest)
        } else {
            cut(text(row, "preview"))
        },
        "allows": allows,
        "busy": row["busy"] == true || approval["busy"] == true,
        "page": page,
        "answers": if is_approval { answers::with_roles(found.list) } else { found.list },
        "multiple": row["multiple"] == true,
        // Ticks and words go together (`reply_command`); a Ghostex that doesn't say so drops the words.
        "takesNote": row["multiple"] == true,
        "asksMerge": asks_merge(row),
        "choices": choices,
        "urgent": urgent,
        "body": if is_approval { String::new() } else { body_of(row) },
        // Text to run in a terminal, for its Copy.
        "command": if is_approval { "" } else { text(row, "command") },
        "why": why::asked(state, row),
        "snooze": row_snooze::choices(row),
        "dismiss": dismiss_of(row),
        "link": link_of(row),
        // The rows folded into it, which Dismiss all takes away with it.
        "copyIds": row["duplicates"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|copy| text(copy, "key"))
            .collect::<Vec<_>>(),
        "markAnswered": row["markAnswered"],
        "reference": reference_of(row),
        "pageMenu": row["pageMenu"],
        // A secret is answered and written back about straight to its session's gxserver
        // (`answerSecretRequest`), with nothing of it passing through the Inbox's own answers.
        "reply": if row["reply"].is_object() && !secret.is_object() {
            reply_of(
                text(row, "key"),
                text(&row["reply"], "name"),
                text(&row["reply"], "title"),
            )
        } else {
            Value::Null
        },
        "menu": if secret.is_object() {
            without_reply(plain_menu(row))
        } else {
            plain_menu(row)
        },
        "pageRows": if secret.is_object() { Value::Null } else { page_rows(row) },
        "secret": secret,
    });
    // What the phone's Merge everything presses, which reads no labels itself.
    if let Some(merge) = inbox_dismiss_all::merge_of(&item).cloned() {
        item["merge"] = merge;
    }
    with_sender(item, row)
}

/// Its Reply is under the item itself: a client from before secret requests would open a box here
/// whose words go nowhere.
fn without_reply(mut menu: Value) -> Value {
    if let Some(rows) = menu.as_array_mut() {
        rows.retain(|row| row["action"] != "reply");
    }
    menu
}

/// What a client draws and answers a secret request with, `null` for any other row.
fn secret_of(state: &ChatState, row: &Value) -> Value {
    let id = text(row, "requestId");
    if text(row, "kind") != "secret" || id.is_empty() {
        return Value::Null;
    }
    let Some(card) = crate::extras::secret_requests::card_of(state, id) else {
        return Value::Null;
    };
    let keeps: Vec<_> = card["keepMenu"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|keep| json!({ "value": keep["value"], "label": keep["label"], "note": keep["note"] }))
        .collect();
    json!({
        "requestId": id,
        // It is a thread's, shown in its coordinator's chat.
        "forwarded": card["fromThread"].is_object(),
        "reason": card["reason"],
        "placeholder": card["placeholder"],
        "note": card["note"],
        "keepLabel": card["keepLabel"],
        // Earlier desktops filter unknown labels but save by index in the original list.
        // Keep their three indices stable and give newer clients the complete ordered menu.
        "keeps": keeps.iter()
            .filter(|keep| matches!(text(keep, "value"), "always" | "week" | "month"))
            .collect::<Vec<_>>(),
        "keepChoices": keeps,
        "canReply": card["reply"].is_object(),
        "replied": card["replied"],
        "refuseKeys": card["reply"]["refuseKeys"],
    })
}

/// The row's own command for the words (`text`), ticks (`picks`) or both a client sent with [`REPLY`],
/// as the chat's Reply box and Choices menu send them (apps/desktop/src/app/native_chat/
/// reply_popover.rs `apply_reply`, work_actions.rs `send_ask_picks`). `None` when its row is gone.
pub fn reply_command(state: &ChatState, context: &ChatContext, sent: &Value) -> Option<Value> {
    let id = text(sent, "id");
    let words = text(sent, "text").trim();
    let picks: Vec<&str> = sent["picks"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    let comment = sent["comment"] == true;
    if id.is_empty() || (words.is_empty() && picks.is_empty() && !comment) {
        return None;
    }
    if let Some((_, prompt)) = open_prompt(state).filter(|(own, _)| own == id) {
        return one_question(&prompt).map(|_| {
            json!({
                "type": "answer",
                "answer": { "kind": "question", "selections": [{ "indices": [], "other": words }] },
            })
        });
    }
    let dock = work_cards::dock(state, context);
    let rows = |value: &Value| value.as_array().cloned().unwrap_or_default();
    let row = rows(&dock["rows"])
        .into_iter()
        .chain(rows(&dock["statuses"]["rows"]))
        .find(|row| text(row, "key") == id || status_id(row) == id)?;
    if !picks.is_empty() {
        let mut command = row["buttons"][0]["command"].clone();
        if row["multiple"] != true || !command.is_object() {
            return None;
        }
        command["picks"] = json!(picks);
        if !words.is_empty() {
            command["note"] = json!(words);
        }
        return Some(command);
    }
    let reply = if comment {
        &row["suggestion"]["comment"]
    } else if row["reply"].is_object() {
        &row["reply"]
    } else {
        &row["suggestion"]["reply"]
    };
    if reply["send"].is_object() {
        let mut command = reply["send"].clone();
        command["text"] = json!(words);
        return Some(command);
    }
    let with = |to: &str| {
        if to.is_empty() {
            words.to_string()
        } else {
            format!("{to}: {words}")
        }
    };
    let (item, tag) = (text(reply, "item"), text(reply, "tag"));
    if !text(reply, "questions").is_empty() {
        return Some(json!({
            "type": "questionsReply",
            "id": reply["questions"],
            "text": with(text(reply, "to")),
            "reply": words,
        }));
    }
    if !item.is_empty() {
        let to = if tag.is_empty() {
            item.to_string()
        } else {
            format!("{item} {tag}")
        };
        return Some(json!({
            "type": "coordinatorBoardAnswer",
            "op": "reply",
            "key": reply["key"],
            "item": item,
            "ask": tag,
            "label": words,
            "text": with(&to),
        }));
    }
    (!tag.is_empty()).then(
        || json!({ "type": "inlineAnswerText", "form": reply["form"], "tag": tag, "text": words }),
    )
}

/// An answer's command with the reader's `note` where it takes it: an agent's question card takes
/// words beside its option (server/src/session_chat_send/ask_answer_keys.rs), the others the note as it is.
pub fn with_note(command: &Value) -> Value {
    let mut command = command.clone();
    if command["type"] == "answer" {
        if let Some(note) = command.as_object_mut().and_then(|own| own.remove("note")) {
            command["answer"]["selections"][0]["other"] = note;
        }
    }
    command
}

/// The question card's id and its prompt, while the agent waits on one.
fn open_prompt(state: &ChatState) -> Option<(String, InteractivePrompt)> {
    let prompt = InteractivePrompt::parse(state.session.prompt.as_ref())?;
    let id = format!(
        "question-card:{}",
        prompt.tool_use_id().unwrap_or(&card_title(&prompt)?)
    );
    Some((id, prompt))
}

/// A row's title is one line: what a longer question says after it (an app's card has the call
/// there) stands under it.
fn title_and_rest(whole: &str) -> (&str, &str) {
    let whole = whole.trim();
    let (title, rest) = whole.split_once('\n').unwrap_or((whole, ""));
    (title.trim_end(), rest.trim())
}

fn card_title(prompt: &InteractivePrompt) -> Option<String> {
    let first = prompt.questions().first()?;
    Some(match first.question.trim() {
        // A safety check's card says what happened in its title.
        _ if is_model_switch(prompt.tool_use_id()) => {
            first.header.clone().unwrap_or("Question".to_string())
        }
        "" => first.header.clone().unwrap_or("Question".to_string()),
        question => question.to_string(),
    })
}

/// The one question a card asks, when it can be answered with one press or a few words. A safety
/// check's card is answered in its chat, where the stopped message waits in the box.
fn one_question(prompt: &InteractivePrompt) -> Option<&crate::questions::model::Question> {
    if is_model_switch(prompt.tool_use_id()) {
        return None;
    }
    match prompt.questions() {
        [only] if !only.multi_select && !only.options.is_empty() => Some(only),
        _ => None,
    }
}

/// A question card the agent is waiting on, which takes the chat box's place and so is no row of
/// the dock. One question to pick an answer for is answered from the list; any other in its chat.
fn question_card(state: &ChatState, context: &ChatContext) -> Option<Value> {
    let Some((id, prompt)) = open_prompt(state) else {
        // Claude's own menu after a safety check, in a terminal chat.
        return TerminalNotice::parse(state.session.terminal_notice.as_ref())
            .filter(|notice| notice.kind == "sessionPausedPrompt")
            .map(|notice| {
                let id = format!("question-card:{}", notice.kind);
                card(state, &id, &notice.title, "", Value::Null, Value::Null)
            });
    };
    let title = card_title(&prompt)?;
    let (title, rest) = title_and_rest(&title);
    let only = one_question(&prompt);
    let words = only.is_some_and(|question| question.allow_custom != Some(false));
    let answers = only.map_or(Value::Null, |question| {
        answers::numbered(question.options.iter().enumerate().map(|(index, option)| {
            json!({
                "label": option.label,
                "description": option.description,
                "recommended": question.recommended == Some(index as u64),
                "command": {
                    "type": "answer",
                    "answer": { "kind": "question", "selections": [{ "indices": [index] }] },
                },
                "takesNote": words,
            })
        }))
    });
    if let Some(question) = only.filter(|_| prompt.is_permission_card()) {
        return Some(permission_card(state, context, &id, question, answers));
    }
    let detail = match prompt.questions().len() {
        0 | 1 => cut(rest),
        count => format!("{count} questions"),
    };
    let reply = if words {
        reply_of(
            &id,
            &work_cards::reply_name(title),
            &work_cards::reply_title(title),
        )
    } else {
        Value::Null
    };
    Some(card(state, &id, title, &detail, answers, reply))
}

/// A permission card, which is an approval like any other in the Inbox (CDXC:SessionStatus 2026-12-26
/// in server/src/session_approval.rs): a short title, and on its own card what the agent sends.
fn permission_card(
    state: &ChatState,
    context: &ChatContext,
    id: &str,
    question: &crate::questions::model::Question,
    answers: Value,
) -> Value {
    let (asked, sends) = title_and_rest(&question.question);
    let title = question.permission_title();
    let held = crate::extras::autopilot_card::line(state, context);
    let mut item = card(
        state,
        id,
        &plain_visible(title.unwrap_or(asked)),
        "",
        answers::with_roles(answers),
        Value::Null,
    );
    item["kind"] = json!("approval");
    item["from"] = json!("");
    // Its row, as every notice's (extras/notice_rows.rs).
    item["notice"] = item["title"].clone();
    let (code, more) = cut_saying_so(&plain_visible(sends), "");
    item["allows"] = json!({
        "code": code,
        // The whole sentence, over what it sends.
        "path": title.map(|_| plain_visible(asked)).unwrap_or_default(),
        "more": more,
        "why": held.as_ref().map_or("", |line| text(line, "held")),
    });
    item
}

fn card(
    state: &ChatState,
    id: &str,
    title: &str,
    detail: &str,
    answers: Value,
    reply: Value,
) -> Value {
    json!({
        "id": id,
        "kind": "card",
        "finished": false,
        "title": title,
        "from": "Question",
        "at": Value::Null,
        "unread": true,
        "reminder": false,
        "detail": detail,
        "allows": Value::Null,
        "busy": false,
        "page": Value::Null,
        "answers": answers,
        "multiple": false,
        "choices": [],
        "urgent": true,
        "body": "",
        "command": "",
        "why": why::asked(state, &json!({})),
        "snooze": row_snooze::card_choices(id),
        "dismiss": Value::Null,
        "reply": reply,
    })
}

/// Who sent the item when it was not the chat that lists it, what opens that chat, and when it was
/// sent, for the jump to it (`inbox_sender`).
fn with_sender(mut item: Value, row: &Value) -> Value {
    item["sentAt"] = row["sentAt"].clone();
    if row["sender"]["own"] == false {
        item["sender"] = row["sender"].clone();
        item["openThread"] = row["openThread"].clone();
    }
    item
}

/// A row's link that is no Live page (those open as themselves), for the bar's Open.
fn link_of(row: &Value) -> Value {
    let action = &row["statusAction"];
    let url = text(action, "url");
    if url.is_empty() || action["page"] == true || row["suggestion"].is_object() {
        return Value::Null;
    }
    json!({ "label": action["label"], "url": url })
}

/// Whether its row says Merge? (`row_asks`).
fn asks_merge(row: &Value) -> bool {
    super::super::row_asks::asks(row) == Some(super::super::row_asks::Asks::Merge)
}

fn finished(state: &ChatState, row: &Value) -> Value {
    let id = status_id(row);
    let note = note_status_id(id).is_some();
    let review = &row["review"];
    let mut out = json!({
        "id": id,
        "kind": if note { "note" } else { "report" },
        "finished": true,
        "title": row["title"],
        "from": why::from(state, row, "", why::Item::Finished),
        "at": row["at"],
        "unread": true,
        "page": page_of(row),
        "read": row["seen"],
        "link": link_of(row),
        "body": body_of(row),
        // Links and numbers, which its card shows when the ⋯ menu's For agents is picked.
        "forAgents": cut(text(row, "detailsBody")),
        "why": why::asked(state, row),
        "snooze": row_snooze::choices(row),
        "menu": plain_menu(row),
        "pageRows": page_rows(row),
        "pageMenu": row["pageMenu"],
        "reference": reference_of(row),
        "reply": if row["reply"].is_object() {
            reply_of(
                id,
                text(&row["reply"], "name"),
                text(&row["reply"], "title"),
            )
        } else {
            Value::Null
        },
    });
    if asks_merge(row) {
        out["asksMerge"] = json!(true);
    }
    // For review: listed under its own heading by a client that knows it (`inbox_review`); an older
    // one shows it among the finished, with its plain Seen.
    if review.is_object() {
        out["review"] = json!({
            "pill": review["pill"],
            "icon": review["icon"],
            "what": review["what"],
            "opened": review["opened"],
            "link": row["statusAction"]["url"],
            "onOpen": review["onOpen"],
            "approve": review["approve"],
        });
    }
    with_sender(out, row)
}

/// The words of a suggestion's Comment + queue: [`REPLY`] with `comment`, which `reply_command` turns
/// into the row's own.
fn comment_of(id: &str, comment: &Value) -> Value {
    if !comment.is_object() {
        return Value::Null;
    }
    json!({
        "label": comment["label"],
        "hint": comment["hint"],
        "words": comment["words"],
        "command": { "type": REPLY, "id": id, "comment": true },
    })
}

/// The choices of a suggestion's Rating menu, `null` from a gxserver that takes none. Beside its
/// own `menu`, where a phone from before them would draw a row that does nothing.
fn rate_of(row: &Value) -> Value {
    let Some(choices) = row[inbox_menu::RATE].as_array() else {
        return Value::Null;
    };
    choices
        .iter()
        .map(|choice| {
            json!({ "id": choice["id"], "label": choice["label"], "checked": choice["checked"] })
        })
        .collect()
}

/// A suggestion: Queue it, with a comment or without, or Dismiss, and Reply, as its card in the chat has them. One from a gxserver
/// that takes no answer to it has only its Seen.
fn suggestion(state: &ChatState, row: &Value) -> Value {
    let id = status_id(row);
    let own = &row["suggestion"];
    let answers = if own.is_object() {
        json!([
            {
                "label": own["doIt"]["label"],
                "command": own["doIt"]["command"],
                "tone": "primary",
                "queues": own["doIt"]["queues"],
            },
            { "label": own["notNow"]["label"], "command": own["notNow"]["command"] },
        ])
    } else {
        json!([{ "label": "Seen", "command": row["seen"], "tone": "primary" }])
    };
    let item = json!({
        "id": id,
        "kind": "suggestion",
        "suggestionType": row["suggestionType"],
        // "x3 +1", when other agents came across it too.
        "count": row["count"],
        // Its rating ("p1", or empty), and the choices of its menu: `updateInbox` `op: "rate"`.
        "priority": row["priority"],
        "rate": rate_of(row),
        "finished": false,
        "title": row["title"],
        "from": why::from(state, row, "", why::Item::Suggestion),
        "at": row["at"],
        "unread": true,
        "page": page_of(row),
        "answers": answers,
        // Beside Queue it. Apart from the answers, which an older client presses as they are.
        "comment": comment_of(id, &own["comment"]),
        // The same for Queue & Pause, which only the row has.
        "pause": own["pause"],
        "read": row["seen"],
        "body": body_of(row),
        "why": why::asked(state, row),
        "snooze": row_snooze::choices(row),
        "menu": plain_menu(row),
        "pageRows": page_rows(row),
        "pageMenu": row["pageMenu"],
        "reference": reference_of(row),
        "reply": if own["reply"].is_object() {
            let mut reply = reply_of(
                id,
                text(&own["reply"], "name"),
                text(&own["reply"], "title"),
            );
            // Add to Chat: what goes into the box of its chat. An older client writes in place.
            reply["pill"] = own["reply"]["pill"].clone();
            reply
        } else {
            Value::Null
        },
    });
    with_sender(item, row)
}

/// `{pings, finished, snoozed, suggestions}` of this chat, or `None` when it has none of them.
/// `suggestions` came later: a client that does not know the field leaves them out, as before.
pub fn items(state: &ChatState, context: &ChatContext) -> Option<Value> {
    let dock = super::super::work_cards::dock(state, context);
    let rows = |value: &Value| value.as_array().cloned().unwrap_or_default();
    let dock_rows = rows(&dock["rows"]);
    // The question card is no row of the dock, so its snooze is read here.
    let card = question_card(state, context);
    let card_snoozed = (card.as_ref()).and_then(|card| {
        let (back, unsnooze) =
            row_snooze::card_snoozed(state, text(card, "id"), context.now_millis())?;
        Some(json!({
            "id": card["id"],
            "title": card["title"],
            "back": work_cards::back_in(back, context.now_millis()),
            "unsnooze": unsnooze,
        }))
    });
    let pings: Vec<Value> = card
        .filter(|_| card_snoozed.is_none())
        .into_iter()
        .chain(
            ask_rows(&dock_rows)
                .into_iter()
                // gxserver lists it itself, once, with what the owner's answer needs
                // (server/src/inbox_list/approvals.rs).
                .filter(|row| text(row, "kind") != crate::extras::owner_asks::KIND)
                .map(|row| ping(state, context, row)),
        )
        .collect();
    let done: Vec<Value> = caught_up_statuses(&rows(&dock["statuses"]["rows"]))
        .iter()
        .map(|row| finished(state, row))
        .collect();
    let suggestions: Vec<Value> = rows(&dock["statuses"]["rows"])
        .iter()
        .filter(|row| super::is_suggestion(row))
        .map(|row| suggestion(state, row))
        .collect();
    let snoozed: Vec<Value> = rows(&dock["snoozed"])
        .iter()
        .map(|row| {
            json!({
                "id": text(row, "key"),
                "title": row["title"],
                // "back in 40m", as the chat's Snoozed drawer says it.
                "back": row["age"],
                "unsnooze": row["unsnooze"],
            })
        })
        .chain(card_snoozed)
        .collect();
    if [&pings, &done, &snoozed, &suggestions]
        .iter()
        .all(|rows| rows.is_empty())
    {
        return None;
    }
    Some(json!({
        "pings": pings,
        "finished": done,
        "snoozed": snoozed,
        "suggestions": suggestions,
    }))
}

/// The command that makes the done item `id` open again ([`super::looking`]).
pub fn restores(state: &ChatState, context: &ChatContext, id: &str) -> Option<Value> {
    if let Some((_, unsnooze)) = row_snooze::card_snoozed(state, id, context.now_millis()) {
        return Some(unsnooze);
    }
    let dock = super::super::work_cards::dock(state, context);
    let rows = |value: &Value| value.as_array().cloned().unwrap_or_default();
    super::Past {
        recent: &rows(&dock["recent"]),
        snoozed: &rows(&dock["snoozed"]),
        queued: &crate::extras::suggestion_queue::rows(state),
    }
    .way_back(id)
}

#[test]
fn old_inbox_clients_still_save_by_the_same_three_indices() {
    let mut state = ChatState::default();
    crate::extras::secret_requests::receive(
        &mut state,
        json!([{
            "id": "r", "label": "Example", "status": "pending", "keepChoice": true
        }]),
    );
    let secret = secret_of(&state, &json!({"kind": "secret", "requestId": "r"}));
    let values = |key: &str| {
        secret[key]
            .as_array()
            .unwrap()
            .iter()
            .map(|item| text(item, "value"))
            .collect::<Vec<_>>()
    };
    assert_eq!(values("keeps"), ["always", "week", "month"]);
    assert_eq!(
        values("keepChoices"),
        ["always", "hour", "day", "threeDays", "week", "month"]
    );
}
