//! Secret requests (server/src/secret_requests/): the private cards, opened from the Inbox's Pings, where the
//! user answers an agent's `ghostex secret request`, and their Save, Decline and Reply.
//!
//! The typed value never lives here: the renderer keeps it in its own masked field and hands it
//! over once, in the `answerSecretRequest` action, which this module turns straight into the RPC
//! without storing it. The document carries only what the agent asked and the card's state.
//!
//! CDXC:Secrets 2026-11-02 WHY:
//! An agent asks for a password, key or token with `ghostex secret request`; the card shows its label and reason, a masked field, and Save privately / Decline. The value goes from the field to gxserver, which writes it to an owner-only file the agent's commands read, so it never reaches the transcript, the composer draft, client storage or the model. A request whose agent stopped waiting shows as ended and refuses answers.
//! SEE-ALSO: apps/desktop/src/app/native_chat/secret_request.rs (desktop and web), apps/mobile/app/src/chat/native/cards/SecretRequestCard.tsx (phone), server/src/secret_requests/ (the store and the CLI's wait).
//!
//! CDXC:Secrets 2026-11-30 DECISION:
//! User: "When saving the key successfully, please make it show a green lock icon, and have a button to close this card on bottom right." Then, on the Live page with pictures: "Make the close button say "Got it". Make the lock's green like the green we have for done icons in the chat transcript. Make the close button not on it's own row please. Make the lock icon vertically sligned with the title of the card pls". A saved card (`saved`) draws its lock, icon only, in the green of the transcript's done check badge (`badge.fill` in visual/single-line-card.json), and "Got it" (`closeLabel`, shown when `dismissible`) sits at the right of its title row; every secret card's lock sits level with its title. Got it sends `answerSecretRequest` with `{ type: "dismiss" }`; gxserver marks the request dismissed and leaves it out of every chat's `secretRequests`, so it stays closed on reload and on the user's other devices while the waiting CLI can still collect its file. The button shows only when gxserver says the row can be closed, so an older gxserver keeps today's card.

mod keep;
use keep::{keep_choice, KEEP_CHOICES, KEEP_LABEL};
pub use keep::{keep_rejected, UNSUPPORTED_KEEP};

use serde_json::{json, Value};

use crate::action::UserAction;
use crate::effect::Effect;
use crate::state::ChatState;
use crate::wire::ChatRpcMethod;

const DEFAULT_PLACEHOLDER: &str = "Paste the secret";
const REFERENCE_PLACEHOLDER: &str = "Paste the secret or an op:// reference";
/// The note of a card from a gxserver that keeps every file a day and offers no choice.
const LEGACY_PRIVACY_NOTE: &str =
    "Kept out of the chat. Saved to a private file only this agent's commands can read, deleted after 24 hours.";

fn text<'a>(value: &'a Value, key: &str) -> &'a str {
    value.get(key).and_then(Value::as_str).unwrap_or_default()
}

/// A frame's `secretRequests`: kept as sent. A card keeps its last refusal while it stays open or
/// stays saved (a refused Got it), and forgets it once it moves on or closes otherwise.
pub fn receive(state: &mut ChatState, requests: Value) {
    let status_of = |rows: Option<&Value>, id: &str| -> String {
        rows.and_then(Value::as_array)
            .and_then(|rows| rows.iter().find(|row| text(row, "id") == id))
            .map(|row| text(row, "status").to_string())
            .unwrap_or_default()
    };
    let previous = state.session.secret_requests.take();
    for row in requests.as_array().into_iter().flatten() {
        let from = (text(row, "fromProjectId"), text(row, "fromSessionId"));
        if !from.0.is_empty() && !from.1.is_empty() {
            let from = (from.0.to_string(), from.1.to_string());
            state.extras.panels.secret_request_threads.insert(from);
        }
    }
    let has_inbox_version = state.session.server_inbox_version.is_some();
    let panels = &mut state.extras.panels;
    panels.secret_request_errors.retain(|id, _| {
        let now = status_of(Some(&requests), id);
        id == ATTACH
            || matches!(now.as_str(), "pending" | "saved")
                && now == status_of(previous.as_ref(), id)
    });
    panels
        .secret_request_keep
        .retain(|id, _| id == ATTACH || status_of(Some(&requests), id) == "pending");
    let in_flight: std::collections::BTreeSet<String> = panels
        .secret_request_calls
        .values()
        .map(|call| call.id.clone())
        .collect();
    if has_inbox_version {
        panels.secret_request_optimistic_closed.retain(|id, kind| {
            if in_flight.contains(id) {
                return true;
            }
            let now = status_of(Some(&requests), id);
            match kind.as_str() {
                "dismiss" => !now.is_empty(),
                "decline" | "save" => now == "pending",
                _ => false,
            }
        });
    }
    state.session.secret_requests = Some(requests);
    crate::extras::relayed_approvals::forget_dismissals(state);
}

/// Whether the user put the request `row` away in this chat (`relayed_approvals::dismiss`).
fn is_dismissed(state: &ChatState, row: &Value) -> bool {
    let key = format!("{ROW_KEY}{}", text(row, "id"));
    crate::extras::relayed_approvals::dismissed_here(state, &key)
        .unwrap_or_else(|| row["dismissedAtMs"].is_i64())
}

/// The open requests as gxserver sent them.
fn pending(state: &ChatState) -> impl Iterator<Item = &Value> {
    (state.session.secret_requests.as_ref())
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|row| text(row, "status") == "pending")
}

