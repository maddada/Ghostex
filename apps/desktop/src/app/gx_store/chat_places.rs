//! Where the user put chats in Ghostex Classic's list: read from this computer's gxserver, handed to
//! gx-core with the rest of the list's inputs, and changed there. While the window shows Ghostex
//! Flow its lanes have the same places (flow_lanes.rs) and this rests.

use std::sync::Arc;

use ghostex_gx_core::flow_lanes::{FlowDocument, FlowEditContext};
use ghostex_gx_core::{
    SessionPlace, SessionPlaceLands, SessionPlaceMenu, plan_session_drop, plan_session_place,
    session_place_menu,
};
use serde_json::{Value, json};

use super::rpc::gx_rpc;
use crate::GhostexGpuiApp;

#[derive(Default)]
pub(crate) struct ChatPlacesHost {
    /// The newest read or change sent; an older answer is dropped.
    request: u64,
    /// gxserver has answered, also when it has none to give.
    answered: bool,
}

impl ChatPlacesHost {
    fn next_request(&mut self) -> u64 {
        self.request += 1;
        self.request
    }
}

impl GhostexGpuiApp {
    /// Reads the places: when this computer's gxserver is back, and when it says they changed (here,
    /// in the CLI, or on another computer). An older gxserver has none.
    pub(super) fn gx_store_read_chat_places(&mut self, cx: &mut gpui::Context<Self>) {
        let request = self.gx_store.chat_places.next_request();
        cx.spawn(async move |this, cx| {
            let answer = gx_rpc(None, "/api/readFlowLanes", json!({})).await;
            let _ = this.update(cx, |this, cx| {
                if let Ok(answer) = &answer {
                    this.gx_store_chat_places_read(request, answer, cx);
                }
                if !std::mem::replace(&mut this.gx_store.chat_places.answered, true) {
                    this.gx_store_sidebar_state_changed(cx);
                }
            });
        })
        .detach();
    }

    /// Whether the list knows which chats were put elsewhere, and so which Space a chat is in.
    pub(super) fn gx_store_chat_places_known(&self) -> bool {
        self.gx_store.chat_places.answered || self.gx_store_chat_places().is_some()
    }

    fn gx_store_chat_places_read(
        &mut self,
        request: u64,
        answer: &Value,
        cx: &mut gpui::Context<Self>,
    ) {
        #[cfg(not(ghostex_web))]
        {
            self.gx_store_sign_ins_read(answer, cx);
            if self.gx_store.flow_lanes.running() {
                return;
            }
        }
        let wire = answer.get("flowLanes");
        let is_newest = self.gx_store.chat_places.request == request;
        if let Some(wire) = wire.filter(|_| is_newest) {
            self.gx_store_set_chat_places(Some(FlowDocument::from_wire(wire)), cx);
        }
    }

    pub(super) fn gx_store_set_chat_places(
        &mut self,
        places: Option<FlowDocument>,
        cx: &mut gpui::Context<Self>,
    ) {
        let host = &mut self.gx_store.sidebar_list.last_inputs.host;
        if host.chat_places.as_deref() == places.as_ref() {
            return;
        }
        host.chat_places = places.map(Arc::new);
        // The list may be in the middle of being built.
        self.gx_store.sidebar_list.mark_dirty();
        cx.spawn(async move |this, cx| {
            let _ = this.update(cx, |this, cx| this.gx_store_sidebar_state_changed(cx));
        })
        .detach();
    }

    /// Puts a chat where `place` says, with a notice that offers to undo it.
    fn gx_store_put_chat(&mut self, place: SessionPlace, cx: &mut gpui::Context<Self>) {
        let Some(places) = self.gx_store_chat_places() else {
            return;
        };
        let context = FlowEditContext {
            token: "shown",
            ..FlowEditContext::default()
        };
        match places.apply(&place.edits, &place.names, &context) {
            Ok(applied) => self.gx_store_set_chat_places(Some(applied.document), cx),
            Err(reason) => return self.gx_store_chat_not_moved(&reason, cx),
        }
        let change = json!({ "edits": place.edits, "names": place.names });
        // gxserver's words are Ghostex Flow's, and there are no lanes here.
        let own_line = !matches!(place.lands, SessionPlaceLands::On(_));
        let says = own_line.then(|| ghostex_i18n::tr("On its own line").to_string());
        self.gx_store_send_chat_place(change, Some((place.row, says)), cx);
    }

