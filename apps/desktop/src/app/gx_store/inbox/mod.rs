//! The Inbox of every project as this app holds it: each computer's own list (gxserver
//! server/src/inbox_list), joined by gx-core `inbox_list.rs` for the sidebar's Inbox row
//! (native_sidebar/inbox_row.rs) and the page it opens (app/native_inbox/).
//!
//! A computer's list is read when its stream goes live and whenever its daemon announces
//! `inboxChanged`. A click on a row leaves the list at once; gxserver waits out the Undo and sends
//! the answer, so closing the app never loses it.

mod asked;
mod machines;

use std::collections::BTreeMap;
use std::rc::Rc;

use ghostex_gx_core::{
    INBOX_READ_ENDPOINT, INBOX_UPDATE_ENDPOINT, InboxList, MachineId, MachineInbox, SessionKey,
    joined_inbox, sidebar_project_order,
};
use serde_json::{Value, json};
use web_time::{Duration, Instant};

pub(crate) use asked::PageAsk;

use super::gx_rpc;
use crate::GhostexGpuiApp;

/// How long an answer can be taken back, as Catch up's (gx-chat-core `inbox_catch_up/held.rs`).
pub(crate) const UNDO: Duration = Duration::from_millis(5_000);
/// How soon a list that could not be read is asked for again, and the longest it comes to wait.
const RETRY_FIRST: Duration = Duration::from_secs(2);
const RETRY_LONGEST: Duration = Duration::from_secs(60);

/// One item of the list, wherever it is.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct InboxItemRef {
    pub(crate) session: SessionKey,
    pub(crate) item: String,
}

/// An answer that can still be taken back.
#[derive(Clone, Debug)]
pub(crate) struct HeldInboxAnswer {
    pub(crate) id: String,
    pub(crate) item: InboxItemRef,
    /// "Allow: Send the test order".
    pub(crate) words: String,
    pub(crate) until: Instant,
}

#[derive(Default)]
pub(crate) struct InboxHost {
    lists: BTreeMap<MachineId, Value>,
    /// The number of the last call each list came from: an older answer that arrives later is
    /// dropped.
    applied: BTreeMap<MachineId, u64>,
    calls: u64,
    /// The number of the last read of each list: a read that failed is tried again only while no
    /// later one was made.
    reads: BTreeMap<MachineId, u64>,
    /// The items a click just answered, gone from the list before gxserver says so.
    leaving: Vec<InboxItemRef>,
    asked: Vec<asked::AskedPage>,
    held: Vec<HeldInboxAnswer>,
    /// The computers and whether each was online, as the last join saw them.
    machines: Vec<(MachineId, bool)>,
    joined: Rc<InboxList>,
}

impl InboxHost {
    pub(crate) fn list(&self) -> Rc<InboxList> {
        self.joined.clone()
    }

    /// The newest answer that can still be taken back.
    pub(crate) fn held(&self) -> Option<&HeldInboxAnswer> {
        self.held.last().filter(|held| held.until > Instant::now())
    }

    fn next_call(&mut self) -> u64 {
        self.calls += 1;
        self.calls
    }

    fn hold(&mut self, machine: &MachineId, call: u64, list: Option<Value>) {
        let applied = self.applied.entry(machine.clone()).or_default();
        if *applied > call {
            return;
        }
        *applied = call;
        match list {
            Some(list) => {
                self.lists.insert(machine.clone(), list);
            }
            None => {
                self.lists.remove(machine);
            }
        }
    }

    /// `list` without the rows a click just answered and the pages just asked to be changed.
    fn without_leaving(&self, machine: &MachineId, list: &Value) -> Value {
        let mut list = list.clone();
        for project in list["projects"].as_array_mut().into_iter().flatten() {
            let project_id = project["projectId"].clone();
            let mut unread = 0;
            for field in ["pings", "finished", "snoozed"] {
                let Some(rows) = project[field].as_array_mut() else {
                    continue;
                };
                rows.retain(|row| {
                    !self.leaving.iter().any(|leaving| {
                        leaving.session.machine == *machine
                            && project_id == leaving.session.project_id.as_str()
                            && row["sessionId"] == leaving.session.session_id.as_str()
                            && row["id"] == leaving.item.as_str()
                    }) && !self.is_asked(machine, row)
                });
                if field == "pings" {
                    unread = rows.iter().filter(|row| row["unread"] == true).count();
                }
            }
            project["unread"] = json!(unread);
        }
        list
    }
}

