//! The Cloud box group of a project's page (`/api/cloudBoxes` `projectSettings`, `snapshots`): the
//! service and size its boxes start on, its snapshots with the one in use, Update and Delete
//! (Q1002, Q1004, D9), and the `.env*` files and variable names a box gets at start (Q1020).
//! Secret values never pass through here; gxserver reads them at boot. "Set up cloud box" opens a
//! new chat in the project with a setup prompt in its message box (Q1003, guided agent); nothing
//! starts or bills until the user sends it (`apps/desktop/src/app/gx_store/create/cloud_box_setup.rs`).
use super::super::super::super::native_modal_kit::*;
use super::super::super::catalog::SettingOption;
use super::super::super::fields::notice::settings_notice_colors;
use super::super::super::fields::{
    ButtonVariant, MenuRow, MoreMenu, Off, Wait, checkbox_control, icon, keep_answer, last_answer,
    settings_button, settings_more_menu, settings_section, settings_select,
};
use super::super::super::model::SettingsTabId;
use super::super::super::palette::SettingsPalette;
use super::super::super::store::{post_store_message, store_gxserver_rpc};
use super::items::ProjectItem;
use super::value_row::{
    EditRow, TextKind, TextSpec, ValueRow, ValueState, edit_row, page_action, row_button,
    save_button, to_come, value_row, value_row_to_come,
};
use super::{PAGE, ProjectsTab};
use ghostex_gx_protocol::cloud_box::{
    CLOUD_BOXES_ROUTE, CloudBox, CloudBoxSize, CloudProvider, CloudProviderConnectionState,
    CloudSnapshot, CloudSnapshotStatus, ListResult, ProjectCloudBoxSettings, ProjectSettingsResult,
    ProvidersResult, SizesResult, SnapshotsResult,
};
use gpui::{
    AnyElement, App, Context, IntoElement, ParentElement as _, SharedString, Styled as _, Window,
    div, px,
};
use gpui_component::{h_flex, v_flex};
use serde_json::{Value, json};
use std::collections::HashSet;
use std::time::Duration;

const READ_TIMEOUT: Duration = Duration::from_secs(30);
/// Saving a snapshot asks the provider to start it; deleting one waits for the provider.
const CHANGE_TIMEOUT: Duration = Duration::from_secs(90);
const SAVE_FAILED: &str = "Couldn't save the cloud box settings";
/// The rows of the group's card: one for a project without a cloud box, else the service, the
/// snapshots (or the row that says there are none) and the files.
const NO_BOX_ROWS: usize = 1;
const ROWS_WITH_ONE_SNAPSHOT: usize = 3;

#[derive(Clone, Default)]
pub(super) struct ProjectCloudBoxState {
    /// The project the data below belongs to; another project starts with its last known data.
    project_id: String,
    settings: Option<ProjectCloudBoxSettings>,
    /// `settings` is this visit's own answer. What the last visit knew is only drawn: a save made
    /// from it would put old values back.
    own_answer: bool,
    /// Since when this project's answers are waited for.
    wait: Wait,
    /// How often the settings were read here. Only the newest read's answer counts.
    reads: u64,
    env_files: Vec<String>,
    settings_error: Option<String>,
    snapshots: Option<Vec<CloudSnapshot>>,
    /// `snapshots` is this visit's own answer; their buttons wait for it.
    own_snapshots: bool,
    snapshots_error: Option<String>,
    /// The group was drawn before its answers came, so nothing may come in above it any more.
    pub(super) drawn_unread: bool,
    providers: Option<Vec<CloudProvider>>,
    sizes: Vec<CloudBoxSize>,
    /// This project's boxes (Update needs a running one).
    boxes: Vec<CloudBox>,
    /// Snapshot ids with an action in flight, `settings` while a save is out, and `reading` while
    /// the settings or snapshots are read again.
    busy: HashSet<String>,
}

impl ProjectCloudBoxState {
    /// Which rows the group has depends on three answers; until they are there it is skeletons.
    fn unread(&self) -> bool {
        match (&self.settings, &self.settings_error) {
            (None, error) => error.is_none(),
            _ => {
                self.providers.is_none()
                    || (self.snapshots.is_none() && self.snapshots_error.is_none())
            }
        }
    }

    /// No service is connected and nothing was picked for the project: one row says so.
    fn no_box_yet(&self, settings: &ProjectCloudBoxSettings) -> bool {
        settings.provider.is_none()
            && settings.size.is_none()
            && settings.secrets.files.is_empty()
            && settings.secrets.vars.is_empty()
            && self.snapshots.as_ref().is_none_or(Vec::is_empty)
            && self.connected_services().next().is_none()
    }

    fn connected_services(&self) -> impl Iterator<Item = &CloudProvider> {
        (self.providers.iter().flatten())
            .filter(|provider| provider.state == CloudProviderConnectionState::Connected)
    }

    /// How many rows the card has, once its answers are there.
    fn row_count(&self) -> Option<usize> {
        let settings = self.shown_settings().filter(|_| !self.unread())?;
        let snapshots = self.snapshots.as_ref()?.len();
        if self.no_box_yet(settings) {
            return Some(NO_BOX_ROWS);
        }
        Some(ROWS_WITH_ONE_SNAPSHOT - 1 + snapshots.max(1))
    }

    /// What of this project couldn't be read and isn't known from before, in words, and why.
    pub(super) fn what_is_unread(
        &self,
        project_id: &str,
    ) -> Option<(&'static str, Option<String>)> {
        if self.project_id != project_id {
            return None;
        }
        if let Some(error) = self.settings_error.as_ref()
            && self.shown_settings().is_none()
        {
            let words = "Ghostex couldn't read this project's cloud box settings";
            return Some((words, Some(error.clone())));
        }
        let error = (self.snapshots_error.as_ref()).filter(|_| self.snapshots.is_none())?;
        let words = "Ghostex couldn't read this project's snapshots";
        Some((words, Some(error.clone())))
    }

    pub(super) fn reads_again(&self, project_id: &str) -> bool {
        self.what_is_unread(project_id).is_some() && self.busy.contains("reading")
    }

    /// Whether the rows can be changed: they show this visit's answer and no save is out.
    fn may_change(&self) -> bool {
        self.own_answer && !self.busy.contains("settings")
    }

    /// Whether the rows' controls are off, as [`Self::may_change`] says.
    fn off(&self, cx: &App) -> Off {
        let failed = self.settings_error.is_some();
        let unread = self.wait.off(self.own_answer, failed, cx);
        unread.or(self.busy.contains("settings"))
    }

