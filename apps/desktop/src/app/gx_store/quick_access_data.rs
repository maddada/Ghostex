//! What Quick Access reads from the store: every machine's groups and sessions, the HUD, the Action
//! run states, the custom tag catalogs, the connected computers and the Inbox.
//!
//! CDXC:AppModal 2026-09-25 WHY:
//! The runtime's Quick Access read the zustand `sidebarStore`, which the runtime's publish filled
//! with its whole group projection. That projection is the store's own sidebar model now, so the
//! groups are built here from the store, one model per machine, with the rows before any tag,
//! Space or hidden filter (gx-core `quick_access_store_groups`). The HUD is the one gx_store/hud/
//! composes into `runtime_facts`, where every reader takes it.

use ghostex_gx_core::{
    ChangeSummary, HotkeyPlatformWire, MachineId, QuickAccessData, QuickAccessInboxItem,
    QuickAccessMachine, QuickAccessOpenTarget, QuickAccessRunState, QuickAccessSpace,
    QuickAccessStoreGroup, SidebarViewModel, project_sidebar_icon_data_url,
    quick_access_store_groups,
};
use serde_json::Value;

use crate::GhostexGpuiApp;
use crate::app::helpers::gpui_visible_open_targets_from_current_settings;
use crate::app::model::GpuiSidebarCommandRunState;
use crate::app::window::quick_access::model::{
    QuickAccessIcon, QuickAccessRow, QuickAccessSnapshot,
};

