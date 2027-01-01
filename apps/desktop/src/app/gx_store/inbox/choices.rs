//! Which projects the Inbox shows and which are muted, as just chosen here: the list follows the
//! click at once, and each computer is told one choice after the other, so a quick second click
//! never overtakes the first.

use std::collections::HashSet;
use std::rc::Rc;

use ghostex_gx_core::{InboxProject, MachineId, ProjectKey};
use ghostex_i18n::{tr, tr_args};
use gpui::{App, Context, WeakEntity};
use serde_json::{Value, json};

use super::{InboxHost, change_inbox};
use crate::GhostexGpuiApp;
use crate::app::screenshot_mode::masked_string;
use crate::app::window::toast::{
    GpuiAppToast, GpuiAppToastAction, GpuiAppToastLevel, GpuiChatUndoToast, UndoClock,
};

/// One notice at a time: unmuting another project replaces the last one's.
const TOAST_ID: &str = "inbox-unmute";

/// A choice its computer has not confirmed yet.
pub(super) struct Choice {
    machine: MachineId,
    params: Value,
}

impl InboxHost {
    /// `list` as it will be once the choices on their way are in. While the Projects menu is open,
    /// a project stays in it that its computer no longer lists (neither muted nor left out, with
    /// nothing in it), or its row would vanish under the click that ticked it.
    pub(super) fn with_choices(&self, machine: &MachineId, mut list: Value) -> Value {
        let Some(projects) = list["projects"].as_array_mut() else {
            return list;
        };
        if self.when_opened.is_some() {
            for project in (self.joined.projects.iter()).filter(|kept| kept.machine == *machine) {
                let id = project.project_id.as_str();
                if !projects.iter().any(|listed| listed["projectId"] == id) {
                    projects.push(json!({ "projectId": id, "name": project.name }));
                }
            }
        }
        for choice in (self.choices.iter()).filter(|choice| choice.machine == *machine) {
            for project in projects.iter_mut() {
                let Some(id) = project["projectId"].as_str() else {
                    continue;
                };
                match choice.params["op"].as_str() {
                    Some("mute") if choice.params["projectId"] == id => {
                        project["muted"] = choice.params["muted"].clone();
                    }
                    Some("projects") => {
                        if let Some(left_out) = choice.params["leftOut"].get(id).cloned() {
                            project["leftOut"] = left_out;
                        }
                    }
                    _ => {}
                }
            }
        }
        list
    }

    /// Notes which projects the Projects menu opened with, until it closes.
    pub(super) fn note_projects_menu(&mut self, open: bool) {
        if !open {
            self.when_opened = None;
        } else if self.when_opened.is_none() {
            let keys = self.joined.projects.iter().map(InboxProject::key);
            self.when_opened = Some(keys.collect());
        }
    }

    /// The Projects menu is about to open: what an earlier opening noted no longer counts.
    pub(crate) fn projects_menu_opens(&mut self) {
        self.when_opened = None;
    }

    pub(crate) fn projects_when_opened(&self) -> Option<&HashSet<String>> {
        self.when_opened.as_ref()
    }
}

impl GhostexGpuiApp {
    /// Mute, Unmute, or projects ticked in the Projects menu.
    pub(crate) fn gx_store_choose_inbox_project(
        &mut self,
        machine: MachineId,
        params: Value,
        cx: &mut Context<Self>,
    ) {
        let choices = &mut self.gx_store.inbox.choices;
        let going = choices.iter().any(|choice| choice.machine == machine);
        choices.push(Choice {
            machine: machine.clone(),
            params,
        });
        self.gx_store_join_inbox(cx);
        if going {
            return;
        }
        cx.spawn(async move |this, cx| {
            loop {
                let next = this.update(cx, |this, _| {
                    let choices = &this.gx_store.inbox.choices;
                    let next = choices.iter().find(|choice| choice.machine == machine);
                    next.map(|choice| choice.params.clone())
                });
                let Ok(Some(params)) = next else { return };
                let change = change_inbox(&this, &machine, params.clone(), cx).await;
                let Some((call, answer)) = change else {
                    return;
                };
                let landed = this.update(cx, |this, cx| {
                    let choices = &mut this.gx_store.inbox.choices;
                    if let Some(at) = choices.iter().position(|choice| choice.machine == machine) {
                        choices.remove(at);
                    }
                    if answer.is_err() {
                        this.take_back_unmute_notice(&machine, &params, cx);
                    }
                    let failed = "Your choice was not saved";
                    this.gx_store_take_inbox_update(machine.clone(), call, answer, failed, cx);
                });
                if landed.is_err() {
                    return;
                }
            }
        })
        .detach();
    }

