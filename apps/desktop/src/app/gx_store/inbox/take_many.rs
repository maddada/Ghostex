//! Several rows of the Inbox of every project taken at once behind one Undo (`clear_all.rs` says
//! which).
//!
//! CDXC:Inbox 2026-12-25 DECISION:
//! User: "add dismiss all for pings (with undo)". The rule is the chat Inbox's own (gx-chat-core
//! `inbox_dismiss_all`): each ping's own Dismiss, permissions and secrets stay and the Undo line
//! says how many and why.
//!
//! CDXC:Inbox 2026-12-25 WHY:
//! Unlike one answer, whose wait gxserver keeps (`mod.rs`), this press waits here and nothing is
//! sent before its Undo is over: closing Ghostex inside it dismisses nothing. It then goes out as
//! single answers with no wait, which every gxserver with an Inbox takes.
//! SEE-ALSO: the phone's src/inbox/takeMany.ts.

use std::collections::BTreeMap;

use ghostex_gx_core::{INBOX_READ_ENDPOINT, MachineId, SessionKey};
use serde_json::{Value, json};
use web_time::Instant;

use super::clear_all::{InboxSweep, remove_answers};
use super::{
    HeldInboxAnswer, InboxAnswer, InboxHost, InboxItemRef, OUT_OF_REACH, gx_rpc, undo_many,
};
use crate::GhostexGpuiApp;

/// A press waiting out its Undo.
pub(super) struct Waiting {
    id: String,
    sweep: InboxSweep,
    answers: Vec<InboxAnswer>,
    /// The copies that the list folds into a row: each is a row of its own once that one is gone,
    /// and leaves with it.
    copies: Vec<InboxItemRef>,
}

/// One row of a press.
pub(super) struct Picked {
    answer: InboxAnswer,
    copies: Vec<InboxItemRef>,
}

impl Picked {
    pub(super) fn new(session: SessionKey, row: &Value, command: Value) -> Self {
        let copies = (row["copyIds"].as_array().into_iter().flatten())
            .map(|copy| InboxItemRef {
                session: session.clone(),
                item: copy.as_str().unwrap_or_default().to_string(),
            })
            .collect();
        Self {
            answer: answer_to(session, row, command),
            copies,
        }
    }
}

fn answer_to(session: SessionKey, row: &Value, command: Value) -> InboxAnswer {
    InboxAnswer {
        item: InboxItemRef {
            session,
            item: row["id"].as_str().unwrap_or_default().to_string(),
        },
        offer: row["offer"].as_str().unwrap_or_default().to_string(),
        command,
    }
}

impl InboxHost {
    /// Undo on a press that has not gone out: forgetting it is all there is to take back.
    pub(super) fn forget_many(&mut self, id: &str) -> bool {
        let Some(at) = self.taking.iter().position(|waiting| waiting.id == id) else {
            return false;
        };
        let waiting = self.taking.remove(at);
        self.back(waiting.answers.iter().map(|answer| &answer.item));
        self.back(&waiting.copies);
        true
    }

    /// The items are the list's again.
    pub(super) fn back<'a>(&mut self, items: impl IntoIterator<Item = &'a InboxItemRef>) {
        for item in items {
            self.leaving.retain(|leaving| leaving != item);
        }
    }

    /// The row as its computer lists it now, also while it is leaving.
    pub(super) fn listed(&self, item: &InboxItemRef) -> Option<&Value> {
        (self.lists.get(&item.session.machine)?["projects"].as_array()?)
            .iter()
            .filter(|project| project["projectId"] == item.session.project_id.as_str())
            .flat_map(|project| {
                ["pings", "finished", "suggestions"].map(|field| project[field].as_array())
            })
            .flatten()
            .flatten()
            .find(|row| {
                row["sessionId"] == item.session.session_id.as_str()
                    && row["id"] == item.item.as_str()
            })
    }
}