/// Whether the open request `id` is dismissed here; `None` for one that has no Dismiss.
pub(crate) fn dismissed(state: &ChatState, id: &str) -> Option<bool> {
    pending(state)
        .find(|row| text(row, "id") == id && row["canDismiss"] == true)
        .map(|row| is_dismissed(state, row))
}

/// The open requests of the thread, each with whether it is dismissed.
pub(crate) fn thread_waits(state: &ChatState, project_id: &str, session_id: &str) -> Vec<bool> {
    pending(state)
        .filter(|row| {
            text(row, "fromProjectId") == project_id && text(row, "fromSessionId") == session_id
        })
        .map(|row| is_dismissed(state, row))
        .collect()
}

/// What gxserver's last frame says of each open request's Dismiss, by its row's key.
pub(crate) fn sent_dismissals(state: &ChatState) -> Vec<(String, bool)> {
    pending(state)
        .map(|row| {
            let key = format!("{ROW_KEY}{}", text(row, "id"));
            (key, row["dismissedAtMs"].is_i64())
        })
        .collect()
}

/// The dismissed requests for the Inbox's Recent: when each was put away, its key and its label.
pub(crate) fn dismissed_rows(state: &ChatState, now_ms: i64) -> Vec<(i64, String, String)> {
    pending(state)
        .filter(|row| is_dismissed(state, row))
        .map(|row| {
            (
                row["dismissedAtMs"].as_i64().unwrap_or(now_ms),
                format!("{ROW_KEY}{}", text(row, "id")),
                text(row, "label").to_string(),
            )
        })
        .collect()
}

/// What the Keep choice `value` is called.
pub fn keep_label(value: &str) -> Option<&'static str> {
    KEEP_CHOICES
        .iter()
        .find(|choice| choice.0 == value)
        .map(|choice| choice.1)
}

/// How the dock's row of a request is keyed.
pub const ROW_KEY: &str = "secret:";
/// Said instead of sending a reply that holds what belongs in the private field.
const REPLY_HOLDS_KEY: &str = "Looks like the key. Use the private field instead.";

/// The dock's own Reply for an open request, `null` with a gxserver from before it.
fn reply_of(row: &Value) -> Value {
    if row.get("canReply") != Some(&Value::Bool(true)) {
        return Value::Null;
    }
    json!({
        "name": crate::extras::work_cards::reply_name(text(row, "label")),
        "title": crate::extras::work_cards::reply_title(text(row, "label")),
        "send": { "type": "answerSecretRequest", "requestId": row["id"] },
        // Only sent on its own: it goes to the command that waits, not into the chat.
        "sendOnly": true,
        "refuseKeys": REPLY_HOLDS_KEY,
    })
}

/// The open requests as rows of the Inbox's Pings, newest first, each with when it was asked. A row
/// names its card (`requestId`), which opens floating from it (CDXC:Inbox 2026-12-26 in
/// `notice_rows`; it replaces the card this drew in the row's place).
///
/// CDXC:Secrets 2026-12-25 DECISION:
/// User, of the card that stood apart above the chat box: "let's please show these secret requests as a
/// new type of ping that appears top of "pings" area". An open request is a ping of its own kind,
/// first of all pings, the newest first when there are several (CDXC:Inbox 2027-01-01 in `work_cards::dock`). It is listed and counted once: in
/// Pings, in Catch up and in the Inbox of every project, for a worker thread in its coordinator's.
/// Your own agent's has no Dismiss (it is stopped on it); a thread's does since 2026-12-27
/// (`relayed_approvals::dismiss_command`). An Inbox folded to a line opens for it. Since
/// 2026-12-27 it can be snoozed (CDXC:Coordinators in `inbox_snooze_all`): the agent keeps waiting,
/// for as long as its request lasts.
/// SEE-ALSO: `work_cards::dock`, `inbox_catch_up::items` (the Inbox of every project),
/// server/src/inbox_list/read.rs (its order there).
pub(crate) fn dock_rows(state: &ChatState) -> Vec<(i64, Value)> {
    let closed = &state.extras.panels.secret_request_optimistic_closed;
    let mut rows: Vec<(i64, Value)> = state
        .session
        .secret_requests
        .as_ref()
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|row| {
            let id = text(row, "id");
            text(row, "status") == "pending"
                && !id.is_empty()
                && !text(row, "label").is_empty()
                && !closed.contains_key(id)
                && !is_dismissed(state, row)
        })
        .map(|row| {
            let id = text(row, "id");
            let at = row["createdAtMs"].as_f64().unwrap_or_default() as i64;
            let key = format!("{ROW_KEY}{id}");
            let dismiss = (row["canDismiss"] == true)
                .then(|| crate::extras::relayed_approvals::dismiss_command(&key, true));
            let shown = json!({
                "key": key,
                "dismiss": dismiss,
                "kind": "secret",
                "status": "needs",
                "requestId": id,
                "title": text(row, "label"),
                "thread": text(row, "fromThreadTitle").trim(),
                "asker": if text(row, "fromSessionId").is_empty() {
                    Value::Null
                } else {
                    json!({
                        "projectId": text(row, "fromProjectId"),
                        "sessionId": text(row, "fromSessionId"),
                        "title": text(row, "fromThreadTitle"),
                    })
                },
                "askedAt": at,
                "detail": [],
                "buttons": [],
                "busy": false,
                "reply": reply_of(row),
                "mention": "",
                "needs": true,
                "holds": true,
                "stays": true,
            });
            (at, shown)
        })
        .collect();
    rows.sort_by_key(|(at, _)| std::cmp::Reverse(*at));
    rows
}

