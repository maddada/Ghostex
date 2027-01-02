//! Where the user put chats in Ghostex Classic's list: read from this computer's gxserver, handed to
//! gx-core with the rest of the list's inputs, and changed there. The strips of Ghostex Flow are
//! worked out from the same places (flow_lanes.rs).

use std::sync::Arc;

#[cfg(not(ghostex_web))]
use ghostex_gx_core::flow_lanes::{FlowChatMove, FlowEdit, FlowNames, flow_chat_ref};
use ghostex_gx_core::flow_lanes::{FlowDocument, FlowEditContext};
use ghostex_gx_core::{
    ProjectKey, RowWork, SessionKey, SessionPlace, SessionPlaceLands, SidebarUndoStep,
    plan_session_drop, plan_session_home, plan_session_under, session_place_back_to,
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
    /// The places as gxserver has them.
    saved: Option<FlowDocument>,
    /// The chats on their way to another project, each shown there already.
    moving: Vec<(SessionKey, SessionPlace)>,
}

/// The notice a change to the places is undone from.
#[derive(Default)]
pub(super) struct ChatPlaceNotice {
    /// The sidebar row it sits beside.
    pub(super) row: Option<String>,
    /// Its words, else what gxserver calls the change.
    pub(super) says: Option<String>,
    /// Which chats of the drop could not go.
    pub(super) stays: Option<String>,
    /// What else the drop changed.
    pub(super) steps: Vec<SidebarUndoStep>,
}

impl ChatPlacesHost {
    fn next_request(&mut self) -> u64 {
        self.request += 1;
        self.request
    }
}

/// Why a change on another computer did not go through, in plain words: a call nobody answered
/// speaks of tunnels and requests.
pub(crate) fn why_not_changed(message: String) -> String {
    match message.starts_with("Remote gxserver ") {
        true => "That computer didn't answer.".to_string(),
        false => message,
    }
}

impl GhostexGpuiApp {
    /// What tells projects of one name apart in a list of `(computer, project id, name)`: the end
    /// of each one's folder (gx-core `same_name_notes`).
    pub(crate) fn gx_store_same_name_notes(
        &self,
        projects: &[(ghostex_gx_core::MachineId, String, String)],
    ) -> Vec<Option<String>> {
        let store = self.gx_store.core.presentation();
        let places: Vec<(&str, &str)> = (projects.iter())
            .map(|(machine, id, name)| {
                let project = (store.loaded(machine)).and_then(|loaded| loaded.project(id));
                let path = project.and_then(|project| project.path.as_deref());
                (name.as_str(), path.unwrap_or_default())
            })
            .collect();
        ghostex_gx_core::same_name_notes(&places)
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
        self.gx_store.chat_places.saved = places.clone();
        self.gx_store_show_chat_places(places, cx);
    }

    /// Shows a chat that is being moved under its new project, still saying "Moving…"
    /// (CDXC:SessionStatus 2026-12-24 in packages/gx-core/src/row_work.rs). Its own project has it
    /// until gxserver is done, so nothing of an open chat changes.
    pub(crate) fn gx_store_chat_moves(
        &mut self,
        session: &SessionKey,
        project: &ProjectKey,
        cx: &mut gpui::Context<Self>,
    ) {
        self.gx_store_say_row_work(session, Some(RowWork::Moving), cx);
        let list = &self.gx_store.sidebar_list;
        let row = session.to_sidebar_session_id();
        let place = plan_session_under(
            &self.gx_store.core,
            &list.last_inputs,
            list.model(),
            &row,
            project,
        );
        if let Some(place) = place {
            let places = &mut self.gx_store.chat_places;
            places.moving.push((session.clone(), place));
            let saved = places.saved.clone();
            self.gx_store_show_chat_places(saved, cx);
        }
    }

    /// That move is done or failed.
    pub(crate) fn gx_store_chat_move_over(
        &mut self,
        session: &SessionKey,
        cx: &mut gpui::Context<Self>,
    ) {
        self.gx_store_say_row_work(session, None, cx);
        let places = &mut self.gx_store.chat_places;
        places.moving.retain(|(moving, _)| moving != session);
        let saved = places.saved.clone();
        self.gx_store_show_chat_places(saved, cx);
    }

