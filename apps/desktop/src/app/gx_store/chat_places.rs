//! Where the user put chats in Ghostex Classic's list: read from this computer's gxserver, handed to
//! gx-core with the rest of the list's inputs, and changed there. The strips of Ghostex Flow are
//! worked out from the same places (flow_lanes.rs).

use std::sync::Arc;

use ghostex_gx_core::flow_lanes::{FlowDocument, FlowEditContext};
use ghostex_gx_core::{
    SessionPlace, SessionPlaceLands, SessionPlaceMenu, SessionPlaceTo, plan_session_drop,
    plan_session_place, session_place_menu,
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
        self.gx_store_sign_ins_read(answer, cx);
        let wire = answer.get("flowLanes");
        let is_newest = self.gx_store.chat_places.request == request;
        if let Some(wire) = wire.filter(|_| is_newest) {
            self.gx_store_set_chat_places(Some(FlowDocument::from_wire(wire)), cx);
        }
        #[cfg(not(ghostex_web))]
        self.flow_space_read_accounts(cx);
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
        #[cfg(not(ghostex_web))]
        self.gx_store_flow_places_changed(cx);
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
        self.gx_store_send_chat_place(change, Some((Some(place.row), says)), cx);
    }

    pub(super) fn gx_store_chat_places(&self) -> Option<Arc<FlowDocument>> {
        let inputs = &self.gx_store.sidebar_list.last_inputs;
        inputs.host.chat_places.clone()
    }

    /// Takes back the change `id`.
    pub(crate) fn gx_store_undo_chat_place(&mut self, id: &str, cx: &mut gpui::Context<Self>) {
        self.gx_store_send_chat_place(json!({ "undo": id }), None, cx);
    }

    /// `undo_beside`: the change is undone from a notice beside this sidebar row, which says this or
    /// what gxserver calls the change.
    pub(super) fn gx_store_send_chat_place(
        &mut self,
        change: Value,
        undo_beside: Option<(Option<String>, Option<String>)>,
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
                        this.lanes_undo_record(id, says.unwrap_or(said), row, cx);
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

    pub(super) fn gx_store_chat_not_moved(&mut self, reason: &str, cx: &mut gpui::Context<Self>) {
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

    /// The menu's `{type: "placeSession", sessionId, group}` for Show under project, `ownLine` in
    /// place of `group` for its own line, and neither for Back to.
    pub(crate) fn gx_store_place_session(&mut self, command: &Value, cx: &mut gpui::Context<Self>) {
        let list = &self.gx_store.sidebar_list;
        let to = match (command["group"].as_str(), command["ownLine"] == true) {
            (Some(group), _) => SessionPlaceTo::Under(group),
            (None, true) => SessionPlaceTo::OwnLine,
            (None, false) => SessionPlaceTo::Home,
        };
        let place = command["sessionId"].as_str().and_then(|session_id| {
            plan_session_place(
                &self.gx_store.core,
                &list.last_inputs,
                list.model(),
                session_id,
                to,
            )
        });
        if let Some(place) = place {
            self.gx_store_put_chat(place, cx);
        }
    }

    /// A chat's menu with where else it can stand: with another project, on a line of its own, or
    /// back with its own project.
    ///
    /// CDXC:Sidebar 2026-12-24 WHY: Move to project, the row above, really moves the chat, and these only change where it stands. So they are a part of the menu of their own and the page of projects says it.
    /// SEE-ALSO: apps/mobile/app/src/contract/chatPlaces.ts and the phone's long press.
    pub(crate) fn gx_store_with_place_rows(
        &self,
        session_id: &str,
        mut rows: Vec<Value>,
    ) -> Vec<Value> {
        if rows.is_empty() {
            return rows;
        }
        let list = &self.gx_store.sidebar_list;
        let SessionPlaceMenu {
            projects,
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
        let under = projects.into_iter().map(|project| {
            let command = json!({ "type": "placeSession", "sessionId": session_id, "group": project.group_id });
            json!({ "label": project.title, "suffix": project.computer, "icon": "folder", "command": command })
        });
        let mut page =
            vec![json!({ "label": ghostex_i18n::tr("Changes only its place"), "heading": true })];
        page.extend(under);
        let under = (page.len() > 1).then(|| {
            json!({
                "label": ghostex_i18n::tr("Show under project"),
                "icon": "corner-down-right",
                "presentation": "page",
                "children": page,
            })
        });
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
        let mut places: Vec<Value> = back.into_iter().chain(under).chain(own).collect();
        if places.is_empty() {
            return rows;
        }
        let line = json!({ "separator": true });
        places.insert(0, line.clone());
        if rows.get(at).is_some_and(|next| next["separator"] != true) {
            places.push(line);
        }
        rows.splice(at..at, places);
        rows
    }
}