    /// The settings to show. Known ones make way for the error when this visit couldn't read them.
    fn shown_settings(&self) -> Option<&ProjectCloudBoxSettings> {
        let failed = self.settings_error.is_some() && !self.own_answer;
        self.settings.as_ref().filter(|_| !failed)
    }

    /// The settings are read again: nothing can be changed until the answer to this read.
    fn start_read(&mut self) -> u64 {
        self.busy.insert("reading".to_string());
        self.own_answer = false;
        self.reads += 1;
        self.reads
    }

    fn take_read(&mut self, read: u64, result: Result<ProjectSettingsResult, String>) {
        if read != self.reads {
            return;
        }
        self.busy.remove("reading");
        match result {
            Ok(answer) => {
                self.settings = Some(answer.settings);
                self.env_files = answer.env_files;
                self.settings_error = None;
                self.own_answer = true;
            }
            Err(error) => self.settings_error = Some(error),
        }
    }

    /// Keeps what was read for the next time the page opens.
    fn keep(&self) {
        let known = Self {
            own_answer: false,
            own_snapshots: false,
            // Update asks for one that runs now.
            boxes: Vec::new(),
            providers: self
                .providers
                .as_ref()
                .map(|providers| providers.iter().map(drawn_of).collect()),
            settings_error: None,
            snapshots_error: None,
            drawn_unread: false,
            busy: HashSet::new(),
            ..self.clone()
        };
        keep_answer(PAGE, None, &known_key(&self.project_id), known);
    }
}

/// What the card draws of a connected service. Whose account it is stays out of what is kept.
fn drawn_of(provider: &CloudProvider) -> CloudProvider {
    CloudProvider {
        account_label: None,
        account_email: None,
        org_id: None,
        plan: None,
        limits: None,
        connected_at: None,
        purpose: None,
        unavailable_reason: None,
        error: None,
        ..provider.clone()
    }
}

fn known_key(project_id: &str) -> String {
    format!("cloudBox:{project_id}")
}

/// The card's name for `SettingsStore::skeleton_rows`.
fn rows_key(project_id: &str) -> String {
    format!("projects/cloudBox/{project_id}")
}

/// The files ticked for a box, until the row is saved.
pub(super) struct FileDraft {
    ticked: Vec<String>,
    seeded: Vec<String>,
}

/// The group's card, and what is said above it when new boxes can't start.
#[derive(Default)]
pub(super) struct CloudBoxBlocks {
    pub(super) notice: Option<AnyElement>,
    pub(super) section: Option<AnyElement>,
}

fn rpc_error(error: String) -> String {
    if error.trim().is_empty() {
        "gxserver did not answer.".to_string()
    } else {
        error
    }
}

fn parse<T: serde::de::DeserializeOwned>(result: Result<Value, String>) -> Result<T, String> {
    serde_json::from_value(result.map_err(rpc_error)?)
        .map_err(|error| ghostex_i18n::tr_args("Unexpected answer: {error}", &[("error", &error)]))
}

