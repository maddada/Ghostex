//! Secret requests (server/src/secret_requests/): the private cards above the composer where the
//! user answers an agent's `ghostex secret request`, and their Save and Decline.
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
const KEEP_LABEL: &str = "Keep";

/// How long a saved secret's file is kept: `(value, menu label, the card's note, the saved
/// card's line)`, the default first.
///
/// CDXC:Secrets 2026-12-05 DECISION:
/// User: "lets please make it not save for 24h by default. let the user pick, but by default make it save without expiry but user can pick to save for 1 week or 1 month if they want from dropdown in the card". The open card has a Keep menu (No expiry, preselected; 1 week; 1 month) whose pick is sent as `answer.keep` with Save. The menu shows only when gxserver says it keeps the file for the time picked (`keepChoice` on the row); an older gxserver keeps today's 24 hour note and no menu.
/// SEE-ALSO: server/src/secret_requests/store.rs (`SecretKeep`, the sweep), apps/desktop/src/app/native_chat/secret_request.rs, apps/mobile/app/src/chat/native/cards/SecretRequestCard.tsx.
const KEEP_CHOICES: [(&str, &str, &str, &str); 3] = [
    (
        "always",
        "No expiry",
        "Kept out of the chat. Saved to a private file only this agent's commands can read, with no expiry.",
        "Saved privately, no expiry",
    ),
    (
        "week",
        "1 week",
        "Kept out of the chat. Saved to a private file only this agent's commands can read, deleted after 1 week.",
        "Saved privately for 1 week",
    ),
    (
        "month",
        "1 month",
        "Kept out of the chat. Saved to a private file only this agent's commands can read, deleted after 1 month.",
        "Saved privately for 1 month",
    ),
];

fn keep_choice(
    value: &str,
) -> Option<&'static (&'static str, &'static str, &'static str, &'static str)> {
    KEEP_CHOICES.iter().find(|choice| choice.0 == value)
}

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
    let has_inbox_version = state.session.server_inbox_version.is_some();
    let panels = &mut state.extras.panels;
    panels.secret_request_errors.retain(|id, _| {
        let now = status_of(Some(&requests), id);
        matches!(now.as_str(), "pending" | "saved") && now == status_of(previous.as_ref(), id)
    });
    panels
        .secret_request_keep
        .retain(|id, _| status_of(Some(&requests), id) == "pending");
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
                "decline" => now == "pending",
                _ => false,
            }
        });
    }
    state.session.secret_requests = Some(requests);
}

/// Whether the current chat already carries an open (pending) secret request forwarded from the
/// local worker thread `(project_id, session_id)`. Used by `work_cards::dock` to avoid drawing a
/// redundant "Open thread" Inbox row while the live password card is already open above the box.
pub(crate) fn has_open_forwarded_from(
    state: &ChatState,
    project_id: &str,
    session_id: &str,
) -> bool {
    if project_id.is_empty() || session_id.is_empty() {
        return false;
    }
    state
        .session
        .secret_requests
        .as_ref()
        .and_then(Value::as_array)
        .is_some_and(|rows| {
            rows.iter().any(|row| {
                let id = text(row, "id");
                text(row, "status") == "pending"
                    && !state
                        .extras
                        .panels
                        .secret_request_optimistic_closed
                        .contains_key(id)
                    && text(row, "fromProjectId") == project_id
                    && text(row, "fromSessionId") == session_id
            })
        })
}

/// The cards, oldest first: `[{ id, label, reason, placeholder, status, open, saved, dismissible,
/// busy, error, note, closedLabel, closeLabel, keepChoice, keep, keepLabel, keepValueLabel,
/// keepMenu, fromThread? }]`. `keepMenu` rows are `{ value, label, checked, command }`, `command`
/// being the action that picks the row. Answered cards linger briefly so a second client sees them
/// close; a saved one closes for good on its Got it.
pub fn project(state: &ChatState) -> Value {
    let panels = &state.extras.panels;
    let rows = state
        .session
        .secret_requests
        .as_ref()
        .and_then(Value::as_array)
        .map_or(&[][..], Vec::as_slice);
    let cards: Vec<Value> = rows
        .iter()
        .filter(|row| !text(row, "id").is_empty() && !text(row, "label").is_empty())
        .filter(|row| {
            let id = text(row, "id");
            panels
                .secret_request_optimistic_closed
                .get(id)
                .map(String::as_str)
                != Some("dismiss")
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
                .any(|pending| pending.id == id);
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
            let note = if forwarded {
                raw_note.replace("only this agent's commands", "only that thread's commands")
            } else {
                raw_note.to_string()
            };
            let keep_menu: Vec<Value> = KEEP_CHOICES
                .iter()
                .map(|choice| {
                    json!({
                        "value": choice.0,
                        "label": choice.1,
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
            });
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
pub fn answer(state: &mut ChatState, action: &UserAction, request_id: u64) -> Option<Effect> {
    let id = action
        .param("requestId")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|id| !id.is_empty())?
        .to_string();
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
    let keep_offered = row_of(state).is_some_and(|row| {
        text(&row, "status") == "pending" && row.get("keepChoice") == Some(&Value::Bool(true))
    });
    let picked_keep = action
        .param("keep")
        .and_then(Value::as_str)
        .and_then(keep_choice);
    if !dismiss && !decline && action.param("secret").is_none() {
        if let Some(choice) = picked_keep.filter(|_| keep_offered) {
            state
                .extras
                .panels
                .secret_request_keep
                .insert(id, choice.0.to_string());
        }
        return None;
    }
    let answerable = state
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
            .any(|pending| pending.id == id)
        || panels.secret_request_optimistic_closed.contains_key(&id)
    {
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

/// Takes the answer to [`answer`]: a refusal rolls back any optimistic dismiss/decline and shows
/// the reason on the card (the field keeps any typed secret so the user can retry); success holds
/// until gxserver's frame confirms. `false` when `request_id` is not one of these calls.
pub fn settle(state: &mut ChatState, request_id: u64, answer: Result<&Value, String>) -> bool {
    let panels = &mut state.extras.panels;
    let Some(call) = panels.secret_request_calls.remove(&request_id) else {
        return false;
    };
    if let Err(message) = answer {
        if matches!(call.kind.as_str(), "dismiss" | "decline") {
            panels.secret_request_optimistic_closed.remove(&call.id);
        }
        let message = if message.trim().is_empty() {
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
}
