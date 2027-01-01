//! The projects and chats of the sidebar, kept up to date while Gx Air shows.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Duration;

use ghostex_gx_air_core::{ARCHIVE_AFTER_DAYS, AirList, AirSource, build};
use ghostex_gx_core::{GroupCore, MachineId, ProjectKey, SpaceGroups, SpacePlace};
use gpui::{Context, Task};
use serde_json::{Value, json};

use super::groups::GroupFolds;
use crate::GhostexGpuiApp;

#[derive(Default)]
pub(super) struct OpenChat {
    pub(super) row_id: Option<String>,
    /// The project without a chat yet whose first coordinator is being started there.
    pub(super) starting: Option<String>,
}

#[derive(Default)]
pub(crate) struct AirSidebar {
    pub(super) list: Arc<AirList>,
    /// The projects that are folded out, by group id.
    pub(super) open: HashSet<String>,
    /// Those whose sessions all show.
    pub(super) all_sessions: HashSet<String>,
    pub(super) archived_open: bool,
    pub(super) groups: GroupFolds,
    /// The first coordinator started in a project and not sent yet, by group id.
    started: HashMap<String, String>,
    /// Runs when a project goes under Archived.
    due: Option<Task<()>>,
}

impl AirSidebar {
    pub(super) fn read(saved: &Value) -> Self {
        let open = saved["open"].as_array();
        Self {
            open: open
                .into_iter()
                .flatten()
                .filter_map(|id| id.as_str().map(str::to_string))
                .collect(),
            archived_open: saved["archivedOpen"] == Value::Bool(true),
            groups: GroupFolds::read(saved),
            ..Self::default()
        }
    }

    pub(super) fn untouched(&self) -> bool {
        self.open.is_empty() && !self.archived_open && self.groups.untouched()
    }

    pub(super) fn json(&self) -> Value {
        let mut open: Vec<&String> = self.open.iter().collect();
        open.sort();
        let mut saved = json!({ "open": open, "archivedOpen": self.archived_open });
        self.groups.write(&mut saved);
        saved
    }
}

/// `gxAirArchiveAfter`: a number of days, or `never`.
fn archive_after_days() -> Option<i64> {
    let settings = crate::shared_settings::shared_sidebar_settings_snapshot();
    let saved = settings.object().get("gxAirArchiveAfter");
    match saved.and_then(Value::as_str) {
        Some("never") => None,
        saved => saved
            .and_then(|days| days.parse().ok())
            .filter(|days| *days > 0)
            .or(Some(ARCHIVE_AFTER_DAYS)),
    }
}

/// The id of the computer a group of the sidebar is on.
pub(super) fn machine_id_of(group_id: &str) -> String {
    let project = ProjectKey::parse_sidebar_group_id(group_id);
    let machine = project.as_ref().and_then(|key| key.machine.remote_id());
    let machine = machine.unwrap_or(ghostex_gx_core::LOCAL_MACHINE_ID);
    machine.to_string()
}

impl GhostexGpuiApp {
    /// The lists of the computers moved (gx_store/unified_sidebar.rs).
    pub(crate) fn gx_air_list_changed(&mut self, cx: &mut Context<Self>) {
        if !self.gx_air_on() {
            self.gx_air.sidebar.due = None;
            return;
        }
        let now = chrono::Utc::now().timestamp_millis();
        let inputs = &self.gx_store.sidebar_list.last_inputs;
        let spaces = SpaceGroups::read(self.gx_store.core.presentation(), inputs);
        let hidden = self.gx_store.unified_sidebar.hidden_machine_groups();
        let place = |group: &GroupCore| {
            if hidden.contains(group.group_id.as_str()) {
                return SpacePlace::LeftOut;
            }
            let (Some(spaces), Some(project)) = (&spaces, &group.project_context) else {
                return SpacePlace::Other;
            };
            let machine = match &group.remote_machine {
                Some(machine) => MachineId::Remote(machine.machine_id.clone()),
                None => MachineId::Local,
            };
            let parent = project.worktree.as_ref();
            let parent = parent.map(|worktree| worktree.parent_project_id.as_str());
            spaces.place(&machine, &project.project_id, parent)
        };
        let sources: Vec<AirSource<'_>> = self
            .gx_store
            .unified_sidebar
            .machine_groups()
            .map(|(group, rows)| AirSource {
                group,
                rows,
                place: place(group),
            })
            .collect();
        let spaces: Option<Vec<(String, String)>> = spaces.as_ref().map(|spaces| {
            let shown = spaces.spaces();
            shown.map(|(id, name)| (id.into(), name.into())).collect()
        });
        let open = self.gx_air_open_chat_place().row_id;
        let shown = &self.gx_air.sidebar.list.groups;
        let reading = shown
            .iter()
            .flat_map(|group| &group.projects)
            .find(|project| open.as_deref().is_some_and(|open| project.holds(open)))
            .map(|project| project.group_id.clone());
        let list = build(
            &sources,
            spaces.as_deref(),
            crate::app::native_sidebar::gbots_rows::gbots_on(),
            now,
            reading.as_deref(),
            archive_after_days(),
        );
        let due = list
            .next_change_ms
            .map(|at| (at - now).max(0) as u64 + 1000);
        // Longer than a day is not waited for at once: a computer that slept meanwhile would be late.
        self.gx_air.sidebar.due = due.map(|wait| {
            let wait = Duration::from_millis(wait.min(24 * 60 * 60 * 1000));
            cx.spawn(async move |app, cx| {
                cx.background_executor().timer(wait).await;
                let _ = app.update(cx, |app, cx| app.gx_air_list_changed(cx));
            })
        });
        self.refresh_air_search_ids(cx);
        let sidebar = &mut self.gx_air.sidebar;
        if *sidebar.list != list {
            sidebar.list = Arc::new(list);
            self.track_gx_air_folds();
            cx.notify();
        }
    }

