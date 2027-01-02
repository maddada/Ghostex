//! A coordinator's and a thread's rows in the session context menu: Control Panel, Make Main
//! Coordinator, Mark Thread Done and Reopen Thread (`coordinatorSessionAction`), on this computer
//! or a remote one.
//!
//! The Control panel opens in the same frame as the click with what was last known of it, which is
//! read when the coordinator's menu opens.
//!
//! SEE-ALSO: packages/gx-core/src/sidebar_menu/session.rs (`coordinator_rows`), server/src/server/coordinator_resolve.rs (`/api/resolveCoordinatorThread`), apps/desktop/src/app/coordinator_control_lifecycle.rs.

use std::collections::{HashMap, HashSet};
use std::time::Duration;

use ghostex_gx_core::{LOCAL_MACHINE_ID, MachineId, SessionKey};
use serde_json::{Value, json};
use web_time::Instant;

use super::{gx_rpc, gx_rpc_with_timeout};
use crate::GhostexGpuiApp;
use crate::app::model::GpuiRemoteGxserverRequestTarget;
use crate::app::window::coordinator_control::PanelPage;

const MAX_CACHED_CONTROL_PANELS: usize = 32;
const MAX_CONCURRENT_PREFETCHES: usize = 4;
const PREFETCH_FRESH_WINDOW: Duration = Duration::from_secs(5);
const PREFETCH_TIMEOUT: Duration = Duration::from_secs(10);

/// A coordinator's Control panel: `(machine_id, project_id, session_id)`.
pub(crate) type CoordinatorCacheKey = (String, String, String);

struct CachedControlPanel {
    data: Value,
    fetched_at: Instant,
}

/// What was last known of the coordinators' Control panels.
#[derive(Default)]
pub(crate) struct CoordinatorModalCache {
    control_panels: HashMap<CoordinatorCacheKey, CachedControlPanel>,
    /// How often each was saved here, so a read that started before a save never replaces what
    /// was saved.
    saves: HashMap<CoordinatorCacheKey, u64>,
    being_read: HashSet<CoordinatorCacheKey>,
}

impl CoordinatorModalCache {
    pub(crate) fn get_control_panel(&self, key: &CoordinatorCacheKey) -> Option<&Value> {
        self.control_panels.get(key).map(|entry| &entry.data)
    }

    pub(crate) fn saves_of(&self, key: &CoordinatorCacheKey) -> u64 {
        self.saves.get(key).copied().unwrap_or(0)
    }

    /// Keeps `data`, as a save answered it (`from_save`) or a read that started after `started`
    /// saves. A save that answers nothing to keep makes the next open read again.
    pub(crate) fn record_control_panel(
        &mut self,
        key: &CoordinatorCacheKey,
        data: Value,
        from_save: bool,
        started: Option<u64>,
    ) {
        if from_save {
            *self.saves.entry(key.clone()).or_insert(0) += 1;
        } else if started.is_some_and(|started| started != self.saves_of(key)) {
            return;
        }
        if !data.is_object() {
            self.control_panels.remove(key);
            return;
        }
        if !self.control_panels.contains_key(key)
            && self.control_panels.len() >= MAX_CACHED_CONTROL_PANELS
        {
            let oldest = (self.control_panels.iter())
                .min_by_key(|(_, entry)| entry.fetched_at)
                .map(|(key, _)| key.clone());
            if let Some(oldest) = oldest {
                self.control_panels.remove(&oldest);
            }
        }
        let entry = CachedControlPanel {
            data,
            fetched_at: Instant::now(),
        };
        self.control_panels.insert(key.clone(), entry);
    }

    fn is_fresh(&self, key: &CoordinatorCacheKey) -> bool {
        (self.control_panels.get(key))
            .is_some_and(|entry| entry.fetched_at.elapsed() < PREFETCH_FRESH_WINDOW)
    }
}

pub(crate) fn coordinator_machine_key(machine: &MachineId) -> String {
    match machine {
        MachineId::Local => LOCAL_MACHINE_ID.to_string(),
        MachineId::Remote(id) => id.clone(),
    }
}

impl GhostexGpuiApp {
    /// The title the sidebar knows for `session`.
    pub(crate) fn coordinator_title(&self, session: &SessionKey) -> Option<String> {
        self.gx_store
            .core
            .presentation()
            .loaded(&session.machine)
            .and_then(|loaded| loaded.server_session(&session.project_id, &session.session_id))
            .map(|row| {
                row.display_title
                    .as_deref()
                    .filter(|title| !title.trim().is_empty())
                    .unwrap_or(row.title.as_str())
                    .to_string()
            })
            .filter(|title| !title.trim().is_empty())
    }

    /// [`Self::coordinator_title`], or words that fit in a sentence.
    pub(crate) fn coordinator_known_title(&self, session: &SessionKey) -> String {
        self.coordinator_title(session)
            .unwrap_or_else(|| "this coordinator".to_string())
    }

