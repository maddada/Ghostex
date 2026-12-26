//! A chat with no window: gxserver reads a session as a chat would, takes what the Inbox of every
//! project lists from it, and runs a row's command, so the list on any client does exactly what the
//! chat's own Inbox does (server/src/inbox_list).
//!
//! CDXC:Inbox 2026-12-23 WHY:
//! A command only works against a chat's loaded state (an approval checks that its card is still
//! open, a to-do reads the version it answers), and a client that shows every project cannot keep
//! every chat loaded, least of all a phone. The rules stay here, once, and gxserver only carries
//! the calls out.

use serde_json::{json, Value};

use crate::effect::Effect;
use crate::event::Event;
use crate::extras::inbox_catch_up::items;
use crate::state::{ChatContext, ChatState, ReadKind};
use crate::wire::{ChatRpcMethod, RpcOutcome};
use crate::{turn, UserAction};

/// How many effects may follow from one event, past which something loops.
const MAX_STEPS: usize = 40;

/// A call a command makes, for the caller to carry out and [`HeadlessChat::settle`].
#[derive(Clone, Debug)]
pub struct Call {
    pub id: u64,
    pub method: String,
    pub params: Value,
}

/// The chat's state behind a pointer to its own destructor.
///
/// CDXC:Inbox 2026-12-26 WHY:
/// gxserver hands a chat between tasks, and the compiler put a copy of the state's 100 KB
/// destructor beside each of the six places that may drop one. Behind `dyn` there is one.
trait Held: Send {
    fn state(&self) -> &ChatState;
    fn state_mut(&mut self) -> &mut ChatState;
}

impl Held for ChatState {
    fn state(&self) -> &ChatState {
        self
    }
    fn state_mut(&mut self) -> &mut ChatState {
        self
    }
}

pub struct HeadlessChat {
    chat: Box<dyn Held>,
    context: ChatContext,
    refusal: Option<String>,
}

impl HeadlessChat {
    /// The chat of `session_id` as `result` (a `readSessionChat` answer) has it. `ids` is 32
    /// random bytes for the ids its calls carry. `None` when the answer is no chat. Boxed: a chat's
    /// state is large, and gxserver hands it between tasks.
    pub fn read(
        project_id: &str,
        session_id: &str,
        result: &Value,
        now_ms: f64,
        ids: [u128; 2],
    ) -> Option<Box<Self>> {
        crate::session::reads::parse_read(result)?;
        let mut state = Box::new(ChatState::default());
        state.identity.project_id = project_id.to_string();
        state.identity.session_id = session_id.to_string();
        state.identity.session_key = format!("inbox:{project_id}:{session_id}");
        state.core.controller_started = true;
        let context = ChatContext {
            now_ms,
            ..Default::default()
        }
        .with_random_ids(ids);
        let Effect::SendRpc { request_id, .. } =
            crate::session::reads::issue_read(&mut state, &context, ReadKind::Seed, None)
        else {
            return None;
        };
        let mut chat = Box::new(Self {
            chat: state,
            context,
            refusal: None,
        });
        // What a chat with a window asks for next (its catalog, its menus) nobody needs here.
        chat.drive(Event::RpcSettled {
            request_id,
            outcome: Box::new(RpcOutcome::Ok {
                result: result.clone(),
            }),
        });
        chat.refusal = None;
        chat.chat.state_mut().questions.press_guard.card_was_read();
        Some(chat)
    }

    /// `{pings, finished, snoozed}` (`extras/inbox_catch_up/items.rs`), or `None` with nothing open.
    pub fn items(&self) -> Option<Value> {
        items::items(self.chat.state(), &self.context)
    }

    /// What marks the seen item `id` unread again, while Recent still has it.
    pub fn restores(&self, id: &str) -> Option<Value> {
        items::restores(self.chat.state(), &self.context, id)
    }

    /// Runs a row's command and gives the calls it makes. An empty list means it did nothing: what
    /// it answers is gone, or it was refused ([`Self::refusal`]).
    pub fn run(&mut self, command: &Value) -> Vec<Call> {
        self.refusal = None;
        let replied;
        let command = if command["type"] == items::REPLY {
            match items::reply_command(self.chat.state(), &self.context, command) {
                Some(own) => {
                    replied = own;
                    &replied
                }
                None => return Vec::new(),
            }
        } else {
            command
        };
        match serde_json::from_value::<UserAction>(command.clone()) {
            Ok(action) => self.drive(Event::Action(Box::new(action))),
            Err(_) => Vec::new(),
        }
    }

