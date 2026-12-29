//! A REMOTE machine's project collections and Spaces documents: read from that machine's side
//! state, edited by the same planners this computer's use, and sent back down its own tunnel.
//!
//! CDXC:RemoteMachines 2026-09-25 DECISION:
//! A Project Group or Space edit made on a remote machine's tab keeps its exact behaviour (the same
//! `/api/updateSidebarProjectCollections` or `/api/updateSidebarSpaces` call with the same `state`,
//! the same 20-second limit, the same shaping, no toast, and the machine's presentation refreshed
//! afterwards), but it is sent from Rust through `gx_rpc(remote, ...)` instead of reaching the old
//! runtime's `updateRemoteSidebarProjectCollections` and `updateRemoteSidebarSpaces`. This
//! supersedes the 2026-09-21 decision (plan question 3 option A) that routed the edit through those
//! runtime functions: the user decided on 2026-09-21 to delete QuickJS from the desktop ("after
//! chat, port the app runtime ... and delete QuickJS from desktop") and on 2026-09-25 "i want this
//! whole project done"; the port's orchestrator took this recommended option while the user was
//! asked, and the user may still revert it. The STORE computes the document, as it does for this
//! computer's; `handleSidebarMessage` never had arms for the gestures themselves (`moveGroup`,
//! `moveToSpace` and the rest), because the page answered that family itself.
//!
//! **A remote document is HELD, never owned.** There is no stored key, no debounce, no
//! pending-push guard and no echo funnel: `updateSidebarProjectCollections` with a
//! `remoteMachineId` is one direct call, and the machine's answer comes back on the presentation
//! and replaces the held copy. That is what the page did and all it did, so nothing here waits for
//! a read before it edits, and blocker 9's drop queue must never hold a remote drop for this
//! computer's keys.
//!
//! CDXC:RemoteMachines 2026-12-29 DECISION:
//! User, of what was still slow on another computer ("Changing groups"): "can we speed up the slow
//! ones too?" An edit shows at once, over the copy that machine publishes (gx-core `DocumentEdit`),
//! and when the machine refuses or does not answer it goes back and one notice says why. This
//! supersedes "no toast" above; the call and its 20 seconds are the same. One document is on its
//! way at a time: the next one holds everything the one before changed, so only the newest waits.
//!
//! SEE-ALSO: apps/desktop/src/app/gx_store/project_docs.rs.

use std::collections::HashMap;
use std::time::Duration;

use ghostex_gx_core::{
    CollectionsDocument, Event, Intent, MachineId, SideStateUpdate, SpacesDocument,
};
use serde_json::{Value, json};

use super::gx_rpc_with_timeout;
use crate::GhostexGpuiApp;
use crate::app::helpers::gpui_remote_sidebar_request_params;

/// `requestRemoteGxserver`'s default limit, which both edits used.
const REMOTE_TIMEOUT: Duration = Duration::from_secs(20);

const NOT_CONNECTED: &str = "That computer isn't connected.";
/// By when a machine that took an edit has published it.
const PUBLISHED_BY: Duration = Duration::from_secs(5);

/// A document on its way, and as the list shows it meanwhile.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Edited {
    wire: Value,
    shown: Option<SideStateUpdate>,
}

/// The per-machine state a remote edit needs, and what this run did with them. Memory only.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct RemoteProjectDocsHost {
    /// `adoptCollections`'s `Math.max(parsed.nextCollectionNumber, previous?.nextCollectionNumber
    /// ?? 1)`, kept per machine.
    next_collection_numbers: HashMap<String, i64>,
    /// The machine and path of each document on its way, with the newer one that goes after it.
    sending: HashMap<(String, &'static str), Option<Edited>>,
    /// When the last notice that an edit failed was shown.
    said_ms: u64,
    pub(super) counters: RemoteProjectDocCounters,
}

/// What this app run sent down the machine tunnels. Memory only.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct RemoteProjectDocCounters {
    /// Collections documents sent to a remote machine.
    pub(crate) collection_writes: u64,
    /// Spaces documents sent to a remote machine.
    pub(crate) space_writes: u64,
    /// Project order writes a remote gesture did not send at all. See
    /// `ProjectMovePlan::without_group_order`: the order the sidebar page posted for a remote drag
    /// named two machines and was refused by the runtime, so a remote reorder has never saved one.
    pub(crate) orders_dropped: u64,
    /// Edits not sent because the machine has no live tunnel or the document failed the bridge's
    /// shaping. Its own counter because a silent drop here is an edit that vanished.
    pub(crate) unsent: u64,
}