impl ProjectsTab {
    fn cloud_rpc(
        &self,
        action: &str,
        mut params: Value,
        timeout: Duration,
        reply: impl FnOnce(&mut Self, Result<Value, String>, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) {
        if let Some(map) = params.as_object_mut() {
            map.insert("action".into(), json!(action));
        }
        let this = cx.weak_entity();
        store_gxserver_rpc(
            &self.store.clone(),
            CLOUD_BOXES_ROUTE,
            params,
            timeout,
            move |result, cx: &mut App| {
                let _ = this.update(cx, |page, cx| {
                    reply(page, result, cx);
                    page.cloud_box.keep();
                    page.remember_cloud_box_rows(cx);
                    cx.notify();
                });
            },
            cx,
        );
    }

    /// Reads the project's cloud box. What is known of it stays until the answers replace it.
    fn load_cloud_box(&mut self, project_id: &str, cx: &mut Context<Self>) {
        if self.cloud_box.project_id != project_id {
            let known = last_answer(PAGE, None, &known_key(project_id));
            let reads = self.cloud_box.reads;
            self.cloud_box = known.unwrap_or_else(|| ProjectCloudBoxState {
                project_id: project_id.to_string(),
                ..Default::default()
            });
            // Counted on across projects: an answer to an earlier look at this one stays old.
            self.cloud_box.reads = reads;
            self.cloud_box.wait = Wait::begin(cx);
        }
        let read = self.cloud_box.start_read();
        let id = project_id.to_string();
        self.cloud_rpc(
            "projectSettings",
            json!({ "projectId": id }),
            READ_TIMEOUT,
            move |page, result, _cx| {
                if page.cloud_box.project_id == id {
                    page.cloud_box.take_read(read, parse(result));
                }
            },
            cx,
        );
        self.load_cloud_snapshots(cx);
        let id = project_id.to_string();
        self.cloud_rpc(
            "list",
            json!({ "projectId": id }),
            READ_TIMEOUT,
            move |page, result, _cx| {
                if let (true, Ok(answer)) =
                    (page.cloud_box.project_id == id, parse::<ListResult>(result))
                {
                    page.cloud_box.boxes = answer.boxes;
                }
            },
            cx,
        );
        self.cloud_rpc(
            "providers",
            json!({}),
            READ_TIMEOUT,
            |page, result, _cx| match parse::<ProvidersResult>(result) {
                Ok(answer) => page.cloud_box.providers = Some(answer.providers),
                Err(_) => _ = page.cloud_box.providers.get_or_insert_default(),
            },
            cx,
        );
        self.cloud_rpc(
            "sizes",
            json!({}),
            READ_TIMEOUT,
            |page, result, _cx| {
                if let Ok(answer) = parse::<SizesResult>(result) {
                    page.cloud_box.sizes = answer.sizes;
                }
            },
            cx,
        );
    }

    fn load_cloud_snapshots(&mut self, cx: &mut Context<Self>) {
        let id = self.cloud_box.project_id.clone();
        self.cloud_rpc(
            "snapshots",
            json!({ "projectId": id }),
            READ_TIMEOUT,
            move |page, result, _cx| {
                if page.cloud_box.project_id != id {
                    return;
                }
                page.cloud_box.busy.remove("reading");
                match parse::<SnapshotsResult>(result) {
                    Ok(answer) => {
                        page.cloud_box.snapshots = Some(answer.snapshots);
                        page.cloud_box.own_snapshots = true;
                        page.cloud_box.snapshots_error = None;
                    }
                    Err(error) => {
                        if !page.cloud_box.own_snapshots {
                            page.cloud_box.snapshots = None;
                        }
                        page.cloud_box.snapshots_error = Some(error);
                    }
                }
            },
            cx,
        );
    }

    /// Makes `change` in the project's Cloud Box settings. gxserver replaces them as a whole, and
    /// it changes them itself too (the snapshot in use, when an Update is done), so they are read
    /// right before and only `change` differs in what is written.
    fn save_cloud_box_settings(
        &mut self,
        change: impl Fn(&mut ProjectCloudBoxSettings) + 'static,
        cx: &mut Context<Self>,
    ) {
        if !self.cloud_box.may_change() {
            return;
        }
        let Some(shown) = self.cloud_box.settings.as_mut() else {
            return;
        };
        let before = shown.clone();
        change(shown);
        self.cloud_box.busy.insert("settings".to_string());
        let project_id = self.cloud_box.project_id.clone();
        let store = self.store.clone();
        let this = cx.weak_entity();
        let read = json!({ "action": "projectSettings", "projectId": project_id });
        // Not through `cloud_rpc`: the change is written also when Settings closed meanwhile.
        store_gxserver_rpc(
            &self.store.clone(),
            CLOUD_BOXES_ROUTE,
            read.clone(),
            READ_TIMEOUT,
            move |result, cx: &mut App| {
                let notices = store.clone();
                let answered = move |result: Result<ProjectSettingsResult, String>,
                                     cx: &mut App| {
                    let error = result.as_ref().err().cloned();
                    let on_page = this.update(cx, |page, cx| {
                        match result {
                            Ok(saved) if page.cloud_box.project_id == project_id => {
                                page.cloud_box.busy.remove("settings");
                                page.cloud_box.settings = Some(saved.settings);
                            }
                            Ok(_) => {}
                            Err(error) => {
                                page.cloud_box_save_failed(&project_id, before, &error, cx)
                            }
                        }
                        page.cloud_box.keep();
                        cx.notify();
                    });
                    // Settings closed: the notice shows in the app's own window.
                    if let (Err(_), Some(error)) = (on_page, error) {
                        notices.update(cx, |store, cx| {
                            store.toast("error", SAVE_FAILED, &error, cx)
                        });
                    }
                };
                let mut newest = match parse::<ProjectSettingsResult>(result) {
                    Ok(newest) => newest,
                    Err(error) => return answered(Err(error), cx),
                };
                change(&mut newest.settings);
                let mut write = read;
                write["settings"] = json!(newest.settings);
                store_gxserver_rpc(
                    &store,
                    CLOUD_BOXES_ROUTE,
                    write,
                    READ_TIMEOUT,
                    move |result, cx: &mut App| answered(parse(result), cx),
                    cx,
                );
            },
            cx,
        );
    }

    fn cloud_box_save_failed(
        &mut self,
        project_id: &str,
        before: ProjectCloudBoxSettings,
        error: &str,
        cx: &mut Context<Self>,
    ) {
        self.toast_error(SAVE_FAILED, error, cx);
        if self.cloud_box.project_id == project_id {
            self.cloud_box.busy.remove("settings");
            self.cloud_box.settings = Some(before);
            self.load_cloud_box(project_id, cx);
        }
    }

    fn change_snapshot(
        &mut self,
        action: &'static str,
        params: Value,
        busy_key: String,
        cx: &mut Context<Self>,
    ) {
        self.cloud_box.busy.insert(busy_key.clone());
        cx.notify();
        self.cloud_rpc(
            action,
            params,
            CHANGE_TIMEOUT,
            move |page, result, cx| {
                page.cloud_box.busy.remove(&busy_key);
                if let Err(error) = parse::<Value>(result) {
                    let title = match action {
                        "setDefaultSnapshot" => "Couldn't use this snapshot",
                        "deleteSnapshot" => "Couldn't delete the snapshot",
                        _ => "Couldn't update the snapshot",
                    };
                    page.toast_error(title, &error, cx);
                }
                page.load_cloud_snapshots(cx);
            },
            cx,
        );
    }

    pub(super) fn toast_error(&self, title: &str, description: &str, cx: &mut App) {
        self.store
            .update(cx, |store, cx| store.toast("error", title, description, cx));
    }

    /// Whether the files ticked for a box were changed and not saved yet.
    pub(super) fn holds_file_draft(&self) -> bool {
        self.file_drafts
            .values()
            .any(|draft| draft.ticked != draft.seeded)
    }

    /// The Cloud box group of `project`.
    pub(super) fn cloud_box_blocks(
        &mut self,
        p: &SettingsPalette,
        project: &ProjectItem,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> CloudBoxBlocks {
        if !self.store.read(cx).request().gxserver_rpc_available {
            return CloudBoxBlocks::default();
        }
        if self.cloud_box.project_id != project.project_id {
            self.load_cloud_box(&project.project_id, cx);
        }
        let settings =
            (self.cloud_box.shown_settings().cloned()).filter(|_| !self.cloud_box.unread());
        let Some(settings) = settings else {
            self.cloud_box.drawn_unread = true;
            return CloudBoxBlocks {
                notice: None,
                section: self.cloud_box_to_come(p, project, window, cx),
            };
        };
        let set_up = self.set_up_button(p, project, cx);
        // Without the snapshots, which couldn't be read, the card keeps the shape it waited in.
        let unknown = self.cloud_box.snapshots.is_none();
        let one_row =
            !unknown || self.cloud_box_rows_to_come(&project.project_id, cx) == NO_BOX_ROWS;
        if one_row && self.cloud_box.no_box_yet(&settings) {
            let row = no_box_row(set_up);
            let row = if unknown {
                value_row_to_come(p, row, Some(0))
            } else {
                value_row(p, row)
            };
            return CloudBoxBlocks {
                notice: None,
                section: cloud_box_section(p, None, vec![row]),
            };
        }
        let mut rows = vec![self.new_boxes_row(p, &settings, false, window, cx)];
        rows.extend(self.snapshot_rows(p, cx));
        rows.push(self.box_files_row(p, project, &settings, window, cx));
        // Drawn late it would push the group down; the first row names the service then too.
        let notice = if self.cloud_box.drawn_unread {
            None
        } else {
            self.service_notice(p, project, &settings, cx)
        };
        CloudBoxBlocks {
            notice,
            section: cloud_box_section(p, Some(set_up), rows),
        }
    }

    /// Whether something was picked or saved for `project`'s cloud boxes. Saving a snapshot gives it
    /// to every worktree too: one that only has what `parent` has has none of its own.
    pub(super) fn has_own_cloud_box(
        &self,
        project: &ProjectItem,
        parent: Option<&ProjectItem>,
        cx: &App,
    ) -> bool {
        let store = self.store.read(cx);
        if !store.built_in_extension_on(ghostex_settings_catalog::built_in_extensions::CLOUD_BOXES)
        {
            return false;
        }
        let saved = |project: &ProjectItem| {
            // A change made on its page a moment ago isn't in the app's list of projects yet.
            let read = (self.cloud_box.settings.as_ref()).filter(|_| {
                self.cloud_box.own_answer && self.cloud_box.project_id == project.project_id
            });
            ProjectCloudBoxSettings {
                remember: None,
                ..read.unwrap_or(&project.cloud_box).clone()
            }
        };
        let own = saved(project);
        own.picked() && parent.is_none_or(|parent| saved(parent) != own)
    }

    /// How many rows the group most likely has: as many as the last time, else what the services
    /// connected in Settings > Cloud Boxes make of a project without a snapshot.
    fn cloud_box_rows_to_come(&self, project_id: &str, cx: &App) -> usize {
        let store = self.store.read(cx);
        let connected = (store.cloud_services_on())
            .is_some_and(|on| on.iter().any(|service| service != "agentbox"));
        let guess = if connected {
            ROWS_WITH_ONE_SNAPSHOT
        } else {
            NO_BOX_ROWS
        };
        store.skeleton_rows(&rows_key(project_id), guess)
    }

    /// Remembers how many rows the group has, only for a project where the guess would be wrong.
    fn remember_cloud_box_rows(&mut self, cx: &mut Context<Self>) {
        let project_id = self.cloud_box.project_id.clone();
        let Some(rows) = self.cloud_box.row_count() else {
            return;
        };
        if self.cloud_box_rows_to_come(&project_id, cx) != rows {
            self.store.update(cx, |store, cx| {
                store.remember_rows(&rows_key(&project_id), rows, cx)
            });
        }
    }

    /// The group until its answers are there. When its settings couldn't be read it stays so, and
    /// the line under the project's name says why.
    fn cloud_box_to_come(
        &mut self,
        p: &SettingsPalette,
        project: &ProjectItem,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let set_up = self.set_up_button(p, project, cx);
        let count = self.cloud_box_rows_to_come(&project.project_id, cx);
        if count == NO_BOX_ROWS {
            let row = value_row_to_come(p, no_box_row(set_up), Some(0));
            return cloud_box_section(p, None, vec![row]);
        }
        let likely = ProjectCloudBoxSettings::default();
        let mut rows = vec![self.new_boxes_row(p, &likely, true, window, cx)];
        rows.extend(snapshot_rows_to_come(p, count, cx));
        let key = "project-cloud-box-files-to-come";
        let button = row_button(
            p,
            format!("{key}-change"),
            "Change",
            false,
            |_, _, _| {},
            cx,
        );
        let files = ValueRow {
            key: key.into(),
            label: FILES_LABEL.into(),
            help: Some(FILES_HELP.into()),
            value: ghostex_i18n::tr("None").to_string(),
            full: None,
            state: None,
            controls: vec![to_come(p, button)],
        };
        rows.push(value_row_to_come(p, files, None));
        cloud_box_section(p, Some(set_up), rows)
    }

    /// Reads again what [`ProjectCloudBoxState::what_is_unread`] says.
    pub(super) fn read_cloud_box_again(&mut self, project_id: &str, cx: &mut Context<Self>) {
        if self.cloud_box.busy.contains("reading")
            || self.cloud_box.what_is_unread(project_id).is_none()
        {
            return;
        }
        if self.cloud_box.shown_settings().is_none() {
            self.load_cloud_box(project_id, cx);
        } else {
            self.cloud_box.busy.insert("reading".to_string());
            self.load_cloud_snapshots(cx);
        }
    }

    fn set_up_button(
        &mut self,
        p: &SettingsPalette,
        project: &ProjectItem,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let project_id = project.project_id.clone();
        settings_button(
            p,
            "project-cloud-box-set-up",
            "Set up cloud box",
            Some("titlebar/cloud.svg"),
            ButtonVariant::Outline,
            false,
            None,
            move |page: &mut Self, _, cx| {
                post_store_message(
                    &page.store,
                    json!({ "type": "setUpCloudBox", "projectId": project_id }),
                    cx,
                );
            },
            cx,
        )
    }

    /// The service picked for this project isn't connected any more, so its new boxes can't start.
    fn service_notice(
        &mut self,
        p: &SettingsPalette,
        project: &ProjectItem,
        settings: &ProjectCloudBoxSettings,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let picked = settings.provider.as_ref()?;
        let service = self
            .cloud_box
            .providers
            .iter()
            .flatten()
            .find(|provider| provider.id == *picked)
            .filter(|provider| provider.state != CloudProviderConnectionState::Connected)?;
        let service = service.label.clone();
        let name = crate::app::screenshot_mode::masked_string(project.name.clone());
        let mut colors = settings_notice_colors(p);
        colors.icon = p.agent_flag_warning_yellow();
        Some(
            NoticeCard::new(
                "project-cloud-box-service",
                icon::ALERT_TRIANGLE,
                ghostex_i18n::tr_args("{service} isn't connected", &[("service", &service)]),
            )
            .body(ghostex_i18n::tr_args(
                "New cloud boxes for {project} can't start. Connect it again, or pick another service below.",
                &[("project", &name)],
            ))
            .action(NoticeAction::primary(
                ghostex_i18n::tr_args("Connect {service}", &[("service", &service)]),
                bind_press(cx, |page: &mut Self, _window, cx| {
                    page.store.update(cx, |store, cx| {
                        store.set_active_tab(SettingsTabId::CloudBoxes, cx)
                    });
                }),
            ))
            .render(&colors),
        )
    }

    /// `coming`: `settings` are only the likely ones, for the size of the skeletons.
    fn new_boxes_row(
        &mut self,
        p: &SettingsPalette,
        settings: &ProjectCloudBoxSettings,
        coming: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mut provider_options = vec![SettingOption {
            label: "First connected".to_string(),
            value: String::new(),
        }];
        let connected = self.cloud_box.connected_services();
        provider_options.extend(connected.map(|provider| SettingOption {
            label: provider.label.clone(),
            value: provider.id.as_str().to_string(),
        }));
        let provider = settings
            .provider
            .as_ref()
            .map(|provider| provider.as_str().to_string())
            .unwrap_or_default();
        if !provider_options
            .iter()
            .any(|option| option.value == provider)
        {
            let label = settings
                .provider
                .as_ref()
                .map(|provider| provider.label().to_string())
                .unwrap_or_default();
            provider_options.push(SettingOption {
                label: ghostex_i18n::tr_args("{service} (not connected)", &[("service", &label)]),
                value: provider.clone(),
            });
        }
        let size_provider = if provider.is_empty() {
            (self.cloud_box.connected_services().next())
                .map(|provider| provider.id.as_str().to_string())
        } else {
            Some(provider.clone())
        };
        let mut size_options = vec![SettingOption {
            label: "Usual size".to_string(),
            value: String::new(),
        }];
        size_options.extend(
            self.cloud_box
                .sizes
                .iter()
                .filter(|size| Some(size.provider.as_str()) == size_provider.as_deref())
                .map(|size| SettingOption {
                    label: match size.usd_per_hour {
                        Some(rate) if rate > 0.0 => format!("{} · ≈${rate:.2}/h", size.label),
                        _ => size.label.clone(),
                    },
                    value: size.id.clone(),
                }),
        );
        let size = settings.size.clone().unwrap_or_default();
        if !size_options.iter().any(|option| option.value == size) {
            size_options.push(SettingOption {
                label: size.clone(),
                value: size.clone(),
            });
        }
        let waiting = self.cloud_box.off(cx);
        let provider_select = settings_select(
            self,
            p,
            "project-cloud-box-provider",
            &provider_options,
            &provider,
            Some(210.0),
            waiting,
            None,
            |page: &mut Self, value, _window, cx| {
                page.save_cloud_box_settings(
                    move |settings| {
                        let next = (!value.is_empty()).then(|| {
                            ghostex_gx_protocol::cloud_box::CloudProviderId::from_wire(&value)
                        });
                        if settings.provider != next {
                            settings.size = None;
                        }
                        settings.provider = next;
                    },
                    cx,
                )
            },
            window,
            cx,
        );
        let size_select = settings_select(
            self,
            p,
            "project-cloud-box-size",
            &size_options,
            &size,
            Some(220.0),
            waiting,
            None,
            |page: &mut Self, value, _window, cx| {
                page.save_cloud_box_settings(
                    move |settings| settings.size = (!value.is_empty()).then(|| value.clone()),
                    cx,
                )
            },
            window,
            cx,
        );
        let select = |select: AnyElement| if coming { to_come(p, select) } else { select };
        value_row(
            p,
            ValueRow {
                key: "project-cloud-box-defaults".into(),
                label: "New boxes start on".into(),
                help: Some(
                    "The service and machine size a new cloud box of this project starts with. You connect services in Settings › Cloud Boxes."
                        .into(),
                ),
                value: String::new(),
                full: None,
                state: None,
                controls: vec![
                    h_flex()
                        .flex_wrap()
                        .justify_end()
                        .gap(px(8.0))
                        .child(select(provider_select))
                        .child(select(size_select))
                        .into_any_element(),
                ],
            },
        )
    }

    fn snapshot_rows(&mut self, p: &SettingsPalette, cx: &mut Context<Self>) -> Vec<AnyElement> {
        // Snapshots this visit read stay when a later read fails.
        let Some(snapshots) = self.cloud_box.snapshots.clone() else {
            // They couldn't be read, which the line under the project's name says.
            let count = self.cloud_box_rows_to_come(&self.cloud_box.project_id, cx);
            return snapshot_rows_to_come(p, count, cx);
        };
        if snapshots.is_empty() {
            let words =
                "New boxes start empty. Set up cloud box installs the project once and saves it.";
            let row = ValueRow {
                key: "project-cloud-box-snapshots".into(),
                label: "No snapshot yet".into(),
                help: None,
                value: ghostex_i18n::tr(words).to_string(),
                full: None,
                state: None,
                controls: Vec::new(),
            };
            return vec![value_row(p, row)];
        }
        // Update saves the one in use again from a box of this project that is running now (D9).
        let running_box = self
            .cloud_box
            .boxes
            .iter()
            .find(|row| row.state.is_reachable())
            .map(|row| row.box_id.clone());
        snapshots
            .into_iter()
            .map(|snapshot| self.snapshot_row(p, snapshot, running_box.clone(), cx))
            .collect()
    }

    fn snapshot_row(
        &mut self,
        p: &SettingsPalette,
        snapshot: CloudSnapshot,
        running_box: Option<String>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = snapshot.snapshot_id.clone();
        let cloud = &self.cloud_box;
        let failed = cloud.snapshots_error.is_some();
        let unread = cloud.wait.off(cloud.own_snapshots, failed, cx);
        let busy = unread.or(cloud.busy.contains(&id));
        let mut controls: Vec<AnyElement> = Vec::new();
        if snapshot.is_default {
            let reason: SharedString = if running_box.is_some() {
                "Saving…".into()
            } else {
                "Start a cloud box chat in this project first. Update then saves that box over this snapshot.".into()
            };
            let id = id.clone();
            controls.push(settings_button(
                p,
                SharedString::from(format!("project-cloud-box-update-{id}")),
                "Update",
                None,
                ButtonVariant::Outline,
                busy.or(running_box.is_none()),
                Some(reason),
                move |page: &mut Self, _window, cx| {
                    if let Some(box_id) = running_box.clone() {
                        page.change_snapshot(
                            "saveSnapshot",
                            json!({ "boxId": box_id, "replaceDefault": true }),
                            id.clone(),
                            cx,
                        );
                    }
                },
                cx,
            ));
        } else if snapshot.status == CloudSnapshotStatus::Ready {
            let id = id.clone();
            controls.push(row_button(
                p,
                format!("project-cloud-box-default-{id}"),
                "Use this one",
                busy,
                move |page, _window, cx| {
                    page.change_snapshot(
                        "setDefaultSnapshot",
                        json!({ "snapshotId": id.clone() }),
                        id.clone(),
                        cx,
                    )
                },
                cx,
            ));
        }
        let delete = {
            let id = id.clone();
            MenuRow::action("Delete", move |page: &mut Self, cx| {
                page.change_snapshot(
                    "deleteSnapshot",
                    json!({ "snapshotId": id.clone() }),
                    id.clone(),
                    cx,
                )
            })
            .destructive()
            .off(busy)
        };
        let key = format!("snapshot-{id}");
        controls.push(settings_more_menu(
            self,
            p,
            MoreMenu {
                page: "projects",
                key: &key,
                tooltip: "More for this snapshot".into(),
                size: 32.0,
            },
            vec![delete],
            cx,
        ));
        value_row(
            p,
            ValueRow {
                key: format!("project-cloud-box-{key}").into(),
                label: ghostex_i18n::tr_args("Snapshot “{name}”", &[("name", &snapshot.name)])
                    .into(),
                help: Some(
                    "A saved box of this project. New boxes start as a copy of the one in use, so nothing has to be installed again."
                        .into(),
                ),
                value: snapshot_facts(&snapshot),
                full: None,
                state: snapshot.is_default.then_some(ValueState::InUse),
                controls,
            },
        )
    }

    fn box_files_row(
        &mut self,
        p: &SettingsPalette,
        project: &ProjectItem,
        settings: &ProjectCloudBoxSettings,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let project_id = project.project_id.clone();
        let key = format!("{project_id}:boxFiles");
        if self.typed(&key).is_none() {
            let parts: Vec<String> = [&settings.secrets.files, &settings.secrets.vars]
                .into_iter()
                .filter(|names| !names.is_empty())
                .map(|names| names.join(", "))
                .collect();
            let value = if parts.is_empty() {
                ghostex_i18n::tr("None").to_string()
            } else {
                parts.join(" · ")
            };
            let secrets = settings.secrets.clone();
            let owner = key.clone();
            let change = row_button(
                p,
                format!("{key}-change"),
                "Change",
                // The form starts from these lists and saves them whole.
                self.cloud_box.off(cx),
                move |page, _window, cx| {
                    page.file_drafts.insert(
                        project_id.clone(),
                        FileDraft {
                            ticked: secrets.files.clone(),
                            seeded: secrets.files.clone(),
                        },
                    );
                    page.open_text(&owner, secrets.vars.join(", "), cx);
                },
                cx,
            );
            return value_row(
                p,
                ValueRow {
                    key: key.into(),
                    label: FILES_LABEL.into(),
                    help: Some(FILES_HELP.into()),
                    value,
                    full: None,
                    state: None,
                    controls: vec![change],
                },
            );
        }
        let ticked = self
            .file_drafts
            .get(&project_id)
            .map(|draft| draft.ticked.clone())
            .unwrap_or_default();
        // Files ticked earlier that no longer exist stay listed, so they can be unticked.
        let mut files = self.cloud_box.env_files.clone();
        for file in settings.secrets.files.iter().chain(&ticked) {
            if !files.contains(file) {
                files.push(file.clone());
            }
        }
        let quiet = |text: &str| {
            div()
                .text_size(px(13.0))
                .line_height(px(18.0))
                .text_color(hsla(p.muted))
                .child(ghostex_i18n::tr(text).to_string())
        };
        let mut list = v_flex().w_full().gap(px(8.0));
        if files.is_empty() {
            list = list.child(quiet("This project has no .env files."));
        }
        for file in files {
            let label = div()
                .text_size(px(13.0))
                .text_color(hsla(p.foreground))
                .child(file.clone())
                .into_any_element();
            let project_id = project_id.clone();
            list = list.child(checkbox_control(
                p,
                SharedString::from(format!("project-cloud-box-file-{file}")),
                ticked.contains(&file),
                Some(label),
                8.0,
                move |page: &mut Self, next, _window, cx| {
                    if let Some(draft) = page.file_drafts.get_mut(&project_id) {
                        draft.ticked.retain(|kept| *kept != file);
                        if next {
                            draft.ticked.push(file.clone());
                            draft.ticked.sort();
                        }
                        cx.notify();
                    }
                },
                cx,
            ));
        }
        let spec = TextSpec {
            kind: TextKind::Line {
                width: None,
                secret: false,
            },
            placeholder: "DATABASE_URL, STRIPE_KEY",
            normalize: None,
        };
        let keys = v_flex()
            .w_full()
            .gap(px(6.0))
            .child(quiet(
                "Names of keys from this computer, with commas between them",
            ))
            .child(self.text_field(p, &key, spec, window, cx))
            .into_any_element();
        let save = {
            let (key, project_id) = (key.clone(), project_id.clone());
            page_action(move |page, _window, cx| {
                // Enter comes here too, also while the button waits.
                if !page.cloud_box.may_change() {
                    return;
                }
                let vars = key_names(&page.typed(&key).unwrap_or_default());
                let files = page
                    .file_drafts
                    .remove(&project_id)
                    .map(|draft| draft.ticked)
                    .unwrap_or_default();
                page.save_cloud_box_settings(
                    move |settings| {
                        settings.secrets.files = files.clone();
                        settings.secrets.vars = vars.clone();
                    },
                    cx,
                );
                page.close_text(&key, cx);
            })
        };
        let cancel = {
            let key = key.clone();
            page_action(move |page, _window, cx| {
                page.file_drafts.remove(&project_id);
                page.close_text(&key, cx);
            })
        };
        let button = save_button(
            p,
            format!("{key}-save"),
            "Save",
            true,
            self.cloud_box.off(cx),
            save.clone(),
            cx,
        );
        edit_row(
            p,
            EditRow {
                key: key.into(),
                label: FILES_LABEL.into(),
                help: Some(FILES_HELP.into()),
                fields: vec![list.into_any_element(), keys],
                note: None,
                cancel,
                save,
                enter_is_a_new_line: false,
                buttons: vec![button],
            },
            cx,
        )
    }
}

const FILES_LABEL: &str = "Files and keys it gets";
const FILES_HELP: &str = "The .env files and keys a cloud box of this project gets each time one starts, with the values on this computer. They are never saved in a snapshot.";

/// The card's only row while the project has no cloud box.
fn no_box_row(set_up: AnyElement) -> ValueRow {
    ValueRow {
        key: "project-cloud-box-none".into(),
        label: "No cloud box yet".into(),
        help: None,
        value: ghostex_i18n::tr(
            "An agent installs the project on a box and saves it, so new boxes start ready.",
        )
        .to_string(),
        full: None,
        state: None,
        controls: vec![set_up],
    }
}

/// The skeletons of the snapshots in a card of `count` rows.
fn snapshot_rows_to_come(
    p: &SettingsPalette,
    count: usize,
    cx: &mut Context<ProjectsTab>,
) -> Vec<AnyElement> {
    let snapshots = count.saturating_sub(ROWS_WITH_ONE_SNAPSHOT - 1).max(1);
    (0..snapshots)
        .map(|index| snapshot_row_to_come(p, index, cx))
        .collect()
}

/// The skeleton of a snapshot's row, the newest first, which is the one in use.
fn snapshot_row_to_come(
    p: &SettingsPalette,
    index: usize,
    cx: &mut Context<ProjectsTab>,
) -> AnyElement {
    let key = format!("project-cloud-box-snapshot-to-come-{index}");
    let words = if index == 0 { "Update" } else { "Use this one" };
    let button = row_button(p, format!("{key}-button"), words, false, |_, _, _| {}, cx);
    let row = ValueRow {
        key: key.into(),
        label: SharedString::default(),
        help: None,
        value: "snapshot".to_string(),
        full: None,
        state: (index == 0).then_some(ValueState::InUse),
        controls: vec![to_come(p, button), to_come(p, div().size(px(32.0)))],
    };
    value_row_to_come(p, row, Some(index))
}

fn cloud_box_section(
    p: &SettingsPalette,
    action: Option<AnyElement>,
    rows: Vec<AnyElement>,
) -> Option<AnyElement> {
    settings_section(p, "Cloud box", None, action, rows).map(IntoElement::into_any_element)
}

/// "Instabox · 21 Dec 2026 · main", with what is going on when it isn't ready.
fn snapshot_facts(snapshot: &CloudSnapshot) -> String {
    let day = |at: &Option<String>| {
        ghostex_gx_chat_core::menus::cloud_box::plain_day(at.as_deref()?.get(..10)?)
    };
    let mut facts = vec![snapshot.provider.label().to_string()];
    match snapshot.status {
        CloudSnapshotStatus::Pending => facts.push(ghostex_i18n::tr("Saving…").to_string()),
        CloudSnapshotStatus::Failed => facts.push(
            snapshot
                .error
                .clone()
                .unwrap_or_else(|| ghostex_i18n::tr("Saving it failed").to_string()),
        ),
        _ => {}
    }
    facts.extend(day(&snapshot.created_at));
    facts.extend(snapshot.base_branch.clone());
    if let Some(day) = day(&snapshot.expires_at) {
        facts.push(ghostex_i18n::tr_args("deleted on {day}", &[("day", &day)]));
    }
    if snapshot.shared_with_org {
        facts.push(ghostex_i18n::tr("shared with your Instabox team").to_string());
    }
    facts.join(" · ")
}

/// The variable names in what was typed, each once.
fn key_names(typed: &str) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    for name in typed.split([',', ' ', '\n']).map(str::trim) {
        let valid = !name.is_empty()
            && name
                .chars()
                .all(|ch| ch.is_ascii_alphanumeric() || ch == '_');
        if valid && !names.iter().any(|known| known == name) {
            names.push(name.to_string());
        }
    }
    names
}

#[cfg(all(test, feature = "modal-demo-snapshot"))]
mod tests {
    use super::super::super::sync::tests::{Host, settings};
    use super::*;
    use gpui::{AppContext as _, Entity, TestAppContext};
    use std::cell::RefCell;
    use std::rc::Rc;