    /// The unmute was refused: the notice that says it was done goes.
    fn take_back_unmute_notice(
        &mut self,
        machine: &MachineId,
        params: &Value,
        cx: &mut Context<Self>,
    ) {
        let refused = params["op"] == "mute" && params["muted"] == false;
        let said = &mut self.gx_store.inbox.unmuted;
        let same = |said: &ProjectKey| {
            said.machine == *machine && params["projectId"] == said.project_id.as_str()
        };
        if refused && said.as_ref().is_some_and(same) {
            *said = None;
            self.remove_gpui_app_toast(TOAST_ID, cx);
        }
    }

    fn gx_store_leave_out(&mut self, project: &ProjectKey, left_out: bool, cx: &mut Context<Self>) {
        let project_id = project.project_id.as_str();
        let params = json!({ "op": "projects", "leftOut": { project_id: left_out } });
        self.gx_store_choose_inbox_project(project.machine.clone(), params, cx);
    }

    /// A muted project picked in the Projects menu: the sidebar's Unmute, and it is ticked. One
    /// muted with its Space or its main project can't be unmuted alone (CDXC:Mute 2026-12-28 in
    /// server/src/inbox_list/mutes.rs), so the notice says so and offers what the sidebar does.
    pub(crate) fn gx_store_unmute_picked(&mut self, project: ProjectKey, cx: &mut Context<Self>) {
        let list = self.gx_store.inbox.list();
        let listed = |key: &ProjectKey| {
            (list.projects.iter())
                .find(|listed| listed.machine == key.machine && listed.project_id == key.project_id)
        };
        let Some(picked) = listed(&project).filter(|picked| picked.muted) else {
            return;
        };
        let (name, left_out) = (masked_string(picked.name.clone()), picked.left_out);
        // A worktree goes with its main project, into its Space too.
        let main = self.main_project_of(&project);
        let space = (std::iter::once(&project).chain(main.as_ref().map(|(main, ..)| main)))
            .find_map(|key| list.muted_space_of(&key.machine, &key.project_id));
        if let Some(space) = space {
            let command = json!({
                "type": "setSpaceMuted",
                "machineId": space.machine.remote_id(),
                "spaceId": space.space_id,
                "muted": false,
            });
            let itself = !picked.muted_by_space;
            let space = masked_string(space.name.clone());
            let app = cx.weak_entity();
            let run: Rc<dyn Fn(&mut App)> = Rc::new(move |cx| {
                let _ = app.update(cx, |app, cx| {
                    app.gx_store_run_mute(&command, cx);
                    if itself {
                        app.gx_store_mute_project(project.clone(), false, cx);
                    }
                    if left_out {
                        app.gx_store_leave_out(&project, false, cx);
                    }
                });
            });
            self.show_unmute_notice(
                GpuiAppToastLevel::Info,
                tr_args("{project} is muted with its Space", &[("project", &name)]),
                tr_args(
                    "It can't be unmuted alone. Unmute {space} to show all of its projects again.",
                    &[("space", &space)],
                ),
                Some(tr_args("Unmute {space}", &[("space", &space)])),
                run,
                cx,
            );
            return;
        }
        if let Some((main, main_name, true)) = main {
            let main_name = masked_string(main_name);
            let app = cx.weak_entity();
            let run: Rc<dyn Fn(&mut App)> = Rc::new(move |cx| {
                let _ = app.update(cx, |app, cx| {
                    app.gx_store_mute_project(main.clone(), false, cx);
                    // Muted by itself as well.
                    app.gx_store_mute_project(project.clone(), false, cx);
                    if left_out {
                        app.gx_store_leave_out(&project, false, cx);
                    }
                });
            });
            self.show_unmute_notice(
                GpuiAppToastLevel::Info,
                tr_args(
                    "{project} is muted with its main project",
                    &[("project", &name)],
                ),
                tr_args(
                    "A worktree can't be unmuted alone. Unmute {project} to show both again.",
                    &[("project", &main_name)],
                ),
                Some(tr_args("Unmute {space}", &[("space", &main_name)])),
                run,
                cx,
            );
            return;
        }
        // The copies on other computers that Undo mutes again: those that were muted.
        let copies = self.gx_store_other_copies(&project).into_iter();
        let muted: Vec<ProjectKey> = std::iter::once(project.clone())
            .chain(copies.filter(|copy| listed(copy).is_some_and(|copy| copy.muted)))
            .collect();
        self.gx_store_mute_project(project.clone(), false, cx);
        // Each computer keeps its own ticks, and the line it was picked in stands for all of them.
        let left_out: Vec<ProjectKey> = (muted.iter())
            .filter(|copy| listed(copy).is_some_and(|copy| copy.left_out))
            .cloned()
            .collect();
        for copy in &left_out {
            self.gx_store_leave_out(copy, false, cx);
        }
        let unmuted = project.clone();
        let app = cx.weak_entity();
        let run: Rc<dyn Fn(&mut App)> = Rc::new(move |cx| {
            let _ = app.update(cx, |app, cx| {
                for copy in &muted {
                    let params =
                        json!({ "op": "mute", "projectId": copy.project_id, "muted": true });
                    app.gx_store_choose_inbox_project(copy.machine.clone(), params, cx);
                }
                for copy in &left_out {
                    app.gx_store_leave_out(copy, true, cx);
                }
            });
        });
        self.show_unmute_notice(
            GpuiAppToastLevel::Success,
            tr_args("{project} unmuted", &[("project", &name)]),
            tr("Its messages, dots and notifications are back.").to_string(),
            None,
            run,
            cx,
        );
        self.gx_store.inbox.unmuted = Some(unmuted);
    }

