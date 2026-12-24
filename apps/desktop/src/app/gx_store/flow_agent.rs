//! Flow, the agent, as this window shows it: the merges it suggests, what it finds for the New
//! lane box, and the chat with it. gxserver runs it (`server/src/flow_agent/`); everything here is
//! read from the lanes or asked for, and nothing runs until the user opens something.
//!
//! What the sidebar draws is not here: this answers what there is to draw and takes the clicks.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use ghostex_gx_core::SessionKey;
use ghostex_gx_core::flow_lanes::{FlowFind, FlowNames, FlowSuggestion, flow_offers};
use gpui::Task;
use serde_json::json;

use super::host::now_ms;
use super::rpc::{gx_rpc, gx_rpc_with_timeout};
use crate::GhostexGpuiApp;
use crate::app::native_sidebar::flow::lane_row_id;

/// How long the name in the New lane box has to stand still before Flow is asked about it: each
/// question is a run of the Background model.
const TYPING_STOPPED: Duration = Duration::from_millis(900);
/// The Background model can take a while; the words' own finds are there meanwhile.
const FIND_TIMEOUT: Duration = Duration::from_secs(90);
/// A shorter name says too little (the server refuses it too).
const SHORTEST_NAME: usize = 3;

/// What Flow found for the names typed in the open New lane box.
#[derive(Default)]
pub(crate) struct FlowFindsHost {
    found: HashMap<String, Arc<Vec<FlowFind>>>,
    /// The name being looked for, and the work that does it; dropping it drops its answer.
    finding: Option<(String, Task<()>)>,
}

/// What a new lane could take along, and whether Flow is still looking.
pub(crate) struct FlowLaneFinds {
    /// The ones that share the name's words first, then what Flow found on top of them. `sure`
    /// ones start with a tick.
    pub(crate) offers: Vec<FlowFind>,
    pub(crate) finding: bool,
}

impl GhostexGpuiApp {
    /// The lanes Flow thinks belong together and that the user didn't put off, as the rows of one
    /// list; empty when there is nothing to ask. The same on every computer, until they are
    /// answered on one.
    pub(super) fn gx_store_flow_suggestions(&self) -> Vec<FlowSuggestion> {
        let lanes = &self.gx_store.flow_lanes;
        match (lanes.document(), &lanes.list) {
            (Some(document), Some(list)) => document.flow_suggestions_now(list, now_ms()),
            _ => Vec::new(),
        }
    }

    /// Merges the lanes of each of `yes` as one change, with the usual notice that offers to undo
    /// it. Those of `no` are never suggested again, on any computer.
    pub(crate) fn gx_store_answer_flow_suggestions(
        &mut self,
        yes: &[FlowSuggestion],
        no: &[FlowSuggestion],
        cx: &mut gpui::Context<Self>,
    ) {
        let names: FlowNames = yes.iter().flat_map(FlowSuggestion::names).collect();
        let row = yes
            .first()
            .map(|suggestion| lane_row_id(&suggestion.into.id));
        self.gx_store_answer_flow_merges(ids(yes), ids(no), Vec::new(), names, row, cx);
    }

    /// "Not now": the list closes and comes back another day, on every computer.
    pub(crate) fn gx_store_put_off_flow_suggestions(
        &mut self,
        later: &[FlowSuggestion],
        cx: &mut gpui::Context<Self>,
    ) {
        let (none, names) = (Vec::new(), FlowNames::default());
        self.gx_store_answer_flow_merges(none.clone(), none, ids(later), names, None, cx);
    }

    /// Looks for what fits a lane called `name`, once it has stood still for a moment. Called for
    /// every letter typed; a name looked for before in the same box is not asked about again.
    pub(crate) fn gx_store_look_for_flow_lane(&mut self, name: &str, cx: &mut gpui::Context<Self>) {
        let name = name.trim().to_string();
        let host = &mut self.gx_store.flow_lanes.finds;
        if host
            .finding
            .as_ref()
            .is_some_and(|(known, _)| *known == name)
        {
            return;
        }
        host.finding = None;
        if name.chars().count() < SHORTEST_NAME || host.found.contains_key(&name) {
            return;
        }
        let looking = cx.spawn({
            let name = name.clone();
            async move |this, cx| {
                cx.background_executor().timer(TYPING_STOPPED).await;
                let Ok(params) = this.update(cx, |this, _| this.flow_find_params(&name)) else {
                    return;
                };
                let answer =
                    gx_rpc_with_timeout(None, "/api/flowAgent", params, FIND_TIMEOUT).await;
                // Without an answer the box keeps what the words found, and doesn't ask again.
                let finds: Vec<FlowFind> = answer
                    .ok()
                    .and_then(|answer| serde_json::from_value(answer["finds"].clone()).ok())
                    .unwrap_or_default();
                let _ = this.update(cx, |this, cx| {
                    let host = &mut this.gx_store.flow_lanes.finds;
                    host.found.insert(name, Arc::new(finds));
                    host.finding = None;
                    this.notify_native_sidebar(cx);
                });
            }
        });
        self.gx_store.flow_lanes.finds.finding = Some((name, looking));
    }