    type Store = Entity<super::super::super::super::store::SettingsStore>;

    /// The page at project P1, with its reads on their way: the settings' one first.
    fn open(store: &Store, cx: &mut TestAppContext) -> Entity<ProjectsTab> {
        let page = cx.update(|cx| cx.new(|cx| ProjectsTab::new(store.clone(), cx)));
        page.update(cx, |page, cx| page.load_cloud_box("P1", cx));
        page
    }

    fn answer(
        host: &Rc<RefCell<Host>>,
        index: usize,
        result: Result<Value, String>,
        cx: &mut TestAppContext,
    ) {
        let (_, reply) = host.borrow_mut().asked.remove(index);
        let result = result.map(|settings| json!({ "projectId": "P1", "settings": settings }));
        cx.update(|cx| reply(result, cx));
        cx.run_until_parked();
    }

    fn pick_size(page: &Entity<ProjectsTab>, size: &'static str, cx: &mut TestAppContext) {
        page.update(cx, |page, cx| {
            page.save_cloud_box_settings(|settings| settings.size = Some(size.to_string()), cx)
        });
    }

    fn sent(host: &Rc<RefCell<Host>>) -> Value {
        host.borrow().sent.last().cloned().unwrap_or_default()
    }

    #[gpui::test]
    fn a_save_changes_one_value_of_the_newest_settings(cx: &mut TestAppContext) {
        let (store, host) = settings(cx);
        let page = open(&store, cx);
        answer(
            &host,
            0,
            Ok(json!({ "snapshotId": "old", "size": "small" })),
            cx,
        );

        pick_size(&page, "large", cx);
        assert_eq!(sent(&host)["settings"], Value::Null, "it reads first");
        let last = host.borrow().asked.len() - 1;
        let newest = json!({
            "snapshotId": "new",
            "size": "small",
            "secrets": { "files": [".env"], "vars": ["KEY"] },
        });
        answer(&host, last, Ok(newest), cx);
        assert_eq!(
            sent(&host)["settings"],
            json!({
                "snapshotId": "new",
                "size": "large",
                "secrets": { "files": [".env"], "vars": ["KEY"] },
            })
        );
    }

