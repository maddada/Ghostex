//! Dismiss all pings in the Inbox of every project: of one project, or of all the projects shown.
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
//! SEE-ALSO: the phone's src/inbox/dismissAll.ts.

use std::collections::BTreeMap;

use ghostex_gx_chat_core::extras::inbox_dismiss_all::{PressCount, stays};
use ghostex_gx_core::{INBOX_READ_ENDPOINT, InboxProject, MachineId, SessionKey};
use serde_json::{Value, json};
use web_time::Instant;

use super::{HeldInboxAnswer, InboxAnswer, InboxHost, InboxItemRef, OUT_OF_REACH, UNDO, gx_rpc};
use crate::GhostexGpuiApp;

/// A press waiting out its Undo.
pub(super) struct Waiting {
    id: String,
    answers: Vec<InboxAnswer>,
    /// The copies of a ping that the list folds into it: each is a ping of its own once that one
    /// is gone, and leaves with it.
    copies: Vec<InboxItemRef>,
}

/// Whether Dismiss all would dismiss any of the project's pings.
pub(crate) fn can_dismiss_all(project: &InboxProject) -> bool {
    project.pings.iter().any(|row| stays(row).is_none())
}

fn answer_to(session: SessionKey, row: &Value) -> InboxAnswer {
    InboxAnswer {
        item: InboxItemRef {
            session,
            item: row["id"].as_str().unwrap_or_default().to_string(),
        },
        offer: row["offer"].as_str().unwrap_or_default().to_string(),
        command: row["dismiss"]["command"].clone(),
    }
}

impl InboxHost {
    /// Undo on a press that has not gone out: forgetting it is all there is to take back.
    pub(super) fn forget_dismiss_all(&mut self, id: &str) -> bool {
        let Some(at) = self.dismissing.iter().position(|waiting| waiting.id == id) else {
            return false;
        };
        let waiting = self.dismissing.remove(at);
        self.back(waiting.answers.iter().map(|answer| &answer.item));
        self.back(&waiting.copies);
        true
    }

    /// The items are the list's again.
    fn back<'a>(&mut self, items: impl IntoIterator<Item = &'a InboxItemRef>) {
        for item in items {
            self.leaving.retain(|leaving| leaving != item);
        }
    }

    /// The row as its computer lists it now, also while it is leaving.
    fn listed(&self, item: &InboxItemRef) -> Option<&Value> {
        (self.lists.get(&item.session.machine)?["projects"].as_array()?)
            .iter()
            .filter(|project| project["projectId"] == item.session.project_id.as_str())
            .flat_map(|project| project["pings"].as_array().into_iter().flatten())
            .find(|row| {
                row["sessionId"] == item.session.session_id.as_str()
                    && row["id"] == item.item.as_str()
            })
    }
}

impl GhostexGpuiApp {
    /// Takes every ping that has a Dismiss out of the list, those of `project` (its computer and
    /// id) or of all the projects shown, behind one Undo.
    pub(crate) fn gx_store_dismiss_all_inbox_pings(
        &mut self,
        project: Option<(MachineId, String)>,
        cx: &mut gpui::Context<Self>,
    ) {
        let list = self.gx_store.inbox.list();
        let mut count = PressCount::default();
        let (mut answers, mut copies) = (Vec::new(), Vec::new());
        for shown in list.shown().filter(|shown| {
            project
                .as_ref()
                .is_none_or(|(machine, id)| shown.machine == *machine && shown.project_id == *id)
        }) {
            // A saved answer is kept to copy; no chat waits for it.
            for row in (shown.pings.iter()).filter(|row| row["kind"] != "savedAnswer") {
                count.add(row);
                if stays(row).is_some() {
                    continue;
                }
                let session = SessionKey {
                    machine: shown.machine.clone(),
                    project_id: shown.project_id.clone(),
                    session_id: row["sessionId"].as_str().unwrap_or_default().to_string(),
                };
                for copy in row["copyIds"].as_array().into_iter().flatten() {
                    copies.push(InboxItemRef {
                        session: session.clone(),
                        item: copy.as_str().unwrap_or_default().to_string(),
                    });
                }
                answers.push(answer_to(session, row));
            }
        }
        if answers.is_empty() {
            return;
        }
        let id = uuid::Uuid::new_v4().to_string();
        let host = &mut self.gx_store.inbox;
        host.leaving
            .extend(answers.iter().map(|answer| answer.item.clone()));
        host.leaving.extend(copies.iter().cloned());
        host.held.retain(|held| held.until > Instant::now());
        host.held.push(HeldInboxAnswer {
            id: id.clone(),
            answers: Vec::new(),
            words: match count.stayed() {
                stayed if stayed.is_empty() => count.label(),
                stayed => format!("{}. {stayed}", count.label()),
            },
            until: Instant::now() + UNDO,
        });
        host.dismissing.push(Waiting {
            id: id.clone(),
            answers,
            copies,
        });
        self.gx_store_join_inbox(cx);
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(UNDO).await;
            let _ = this.update(cx, |this, cx| {
                this.gx_store_send_dismiss_all(&id, cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// The Undo is over: each ping's own Dismiss goes out, one after the other on a computer.
    fn gx_store_send_dismiss_all(&mut self, id: &str, cx: &mut gpui::Context<Self>) {
        let host = &mut self.gx_store.inbox;
        host.held.retain(|held| held.id != id);
        let Some(at) = host.dismissing.iter().position(|waiting| waiting.id == id) else {
            return;
        };
        let waiting = host.dismissing.remove(at);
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
                dismiss_on(&this, machine, answers, copies, cx).await;
            })
            .detach();
        }
    }
}

/// gxserver's words when the user's answer from another device waits out its Undo
/// (server/src/server/held_answers.rs `answered_elsewhere`).
const ANSWERED_ELSEWHERE: &str = "An answer from another device is on its way.";

/// Dismisses `answers` on their computer. One answered or changed meanwhile is refused there and
/// is simply what the list says it is now; only one that is still there as it was did not go.
async fn dismiss_on(
    app: &gpui::WeakEntity<GhostexGpuiApp>,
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
                (stays(row).is_none()).then(|| (at, answer_to(copies[at].session.clone(), row)))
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
        refused.retain(|(answer, _)| {
            (host.listed(&answer.item)).is_some_and(|row| row["offer"] == answer.offer.as_str())
        });
        host.back(refused.iter().map(|(answer, _)| &answer.item));
        // The user answered it on another device: nothing to report.
        refused.retain(|(_, words)| words != ANSWERED_ELSEWHERE);
        host.back(&copies);
        app.gx_store_join_inbox(cx);
        app.gx_store_refresh_inbox(machine, cx);
        if let Some((_, words)) = refused.last() {
            let title = match refused.len() {
                1 => "1 ping was not dismissed".to_string(),
                count => format!("{count} pings were not dismissed"),
            };
            app.dispatch_gpui_app_modal_toast("error", &title, words, cx);
        }
    });
}