/// The card of the open request `id`, as [`project`] draws it.
pub(crate) fn card_of(state: &ChatState, id: &str) -> Option<Value> {
    project(state)
        .as_array()?
        .iter()
        .find(|card| text(card, "id") == id)
        .cloned()
}

/// Whether the secret requests of the local worker thread `(project_id, session_id)` come to this
/// chat, so its board row "Secret needed in …" (`work_cards::dock`) has nothing to add. True from
/// its first request on, not only while one is open: the board says "waits for a secret" until its
/// next refresh, and that row came up, counted, right after the request was saved.
pub(crate) fn come_here_from(state: &ChatState, project_id: &str, session_id: &str) -> bool {
    state
        .extras
        .panels
        .secret_request_threads
        .iter()
        .any(|(project, session)| project == project_id && session == session_id)
}

// CDXC:Secrets 2026-12-20 DECISION: Attach > Secret and /secret use the same
// masked card and retention choices. This local card never becomes a server
// request. Only the renderer holds pasted bytes until the owner chooses Save.
const ATTACH: &str = "composer-secret";

pub(crate) fn saving_attachment(state: &ChatState) -> bool {
    state
        .extras
        .panels
        .secret_request_calls
        .values()
        .any(|call| call.id == ATTACH)
}

pub fn open_attachment(state: &mut ChatState) {
    if state.session.can_attach_secret {
        state.extras.panels.attaching_secret = true;
        state.core.request_publish();
    }
}

fn close_attachment(panels: &mut crate::state::PanelsState) {
    panels.attaching_secret = false;
    panels.secret_attachment_name.clear();
    panels.secret_request_keep.remove(ATTACH);
    panels.secret_request_errors.remove(ATTACH);
}

/// The cards, oldest first: `[{ id, label, reason, placeholder, status, open, saved, dismissible,
/// busy, error, note, closedLabel, closeLabel, keepChoice, keep, keepLabel, keepValueLabel,
/// keepMenu, fromThread? }]`. `keepMenu` rows are `{ value, label, checked, command }`, `command`
/// being the action that picks the row. Only open requests are cards: one that ended is a line in
/// the transcript (`transcript/secret_lines.rs`, CDXC:Secrets 2026-12-22 there). A gxserver that
/// sends no lines keeps its closed cards, or an answer would leave nothing on screen: they linger
/// briefly, and a saved one closes for good on its Got it.
pub fn project(state: &ChatState) -> Value {
    let panels = &state.extras.panels;
    let ended_are_lines = state.session.secret_lines.is_some();
    let rows = state
        .session
        .secret_requests
        .as_ref()
        .and_then(Value::as_array)
        .map_or(&[][..], Vec::as_slice);
    let local = (state.session.can_attach_secret && panels.attaching_secret).then(|| json!({
        "id":ATTACH, "status":"pending", "keepChoice":true,
        "label":"Add a secret", "reason":"The name and file path will appear in chat. Keep the value in the private field."
    }));
    let cards: Vec<Value> = rows
        .iter()
        .chain(local.iter())
        .filter(|row| !text(row, "id").is_empty() && !text(row, "label").is_empty())
        .filter(|row| {
            let id = text(row, "id");
            panels
                .secret_request_optimistic_closed
                .get(id)
                .map(String::as_str)
                != Some("dismiss")
                && !is_dismissed(state, row)
        })
        .filter(|row| {
            let answered = panels
                .secret_request_optimistic_closed
                .contains_key(text(row, "id"));
            !ended_are_lines || (text(row, "status") == "pending" && !answered)
        })
        .map(|row| {
            let id = text(row, "id");
            let optimistic_declined = panels
                .secret_request_optimistic_closed
                .get(id)
                .map(String::as_str)
                == Some("decline");
            let status = if optimistic_declined {
                "declined"
            } else {
                text(row, "status")
            };
            let open = status == "pending";
            let saved = status == "saved";
            let busy = panels
                .secret_request_calls
                .values()
                .any(|pending| pending.id == id && pending.kind != "reply");
            let accepts_reference = row.get("acceptsReference") == Some(&Value::Bool(true));
            let placeholder = match text(row, "placeholder") {
                "" if accepts_reference => REFERENCE_PLACEHOLDER,
                "" => DEFAULT_PLACEHOLDER,
                placeholder => placeholder,
            };
            // A gxserver that keeps the file for the time picked says so; older ones keep a day.
            let keep_choice_shown = open && row.get("keepChoice") == Some(&Value::Bool(true));
            let picked = panels
                .secret_request_keep
                .get(id)
                .and_then(|value| keep_choice(value))
                .unwrap_or(&KEEP_CHOICES[0]);
            let saved_for = keep_choice(text(row, "keep"));
            let from_title = text(row, "fromThreadTitle").trim();
            let from_project = text(row, "fromProjectId").trim();
            let from_session = text(row, "fromSessionId").trim();
            let from_global_ref = text(row, "fromGlobalRef").trim();
            let forwarded = !from_title.is_empty() || !from_session.is_empty();
            let raw_note = if keep_choice_shown {
                picked.2
            } else {
                LEGACY_PRIVACY_NOTE
            };
            let worded = |note: &str| {
                if forwarded {
                    note.replace("only this agent's commands", "only that thread's commands")
                } else {
                    note.to_string()
                }
            };
            let note = worded(raw_note);
            let keep_menu: Vec<Value> = KEEP_CHOICES
                .iter()
                .map(|choice| {
                    json!({
                        "value": choice.0,
                        "label": choice.1,
                        "note": worded(choice.2),
                        "checked": choice.0 == picked.0,
                        "command": {
                            "type": "answerSecretRequest",
                            "requestId": id,
                            "keep": choice.0,
                        },
                    })
                })
                .collect();
            let base_closed = match status {
                "saved" => saved_for.map_or("Saved privately", |choice| choice.3),
                "declined" => "Declined",
                "timedOut" => "Timed out: the agent stopped waiting",
                "cancelled" => "Ended: the agent stopped waiting",
                _ => "",
            };
            let title = if from_title.is_empty() {
                "Secret requested".to_string()
            } else {
                format!("Secret requested \u{b7} {from_title}")
            };
            let closed_label = if base_closed.is_empty() || from_title.is_empty() {
                base_closed.to_string()
            } else {
                format!("{base_closed} \u{b7} {from_title}")
            };
            let mut card = json!({
                "id": id,
                "title": title,
                "label": text(row, "label"),
                // The agent's own words; Broadcast mode masks them with the rest of the document
                // (`transcript::screen_mask::mask_document`), keeping `realReason` beside them.
                "reason": text(row, "reason"),
                "placeholder": placeholder,
                "status": status,
                "open": open,
                "saved": saved,
                "dismissible": saved && row.get("dismissible") == Some(&Value::Bool(true)),
                "closeLabel": "Got it",
                // The × of a thread's open card: puts it away here, unanswered.
                "dismiss": (open && !busy && row.get("canDismiss") == Some(&Value::Bool(true)))
                    .then(|| crate::extras::relayed_approvals::dismiss_command(
                        &format!("{ROW_KEY}{id}"),
                        true,
                    )),
                "busy": busy,
                "error": panels.secret_request_errors.get(id).cloned().unwrap_or_default(),
                "note": note,
                "keepChoice": keep_choice_shown,
                "keep": picked.0,
                "keepLabel": KEEP_LABEL,
                "keepValueLabel": picked.1,
                "keepMenu": if keep_choice_shown { Value::Array(keep_menu) } else { Value::Null },
                "saveLabel": if busy { "Saving…" } else { "Save privately" },
                "declineLabel": "Decline",
                "closedLabel": closed_label,
                "acceptsReference": accepts_reference,
                "reply": if open { reply_of(row) } else { Value::Null },
                // What the user wrote back last, so they see it went out with the card still open.
                "replied": match text(row, "lastReply") {
                    words if open && !words.is_empty() => format!("You wrote: {words}"),
                    _ => String::new(),
                },
            });
            if id == ATTACH {
                card["attachment"] = json!(true);
                card["title"] = json!("");
                card["declineLabel"] = json!("Cancel");
                card["note"] = json!(raw_note.replace(
                    "only this agent's commands can read",
                    "on the agent's computer"
                ));
            }
            if forwarded {
                card["fromThread"] = json!({
                    "title": from_title,
                    "projectId": from_project,
                    "sessionId": from_session,
                    "globalRef": from_global_ref,
                });
            }
            card
        })
        .collect();
    Value::Array(cards)
}