    /// The chat on the right, as the sidebar knows it.
    pub(super) fn gx_air_open_chat_place(&self) -> OpenChat {
        let row_id = self
            .workarea_header_session_id()
            .and_then(|session| self.workspace_terminal_session_key(session))
            .map(|key| key.to_sidebar_session_id());
        let here = self
            .agents_workspace_project_id
            .as_deref()
            .and_then(ghostex_gx_core::ProjectKey::parse_workspace_project_id)
            .map(|project| project.to_sidebar_group_id());
        let starting = self
            .gx_air
            .sidebar
            .list
            .projects()
            .find(|project| Some(&project.group_id) == here.as_ref())
            .filter(|project| project.opens().is_none())
            .map(|project| project.group_id.clone());
        OpenChat { row_id, starting }
    }

    /// The first coordinator of a project that is on screen and not sent yet: a click on the
    /// project comes back to it instead of starting another.
    pub(super) fn gx_air_keep_started_draft(&mut self) {
        let open = self.gx_air_open_chat_place();
        if let (Some(group_id), Some(row_id)) = (open.starting, open.row_id) {
            self.gx_air.sidebar.started.insert(group_id, row_id);
        }
    }

    pub(super) fn gx_air_open_chat(&mut self, row_id: &str, cx: &mut Context<Self>) {
        self.gx_air_keep_started_draft();
        self.dispatch_native_sidebar_ui(
            json!({ "type": "selectSession", "sessionId": row_id, "mode": "focus" }),
            cx,
        );
        self.react_to_native_sidebar_session_click(row_id, cx);
    }

    /// A click on a project: its main coordinator, else its newest chat, else a new coordinator. A
    /// GBot opens its main chat, which is started when it has none.
    ///
    /// CDXC:GxAir 2026-12-26 DECISION: User: every project has one coordinator, which is who you talk to when you open the project.
    pub(super) fn gx_air_open_project(&mut self, group_id: &str, cx: &mut Context<Self>) {
        self.gx_air_keep_started_draft();
        let list = self.gx_air.sidebar.list.clone();
        let Some(project) = list.all().find(|project| project.group_id == group_id) else {
            return;
        };
        match project.opens() {
            Some(chat) => self.gx_air_open_chat(&chat.row_id, cx),
            None if project.bot.is_some() => {
                let bot = project.bot.as_ref().map(|bot| bot.id.clone());
                let machine = machine_id_of(group_id);
                self.open_native_sidebar_gbot_main(&machine, bot.unwrap_or_default(), cx);
            }
            None => {
                let started = self.gx_air.sidebar.started.get(group_id);
                match started.filter(|draft| project.drafts.contains(draft)) {
                    Some(draft) => self.gx_air_open_chat(&draft.clone(), cx),
                    None => self.start_new_coordinator_draft(Some(group_id.to_string()), cx),
                }
            }
        }
    }

    pub(super) fn gx_air_fold_project(&mut self, group_id: &str, cx: &mut Context<Self>) {
        let sidebar = &mut self.gx_air.sidebar;
        if !sidebar.open.remove(group_id) {
            sidebar.open.insert(group_id.to_string());
        } else {
            sidebar.all_sessions.remove(group_id);
        }
        self.persist_shell_layout_state();
        cx.notify();
    }

    pub(super) fn gx_air_fold_archived(&mut self, cx: &mut Context<Self>) {
        let sidebar = &mut self.gx_air.sidebar;
        sidebar.archived_open = !sidebar.archived_open;
        self.persist_shell_layout_state();
        cx.notify();
    }
}
