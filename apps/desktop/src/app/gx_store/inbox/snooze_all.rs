//! Snooze all in the Inbox of every project: a clock on Urgent, and on each project for the pings and
//! the review items under it, with the same in their ⋯.
//!
//! CDXC:Inbox 2026-12-27 WHY:
//! The user wants the dots gone at the press (CDXC:Coordinators 2026-12-27 in gx-chat-core
//! extras/inbox_snooze_all.rs), so unlike the other presses that take many rows (`take_many.rs`),
//! every row's own Snooze goes out at once and Undo brings back what went, as Catch up's Restore does.
//! SEE-ALSO: the phone's src/inbox/snoozeAll.ts.

use std::collections::{BTreeMap, VecDeque};

use ghostex_gx_chat_core::extras::inbox_snooze_all::{command_of, done_label, stayed_label};
use ghostex_gx_core::{InboxList, InboxProject, MachineId, SessionKey};
use serde_json::{Map, Value, json};
use web_time::Instant;

use super::{HeldInboxAnswer, InboxAnswer, InboxItemRef, OUT_OF_REACH};
use crate::GhostexGpuiApp;

/// The fields of a Snooze that say for how long.
const LENGTH: [&str; 3] = ["hours", "snoozeIndefinite", "snoozeUntil"];

/// The rows under one heading.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum SnoozeSection {
    Urgent,
    /// A project's pings and review items, without the ones that stand under Urgent.
    Project(MachineId, String),
}

impl SnoozeSection {
    fn rows<'a>(&self, list: &'a InboxList) -> Vec<(&'a InboxProject, &'a Value)> {
        let urgent = list.urgent();
        match self {
            Self::Urgent => urgent,
            Self::Project(machine, id) => (list.shown())
                .filter(|project| project.machine == *machine && project.project_id == *id)
                .flat_map(|project| {
                    let pings = (project.pings.iter())
                        .filter(|row| urgent.is_empty() || row["urgent"] != true);
                    pings.chain(&project.review).map(move |row| (project, row))
                })
                .collect(),
        }
    }

    /// How many of its rows a press snoozes.
    pub(crate) fn count(&self, list: &InboxList) -> usize {
        let rows = self.rows(list);
        rows.iter()
            .filter(|(_, row)| snooze_of(row).is_some())
            .count()
    }
}

fn snooze_of(row: &Value) -> Option<Value> {
    command_of(row).filter(|_| row["busy"] != true)
}

/// The row's own Snooze for `length`.
fn snooze_for(row: &Value, length: &Map<String, Value>) -> Option<Value> {
    let mut command = snooze_of(row)?;
    let fields = command.as_object_mut()?;
    fields.retain(|name, _| !LENGTH.contains(&name.as_str()));
    fields.extend(length.clone());
    Some(command)
}

impl GhostexGpuiApp {
    /// Snoozes every row of `section` for the length in `picked`, a row of its menu.
    pub(crate) fn gx_store_snooze_inbox(
        &mut self,
        section: SnoozeSection,
        picked: &Value,
        cx: &mut gpui::Context<Self>,
    ) {
        let length: Map<String, Value> = LENGTH
            .into_iter()
            .filter(|name| !picked[*name].is_null())
            .map(|name| (name.to_string(), picked[name].clone()))
            .collect();
        let list = self.gx_store.inbox.list();
        let mut parts: BTreeMap<MachineId, Part> = BTreeMap::new();
        let (mut count, mut stayed) = (0, 0);
        for (project, row) in section.rows(&list) {
            let Some(command) = snooze_for(row, &length) else {
                // A saved answer waits for nobody.
                stayed += usize::from(row["kind"] != "savedAnswer" && row["busy"] != true);
                continue;
            };
            count += 1;
            let session = SessionKey {
                machine: project.machine.clone(),
                project_id: project.project_id.clone(),
                session_id: row["sessionId"].as_str().unwrap_or_default().to_string(),
            };
            let named = |id: &Value| InboxItemRef {
                session: session.clone(),
                item: id.as_str().unwrap_or_default().to_string(),
            };
            let part = parts.entry(project.machine.clone()).or_default();
            let copies = row["copyIds"].as_array().into_iter().flatten().map(named);
            part.copies.extend(copies);
            part.answers.push_back(InboxAnswer {
                item: named(&row["id"]),
                offer: row["offer"].as_str().unwrap_or_default().to_string(),
                command,
            });
        }
        if count == 0 {
            return;
        }
        let id = uuid::Uuid::new_v4().to_string();
        let words = match stayed_label(stayed) {
            stayed if stayed.is_empty() => done_label(count, "items"),
            stayed => format!("{}. {stayed}", done_label(count, "items")),
        };
        let host = &mut self.gx_store.inbox;
        for part in parts.values() {
            let answers = part.answers.iter().map(|answer| &answer.item);
            host.leaving.extend(answers.chain(&part.copies).cloned());
        }
        host.note_held(HeldInboxAnswer {
            id: id.clone(),
            answers: Vec::new(),
            words,
            until: Instant::now(),
            wait: Default::default(),
            reply: None,
            way_back: Some("restoresClosed"),
        });
        self.gx_store_join_inbox(cx);
        for (machine, part) in parts {
            let (id, length) = (id.clone(), length.clone());
            cx.spawn(async move |this, cx| {
                snooze_on(&this, &id, machine, part, &length, cx).await;
            })
            .detach();
        }
    }
}