impl GhostexGpuiApp {
    /// The remote machine whose tab is open, or `None` for this computer's.
    pub(crate) fn gx_store_selected_remote_machine_id(&self) -> Option<String> {
        let selected = self.gx_store.sidebar_ui.selected_machine_id();
        match selected == ghostex_gx_core::LOCAL_MACHINE_ID {
            true => None,
            false => Some(selected.to_string()),
        }
    }

    /// One machine's collections document, as the page's `ui.metadata.collections[machineId]` held
    /// it: the daemon's copy with this run's `nextCollectionNumber` floor over it.
    ///
    /// The floor is the reason this is not a bare parse. The number is an in-memory counter, not a
    /// field the remote daemon maintains, so without it two Add to Group gestures in a row, made
    /// before the first answer comes back, both name their folder "Group 7".
    pub(crate) fn gx_store_remote_collections(&mut self, machine_id: &str) -> CollectionsDocument {
        let mut document = self
            .gx_store
            .core
            .presentation()
            .machine(&MachineId::Remote(machine_id.to_string()))
            .and_then(|machine| machine.side_state().project_collections.as_ref())
            .map(CollectionsDocument::from_wire)
            .unwrap_or_else(CollectionsDocument::empty);
        let held = self
            .gx_store
            .remote_project_docs
            .next_collection_numbers
            .entry(machine_id.to_string())
            .or_insert(1);
        document.next_collection_number = document.next_collection_number.max(*held);
        *held = document.next_collection_number;
        document
    }

    /// One machine's Spaces document, or `None` when it has published none.
    ///
    /// `None` is `ui.metadata.spaces[machineId]` being undefined, which every arm of the planners
    /// treats as "the tick does nothing at all", so it must stay distinct from an empty document.
    pub(crate) fn gx_store_remote_spaces(&self, machine_id: &str) -> Option<SpacesDocument> {
        self.gx_store
            .core
            .presentation()
            .machine(&MachineId::Remote(machine_id.to_string()))
            .and_then(|machine| machine.side_state().spaces.as_ref())
            .map(SpacesDocument::from_wire)
    }

    /// `post({ type: 'updateSidebarProjectCollections', state, remoteMachineId })`.
    pub(crate) fn gx_store_send_remote_collections(
        &mut self,
        machine_id: &str,
        document: &CollectionsDocument,
        cx: &mut gpui::Context<Self>,
    ) {
        // The counter this run just spent, so the next create on the same machine cannot reuse it
        // while the machine's answer is still in flight.
        self.gx_store
            .remote_project_docs
            .next_collection_numbers
            .insert(machine_id.to_string(), document.next_collection_number);
        self.gx_store.remote_project_docs.counters.collection_writes += 1;
        self.gx_store_send_remote_project_doc(
            "/api/updateSidebarProjectCollections",
            machine_id,
            Edited {
                shown: serde_json::from_value(document.to_wire_json())
                    .ok()
                    .map(SideStateUpdate::ProjectCollections),
                wire: document.to_wire_json(),
            },
            cx,
        );
    }

    /// `post({ type: 'updateSidebarSpaces', state, remoteMachineId })`.
    ///
    /// `/api/updateSidebarSpaces` is on the daemon's remote allowlist (`server/src/protocol.rs`),
    /// checked rather than assumed, so this really does reach the machine.
    pub(crate) fn gx_store_send_remote_spaces(
        &mut self,
        machine_id: &str,
        document: &SpacesDocument,
        cx: &mut gpui::Context<Self>,
    ) {
        self.gx_store.remote_project_docs.counters.space_writes += 1;
        self.gx_store_send_remote_project_doc(
            "/api/updateSidebarSpaces",
            machine_id,
            Edited {
                shown: serde_json::from_value(document.to_wire_json())
                    .ok()
                    .map(SideStateUpdate::Spaces),
                wire: document.to_wire_json(),
            },
            cx,
        );
    }