    /// Friendly computer name for a remote coordinator's slow-connect status copy.
    pub(crate) fn coordinator_remote_computer_name(&self, machine: &MachineId) -> Option<String> {
        #[cfg(ghostex_web)]
        {
            let _ = machine;
            None
        }
        #[cfg(not(ghostex_web))]
        {
            let machine_id = machine.remote_id()?;
            self.gx_store
                .remote
                .tabs()
                .iter()
                .find(|tab| tab.machine_id == machine_id)
                .map(|tab| tab.label.clone())
                .filter(|label| !label.trim().is_empty())
                .or_else(|| {
                    self.gx_store
                        .remote
                        .links
                        .get(machine_id)
                        .map(|link| link.name.clone())
                        .filter(|name| !name.trim().is_empty())
                })
        }
    }

    /// Strict reachability check for background prefetches so an offline or backing-off peer is
    /// never probed on menu open and can never cause polling or reconnect storms.
    fn coordinator_machine_reachable_for_prefetch(&self, machine: &MachineId) -> bool {
        match machine {
            MachineId::Local => self.gx_store_sidebar_list_ready(),
            MachineId::Remote(machine_id) => {
                #[cfg(ghostex_web)]
                {
                    let _ = machine_id;
                    false
                }
                #[cfg(not(ghostex_web))]
                {
                    if super::linked::server(machine_id).is_some() {
                        return self
                            .gx_store
                            .remote
                            .links
                            .get(machine_id)
                            .is_some_and(super::linked::Link::is_healthy)
                            && (super::linked::link_only(machine_id).is_none()
                                || self
                                    .remote_machine_connect_states
                                    .get(machine_id)
                                    .map(String::as_str)
                                    == Some(ghostex_gx_core::MACHINE_STATE_CONNECTED));
                    }
                    self.gpui_remote_gxserver_chat_target(machine_id).is_some()
                        && (self
                            .remote_machine_connect_states
                            .get(machine_id)
                            .map(String::as_str)
                            == Some(ghostex_gx_core::MACHINE_STATE_CONNECTED)
                            || super::cloud_boxes::cloud_box_request_target(machine_id).is_some())
                }
            }
        }
    }

    fn coordinator_remote_target_for_prefetch(
        &self,
        machine: &MachineId,
    ) -> Option<Option<GpuiRemoteGxserverRequestTarget>> {
        if !self.coordinator_machine_reachable_for_prefetch(machine) {
            return None;
        }
        match machine {
            MachineId::Local => Some(None),
            MachineId::Remote(machine_id) => {
                self.gpui_remote_gxserver_chat_target(machine_id).map(Some)
            }
        }
    }

    /// Reads a coordinator's Control panel when its Coordinator submenu opens, so the panel stands
    /// at once. Never probes a computer that isn't connected.
    pub(crate) fn gx_store_prefetch_control_panel(
        &mut self,
        sidebar_session_id: &str,
        cx: &mut gpui::Context<Self>,
    ) {
        let Some(session) = SessionKey::parse_sidebar_session_id(sidebar_session_id) else {
            return;
        };
        let Some(remote) = self.coordinator_remote_target_for_prefetch(&session.machine) else {
            return;
        };
        let key: CoordinatorCacheKey = (
            coordinator_machine_key(&session.machine),
            session.project_id.clone(),
            session.session_id.clone(),
        );
        let cache = &mut self.gx_store.coordinator_cache;
        if cache.is_fresh(&key)
            || cache.being_read.len() >= MAX_CONCURRENT_PREFETCHES
            || !cache.being_read.insert(key.clone())
        {
            return;
        }
        let started = cache.saves_of(&key);
        let params = json!({
            "projectId": session.project_id,
            "sessionId": session.session_id,
            "op": "read",
            "room": true,
        });
        cx.spawn(async move |this, cx| {
            let path = "/api/coordinatorControlPanel";
            let answer = gx_rpc_with_timeout(remote, path, params, PREFETCH_TIMEOUT).await;
            let _ = this.update(cx, |this, _| {
                let cache = &mut this.gx_store.coordinator_cache;
                cache.being_read.remove(&key);
                if let Ok(data) = answer {
                    cache.record_control_panel(&key, data, false, Some(started));
                }
            });
        })
        .detach();
    }