    #[gpui::test]
    fn a_change_is_written_also_when_settings_closed_meanwhile(cx: &mut TestAppContext) {
        let (store, host) = settings(cx);
        let page = open(&store, cx);
        answer(&host, 0, Ok(json!({ "size": "small" })), cx);
        pick_size(&page, "large", cx);
        drop(page);
        cx.run_until_parked();
        let last = host.borrow().asked.len() - 1;
        answer(&host, last, Ok(json!({ "size": "small" })), cx);
        assert_eq!(sent(&host)["settings"]["size"], "large");
    }

    #[gpui::test]
    fn a_failed_save_is_said_also_when_settings_closed(cx: &mut TestAppContext) {
        for read_works in [false, true] {
            let (store, host) = settings(cx);
            let page = open(&store, cx);
            answer(&host, 0, Ok(json!({ "size": "small" })), cx);
            pick_size(&page, "large", cx);
            drop(page);
            cx.run_until_parked();
            let newest = |host: &Rc<RefCell<Host>>| host.borrow().asked.len() - 1;
            if read_works {
                answer(&host, newest(&host), Ok(json!({ "size": "small" })), cx);
            }
            answer(&host, newest(&host), Err("no answer".to_string()), cx);
            assert_eq!(host.borrow().told, ["no answer"]);
        }
    }