    /// Hands a call's answer back, and gives the calls that follow from it (a to-do's answer is
    /// recorded first and then sent to the agent).
    pub fn settle(&mut self, id: u64, outcome: RpcOutcome) -> Vec<Call> {
        self.drive(Event::RpcSettled {
            request_id: id,
            outcome: Box::new(outcome),
        })
    }

    /// Why the last command did not go through, in the words the chat would have shown.
    pub fn refusal(&self) -> Option<&str> {
        self.refusal.as_deref()
    }

    /// One event, as [`crate::ChatCore::handle`] runs it for a chat with a window, without the
    /// document, the search, the voice and the timers that only a window has.
    fn turn(&mut self, event: Event) -> Vec<Effect> {
        let state = self.chat.state_mut();
        let mut effects = turn::dispatch(state, event, &self.context);
        turn::refresh(state, &self.context);
        effects.extend(turn::ask_missing(state, &self.context));
        effects
    }

    fn drive(&mut self, event: Event) -> Vec<Call> {
        let mut calls = Vec::new();
        let mut effects = self.turn(event);
        for _ in 0..MAX_STEPS {
            if effects.is_empty() {
                break;
            }
            let mut next = Vec::new();
            for effect in std::mem::take(&mut effects) {
                let follow = match effect {
                    Effect::SendRpc {
                        request_id,
                        method,
                        params,
                    } => {
                        calls.push(Call {
                            id: request_id,
                            method: ChatRpcMethod::as_str(&method).to_string(),
                            params: *params,
                        });
                        continue;
                    }
                    Effect::Toast { level, message } => {
                        if matches!(level.as_str(), "error" | "warning") {
                            self.refusal = Some(message);
                        }
                        continue;
                    }
                    // Nothing is stored for a chat with no window; its flow goes on as if it was.
                    Effect::WriteStorage { key, .. } => Event::StorageWritten { key, error: None },
                    Effect::FlushStorage { store } => Event::StorageWritten {
                        key: crate::StorageKey {
                            store,
                            suffix: String::new(),
                        },
                        error: None,
                    },
                    _ => continue,
                };
                next.extend(self.turn(follow));
            }
            effects = next;
        }
        calls
    }
}

/// What a row offers, as one string: two rows with the same id that ask for different things
/// differ in it, so an answer given to what was shown never answers what replaced it.
pub fn offer_of(item: &Value) -> String {
    json!([
        item["id"],
        item["title"],
        item["allows"],
        item["answers"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|answer| json!([answer["label"], answer["command"]]))
            .collect::<Vec<_>>(),
    ])
    .to_string()
}

/// `command` without the fields its sender fills in (`fields`).
fn without(command: &Value, fields: &[&str]) -> Value {
    let mut command = command.clone();
    if let Some(own) = command.as_object_mut() {
        own.retain(|name, _| !fields.contains(&name.as_str()));
    }
    command
}

/// Whether `command` is one `item` offers: an answer, its Seen, its Approve, its Dismiss, its Mark
/// answered, its Unsnooze, a Snooze of any length, or words or ticks sent through its Reply.
pub fn offers(item: &Value, command: &Value) -> bool {
    const LENGTH: [&str; 3] = ["hours", "snoozeIndefinite", "snoozeUntil"];
    const SENT: [&str; 2] = ["text", "picks"];
    let rows = |value: &Value| value.as_array().cloned().unwrap_or_default();
    let picks = |command: &Value| {
        rows(&command["picks"]).iter().all(|pick| {
            rows(&item["choices"])
                .iter()
                .any(|choice| choice["label"] == *pick)
        })
    };
    command.is_object()
        && (rows(&item["answers"])
            .iter()
            .any(|answer| answer["command"] == *command)
            || item["read"] == *command
            || item["review"]["approve"]["command"] == *command
            || item["dismiss"]["command"] == *command
            || item["markAnswered"] == *command
            || item["unsnooze"] == *command
            || rows(&item["snooze"]).iter().any(|row| {
                row["command"].is_object()
                    && without(&row["command"], &LENGTH) == without(command, &LENGTH)
            })
            || (item["reply"]["command"].is_object()
                && without(command, &SENT) == item["reply"]["command"]
                && picks(command)))
}