    /// The main project of a worktree, its name and whether it is muted itself.
    fn main_project_of(&self, project: &ProjectKey) -> Option<(ProjectKey, String, bool)> {
        let machine = self
            .gx_store
            .core
            .presentation()
            .machine(&project.machine)?;
        let projects = machine.loaded()?.projects();
        let own = (projects.iter()).find(|row| row.project_id == project.project_id)?;
        let main = own.worktree.as_ref()?["parentProjectId"].as_str()?;
        let main = (projects.iter()).find(|row| row.project_id == main)?;
        let key = ProjectKey {
            machine: project.machine.clone(),
            project_id: main.project_id.clone(),
        };
        Some((key, main.title.clone(), main.muted))
    }

    /// `label` is the button's; without one it is Undo.
    fn show_unmute_notice(
        &mut self,
        level: GpuiAppToastLevel,
        title: String,
        description: String,
        label: Option<String>,
        run: Rc<dyn Fn(&mut App)>,
        cx: &mut Context<Self>,
    ) {
        self.gx_store.inbox.unmuted = None;
        let toast = GpuiAppToast {
            id: TOAST_ID.to_string(),
            level,
            title,
            description: Some(description),
            copy_text: None,
            action: Some(GpuiAppToastAction::ChatUndo(Box::new(GpuiChatUndoToast {
                chat: WeakEntity::new_invalid(),
                command: json!({ "inboxUnmute": true }),
                label,
                clock: UndoClock::default(),
                run: Some(run),
            }))),
            loading: false,
            persistent: false,
            duration_ms: super::undo_many().as_millis() as u64,
            epoch: 0,
        };
        self.upsert_gpui_app_toast(toast, cx);
    }
}