    fn gx_store_show_chat_places(
        &mut self,
        saved: Option<FlowDocument>,
        cx: &mut gpui::Context<Self>,
    ) {
        let context = FlowEditContext {
            token: "moving",
            ..FlowEditContext::default()
        };
        let places = saved.map(|saved| {
            let moving = self.gx_store.chat_places.moving.iter();
            moving.fold(saved, |places, (_, place)| {
                let applied = places.apply(&place.edits, &place.names, &context);
                applied.map_or(places, |applied| applied.document)
            })
        });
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
        self.gx_store_put_chats(place, 1, Vec::new(), None, cx);
    }

    /// The same for `count` chats of one drop. `steps` undo what else it changed, and `stays` says
    /// which chats could not go (native_sidebar/selection_drag.rs).
    pub(crate) fn gx_store_put_chats(
        &mut self,
        place: SessionPlace,
        count: usize,
        steps: Vec<SidebarUndoStep>,
        stays: Option<String>,
        cx: &mut gpui::Context<Self>,
    ) {
        let Some(places) = self.gx_store.chat_places.saved.clone() else {
            return;
        };
        let context = FlowEditContext {
            token: "shown",
            ..FlowEditContext::default()
        };
        // Said before the list changes: once the chat is home there is no way home.
        let says = self.gx_store_chat_place_words(&place, count);
        match places.apply(&place.edits, &place.names, &context) {
            Ok(applied) => self.gx_store_set_chat_places(Some(applied.document), cx),
            Err(reason) => return self.gx_store_chat_not_moved(&reason, cx),
        }
        let change = json!({ "edits": place.edits, "names": place.names });
        let notice = ChatPlaceNotice {
            row: Some(place.row),
            says,
            stays,
            steps,
        };
        self.gx_store_send_chat_place(change, Some(notice), cx);
    }

    /// `row` stands for a terminal that belongs in the strip `lane`, whose project its computer
    /// doesn't have.
    #[cfg(not(ghostex_web))]
    pub(crate) fn gx_store_row_goes_in_lane(&mut self, row: &SessionKey, lane: String) {
        self.gx_store.flow_lanes.put.insert(row.clone(), lane);
    }

    /// That row is the session `real` now: it is shown in the strip, and under its project in
    /// Classic's list, on every computer. Without a notice, since the user picked only a computer.
    #[cfg(not(ghostex_web))]
    pub(crate) fn gx_store_row_in_lane_was_made(
        &mut self,
        row: &SessionKey,
        real: &SessionKey,
        cx: &mut gpui::Context<Self>,
    ) {
        let Some(lane) = self.gx_store.flow_lanes.put.remove(row) else {
            return;
        };
        self.gx_store
            .flow_lanes
            .put
            .insert(real.clone(), lane.clone());
        let loaded = self.gx_store.core.presentation().loaded(&real.machine);
        let server = loaded.map(|loaded| loaded.server_id.clone());
        let (Some(server), Some(places)) = (server, self.gx_store.chat_places.saved.clone()) else {
            return;
        };
        let chat = flow_chat_ref(&server, &real.project_id, &real.session_id);
        let mut names = FlowNames::from([(
            chat.clone(),
            ghostex_gx_core::DEFAULT_TERMINAL_SESSION_TITLE.to_string(),
        )]);
        let list = self.gx_store_flow_list();
        if let Some(strip) = list.as_ref().and_then(|list| list.lane(&lane)) {
            names.insert(lane.clone(), strip.name.clone());
        }
        let edits = vec![FlowEdit::PutChats {
            lane: Some(lane),
            chats: vec![FlowChatMove {
                chat,
                home: Some(super::flow_lanes::NO_PROJECT_STRIP.to_string()),
            }],
        }];
        let context = FlowEditContext {
            token: "shown",
            ..FlowEditContext::default()
        };
        match places.apply(&edits, &names, &context) {
            Ok(applied) => self.gx_store_set_chat_places(Some(applied.document), cx),
            Err(reason) => {
                log::warn!("a terminal could not be shown in its strip: {reason}");
                return;
            }
        }
        self.gx_store_send_chat_place(json!({ "edits": edits, "names": names }), None, cx);
    }