    /// Runs `{ type: 'coordinatorSessionAction', sessionId, action }`; false for any other command.
    pub(crate) fn gx_store_run_coordinator_action(
        &mut self,
        command: &Value,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        if command.get("type").and_then(Value::as_str) != Some("coordinatorSessionAction") {
            return false;
        }
        let Some(session) = command
            .get("sessionId")
            .and_then(Value::as_str)
            .and_then(SessionKey::parse_sidebar_session_id)
        else {
            return true;
        };
        let remote = match &session.machine {
            MachineId::Local => None,
            MachineId::Remote(machine_id) => {
                match self.gpui_remote_gxserver_request_target(machine_id) {
                    Some(target) => Some(target),
                    None => {
                        self.dispatch_gpui_sidebar_toast(
                            "warning",
                            "That computer is not connected",
                            "",
                            cx,
                        );
                        return true;
                    }
                }
            }
        };
        let ids = json!({ "projectId": session.project_id, "sessionId": session.session_id });
        match command.get("action").and_then(Value::as_str) {
            Some(action @ ("markDone" | "reopen")) => {
                let resolved = action == "markDone";
                let mut params = ids;
                params["resolved"] = json!(resolved);
                cx.spawn(async move |this, cx| {
                    let answer = gx_rpc(remote, "/api/resolveCoordinatorThread", params).await;
                    let _ = this.update(cx, |this, cx| match answer {
                        Ok(_) if !resolved => this.dispatch_gpui_sidebar_toast(
                            "info",
                            "Thread reopened",
                            "It is back under its coordinator, which hears from it again.",
                            cx,
                        ),
                        Ok(_) => {}
                        Err(error) => this.dispatch_gpui_sidebar_toast(
                            "warning",
                            match (resolved, error.code.as_deref()) {
                                // gxserver marked it done; only closing its session failed.
                                (true, Some("sessionNotClosed")) => "Session not closed",
                                (true, _) => "Thread not marked done",
                                (false, _) => "Thread not reopened",
                            },
                            &error.message,
                            cx,
                        ),
                    });
                })
                .detach();
            }
            // Whether the worker goes along when its coordinator moves to another computer.
            Some(action @ ("staysHere" | "movesAlong")) => {
                let mut params = ids;
                params["stays"] = json!(action == "staysHere");
                cx.spawn(async move |this, cx| {
                    let answer = gx_rpc(remote, "/api/keepCoordinatorThreadHere", params).await;
                    let Err(error) = answer else {
                        return;
                    };
                    let _ = this.update(cx, |this, cx| {
                        this.dispatch_gpui_app_modal_toast(
                            "warning",
                            "That couldn't be saved",
                            &error.message,
                            cx,
                        )
                    });
                })
                .detach();
            }
            Some("controlPanel") => {
                let page = command.get("page").and_then(Value::as_str);
                let page = PanelPage::named(page.unwrap_or_default());
                self.open_coordinator_control(session, remote, page, None, cx);
            }
            // Coordinator > Make Main Coordinator: takes the label from the project's main one (server/src/coordinators/main_coordinator.rs); both rows redraw from
            // the presentation deltas gxserver sends.
            Some("makeMain") => {
                // The pick made last leads a project that is on several computers, also when this
                // one's clock is behind.
                let mut params = ids;
                let project = ghostex_gx_core::ProjectKey {
                    machine: session.machine.clone(),
                    project_id: session.project_id.clone(),
                };
                let presentation = self.gx_store.core.presentation();
                if let Some(at) = presentation.main_coordinator_picked_at(&project) {
                    params["pickedAfter"] = json!(at);
                }
                let is_joined = presentation.has_main_on_another_computer(&project);
                cx.spawn(async move |this, cx| {
                    let answer = gx_rpc(remote, "/api/setMainCoordinator", params).await;
                    let _ = this.update(cx, |this, cx| {
                        let (title, problem) = match &answer {
                            Err(error) => ("Not made main coordinator", error.message.as_str()),
                            // A gxserver from before 15.1 keeps no pick time, so its pick can't
                            // lead a project that is on several computers.
                            Ok(answer) if is_joined && !answer["pickedAt"].is_string() => {
                                (
                                    "Main only on its own computer",
                                    "This project is on several computers. Update Ghostex on that one, then make it main again.",
                                )
                            }
                            Ok(_) => return,
                        };
                        this.dispatch_gpui_sidebar_toast(
                            "warning",
                            title,
                            problem,
                            cx,
                        );
                    });
                })
                .detach();
            }
            #[cfg(not(ghostex_web))]
            Some("moveCoordinator") => self.open_move_coordinator(session, cx),
            // Lead links (server/src/agents/lead_links): Unlink from Lead on a linked session. Its row
            // and its lead's redraw from gxserver's presentation deltas.
            Some("unlinkLead") => {
                let params = json!({ "op": "unlink", "projectId": session.project_id, "sessionId": session.session_id });
                cx.spawn(async move |this, cx| {
                    let answer = gx_rpc(remote, "/api/leadLinks", params).await;
                    let _ = this.update(cx, |this, cx| {
                        if let Err(error) = answer {
                            this.dispatch_gpui_sidebar_toast(
                                "warning",
                                "Not unlinked",
                                &error.message,
                                cx,
                            );
                        }
                    });
                })
                .detach();
            }
            _ => {}
        }
        true
    }
}
