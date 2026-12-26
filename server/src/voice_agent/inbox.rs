//! What waits on the user in a session beyond what its chat shows: a coordinator's open cards,
//! the session's Needs you to-dos and what only the user may allow (owner_asks/), for `get_pending_prompt` and a call's briefing.
//!
//! CDXC:VoiceMode 2026-12-23 WHY: `get_pending_prompt` read only the chat and said nothing waits while cards were open in the Inbox. They are read out but never answered by voice, since a misheard "go" would authorize work, so every answer sends the user to the app. Their words go to the provider only when the user asks: a call's briefing carries the counts, and with questions left out of the read-out they never go.

use std::sync::Arc;

use ghostex_gx_protocol::approval::SensitiveAction;
use serde_json::{json, Value};

use super::question_forms::short;
use super::read_out::ReadOut;
use super::sessions::{SessionInfo, VoiceState};
use crate::domain::DomainRepository;
use crate::server::AppState;
use crate::storage::open_gxserver_database;

/// `waitingForYou` of `get_pending_prompt`: the counts, what the open cards and to-dos ask (on this
/// computer, `texts` wanted and questions not left out by `settings`), and where the user answers
/// them. `None` when nothing waits.
pub(super) async fn waiting(
    state: &Arc<AppState>,
    session: &SessionInfo,
    settings: ReadOut,
    texts: bool,
) -> Option<Value> {
    let mut value = json!({ "counts": session.for_you.to_value()? });
    let mut note = "Cards, Needs you to-dos and approvals counted here can't be answered by voice: the user answers them in the app, as well as any open question not listed under questionForms.".to_string();
    if session.computer.is_some() {
        note.push_str(" This session is on another computer: what its to-dos ask can't be read from here, and its cards and the approvals only the user can give are not counted.");
    } else if settings.hides_questions() {
        note.push_str(" What they ask is hidden by the user's read-out setting for questions: say only how many wait and that they answer them in the app.");
    } else if !texts {
        note.push_str(
            " What they ask is not given here: call get_pending_prompt when the user asks for it.",
        );
    } else {
        let (state, session) = (state.clone(), session.clone());
        let approvals = approvals(&session);
        let (cards, todos) = tokio::task::spawn_blocking(move || read(&state, &session))
            .await
            .unwrap_or_default();
        for (key, asks) in [
            ("cards", cards),
            ("needsYou", todos),
            ("approvals", approvals),
        ] {
            if !asks.is_empty() {
                value[key] = json!(asks);
            }
        }
    }
    value["note"] = json!(note);
    Some(value)
}

/// `get_pending_prompt`'s answer while the chat shows no prompt: what else waits there, an
/// approval that can't be read included, why it waits without asking anything, or that nothing
/// does.
pub(super) fn without_prompt(session: &SessionInfo, forms: bool, for_you: bool) -> Value {
    let (kind, note) = if let Some(attention) = session.attention() {
        let kind = match (forms, for_you) {
            (true, _) => "questionForms",
            (_, true) => "waitingForYou",
            _ => attention.key(),
        };
        (kind, attention.note())
    } else if session.shown_state() == VoiceState::WaitingOnApproval {
        ("approval", "An approval waits here that can't be read from this call. Tell the user to answer it in Ghostex.")
    } else if !forms && session.shown.state == Some(VoiceState::WaitingOnQuestion) {
        ("question", "A question waits here that can't be read from this call. Tell the user to answer it in Ghostex.")
    } else if forms {
        ("questionForms", "")
    } else if for_you {
        ("waitingForYou", "")
    } else if session.computer.is_some() {
        ("none", "No question card or permission prompt is waiting. Ghostex forms and Live pages in a chat on another computer can't be read from here; the user can answer those in Ghostex.")
    } else {
        (
            "none",
            "Nothing is waiting for an answer in this session right now.",
        )
    };
    let mut answer = json!({ "ok": true, "session": session.to_tool_value(), "kind": kind });
    if !note.is_empty() {
        answer["note"] = json!(note);
    }
    answer
}

/// The open cards and to-dos the counts hold. Blocking.
fn read(state: &AppState, session: &SessionInfo) -> (Vec<Value>, Vec<Value>) {
    let Ok(db) = open_gxserver_database(&state.paths) else {
        return Default::default();
    };
    let cards = match session.for_you.cards {
        0 => Vec::new(),
        _ => crate::coordinators::waiting_cards(
            &db,
            &(session.project_id.clone(), session.session_id.clone()),
        ),
    };
    let row = DomainRepository::new(&db, state.metadata.server_id.as_str())
        .get_session(&session.project_id, &session.session_id)
        .ok()
        .flatten()
        .filter(|_| session.for_you.needs_you > 0)
        .unwrap_or_default();
    (
        cards
            .iter()
            .map(|(item, card)| {
                let reference = if card.tag.is_empty() { item } else { &card.tag };
                let answers = crate::coordinators::parse_answers(&card.answers);
                ask(reference, &card.text, &card.detail, answers)
            })
            .collect(),
        crate::session_needs_you::waiting_todos(&row)
            .into_iter()
            .map(todo)
            .collect(),
    )
}

/// What agents ask Ghostex for and only the user may allow (owner_asks/). A step Autopilot held is
/// said without its words: they can be a command, which has a read-out setting of its own.
fn approvals(session: &SessionInfo) -> Vec<Value> {
    let chat = (session.project_id.clone(), session.session_id.clone());
    crate::owner_asks::waiting()
        .into_iter()
        .filter(|ask| ask.homes.iter().any(|home| home.chat == chat))
        .map(|ask| match ask.request.action {
            SensitiveAction::AutopilotHeldStep => json!({ "asks": "Autopilot held a step" }),
            _ => json!({ "asks": short(&ask.request.summary, 300) }),
        })
        .collect()
}

fn todo(item: &Value) -> Value {
    let text = |key: &str| item.get(key).and_then(Value::as_str).unwrap_or_default();
    let answers = item.get("answers").and_then(Value::as_array);
    let options = answers
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(|label| json!({ "label": label, "recommended": label == text("recommended") }))
        .collect();
    ask(text("tag"), text("title"), text("detail"), options)
}

/// One card or to-do as the model gets it: its ref, what it asks, the start of the explanation
/// under it and its one-click answers.
fn ask(reference: &str, text: &str, detail: &str, options: Vec<Value>) -> Value {
    let mut ask = json!({ "ref": reference, "asks": short(text, 300) });
    if !detail.is_empty() {
        ask["detail"] = json!(short(detail, 300));
    }
    if !options.is_empty() {
        ask["options"] = json!(options);
    }
    ask
}
