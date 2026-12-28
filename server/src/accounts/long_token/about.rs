//! What became of a sent token: the other computer goes on by itself (its normal sign-in ends, the
//! user signs in there again, Claude refuses the token), so the computer that sent it asks now and
//! then, and Settings shows what it last heard. The question also tells whether a computer's
//! Ghostex knows the wizard's tokens at all, before anything is sent to it.

use std::collections::{BTreeMap, HashMap};
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use super::send::{self, Failed};
use super::{held, kept, night_cover};
use crate::cloud_boxes::long_token::{self as tokens, ComputerState, Said};
use crate::connected_computers::ConnectedComputer;
use crate::server::AppState;

/// How long an answer is new enough while Settings shows it.
const ASK_EVERY: Duration = Duration::from_secs(20);

/// The answer to `about`: every account whose token `server_id` sent here, and what it does.
pub(super) fn answer(state: &AppState, server_id: &str) -> Value {
    let mut accounts = serde_json::Map::new();
    let refused = signed_out_tokens();
    // Sent by a Ghostex from before the wizard: used here, and no copy is kept.
    for sent in held::all()
        .iter()
        .filter(|sent| sent.from == server_id && !sent.left)
    {
        let does = if refused.contains(&sent.account_id) {
            "refused"
        } else {
            "saved"
        };
        accounts.insert(sent.account_id.clone(), json!({ "state": does }));
    }
    for (id, view) in tokens::views(&state.paths) {
        let sent = view
            .from
            .as_ref()
            .is_some_and(|from| from.server_id == server_id);
        if !view.has_token || !sent || accounts.contains_key(&id) {
            continue;
        }
        let made_at = view.added_at.as_deref().unwrap_or_default();
        let does = if night_cover::refused(&id, made_at) {
            "refused"
        } else if night_cover::on(&id).is_some() {
            "saved"
        } else if night_cover::changes_soon(&id) {
            "changing"
        } else {
            "standsBy"
        };
        let kept_until = kept::until(&id).map(|at| at.to_rfc3339());
        accounts.insert(id, json!({ "state": does, "keptUntil": kept_until }));
    }
    json!({ "accounts": accounts })
}

/// The accounts that run on a token here which a chat reported as no longer working.
fn signed_out_tokens() -> Vec<String> {
    crate::accounts::runtime::current_snapshot()
        .accounts
        .iter()
        .filter(|found| found.long_token && found.status == "loginRequired")
        .map(crate::accounts::endpoint::account_id)
        .collect()
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Knows {
    Yes,
    /// Its Ghostex is older than the wizard.
    No,
}

struct Asked {
    at: Instant,
    knows: Option<Knows>,
}

static ASKED: LazyLock<Mutex<HashMap<String, Asked>>> = LazyLock::new(Default::default);

/// Whether the computer's Ghostex knows the wizard's tokens, as far as it was asked.
pub(super) fn knows(server_id: &str) -> Option<Knows> {
    ASKED
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(server_id)?
        .knows
}

/// Asks every computer that can be reached and wasn't asked just now, each on a thread of its own.
/// Settings reads what they said on its next look.
pub(super) fn ask_soon(state: &AppState) {
    for computer in due(ASK_EVERY) {
        let state = state.clone();
        std::thread::spawn(move || {
            if ask(&state, &computer) {
                crate::cloud_boxes::logins_changed(&state);
            }
        });
    }
}

/// Asks the computers that have a token. BLOCKING.
pub(super) fn ask_now(state: &AppState) {
    let told: Vec<String> = tokens::views(&state.paths)
        .into_values()
        .flat_map(|view| view.computers.into_keys())
        .collect();
    for computer in due(ASK_EVERY) {
        if told.contains(&computer.server_id) {
            ask(state, &computer);
        }
    }
}

fn due(every: Duration) -> Vec<ConnectedComputer> {
    let now = Instant::now();
    let mut asked = ASKED.lock().unwrap_or_else(|e| e.into_inner());
    crate::connected_computers::list()
        .into_iter()
        .filter_map(|listed| crate::connected_computers::find(&listed.server_id))
        .filter(|computer| send::reachable(computer).is_ok())
        .filter(|computer| {
            let last = asked.entry(computer.server_id.clone());
            let mut due = false;
            let last = last.or_insert_with(|| {
                due = true;
                Asked {
                    at: now,
                    knows: None,
                }
            });
            due |= last.at.elapsed() >= every;
            if due {
                last.at = now;
            }
            due
        })
        .collect()
}

/// True when something changed.
fn ask(state: &AppState, computer: &ConnectedComputer) -> bool {
    let (knows, accounts) = match send::call(computer, json!({ "op": "about" })) {
        Ok(answer) => {
            let accounts: BTreeMap<String, Said> = answer["accounts"]
                .as_object()
                .into_iter()
                .flatten()
                .filter_map(|(id, account)| {
                    let state = match account["state"].as_str()? {
                        "saved" => ComputerState::Ready,
                        "changing" => ComputerState::Changing,
                        "standsBy" => ComputerState::StandsBy,
                        "refused" => ComputerState::Refused,
                        _ => return None,
                    };
                    let kept_until = account["keptUntil"].as_str().map(str::to_string);
                    Some((id.clone(), Said { state, kept_until }))
                })
                .collect();
            (Knows::Yes, Some(accounts))
        }
        Err(Failed::Away(_)) => return false,
        // It answered, and doesn't know the question.
        Err(Failed::Older | Failed::Refused(_)) => (Knows::No, None),
    };
    let known = {
        let mut asked = ASKED.lock().unwrap_or_else(|e| e.into_inner());
        asked
            .get_mut(&computer.server_id)
            .and_then(|asked| asked.knows.replace(knows))
    };
    let server_id = &computer.server_id;
    let mut views = tokens::views(&state.paths);
    // Until its token took over there, it read the usage itself and wanted none.
    let took_over: Vec<send::Key> = accounts
        .iter()
        .flatten()
        .filter(|(_, said)| said.state == ComputerState::Ready)
        .filter(|(id, _)| {
            let before = views
                .remove(*id)
                .and_then(|view| view.computers.get(server_id).map(|there| there.state));
            before != Some(ComputerState::Ready)
        })
        .map(|(id, _)| (id.clone(), server_id.clone()))
        .collect();
    let noted =
        accounts.is_some_and(|accounts| tokens::note_about(&state.paths, server_id, &accounts));
    if noted && !took_over.is_empty() {
        took_over.iter().for_each(super::usage::offer_again);
        super::usage::push(state);
    }
    noted || known != Some(knows)
}