impl GhostexGpuiApp {
    /// The store as Quick Access reads it, at `now_ms`.
    pub(crate) fn gx_store_quick_access_data(&mut self, now_ms: u64) -> QuickAccessData {
        let store = &self.gx_store;
        let presentation = store.core.presentation();
        let mut machines: Vec<MachineId> = vec![MachineId::Local];
        machines.extend(
            presentation
                .machines()
                .map(|(machine, _)| machine.clone())
                .filter(|machine| !machine.is_local()),
        );
        let deletes_chats = machines
            .iter()
            .filter(|machine| {
                presentation
                    .loaded_live(machine)
                    .and_then(|loaded| loaded.capabilities.as_ref())
                    .is_some_and(|capabilities| capabilities.delete_session)
            })
            .map(|machine| machine.remote_id().unwrap_or_default().to_string())
            .collect();
        let cache_key: crate::app::quick_access::host::QuickAccessGroupsCacheKey = machines
            .iter()
            .map(|machine| {
                let loaded = presentation.loaded(machine);
                (
                    machine.clone(),
                    loaded.map(|l| l.revision),
                    loaded.is_some_and(|l| l.last_seen),
                )
            })
            .collect();
        let groups = match self.quick_access.cached_groups(&cache_key) {
            Some(cached) => cached,
            None => {
                let mut groups: Vec<QuickAccessStoreGroup> = Vec::new();
                for machine in &machines {
                    let mut inputs = store.sidebar_list.last_inputs.clone();
                    inputs.ui.selected_machine_id = match machine.remote_id() {
                        Some(id) => id.to_string(),
                        None => ghostex_gx_core::LOCAL_MACHINE_ID.to_string(),
                    };
                    // One machine's list each, or the merged one would list the others twice.
                    inputs.host.merge_machines = false;
                    let mut model = SidebarViewModel::new();
                    model.update(&store.core, &inputs, &ChangeSummary::default(), now_ms);
                    groups.extend(quick_access_store_groups(&model, machine));
                }
                self.quick_access.store_groups(cache_key, groups.clone());
                groups
            }
        };
        let local_custom_tags = presentation
            .machine(&MachineId::Local)
            .and_then(|entry| entry.side_state().custom_session_tags.clone());
        let remote_custom_tags = presentation
            .machines()
            .filter(|(machine, _)| !machine.is_local())
            .filter_map(|(_, entry)| entry.side_state().custom_session_tags.clone())
            .collect();
        let command_run_states = self
            .sidebar_command_run_feedback_states
            .iter()
            .filter_map(|(command_id, state)| {
                let status = state.status?;
                Some((
                    command_id.clone(),
                    QuickAccessRunState {
                        status: match status {
                            GpuiSidebarCommandRunState::Error => "error",
                            GpuiSidebarCommandRunState::Running => "running",
                            GpuiSidebarCommandRunState::Success => "success",
                        }
                        .to_string(),
                        active_run_ids: state.active_run_ids.clone(),
                    },
                ))
            })
            .collect();
        // The Commands tab's "Open In" rows: every visible target except Finder, which has a row of
        // its own (Open File/Folder Location).
        let open_targets = gpui_visible_open_targets_from_current_settings()
            .into_iter()
            .filter(|target| target.id != "finder")
            .map(|target| QuickAccessOpenTarget {
                custom: target.id.starts_with("custom:"),
                id: target.id,
                label: target.label,
            })
            .collect();
        // A page cannot open terminal panes or extension surfaces.
        #[cfg(not(ghostex_web))]
        let extensions = self.quick_access_extensions();
        #[cfg(ghostex_web)]
        let extensions = Vec::new();
        QuickAccessData {
            hud: store
                .runtime_facts
                .hud()
                .map(|hud| {
                    serde_json::json!({
                        "settings":hud["settings"],
                        "commands":hud["commands"],
                        "activeProjectId":hud["activeProjectId"],
                        "activeProjectSpaceRefs":hud["activeProjectSpaceRefs"],
                    })
                })
                .unwrap_or(Value::Null),
            groups,
            deletes_chats,
            command_run_states,
            local_custom_tags,
            remote_custom_tags,
            open_targets,
            extensions,
            remote_screens: self
                .remote_screen_open_machines()
                .into_iter()
                .map(
                    |(machine_id, name)| ghostex_gx_core::QuickAccessRemoteScreen {
                        machine_id,
                        name,
                    },
                )
                .collect(),
            platform: if cfg!(target_os = "macos") {
                HotkeyPlatformWire::Mac
            } else if cfg!(target_os = "windows") {
                HotkeyPlatformWire::Windows
            } else {
                HotkeyPlatformWire::Linux
            },
            #[cfg(not(ghostex_web))]
            dead_hotkeys: Default::default(),
            #[cfg(ghostex_web)]
            dead_hotkeys: crate::app::web_host::hotkeys::web_dead_hotkeys(),
            // The web build compiles this file too, and a page cannot update, restart or quit the app.
            app_lifecycle: cfg!(not(ghostex_web)),
            #[cfg(not(ghostex_web))]
            flow_offered: self.may_check_out_flow(),
            #[cfg(ghostex_web)]
            flow_offered: false,
            focused_session_is_native_chat: store
                .core
                .focus()
                .focused_session
                .as_ref()
                .is_some_and(|session| {
                    session.machine.is_local()
                        && presentation
                            .is_native_chat_local_session(&session.project_id, &session.session_id)
                }),
            // Read from the focused chat's view by the Quick Access host (quick_access/host.rs).
            waiting_questions: 0,
            // CDXC:CefRuntime 2026-12-08 in app/workarea/view_visibility.rs; a page has no
            // built-in browser of its own to miss.
            #[cfg(not(ghostex_web))]
            built_in_browser_missing: crate::app::helpers::web_runtime_removed::web_runtime_removed(
            ),
            #[cfg(ghostex_web)]
            built_in_browser_missing: false,
            machines: self.quick_access_machines(),
            inbox: self.quick_access_inbox(),
            spaces: (self.gx_store.sidebar_list.view().spaces.iter())
                .map(|space| QuickAccessSpace {
                    id: space.id.clone(),
                    name: space.name.clone(),
                    color: space.color.clone(),
                    logo: space.logo.clone(),
                })
                .collect(),
        }
    }