    #[gpui::test]
    fn what_the_last_visit_knew_is_only_drawn(cx: &mut TestAppContext) {
        let (store, host) = settings(cx);
        let _first = open(&store, cx);
        answer(&host, 0, Ok(json!({ "size": "small" })), cx);
        host.borrow_mut().asked.clear();

        let page = open(&store, cx);
        let shown = |page: &ProjectsTab| page.cloud_box.shown_settings().cloned();
        assert!(page.read_with(cx, |page, _| shown(page).is_some()));
        let before = host.borrow().sent.len();
        pick_size(&page, "large", cx);
        assert_eq!(host.borrow().sent.len(), before, "nothing is saved from it");

        answer(&host, 0, Err("no answer".to_string()), cx);
        assert!(page.read_with(cx, |page, _| {
            shown(page).is_none() && page.cloud_box.settings_error.is_some()
        }));
    }

    #[gpui::test]
    fn whose_account_it_is_is_not_kept(cx: &mut TestAppContext) {
        let (store, _host) = settings(cx);
        let page = open(&store, cx);
        let provider = json!({
            "id": "instabox", "label": "Instabox", "state": "connected",
            "accountLabel": "Sam", "accountEmail": "sam@example.com", "orgId": "org-1",
        });
        page.update(cx, |page, _| {
            page.cloud_box.providers = Some(vec![serde_json::from_value(provider).unwrap()]);
            page.cloud_box.keep();
        });
        let known: ProjectCloudBoxState = last_answer(PAGE, None, &known_key("P1")).unwrap();
        let kept = json!(known.providers.unwrap()[0]);
        assert_eq!(kept["label"], "Instabox");
        assert_eq!(kept["state"], "connected");
        for private in ["accountLabel", "accountEmail", "orgId"] {
            assert!(kept.get(private).is_none(), "{private} is kept");
        }
    }