    fn gx_store_chat_places(&self) -> Option<Arc<FlowDocument>> {
        let inputs = &self.gx_store.sidebar_list.last_inputs;
        inputs.host.chat_places.clone()
    }

    /// Takes back the change `id`.
    pub(crate) fn gx_store_undo_chat_place(&mut self, id: &str, cx: &mut gpui::Context<Self>) {
        self.gx_store_send_chat_place(json!({ "undo": id }), None, cx);
    }

    fn gx_store_send_chat_place(
        &mut self,
        change: Value,
        undo_beside: Option<(String, Option<String>)>,
        cx: &mut gpui::Context<Self>,
    ) {
        let request = self.gx_store.chat_places.next_request();
        cx.spawn(async move |this, cx| {
            let answer = gx_rpc(None, "/api/updateFlowLanes", change).await;
            let _ = this.update(cx, |this, cx| match answer {
                Ok(answer) => {
                    this.gx_store_chat_places_read(request, &answer, cx);
                    let text = |key: &str| Some(answer.get(key)?.as_str()?.to_string());
                    if let (Some((row, says)), Some(id), Some(said)) =
                        (undo_beside, text("edit"), text("text"))
                    {
                        this.lanes_undo_record(id, says.unwrap_or(said), Some(row), cx);
                    }
                }
                Err(error) => {
                    this.gx_store_chat_not_moved(&error.message, cx);
                    this.gx_store_read_chat_places(cx);
                }
            });
        })
        .detach();
    }

    fn gx_store_chat_not_moved(&mut self, reason: &str, cx: &mut gpui::Context<Self>) {
        self.dispatch_gpui_workspace_action_toast("error", "Couldn't move the chat", reason, cx);
    }

    /// A row released where it gets another place, planned again as the line it showed was.
    pub(crate) fn gx_store_drop_chat_in_place(
        &mut self,
        command: &Value,
        cx: &mut gpui::Context<Self>,
    ) {
        let list = &self.gx_store.sidebar_list;
        let now_ms = super::host::now_ms();
        let drop = plan_session_drop(
            &self.gx_store.core,
            &list.last_inputs,
            list.model(),
            command,
            now_ms,
        );
        if let Some(place) = drop.and_then(|drop| drop.place) {
            self.gx_store_put_chat(place, cx);
        }
    }

    /// The menu's `{type: "placeSession", sessionId, ownLine}`.
    pub(crate) fn gx_store_place_session(&mut self, command: &Value, cx: &mut gpui::Context<Self>) {
        let list = &self.gx_store.sidebar_list;
        let place = command["sessionId"].as_str().and_then(|session_id| {
            plan_session_place(
                &self.gx_store.core,
                &list.last_inputs,
                list.model(),
                session_id,
                command["ownLine"] == true,
            )
        });
        if let Some(place) = place {
            self.gx_store_put_chat(place, cx);
        }
    }

    /// A chat's menu with where else it can stand: back with its project, or on a line of its own.
    pub(crate) fn gx_store_with_place_rows(
        &self,
        session_id: &str,
        mut rows: Vec<Value>,
    ) -> Vec<Value> {
        #[cfg(not(ghostex_web))]
        if self.gx_store.flow_lanes.running() {
            return rows;
        }
        if rows.is_empty() {
            return rows;
        }
        let list = &self.gx_store.sidebar_list;
        let SessionPlaceMenu {
            back_to,
            can_have_own_line,
        } = session_place_menu(
            &self.gx_store.core,
            &list.last_inputs,
            list.model(),
            session_id,
        );
        let row = |label: String, icon: &str, own_line: bool| {
            let command =
                json!({ "type": "placeSession", "sessionId": session_id, "ownLine": own_line });
            json!({ "label": label, "icon": icon, "command": command })
        };
        let back = back_to.map(|to| {
            let label = ghostex_i18n::tr_args("Back to {lane}", &[("lane", &to)]);
            row(label, "arrow-back-up", false)
        });
        let own =
            can_have_own_line.then(|| row("Its own line".to_string(), "layout-board-split", true));
        let after = |name: &str| rows.iter().position(|row| row["label"] == name);
        let park = after("Move to project").or_else(|| after("Park"));
        let at = park.or_else(|| after("Unpark"));
        let at = at.map_or(rows.len(), |at| at + 1);
        rows.splice(at..at, back.into_iter().chain(own));
        rows
    }
}