/// What one computer is told.
#[derive(Default)]
struct Part {
    answers: VecDeque<InboxAnswer>,
    /// The copies folded into a row, each a row of its own once that one is away.
    copies: Vec<InboxItemRef>,
}

/// Snoozes `part` one after the other until it is done, undone or its computer is out of reach.
async fn snooze_on(
    app: &gpui::WeakEntity<GhostexGpuiApp>,
    id: &str,
    machine: MachineId,
    mut part: Part,
    length: &Map<String, Value>,
    cx: &mut gpui::AsyncApp,
) {
    let mut refused: Vec<String> = Vec::new();
    loop {
        let undone = app.update(cx, |app, _| app.gx_store.inbox.is_undone(id));
        if undone.unwrap_or(true) {
            break;
        }
        let Some(answer) = part.answers.pop_front() else {
            let next = app.update(cx, |app, _| {
                let host = &app.gx_store.inbox;
                let at = (part.copies.iter()).position(|copy| host.listed(copy).is_some())?;
                let row = host.listed(&part.copies[at])?;
                let answer = InboxAnswer {
                    item: part.copies[at].clone(),
                    offer: row["offer"].as_str().unwrap_or_default().to_string(),
                    command: snooze_for(row, length)?,
                };
                Some((at, answer))
            });
            let Ok(Some((at, answer))) = next else { break };
            part.copies.remove(at);
            part.answers.push_back(answer);
            continue;
        };
        let session = &answer.item.session;
        let params = json!({
            "op": "answer",
            "projectId": session.project_id,
            "sessionId": session.session_id,
            "item": answer.item.item,
            "offer": answer.offer,
            "command": answer.command,
            "answerId": "",
            "waitMs": 0,
        });
        let Some((call, result)) = super::change_inbox(app, &machine, params, cx).await else {
            return;
        };
        match result {
            Ok(list) => {
                let undone = app.update(cx, |app, cx| {
                    let host = &mut app.gx_store.inbox;
                    host.back([&answer.item]);
                    host.hold(&machine, call, Some(list));
                    // Undo restores what it names; this one landed after it.
                    let undone = host.is_undone(id);
                    if let Some(held) = host.held.iter_mut().find(|held| held.id == id) {
                        held.answers.push((String::new(), answer.item.clone()));
                    }
                    app.gx_store_join_inbox(cx);
                    undone
                });
                if undone.unwrap_or(false) {
                    let restore = super::restore_params(&answer.item);
                    let _ = super::change_inbox(app, &machine, restore, cx).await;
                }
            }
            Err(words) => {
                let gone = OUT_OF_REACH.contains(&words.as_str());
                refused.push(words);
                let _ = app.update(cx, |app, _| app.gx_store.inbox.back([&answer.item]));
                if gone {
                    refused.extend(part.answers.iter().map(|_| String::new()));
                    break;
                }
            }
        }
    }
    let _ = app.update(cx, |app, cx| {
        let host = &mut app.gx_store.inbox;
        host.back(part.answers.iter().map(|answer| &answer.item));
        host.back(&part.copies);
        app.gx_store_join_inbox(cx);
        app.gx_store_refresh_inbox(machine, cx);
        if let Some(words) = refused.iter().find(|words| !words.is_empty()) {
            let title = match refused.len() {
                1 => "1 item was not snoozed".to_string(),
                count => format!("{count} items were not snoozed"),
            };
            app.dispatch_gpui_app_modal_toast("error", &title, words, cx);
        }
    });
}
