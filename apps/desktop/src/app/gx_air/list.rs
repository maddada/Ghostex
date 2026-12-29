//! The projects and chats of the sidebar, kept up to date while Gx Air shows.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Duration;

use ghostex_gx_air_core::{ARCHIVE_AFTER_DAYS, AirList, AirSource, build};
use gpui::{Context, Task};
use serde_json::{Value, json};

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
    /// What Gx AI said last.
    pub(super) ai_line: Option<String>,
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
            ..Self::default()
        }
    }

    pub(super) fn untouched(&self) -> bool {
        self.open.is_empty() && !self.archived_open
    }

    pub(super) fn json(&self) -> Value {
        let mut open: Vec<&String> = self.open.iter().collect();
        open.sort();
        json!({ "open": open, "archivedOpen": self.archived_open })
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

impl GhostexGpuiApp {
    /// The lists of the computers moved (gx_store/unified_sidebar.rs).
    pub(crate) fn gx_air_list_changed(&mut self, cx: &mut Context<Self>) {
        if !self.gx_air_on() {
            self.gx_air.sidebar.due = None;
            return;
        }
        let now = chrono::Utc::now().timestamp_millis();
        let ai = self
            .native_sidebar_chief_of(ghostex_gx_core::LOCAL_MACHINE_ID)
            .map(|chief| chief.sidebar_session_id);
        let sources: Vec<AirSource<'_>> = self
            .gx_store
            .unified_sidebar
            .machine_groups()
            .map(|(group, rows)| AirSource { group, rows })
            .collect();
        let ai_line = sources
            .iter()
            .flat_map(|source| &source.rows)
            .find(|row| Some(&row.sidebar_session_id) == ai.as_ref())
            .and_then(|row| Some(row.last_message.as_ref()?.0.clone()));
        let open = self.gx_air_open_chat_place().row_id;
        let shown = &self.gx_air.sidebar.list.projects;
        let reading = shown
            .iter()
            .find(|project| open.as_deref().is_some_and(|open| project.holds(open)))
            .map(|project| project.group_id.clone());
        let list = build(&sources, now, reading.as_deref(), archive_after_days());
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
        if *sidebar.list != list || sidebar.ai_line != ai_line {
            sidebar.list = Arc::new(list);
            sidebar.ai_line = ai_line;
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
            .all()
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

    /// A click on a project: its main coordinator, else its newest chat, else a new coordinator.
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