    #[gpui::test]
    fn known_snapshots_make_way_when_they_cannot_be_read(cx: &mut TestAppContext) {
        let (store, host) = settings(cx);
        let answer_snapshots = |result: Result<Value, String>, cx: &mut TestAppContext| {
            let (_, reply) = host.borrow_mut().asked.remove(1);
            cx.update(|cx| reply(result, cx));
            cx.run_until_parked();
            host.borrow_mut().asked.clear();
        };
        let _first = open(&store, cx);
        answer_snapshots(Ok(json!({ "snapshots": [] })), cx);

        let page = open(&store, cx);
        assert!(page.read_with(cx, |page, _| {
            page.cloud_box.snapshots.is_some() && !page.cloud_box.own_snapshots
        }));
        answer_snapshots(Err("no answer".to_string()), cx);
        assert!(page.read_with(cx, |page, _| page.cloud_box.snapshots.is_none()));
    }

    #[gpui::test]
    fn a_project_waits_with_as_many_rows_as_it_had(cx: &mut TestAppContext) {
        let (store, host) = settings(cx);
        let page = open(&store, cx);
        let rows = |project: &'static str, cx: &mut TestAppContext| {
            page.read_with(cx, |page, cx| page.cloud_box_rows_to_come(project, cx))
        };
        assert_eq!(rows("P1", cx), NO_BOX_ROWS);
        page.update(cx, |page, _| {
            let snapshot = |id: &str| {
                json!({
                    "snapshotId": id, "provider": "instabox", "projectId": "P1", "name": id,
                    "status": "ready",
                })
            };
            let snapshots = [snapshot("one"), snapshot("two")]
                .map(|snapshot| serde_json::from_value(snapshot).unwrap());
            page.cloud_box.snapshots = Some(snapshots.into());
            page.cloud_box.providers = Some(Vec::new());
            assert_eq!(page.cloud_box.row_count(), None, "the settings are missing");
        });
        answer(&host, 0, Ok(json!({})), cx);
        assert_eq!(rows("P1", cx), 4);