/// Save (`{ requestId, secret }`), Decline (`{ requestId, decline: true }`) or, once saved,
/// Got it (`{ requestId, dismiss: true }`) of one card. An empty Save does nothing; the renderer
/// keeps its Save button off until the field has text. `{ requestId, keep }` alone picks how long
/// an open card's answer is kept and sends nothing; Save sends that pick as `answer.keep`.
/// `{ requestId, text }` writes back to the agent and leaves the card open.
pub fn answer(state: &mut ChatState, action: &UserAction, request_id: u64) -> Option<Effect> {
    let id = action
        .param("requestId")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|id| !id.is_empty())?
        .to_string();
    if id == ATTACH && action.param("open") == Some(&Value::Bool(true)) {
        open_attachment(state);
        return None;
    }
    let attaching =
        id == ATTACH && state.session.can_attach_secret && state.extras.panels.attaching_secret;
    let dismiss = action.param("dismiss") == Some(&Value::Bool(true));
    let decline = action.param("decline") == Some(&Value::Bool(true));
    let row_of = |state: &ChatState| -> Option<Value> {
        state
            .session
            .secret_requests
            .as_ref()
            .and_then(Value::as_array)
            .and_then(|rows| rows.iter().find(|row| text(row, "id") == id).cloned())
    };
    if let Some(words) = action.param("text").and_then(Value::as_str) {
        return reply(state, &id, words.trim(), row_of(state)?, request_id);
    }
    let keep_offered = attaching
        || row_of(state).is_some_and(|row| {
            text(&row, "status") == "pending" && row.get("keepChoice") == Some(&Value::Bool(true))
        });
    let picked_keep = action
        .param("keep")
        .and_then(Value::as_str)
        .and_then(keep_choice);
    if !dismiss && !decline && action.param("secret").is_none() {
        if let Some(choice) = picked_keep.filter(|_| keep_offered) {
            let errors = &mut state.extras.panels.secret_request_errors;
            if errors
                .get(&id)
                .is_some_and(|error| error == UNSUPPORTED_KEEP)
            {
                errors.remove(&id);
            }
            state
                .extras
                .panels
                .secret_request_keep
                .insert(id, choice.0.to_string());
        }
        return None;
    }
    let answerable = attaching
        || state
            .session
            .secret_requests
            .as_ref()
            .and_then(Value::as_array)
            .is_some_and(|rows| {
                rows.iter().any(|row| {
                    text(row, "id") == id
                        && if dismiss {
                            text(row, "status") == "saved"
                                && row.get("dismissible") == Some(&Value::Bool(true))
                        } else {
                            text(row, "status") == "pending"
                        }
                })
            });
    let panels = &mut state.extras.panels;
    if !answerable
        || panels
            .secret_request_calls
            .values()
            .any(|pending| pending.id == id && pending.kind != "reply")
        || panels.secret_request_optimistic_closed.contains_key(&id)
    {
        return None;
    }
    if id == ATTACH && (decline || dismiss) {
        close_attachment(panels);
        return None;
    }
    let (kind, answer) = if dismiss {
        ("dismiss", json!({ "type": "dismiss" }))
    } else if decline {
        ("decline", json!({ "type": "decline" }))
    } else {
        let secret = action.param("secret").and_then(Value::as_str)?;
        if secret.trim().is_empty() {
            return None;
        }
        let mut save = json!({ "type": "save", "secret": secret });
        if attaching {
            let name = action
                .param("name")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim();
            if name.is_empty()
                || name.len() > 48
                || !name
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b" ._-".contains(&b))
                || name.contains(secret.trim())
                || crate::composer::secret_like::looks_like_secret(name)
            {
                panels.secret_request_errors.insert(
                    id,
                    "Use a short name like API_TOKEN. Keep the key out of the name.".into(),
                );
                return None;
            }
            panels.secret_attachment_name = name.to_owned();
            save["type"] = json!("attach");
            // Kept with the file, so agents can tell what it is for (`ghostex secret list`).
            save["label"] = json!(name);
        }
        if !keep_offered && panels.secret_request_keep.contains_key(&id) {
            panels
                .secret_request_errors
                .insert(id, UNSUPPORTED_KEEP.into());
            state.core.request_publish();
            return None;
        }
        if keep_offered {
            let keep = panels
                .secret_request_keep
                .get(&id)
                .map_or(KEEP_CHOICES[0].0, String::as_str);
            save["keep"] = json!(keep);
        }
        ("save", save)
    };
    panels.secret_request_errors.remove(&id);
    if matches!(kind, "dismiss" | "decline") {
        panels
            .secret_request_optimistic_closed
            .insert(id.clone(), kind.to_string());
    }
    panels.secret_request_calls.insert(
        request_id,
        crate::state::PendingSecretCall {
            id: id.clone(),
            kind: kind.to_string(),
        },
    );
    state.core.request_publish();
    Some(Effect::SendRpc {
        request_id,
        method: ChatRpcMethod::AnswerSecretRequest,
        params: Box::new(json!({ "requestId": id, "answer": answer })),
    })
}