    /// What the notice says. gxserver's words are Ghostex Flow's, and there are no lanes here.
    ///
    /// CDXC:Sidebar 2026-12-25 DECISION: User (Q2817): dragging says "Shown under" instead of "Moved to", because the chat keeps working in its own project.
    fn gx_store_chat_place_words(&self, place: &SessionPlace, count: usize) -> Option<String> {
        let SessionPlaceLands::On(group) = &place.lands else {
            return Some(match count {
                1 => ghostex_i18n::tr("On its own line").to_string(),
                _ => format!("{count} chats on lines of their own"),
            });
        };
        let title = self.gx_store.sidebar_list.model().group_title(group)?;
        if count > 1 {
            return Some(format!("{count} chats shown under {title}"));
        }
        let home = self.gx_store_chat_home(&place.row);
        let words = if home.is_some_and(|home| home.lands == place.lands) {
            ghostex_i18n::tr_args("Back in {project}", &[("project", title)])
        } else {
            ghostex_i18n::tr_args("Shown under {project}", &[("project", title)])
        };
        Some(words)
    }

    pub(super) fn gx_store_chat_places(&self) -> Option<Arc<FlowDocument>> {
        let inputs = &self.gx_store.sidebar_list.last_inputs;
        inputs.host.chat_places.clone()
    }

    /// Takes back the change `id`.
    pub(crate) fn gx_store_undo_chat_place(&mut self, id: &str, cx: &mut gpui::Context<Self>) {
        self.gx_store_send_chat_place(json!({ "undo": id }), None, cx);
    }

    /// `notice`: the change is undone from one.
    pub(super) fn gx_store_send_chat_place(
        &mut self,
        change: Value,
        notice: Option<ChatPlaceNotice>,
        cx: &mut gpui::Context<Self>,
    ) {
        let request = self.gx_store.chat_places.next_request();
        cx.spawn(async move |this, cx| {
            let answer = gx_rpc(None, "/api/updateFlowLanes", change).await;
            let _ = this.update(cx, |this, cx| match answer {
                Ok(answer) => {
                    this.gx_store_chat_places_read(request, &answer, cx);
                    let text = |key: &str| Some(answer.get(key)?.as_str()?.to_string());
                    if let (Some(notice), Some(id), Some(said)) =
                        (notice, text("edit"), text("text"))
                    {
                        let says = notice.says.unwrap_or(said);
                        this.selection_undo_record(
                            notice.steps,
                            Some(id),
                            says,
                            notice.stays,
                            notice.row,
                            cx,
                        );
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
        self.dispatch_gpui_sidebar_toast("error", "Couldn't move the chat", reason, cx);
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

    /// The menu's `{type: "placeSession", sessionId}`: back with its own project.
    pub(crate) fn gx_store_place_session(&mut self, command: &Value, cx: &mut gpui::Context<Self>) {
        let place = command["sessionId"]
            .as_str()
            .and_then(|session_id| self.gx_store_chat_home(session_id));
        if let Some(place) = place {
            self.gx_store_put_chat(place, cx);
        }
    }

    fn gx_store_chat_home(&self, session_id: &str) -> Option<SessionPlace> {
        let list = &self.gx_store.sidebar_list;
        let core = &self.gx_store.core;
        plan_session_home(core, &list.last_inputs, list.model(), session_id)
    }

    /// The menu of a chat that was dragged elsewhere, with Back to its own project.
    ///
    /// CDXC:ContextMenus 2026-12-25 DECISION: User (Q2823, "Only Move to project, inside More"), of Show under project and Its own line: "I feel there's too many options now". Both went; dragging still does them, and Back to shows after a drag. Supersedes the rows of 2026-12-24.
    pub(crate) fn gx_store_with_place_rows(
        &self,
        session_id: &str,
        mut rows: Vec<Value>,
    ) -> Vec<Value> {
        if rows.is_empty() {
            return rows;
        }
        let list = &self.gx_store.sidebar_list;
        let core = &self.gx_store.core;
        let Some(home) = session_place_back_to(core, &list.last_inputs, list.model(), session_id)
        else {
            return rows;
        };
        let after = |name: &str| rows.iter().position(|row| row["label"] == name);
        let above = ["Move to Project", "Park", "Unpark"];
        let at = above.into_iter().find_map(after);
        let at = at.map_or(rows.len(), |at| at + 1);
        let line = json!({ "separator": true });
        let back = json!({
            "label": ghostex_i18n::tr_args("Back to {lane}", &[("lane", &home)]),
            "icon": "arrow-back-up",
            "command": { "type": "placeSession", "sessionId": session_id },
        });
        let mut places = vec![line.clone(), back];
        if rows.get(at).is_some_and(|next| next["separator"] != true) {
            places.push(line);
        }
        rows.splice(at..at, places);
        rows
    }
}