    /// Shows the document and sends it, `{ state }`, down the machine's tunnel. The machine's
    /// presentation is read again once the call is back, whatever it said: an edit nobody answered
    /// for may still have landed.
    fn gx_store_send_remote_project_doc(
        &mut self,
        path: &'static str,
        machine_id: &str,
        document: Edited,
        cx: &mut gpui::Context<Self>,
    ) {
        if self
            .gpui_remote_gxserver_request_target(machine_id)
            .is_none()
        {
            self.gx_store.remote_project_docs.counters.unsent += 1;
            self.gx_store_say_groups_not_changed(NOT_CONNECTED, cx);
            return;
        }
        self.gx_store_edit_remote_document(machine_id, &document, false, cx);
        let slot = (machine_id.to_string(), path);
        let sending = &mut self.gx_store.remote_project_docs.sending;
        if let Some(next) = sending.get_mut(&slot) {
            *next = Some(document);
            return;
        }
        sending.insert(slot.clone(), None);
        cx.spawn(async move |this, cx| {
            let mut document = document;
            loop {
                let state = json!({ "state": document.wire });
                let request = this.update(cx, |this, _| {
                    let params = gpui_remote_sidebar_request_params(path, state);
                    params.zip(this.gpui_remote_gxserver_request_target(&slot.0))
                });
                let Ok(request) = request else { return };
                let failed = match request {
                    Some((params, target)) => {
                        gx_rpc_with_timeout(Some(target), path, params, REMOTE_TIMEOUT)
                            .await
                            .err()
                            .map(|error| match error.unanswered {
                                true => "That computer didn't answer.".to_string(),
                                false => error.message,
                            })
                    }
                    None => Some(NOT_CONNECTED.to_string()),
                };
                let next = this.update(cx, |this, cx| {
                    let docs = &mut this.gx_store.remote_project_docs;
                    let next = docs.sending.get_mut(&slot).and_then(Option::take);
                    if next.is_none() {
                        docs.sending.remove(&slot);
                        if let Some(why) = &failed {
                            this.gx_store_edit_remote_document(&slot.0, &document, true, cx);
                            this.gx_store_say_groups_not_changed(why, cx);
                        }
                    }
                    this.refresh_gpui_remote_gxserver_presentation_in_background(&slot.0);
                    next
                });
                match next {
                    Ok(Some(next)) => document = next,
                    Ok(None) if failed.is_none() => break,
                    _ => return,
                }
            }
            // The machine has it: what it publishes shows from here on, also when it kept what it
            // had.
            cx.background_executor().timer(PUBLISHED_BY).await;
            let _ = this.update(cx, |this, cx| {
                this.gx_store_edit_remote_document(&slot.0, &document, true, cx);
            });
        })
        .detach();
    }

    fn gx_store_edit_remote_document(
        &mut self,
        machine_id: &str,
        document: &Edited,
        ends: bool,
        cx: &mut gpui::Context<Self>,
    ) {
        let Some(shown) = document.shown.clone() else {
            return;
        };
        let edit = Intent::EditDocument {
            machine: MachineId::Remote(machine_id.to_string()),
            document: Box::new(shown),
            ends,
        };
        let output = (self.gx_store.core).handle(Event::Intent(edit), super::host::now_ms());
        if !output.changes.is_empty() {
            self.gx_store.sidebar_list.note_changes(&output.changes);
            self.gx_store_update_sidebar_list(cx);
        }
    }

    /// One notice for one press: an Ungroup sends the groups and the Spaces.
    fn gx_store_say_groups_not_changed(&mut self, why: &str, cx: &mut gpui::Context<Self>) {
        let now = super::host::now_ms();
        let said = &mut self.gx_store.remote_project_docs.said_ms;
        if now.saturating_sub(std::mem::replace(said, now)) < 2_000 {
            return;
        }
        let why = format!("{why} It's back as it was.");
        self.dispatch_gpui_app_modal_toast("error", "Couldn't change the groups", &why, cx);
    }

    /// The counters, for the periodic summary in `sidebar_remote.rs`.
    pub(super) fn gx_store_remote_project_doc_counters(&self) -> RemoteProjectDocCounters {
        self.gx_store.remote_project_docs.counters
    }

    /// A remote gesture whose project order write was dropped.
    pub(super) fn gx_store_note_remote_order_dropped(&mut self) {
        self.gx_store.remote_project_docs.counters.orders_dropped += 1;
    }
}

/// The counters as the summary carries them: 4 keys at depth 2.
pub(super) fn remote_project_doc_counters_json(counters: &RemoteProjectDocCounters) -> Value {
    json!({
        "collectionWrites": counters.collection_writes,
        "spaceWrites": counters.space_writes,
        "ordersDropped": counters.orders_dropped,
        "unsent": counters.unsent,
    })
}