/// The user's words back to the agent that asked, with the card still open. Words that hold a key
/// are not sent: they would be read into the agent's context, which is what the card is for.
fn reply(
    state: &mut ChatState,
    id: &str,
    words: &str,
    row: Value,
    request_id: u64,
) -> Option<Effect> {
    if words.is_empty() || text(&row, "status") != "pending" || !reply_of(&row).is_object() {
        return None;
    }
    let panels = &mut state.extras.panels;
    state.core.request_publish();
    if reply_holds_key(words) {
        panels
            .secret_request_errors
            .insert(id.to_string(), REPLY_HOLDS_KEY.to_string());
        return None;
    }
    panels.secret_request_errors.remove(id);
    panels.secret_request_calls.insert(
        request_id,
        crate::state::PendingSecretCall {
            id: id.to_string(),
            kind: "reply".to_string(),
        },
    );
    Some(Effect::SendRpc {
        request_id,
        method: ChatRpcMethod::AnswerSecretRequest,
        params: Box::new(json!({
            "requestId": id,
            "answer": { "type": "reply", "text": words },
        })),
    })
}

/// Whether the words of a reply to a request look like they hold the key it asks for.
pub fn reply_holds_key(words: &str) -> bool {
    use crate::composer::secret_like::{looks_like_secret, private_paste};
    private_paste(words) || looks_like_secret(words)
}

/// Only the server-chosen path joins the current draft. A distinct lock
/// label keeps this out of attachment imports, including cross-machine moves.
pub fn settle_attachment(
    state: &mut ChatState,
    request_id: u64,
    answer: Result<&Value, String>,
) -> Option<Vec<Effect>> {
    let panels = &mut state.extras.panels;
    if panels.secret_request_calls.get(&request_id)?.id != ATTACH {
        return None;
    }
    panels.secret_request_calls.remove(&request_id);
    let refused = answer.as_ref().is_err_and(|message| keep_rejected(message));
    let Some(path) = answer
        .ok()
        .and_then(|v| v["file"].as_str())
        .filter(|s| !s.is_empty() && !s.contains(['\n', '\r']))
    else {
        panels.secret_request_errors.insert(
            ATTACH.into(),
            if refused {
                UNSUPPORTED_KEEP
            } else {
                "Could not save privately. Try again."
            }
            .into(),
        );
        state.core.request_publish();
        return Some(vec![]);
    };
    let reference = format!(
        "[🔒 {}]({})",
        panels.secret_attachment_name,
        path.replace('\\', "/")
            .replace('(', "\\(")
            .replace(')', "\\)")
    );
    close_attachment(panels);
    // Keep typing at the original caret. The attachment belongs to the
    // whole message, so it must not split a word or a markdown link.
    let draft = &state.composer.text;
    let content = format!("{draft} {reference}");
    Some(vec![Effect::SetComposerText {
        content,
        caret: Some(state.composer.caret),
        from_history: false,
    }])
}