impl GhostexGpuiApp {
    /// Reads one computer's list and joins it in. A computer that cannot be reached keeps its last
    /// one, shown again when it is back; one whose Ghostex has no Inbox has none.
    pub(crate) fn gx_store_refresh_inbox(
        &mut self,
        machine: MachineId,
        cx: &mut gpui::Context<Self>,
    ) {
        self.gx_store_read_inbox(machine, RETRY_FIRST, cx);
    }

    /// CDXC:Inbox 2026-12-24 WHY: any failed read used to empty the list in Ghostex web, as if
    /// nothing waited, and nothing asked again until something else changed. Only a Ghostex that
    /// says it has no Inbox for this app empties it; every other failure keeps the last list and
    /// asks again after `retry`, waiting twice as long each time.
    fn gx_store_read_inbox(
        &mut self,
        machine: MachineId,
        retry: Duration,
        cx: &mut gpui::Context<Self>,
    ) {
        let Some(route) = self.gx_store_inbox_route(&machine) else {
            return;
        };
        let call = self.gx_store.inbox.next_call();
        self.gx_store.inbox.reads.insert(machine.clone(), call);
        cx.spawn(async move |this, cx| {
            let answer = gx_rpc(route, INBOX_READ_ENDPOINT, json!({})).await;
            let list = match answer {
                Ok(list) => Some(list),
                Err(error) if matches!(error.code.as_deref(), Some("notFound" | "forbidden")) => {
                    None
                }
                Err(_) => {
                    cx.background_executor().timer(retry).await;
                    let _ = this.update(cx, |this, cx| {
                        if this.gx_store.inbox.reads.get(&machine) == Some(&call) {
                            this.gx_store_read_inbox(machine, (retry * 2).min(RETRY_LONGEST), cx);
                        }
                    });
                    return;
                }
            };
            let _ = this.update(cx, |this, cx| {
                this.gx_store.inbox.hold(&machine, call, list);
                this.gx_store_join_inbox(cx);
            });
        })
        .detach();
    }

    /// Joins every computer's list again and redraws what shows it.
    pub(crate) fn gx_store_join_inbox(&mut self, cx: &mut gpui::Context<Self>) {
        let machines = self.gx_store_inbox_machines();
        let store = &mut self.gx_store;
        let listed = |machine: &MachineId| machines.iter().any(|(listed, ..)| listed == machine);
        store.inbox.lists.retain(|machine, _| listed(machine));
        store.inbox.applied.retain(|machine, _| listed(machine));
        store.inbox.reads.retain(|machine, _| listed(machine));
        store.inbox.machines = machines
            .iter()
            .map(|(machine, _, online)| (machine.clone(), *online))
            .collect();
        store.inbox.settle_asked();
        let inputs = &store.sidebar_list.last_inputs;
        let parts: Vec<(Option<Value>, Vec<String>)> = machines
            .iter()
            .map(|(machine, ..)| {
                let list = store.inbox.lists.get(machine);
                (
                    list.map(|list| store.inbox.without_leaving(machine, list)),
                    match list {
                        Some(_) => sidebar_project_order(&store.core, inputs, machine),
                        None => Vec::new(),
                    },
                )
            })
            .collect();
        let computers: Vec<MachineInbox<'_>> = machines
            .iter()
            .zip(&parts)
            .map(|((machine, name, online), (list, order))| MachineInbox {
                machine,
                machine_name: name,
                online: *online,
                list: list.as_ref(),
                order,
            })
            .collect();
        let joined = joined_inbox(&computers);
        if *store.inbox.joined != joined {
            store.inbox.joined = Rc::new(joined);
        }
        self.refresh_open_inbox_projects_menu();
        self.sync_inbox_tour(cx);
        cx.notify();
    }

    /// The sidebar's list is being brought up to date: join again when a computer went offline,
    /// came back, or joined or left the sidebar, and, while the page is up, to follow the
    /// projects' order.
    pub(in crate::app::gx_store) fn gx_store_inbox_store_changed(
        &mut self,
        cx: &mut gpui::Context<Self>,
    ) {
        let machines: Vec<(MachineId, bool)> = self
            .gx_store_inbox_machines()
            .into_iter()
            .map(|(machine, _, online)| (machine, online))
            .collect();
        if self.inbox_showing() || machines != self.gx_store.inbox.machines {
            self.gx_store_join_inbox(cx);
        }
    }