    /// Only the picked Space's lanes, as for the words' finds.
    fn flow_find_params(&self, name: &str) -> serde_json::Value {
        let lanes = self.gx_store_flow_list().map(|list| {
            let scope = self.gx_store_flow_scope();
            list.lanes()
                .filter(|lane| scope.has(&list, &lane.id))
                .map(|lane| lane.id.clone())
                .collect::<Vec<_>>()
        });
        json!({ "op": "find", "name": name, "lanes": lanes })
    }

    /// What a lane called `name` could take along, at most `most`.
    pub(crate) fn gx_store_flow_lane_finds(&self, name: &str, most: usize) -> FlowLaneFinds {
        let host = &self.gx_store.flow_lanes.finds;
        let name = name.trim();
        let finds = host.found.get(name).cloned().unwrap_or_default();
        FlowLaneFinds {
            offers: match self.gx_store_flow_list() {
                Some(list) => {
                    let words = flow_offers(&list, self.gx_store_flow_scope(), name, most);
                    list.with_finds(words, &finds, most)
                }
                None => Vec::new(),
            },
            finding: host
                .finding
                .as_ref()
                .is_some_and(|(known, _)| known == name),
        }
    }

    /// The New lane box closed: a name typed next time is looked for again, in today's lanes.
    pub(crate) fn gx_store_forget_flow_finds(&mut self) {
        self.gx_store.flow_lanes.finds = FlowFindsHost::default();
    }

    /// Whether `session` is a chat with Flow, which Ghostex Classic never shows. One this window
    /// has just asked for is known before its row arrives.
    pub(crate) fn gx_store_is_flow_chat(&self, session: &SessionKey) -> bool {
        let loaded = self.gx_store.core.presentation().loaded(&session.machine);
        let row = loaded
            .and_then(|loaded| loaded.server_session(&session.project_id, &session.session_id));
        row.is_some_and(|row| row.is_flow_chat)
            || self.gx_store.flow_lanes.agent_chat.as_ref() == Some(session)
    }

    /// Opens the chat with Flow, which is made the first time; `fresh` starts over in a new one.
    pub(crate) fn gx_store_open_flow_agent_chat(
        &mut self,
        fresh: bool,
        cx: &mut gpui::Context<Self>,
    ) {
        let list = self.gx_store_flow_list().filter(|_| !fresh);
        let row = list
            .as_ref()
            .and_then(|list| list.flow.as_ref()?.row.as_ref());
        if let Some(row) = row {
            self.open_flow_chat(&row.sidebar_session_id, cx);
            return;
        }
        let op = if fresh { "newChat" } else { "open" };
        cx.spawn(async move |this, cx| {
            let answer = gx_rpc(None, "/api/flowAgent", json!({ "op": op })).await;
            let _ = this.update(cx, |this, cx| match answer {
                // Whoever went back to Classic meanwhile finds the chat behind Flow's row later.
                _ if !this.islands_on() => {}
                Ok(answer) => {
                    let id = |key: &str| answer[key].as_str().unwrap_or_default().to_string();
                    let (project_id, session_id) = (id("projectId"), id("sessionId"));
                    this.gx_store.flow_lanes.agent_chat =
                        Some(SessionKey::local(project_id.as_str(), session_id.as_str()));
                    if answer["status"] == "created" {
                        this.gx_store_focus_created_session(
                            &project_id,
                            &session_id,
                            false,
                            Some("chat"),
                            cx,
                        );
                    } else {
                        let session = SessionKey::local(project_id, session_id);
                        this.open_flow_chat(&session.to_sidebar_session_id(), cx);
                    }
                }
                Err(error) => this.dispatch_gpui_app_modal_toast(
                    "warning",
                    "Flow didn't open",
                    &error.message,
                    cx,
                ),
            });
        })
        .detach();
    }
}

fn ids(suggestions: &[FlowSuggestion]) -> Vec<String> {
    suggestions.iter().map(|known| known.id.clone()).collect()
}