/// Extract only links to saved private files, before markdown parsing.
pub(crate) fn split_attachments(markdown: &str) -> (std::borrow::Cow<'_, str>, Vec<Value>) {
    use crate::composer::reference_pills::{composer_references, ReferenceKind};
    use crate::composer::text::Utf16Text;
    if !markdown.contains("[🔒 ") {
        return (markdown.into(), Vec::new());
    }
    let mut rows = Vec::new();
    let mut body = String::new();
    let indexed = Utf16Text::new(markdown);
    let code = crate::transcript::native_markdown::code_ranges(markdown);
    let mut cursor = 0;
    for row in composer_references(markdown)
        .into_iter()
        .filter(|r| r.kind == ReferenceKind::Secret)
    {
        let start = indexed.index_of_offset(row.start);
        let end = indexed.index_of_offset(row.end);
        if !code.is_empty() {
            let byte = indexed.slice(0, start).len();
            if code.iter().any(|&(from, to)| from <= byte && byte < to) {
                continue;
            }
        }
        body.push_str(&indexed.slice(cursor, start));
        if body.ends_with(' ') && indexed.at(end) == Some(' ') {
            body.pop();
        }
        cursor = end;
        rows.push(json!({"name": row.label, "path": row.path}));
    }
    if rows.is_empty() {
        return (markdown.into(), rows);
    }
    body.push_str(&indexed.slice(cursor, indexed.len()));
    (body.trim().to_owned().into(), rows)
}