        // Another project isn't touched by it; a connected service gives it the usual rows.
        assert_eq!(rows("P2", cx), NO_BOX_ROWS);
        store.update(cx, |store, cx| {
            store.set_cloud_services_on(&["agentbox"], cx)
        });
        assert_eq!(rows("P2", cx), NO_BOX_ROWS);
        store.update(cx, |store, cx| store.set_cloud_services_on(&["boat"], cx));
        assert_eq!(rows("P2", cx), ROWS_WITH_ONE_SNAPSHOT);
        assert_eq!(rows("P1", cx), 4);
    }

    #[gpui::test]
    fn a_project_with_its_own_cloud_box_is_told_from_the_others(cx: &mut TestAppContext) {
        let (store, _host) = settings(cx);
        let page = open(&store, cx);
        let project = |id: &str, saved: Value| ProjectItem {
            project_id: id.to_string(),
            cloud_box: serde_json::from_value(saved).unwrap(),
            ..Default::default()
        };
        let plain = project("P2", json!({ "remember": "cloud" }));
        let shop = project("P3", json!({ "provider": "boat", "snapshotId": "one" }));
        let same = project("P4", json!({ "provider": "boat", "snapshotId": "one" }));
        let large = project("P5", json!({ "provider": "boat", "size": "large" }));
        let own = |project: &ProjectItem, parent: Option<&ProjectItem>, cx: &TestAppContext| {
            page.read_with(cx, |page, cx| page.has_own_cloud_box(project, parent, cx))
        };
        assert!(!own(&shop, None, cx), "Cloud Boxes is off");
        store.update(cx, |store, cx| {
            store.update_setting("cloudBoxesEnabled", json!(true), cx)
        });
        assert!(own(&shop, None, cx));
        assert!(!own(&plain, None, cx));
        assert!(!own(&same, Some(&shop), cx), "it has its project's");
        assert!(own(&large, Some(&shop), cx));
    }

    #[gpui::test]
    fn what_could_not_be_read_is_said_for_its_own_project(cx: &mut TestAppContext) {
        let (store, host) = settings(cx);
        let page = open(&store, cx);
        answer(&host, 0, Err("no answer".to_string()), cx);
        page.read_with(cx, |page, _| {
            let (_, error) = page.cloud_box.what_is_unread("P1").expect("it failed");
            assert_eq!(error.as_deref(), Some("no answer"));
            assert!(page.cloud_box.what_is_unread("P2").is_none());
            assert!(page.cloud_box.shown_settings().is_none());
        });
    }

    #[gpui::test]
    fn the_answer_to_an_earlier_look_does_not_count(cx: &mut TestAppContext) {
        let (store, host) = settings(cx);
        let page = open(&store, cx);
        let one_look = host.borrow().asked.len();
        for project in ["P2", "P1"] {
            page.update(cx, |page, cx| page.load_cloud_box(project, cx));
        }
        answer(&host, 0, Ok(json!({ "size": "old" })), cx);
        assert!(page.read_with(cx, |page, _| !page.cloud_box.may_change()));
        answer(&host, 2 * one_look - 1, Ok(json!({ "size": "new" })), cx);
        assert!(page.read_with(cx, |page, _| {
            let size = page
                .cloud_box
                .settings
                .as_ref()
                .and_then(|now| now.size.clone());
            page.cloud_box.may_change() && size.as_deref() == Some("new")
        }));
    }
}