    /// Gives the Projects tab's rows (`recentProjectsResult`) the icons chosen in Edit Project. The
    /// message carries only the logo gxserver found in a project's folder.
    pub(crate) fn gx_store_add_chosen_project_icons(&self, message: &mut Value) {
        let machine = match message["machineId"].as_str() {
            Some(id) => MachineId::Remote(id.to_string()),
            None => MachineId::Local,
        };
        let Some(machine) = self.gx_store.core.presentation().machine(&machine) else {
            return;
        };
        for project in message["recentProjects"]
            .as_array_mut()
            .into_iter()
            .flatten()
        {
            // Another computer's row is `remote:<machine>:project:<id>`.
            let Some(project_id) = project["projectId"]
                .as_str()
                .map(|id| id.rsplit(':').next().unwrap_or(id).to_string())
            else {
                continue;
            };
            if let Some(url) = project_sidebar_icon_data_url(machine, &project_id) {
                project["iconDataUrl"] = Value::String(url);
            }
        }
    }

    /// The letter or icon chosen for a project when `picture` is the picture gxserver stored of it
    /// (server/src/project_icon/chosen.rs `draw_into`), for a place that was handed only the
    /// picture. That picture has a tile of its own, so on the glass it would be a square in a square.
    pub(crate) fn gx_store_tile_of_picture(
        &self,
        picture: &str,
    ) -> Option<ghostex_gx_protocol::ProjectIconTile> {
        self.gx_store
            .core
            .presentation()
            .machines()
            .flat_map(|(_, machine)| machine.domain_projects())
            .find_map(|(_, project)| {
                let chosen = project.get("identityIcon")?;
                if chosen["iconDataUrl"].as_str() != Some(picture) {
                    return None;
                }
                let mut tile = ghostex_gx_protocol::ProjectIconTile::read(chosen)?;
                tile.letter = Some(tile.letter_for(project["name"].as_str().unwrap_or_default()));
                Some(tile)
            })
    }

    /// Draws a chosen letter or icon on the glass itself, where a row has the stored picture of it.
    pub(crate) fn gx_store_draw_chosen_tiles(&self, snapshot: &mut QuickAccessSnapshot) {
        for row in snapshot.groups.iter_mut().flat_map(|group| &mut group.rows) {
            let (QuickAccessRow::Project { icon, .. }
            | QuickAccessRow::Prompt {
                project_icon: icon, ..
            }) = row
            else {
                continue;
            };
            let QuickAccessIcon::Image { url } = icon else {
                continue;
            };
            if let Some(tile) = self.gx_store_tile_of_picture(url) {
                *icon = QuickAccessIcon::Tile { tile };
            }
        }
    }

    pub(crate) fn quick_access_machines(&self) -> Vec<QuickAccessMachine> {
        self.gx_store_inbox_machines()
            .into_iter()
            .filter_map(|(machine, name, online)| {
                Some(QuickAccessMachine {
                    id: machine.remote_id()?.to_string(),
                    name,
                    online,
                })
            })
            .collect()
    }

    /// Everything open in the Inbox, as its page lists it, and what is snoozed.
    fn quick_access_inbox(&self) -> Vec<QuickAccessInboxItem> {
        let list = self.gx_store.inbox.list();
        let mut items = Vec::new();
        let open =
            (list.shown()).flat_map(|project| project.rows().map(move |row| (project, row, false)));
        let snoozed = list.snoozed().map(|(project, row)| (project, row, true));
        for (project, row, snoozed) in open.chain(snoozed) {
            let text = |value: &Value| value.as_str().unwrap_or_default().trim().to_string();
            let title = text(&row["title"]);
            if title.is_empty() {
                continue;
            }
            let detail = [
                project.name.as_str(),
                project.computer.as_deref().unwrap_or_default(),
                row["chat"].as_str().unwrap_or_default(),
            ]
            .into_iter()
            .filter(|part| !part.is_empty())
            .collect::<Vec<_>>()
            .join(" · ");
            items.push(QuickAccessInboxItem {
                id: crate::app::quick_access::open_found::inbox_row_id(&project.machine, row),
                title,
                detail,
                icon: crate::app::native_inbox::row_icon(row).to_string(),
                at: row["at"].as_i64().unwrap_or(0),
                waiting: !snoozed && row["finished"] != true && row["kind"] != "savedAnswer",
                page_id: row["page"]["url"]
                    .as_str()
                    .and_then(|url| url.trim_end_matches('/').rsplit('/').next())
                    .unwrap_or_default()
                    .to_string(),
                snoozed,
            });
        }
        items
    }
}