impl GhostexGpuiApp {
    /// Takes `picked` out of the list behind one Undo, which says `words`.
    pub(super) fn gx_store_take_many(
        &mut self,
        sweep: InboxSweep,
        picked: Vec<Picked>,
        words: String,
        cx: &mut gpui::Context<Self>,
    ) {
        let (mut answers, mut copies) = (Vec::new(), Vec::new());
        for mut one in picked {
            copies.append(&mut one.copies);
            answers.push(one.answer);
        }
        if answers.is_empty() {
            return;
        }
        let id = uuid::Uuid::new_v4().to_string();
        let wait = undo_many();
        let host = &mut self.gx_store.inbox;
        host.leaving
            .extend(answers.iter().map(|answer| answer.item.clone()));
        host.leaving.extend(copies.iter().cloned());
        host.note_held(HeldInboxAnswer {
            id: id.clone(),
            answers: Vec::new(),
            words,
            until: Instant::now() + wait,
            wait,
            reply: None,
            way_back: None,
        });
        host.taking.push(Waiting {
            id: id.clone(),
            sweep,
            answers,
            copies,
        });
        self.gx_store_join_inbox(cx);
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(wait).await;
            let _ = this.update(cx, |this, cx| {
                this.gx_store_send_many(&id, cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// The Undo is over: each row's own command goes out, one after the other on a computer.
    fn gx_store_send_many(&mut self, id: &str, cx: &mut gpui::Context<Self>) {
        let host = &mut self.gx_store.inbox;
        let Some(at) = host.taking.iter().position(|waiting| waiting.id == id) else {
            return;
        };
        let waiting = host.taking.remove(at);
        let sweep = waiting.sweep;
        type Part = (Vec<InboxAnswer>, Vec<InboxItemRef>);
        let mut parts: BTreeMap<MachineId, Part> = BTreeMap::new();
        for answer in waiting.answers {
            let part = parts.entry(answer.item.session.machine.clone());
            part.or_default().0.push(answer);
        }
        for copy in waiting.copies {
            let part = parts.entry(copy.session.machine.clone());
            part.or_default().1.push(copy);
        }
        for (machine, (answers, copies)) in parts {
            cx.spawn(async move |this, cx| {
                if sweep == InboxSweep::RemoveAnswers {
                    remove_on(&this, machine, answers, cx).await;
                } else {
                    send_on(&this, sweep, machine, answers, copies, cx).await;
                }
            })
            .detach();
        }
    }
}

/// gxserver's words when the user's answer from another device waits out its Undo
/// (server/src/server/held_answers.rs `answered_elsewhere`).
const ANSWERED_ELSEWHERE: &str = "An answer from another device is on its way.";

/// Takes answers to deleted chats out of their computer's list, all in one call.
async fn remove_on(
    app: &gpui::WeakEntity<GhostexGpuiApp>,
    machine: MachineId,
    answers: Vec<InboxAnswer>,
    cx: &mut gpui::AsyncApp,
) {
    let items: Vec<InboxItemRef> = answers.into_iter().map(|answer| answer.item).collect();
    let Some((call, answer)) = super::change_inbox(app, &machine, remove_answers(&items), cx).await
    else {
        return;
    };
    let _ = app.update(cx, |app, cx| {
        let host = &mut app.gx_store.inbox;
        host.back(&items);
        match answer {
            Ok(list) => {
                host.hold(&machine, call, Some(list));
                app.gx_store_join_inbox(cx);
            }
            Err(words) => {
                app.gx_store_join_inbox(cx);
                let title = InboxSweep::RemoveAnswers.failed(items.len());
                app.dispatch_gpui_app_modal_toast("error", &title, &words, cx);
            }
        }
    });
}

/// Sends `answers` to their computer. One answered or changed meanwhile is refused there and
/// is simply what the list says it is now; only one that is still there as it was did not go.
async fn send_on(
    app: &gpui::WeakEntity<GhostexGpuiApp>,
    sweep: InboxSweep,
    machine: MachineId,
    answers: Vec<InboxAnswer>,
    mut copies: Vec<InboxItemRef>,
    cx: &mut gpui::AsyncApp,
) {
    let mut refused: Vec<(InboxAnswer, String)> = Vec::new();
    let mut queue: std::collections::VecDeque<InboxAnswer> = answers.into();
    loop {
        let Some(answer) = queue.pop_front() else {
            // What was folded into the ones that are gone has a row of its own now.
            let next = app.update(cx, |app, _| {
                let host = &app.gx_store.inbox;
                let at = copies.iter().position(|copy| host.listed(copy).is_some())?;
                let row = host.listed(&copies[at])?;
                let command = sweep.command(row)?;
                Some((at, answer_to(copies[at].session.clone(), row, command)))
            });
            match next {
                Ok(Some((at, answer))) => {
                    copies.remove(at);
                    queue.push_back(answer);
                    continue;
                }
                _ => break,
            }
        };
        let session = &answer.item.session;
        let params = json!({
            "op": "answer",
            "projectId": session.project_id,
            "sessionId": session.session_id,
            "item": answer.item.item,
            "offer": answer.offer,
            "command": answer.command,
            "unlessAnswered": answer.item.item,
            "answerId": "",
            "waitMs": 0,
        });
        match super::change_inbox(app, &machine, params, cx).await {
            None => return,
            Some((call, Ok(list))) => {
                let _ = app.update(cx, |app, cx| {
                    let host = &mut app.gx_store.inbox;
                    host.back([&answer.item]);
                    host.hold(&machine, call, Some(list));
                    app.gx_store_join_inbox(cx);
                });
            }
            Some((_, Err(words))) => {
                let gone = OUT_OF_REACH.contains(&words.as_str());
                refused.push((answer, words.clone()));
                if gone {
                    refused.extend(queue.drain(..).map(|answer| (answer, words.clone())));
                    break;
                }
            }
        }
    }
    let read = app.update(cx, |app, _| {
        let call = app.gx_store.inbox.next_call(&machine);
        (call, app.gx_store_inbox_route(&machine))
    });
    let fresh = match read {
        Ok((call, Some(route))) if !refused.is_empty() => {
            (gx_rpc(route, INBOX_READ_ENDPOINT, json!({ "fresh": true })).await)
                .ok()
                .map(|list| (call, list))
        }
        _ => None,
    };
    let _ = app.update(cx, |app, cx| {
        let host = &mut app.gx_store.inbox;
        if let Some((call, list)) = fresh {
            host.hold(&machine, call, Some(list));
        }
        host.back(refused.iter().map(|(answer, _)| &answer.item));
        refused.retain(|(answer, _)| {
            (host.listed(&answer.item)).is_some_and(|row| row["offer"] == answer.offer.as_str())
        });
        // The user answered it on another device: nothing to report.
        refused.retain(|(_, words)| words != ANSWERED_ELSEWHERE);
        host.back(&copies);
        app.gx_store_join_inbox(cx);
        app.gx_store_refresh_inbox(machine, cx);
        if let Some((_, words)) = refused.last() {
            let title = sweep.failed(refused.len());
            app.dispatch_gpui_app_modal_toast("error", &title, words, cx);
        }
    });
}