/// Takes the answer to [`answer`]: a refusal rolls back any optimistic dismiss/decline and shows
/// the reason on the card (the field keeps any typed secret so the user can retry); success holds
/// until gxserver's frame confirms. `false` when `request_id` is not one of these calls.
pub fn settle(state: &mut ChatState, request_id: u64, answer: Result<&Value, String>) -> bool {
    let panels = &mut state.extras.panels;
    let Some(call) = panels.secret_request_calls.remove(&request_id) else {
        return false;
    };
    if answer.is_ok() && call.kind == "save" && state.session.secret_lines.is_some() {
        // Saved: the card goes now, not when the frame with its line arrives a moment later.
        panels
            .secret_request_optimistic_closed
            .insert(call.id.clone(), call.kind.clone());
        state.core.request_publish();
    }
    if answer.is_ok() && call.kind == "reply" {
        // An earlier reply that failed while this one was on its way.
        if panels.secret_request_errors.remove(&call.id).is_some() {
            state.core.request_publish();
        }
    }
    if let Err(message) = answer {
        if matches!(call.kind.as_str(), "dismiss" | "decline") {
            panels.secret_request_optimistic_closed.remove(&call.id);
        }
        let message = if call.kind == "save" && keep_rejected(&message) {
            UNSUPPORTED_KEEP.to_string()
        } else if message.trim().is_empty() {
            "Could not answer the request. Try again.".to_string()
        } else {
            message
        };
        panels.secret_request_errors.insert(call.id, message);
        state.core.request_publish();
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::action::{ActionKind, UserAction};

    fn state_with(rows: Value) -> ChatState {
        let mut state = ChatState::default();
        receive(&mut state, rows);
        state
    }

    fn row(status: &str) -> Value {
        json!([{
            "id": "r1", "label": "Example token", "reason": "For the example CLI.",
            "status": status, "acceptsReference": true,
        }])
    }

    fn action(params: Value) -> UserAction {
        UserAction {
            kind: ActionKind::AnswerSecretRequest,
            params: params.as_object().cloned().unwrap_or_default(),
        }
    }

    #[test]
    fn a_save_sends_the_value_once_and_never_keeps_it() {
        let mut state = state_with(row("pending"));
        let effect = answer(
            &mut state,
            &action(json!({ "requestId": "r1", "secret": "not-a-real-token" })),
            7,
        )
        .expect("an open card sends its answer");
        let Effect::SendRpc { method, params, .. } = effect else {
            panic!("expected an RPC");
        };
        assert_eq!(method, ChatRpcMethod::AnswerSecretRequest);
        assert_eq!(params["answer"]["secret"], "not-a-real-token");
        let card = project(&state);
        assert_eq!(card[0]["busy"], true);
        assert!(!card.to_string().contains("not-a-real-token"));
        assert!(!format!("{:?}", state.extras.panels).contains("not-a-real-token"));
        // A second press while the first is in flight does nothing.
        assert!(answer(
            &mut state,
            &action(json!({ "requestId": "r1", "secret": "again" })),
            8
        )
        .is_none());
        assert!(settle(&mut state, 7, Err("Could not save".to_string())));
        assert_eq!(project(&state)[0]["error"], "Could not save");
        assert_eq!(project(&state)[0]["busy"], false);
    }

    #[test]
    fn keep_menu_sends_exactly_the_selection_and_an_old_server_cannot_extend_it() {
        let mut rows = row("pending");
        rows[0]["keepChoice"] = json!(true);
        let mut state = state_with(rows.clone());
        state.session.secret_lines = Some(Vec::new());
        let card = &project(&state)[0];
        assert_eq!(card["keep"], "always");
        let menu = card["keepMenu"].as_array().unwrap();
        let labels: Vec<_> = menu.iter().map(|item| text(item, "label")).collect();
        assert_eq!(
            labels,
            [
                "No expiry",
                "1 hour",
                "1 day",
                "3 days",
                "1 week",
                "1 month"
            ]
        );
        let save = action(json!({"requestId":"r1", "secret":"fixture"}));
        for (item, key) in menu
            .iter()
            .zip(["always", "hour", "day", "threeDays", "week", "month"])
        {
            assert!(answer(&mut state, &action(item["command"].clone()), 1).is_none());
            let Effect::SendRpc { params, .. } = answer(&mut state, &save, 2).unwrap() else {
                panic!("expected Save");
            };
            assert_eq!(params["answer"]["keep"], key);
            if matches!(key, "hour" | "day" | "threeDays") {
                let old = "answer.keep must be always, week or month.";
                assert!(settle(&mut state, 2, Err(old.into())));
                receive(&mut state, rows.clone());
                let card = &project(&state)[0];
                assert_eq!(card["open"], true);
                assert_eq!(card["busy"], false);
                assert_eq!(card["error"], UNSUPPORTED_KEEP);
                assert_eq!(card["keep"], key);
                assert!(text(card, "note").contains(text(item, "label")));
                assert!(!card.to_string().contains("fixture"));
                let Effect::SendRpc { params, .. } = answer(&mut state, &save, 3).unwrap() else {
                    panic!("expected manual retry");
                };
                assert_eq!(params["answer"]["keep"], key);
                settle(&mut state, 3, Err(old.into()));
            } else {
                settle(&mut state, 2, Err("Offline".into()));
            }
        }
    }

    #[test]
    fn losing_keep_support_does_not_send_a_save_without_the_pick() {
        let mut rows = row("pending");
        rows[0]["keepChoice"] = json!(true);
        let mut state = state_with(rows);
        answer(
            &mut state,
            &action(json!({"requestId":"r1","keep":"hour"})),
            1,
        );
        receive(&mut state, row("pending"));
        let save = action(json!({"requestId":"r1","secret":"fixture"}));
        assert!(answer(&mut state, &save, 2).is_none());
        assert_eq!(project(&state)[0]["error"], UNSUPPORTED_KEEP);
    }

    #[test]
    fn an_unsupported_attachment_expiry_keeps_the_form_open() {
        let mut state = ChatState::default();
        state.session.can_attach_secret = true;
        open_attachment(&mut state);
        answer(
            &mut state,
            &action(json!({"requestId":ATTACH,"keep":"day"})),
            1,
        );
        let save = action(json!({"requestId":ATTACH,"name":"Example","secret":"fixture"}));
        let Some(Effect::SendRpc { params, .. }) = answer(&mut state, &save, 2) else {
            panic!()
        };
        assert_eq!(params["answer"]["keep"], "day");
        let old = "answer.keep must be always, week or month.";
        assert!(settle_attachment(&mut state, 2, Err(old.into()))
            .unwrap()
            .is_empty());
        let card = &project(&state)[0];
        assert_eq!(card["open"], true);
        assert_eq!(card["keep"], "day");
        assert_eq!(card["error"], UNSUPPORTED_KEEP);
    }

    #[test]
    fn closed_or_empty_answers_send_nothing() {
        let mut state = state_with(row("pending"));
        assert!(answer(
            &mut state,
            &action(json!({ "requestId": "r1", "secret": "  " })),
            1
        )
        .is_none());
        let mut closed = state_with(row("timedOut"));
        assert!(answer(
            &mut closed,
            &action(json!({ "requestId": "r1", "decline": true })),
            1
        )
        .is_none());
        let card = project(&closed);
        assert_eq!(card[0]["open"], false);
        assert_eq!(
            card[0]["closedLabel"],
            "Timed out: the agent stopped waiting"
        );
        assert_eq!(project(&state)[0]["placeholder"], REFERENCE_PLACEHOLDER);
    }

    #[test]
    fn a_reply_leaves_the_card_open_and_never_carries_a_key() {
        let mut state = state_with(json!([{
            "id": "r1", "label": "Example token", "reason": "For the example CLI.",
            "status": "pending", "canReply": true,
        }]));
        let say = |words: &str| action(json!({ "requestId": "r1", "text": words }));
        let key = format!("ghp_{}{}", "Invented707", "Marker123456789");
        assert!(answer(&mut state, &say(&format!("use {key}")), 1).is_none());
        assert_eq!(project(&state)[0]["error"], REPLY_HOLDS_KEY);
        assert!(!format!("{:?}", state.extras.panels).contains(&key));
        let Some(Effect::SendRpc { params, .. }) =
            answer(&mut state, &say("Where do I find it?"), 2)
        else {
            panic!("a reply is sent");
        };
        assert_eq!(params["answer"]["type"], "reply");
        assert_eq!(params["answer"]["text"], "Where do I find it?");
        assert!(settle(&mut state, 2, Ok(&json!({ "ok": true }))));
        let card = project(&state);
        assert_eq!(
            (&card[0]["open"], &card[0]["busy"]),
            (&json!(true), &json!(false))
        );
        // A gxserver from before replies would take one as an answer it does not know.
        let mut older = state_with(row("pending"));
        assert_eq!(project(&older)[0]["reply"], Value::Null);
        assert!(answer(&mut older, &say("Where do I find it?"), 3).is_none());
    }

    #[test]
    fn an_ended_request_is_no_card_once_gxserver_sends_lines() {
        for status in ["saved", "declined", "timedOut", "cancelled"] {
            let mut state = state_with(row(status));
            assert_eq!(project(&state).as_array().unwrap().len(), 1, "{status}");
            state.session.secret_lines = Some(Vec::new());
            assert_eq!(project(&state), json!([]), "{status}");
        }
        let mut state = state_with(row("pending"));
        state.session.secret_lines = Some(Vec::new());
        assert_eq!(project(&state)[0]["open"], true);
    }

    #[test]
    fn an_answered_card_goes_before_the_next_frame() {
        // Save: the card stays, busy, until gxserver took it, so a refusal still shows on it.
        let mut state = state_with(row("pending"));
        state.session.secret_lines = Some(Vec::new());
        let save = action(json!({ "requestId": "r1", "secret": "not-a-real-token" }));
        answer(&mut state, &save, 1).unwrap();
        assert_eq!(project(&state)[0]["busy"], true);
        assert!(settle(&mut state, 1, Err("Could not save".to_string())));
        assert_eq!(project(&state)[0]["error"], "Could not save");
        answer(&mut state, &save, 2).unwrap();
        assert!(settle(&mut state, 2, Ok(&json!({ "ok": true }))));
        assert_eq!(project(&state), json!([]));
        // Decline: at once, and back if gxserver refuses it.
        let mut state = state_with(row("pending"));
        state.session.secret_lines = Some(Vec::new());
        answer(
            &mut state,
            &action(json!({ "requestId": "r1", "decline": true })),
            3,
        )
        .unwrap();
        assert_eq!(project(&state), json!([]));
        assert!(settle(&mut state, 3, Err("Try again".to_string())));
        assert_eq!(project(&state)[0]["error"], "Try again");
    }
}

#[cfg(test)]
mod attachment_tests {
    use super::*;
    use crate::composer::{
        attachment_moves::attachment_reference_paths, reference_pills::composer_references,
        secret_like::private_paste,
    };

    #[test]
    fn private_attachment_is_value_free_before_and_after_save() {
        let marker = format!("ghp_{}{}", "Invented707", "Marker123456789");
        assert!(private_paste(&marker));
        assert!(private_paste(
            "-----BEGIN OPENSSH PRIVATE KEY-----\nfake\n-----END OPENSSH PRIVATE KEY-----"
        ));
        assert!(!private_paste("sk-learn"));
        assert!(!private_paste(&format!("https://example.invalid/{marker}")));
        let mut state = ChatState::default();
        open_attachment(&mut state);
        assert_eq!(project(&state), json!([]));
        state.session.can_attach_secret = true;
        state.composer.text = "use now".into();
        state.composer.caret = 4;
        open_attachment(&mut state);
        let save = UserAction {
            kind: crate::action::ActionKind::AnswerSecretRequest,
            params: json!({"requestId":ATTACH,"name":"DEMO_KEY","secret":marker})
                .as_object()
                .unwrap()
                .clone(),
        };
        let Some(Effect::SendRpc { method, params, .. }) = answer(&mut state, &save, 7) else {
            panic!()
        };
        assert_eq!(method, ChatRpcMethod::AnswerSecretRequest);
        assert_eq!(params["answer"]["secret"], marker);
        assert!(!project(&state).to_string().contains(&marker));
        assert!(!format!("{:?}", state.extras.panels).contains(&marker));
        let file = "/tmp/fake/secret-requests/0123456789abcdef0123456789abcdef";
        assert_eq!(
            crate::composer::reference_menu::reference_menu_rows(file).len(),
            1
        );
        assert!(attachment_reference_paths(&format!("[File #1]({file})")).is_empty());
        assert!(crate::composer::document::send_refused(&state).is_some());
        let effects = settle_attachment(&mut state, 7, Ok(&json!({"file":file}))).unwrap();
        let [Effect::SetComposerText { content, .. }] = effects.as_slice() else {
            panic!()
        };
        assert!(!content.contains(&marker));
        assert_eq!(content, &format!("use now [🔒 DEMO_KEY]({file})"));
        assert!(attachment_reference_paths(content).is_empty());
        let row = &composer_references(content)[0];
        assert_eq!(row.label, "DEMO_KEY");
        assert_eq!(row.kind.as_str(), "secret");
        assert!(!saving_attachment(&state));
        assert!(attachment_reference_paths(&format!(
            "[File #1]({})",
            file.replace("requests/", "requests//./")
        ))
        .is_empty());
        let literal = format!("`{content}`");
        assert_eq!(split_attachments(&literal).0, literal);
        assert!(split_attachments(&literal).1.is_empty());
        let unfinished = format!("arr[0 {content}");
        assert_eq!(composer_references(&unfinished)[0].label, "DEMO_KEY");
        assert_eq!(
            crate::composer::references::remove_reference(content, row.start, row.end).text,
            "use now"
        );
        let (body, rows) = split_attachments(content);
        assert_eq!(body, "use now");
        assert_eq!(rows[0]["name"], "DEMO_KEY");
        assert_eq!(rows[0]["path"], file);
        assert!(!rows[0].to_string().contains(&marker));
        assert_eq!(
            crate::transcript::markdown_links::markdown_reference(file, "🔒 DEMO_KEY").unwrap()
                ["label"],
            "🔒 DEMO_KEY"
        );
        assert_eq!(project(&state), json!([]));
    }
}