    /// Mute, Unmute, or a project ticked in the Projects menu.
    pub(crate) fn gx_store_choose_inbox_project(
        &mut self,
        machine: MachineId,
        params: Value,
        cx: &mut gpui::Context<Self>,
    ) {
        self.gx_store_update_inbox(machine, params, "Your choice was not saved", None, cx);
    }

    /// Runs a row's own command. With `undo` words it can be taken back for a moment.
    pub(crate) fn gx_store_answer_inbox_item(
        &mut self,
        item: InboxItemRef,
        offer: &str,
        command: Value,
        undo: Option<String>,
        cx: &mut gpui::Context<Self>,
    ) {
        if self.gx_store.inbox.leaving.contains(&item) {
            return;
        }
        let id = uuid::Uuid::new_v4().to_string();
        let wait = if undo.is_some() { UNDO.as_millis() } else { 0 };
        let params = json!({
            "op": "answer",
            "projectId": item.session.project_id,
            "sessionId": item.session.session_id,
            "item": item.item,
            "offer": offer,
            "command": command,
            "answerId": id,
            "waitMs": wait as u64,
        });
        let host = &mut self.gx_store.inbox;
        host.leaving.push(item.clone());
        host.held.retain(|held| held.until > Instant::now());
        if let Some(words) = undo {
            host.held.push(HeldInboxAnswer {
                id,
                item: item.clone(),
                words,
                until: Instant::now() + UNDO,
            });
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(UNDO).await;
                let _ = this.update(cx, |_, cx| cx.notify());
            })
            .detach();
        }
        let machine = item.session.machine.clone();
        self.gx_store_join_inbox(cx);
        self.gx_store_update_inbox(machine, params, "Your answer was not sent", Some(item), cx);
    }

    /// Takes the newest answer back.
    pub(crate) fn gx_store_undo_inbox_answer(&mut self, cx: &mut gpui::Context<Self>) {
        let Some(id) = self.gx_store.inbox.held().map(|held| held.id.clone()) else {
            return;
        };
        let host = &mut self.gx_store.inbox;
        let Some(held) = host.held.iter().position(|held| held.id == id) else {
            return;
        };
        let held = host.held.remove(held);
        host.leaving.retain(|leaving| *leaving != held.item);
        self.gx_store_update_inbox(
            held.item.session.machine,
            json!({ "op": "undo", "answerId": held.id }),
            "Too late to undo",
            None,
            cx,
        );
    }

    fn gx_store_update_inbox(
        &mut self,
        machine: MachineId,
        params: Value,
        failed: &'static str,
        answered: Option<InboxItemRef>,
        cx: &mut gpui::Context<Self>,
    ) {
        let route = self.gx_store_inbox_route(&machine);
        let call = self.gx_store.inbox.next_call();
        cx.spawn(async move |this, cx| {
            let answer = match route {
                Some(route) => {
                    gx_rpc(route, INBOX_UPDATE_ENDPOINT, params)
                        .await
                        .map_err(|error| {
                            if error.unanswered {
                                "This computer could not be reached.".to_string()
                            } else {
                                error.message
                            }
                        })
                }
                None => Err("This computer is offline.".to_string()),
            };
            let _ = this.update(cx, |this, cx| {
                let host = &mut this.gx_store.inbox;
                if let Some(answered) = &answered {
                    host.leaving.retain(|leaving| leaving != answered);
                }
                match answer {
                    Ok(list) => {
                        host.hold(&machine, call, Some(list));
                        this.gx_store_join_inbox(cx);
                    }
                    Err(words) => {
                        if let Some(answered) = &answered {
                            host.held.retain(|held| held.item != *answered);
                        }
                        this.gx_store_join_inbox(cx);
                        // The row may have changed under the click: what it is now.
                        this.gx_store_refresh_inbox(machine, cx);
                        this.dispatch_gpui_app_modal_toast("error", failed, &words, cx);
                    }
                }
            });
        })
        .detach();
    }
}
