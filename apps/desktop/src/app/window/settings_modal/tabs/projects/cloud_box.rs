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
    ButtonVariant, MenuRow, MoreMenu, checkbox_control, icon, settings_button, settings_more_menu,
    settings_section, settings_select,
};
use super::super::super::model::SettingsTabId;
use super::super::super::palette::SettingsPalette;
use super::super::super::store::{post_store_message, store_gxserver_rpc};
use super::ProjectsTab;
use super::items::ProjectItem;
use super::value_row::{
    EditRow, TextKind, TextSpec, ValueRow, ValueState, edit_row, page_action, row_button,
    save_button, value_row,
};
use ghostex_gx_protocol::cloud_box::{
    CLOUD_BOXES_ROUTE, CloudBox, CloudBoxSize, CloudProvider, CloudProviderConnectionState,
    CloudSnapshot, CloudSnapshotStatus, ListResult, ProjectCloudBoxSettings, ProvidersResult,
    SizesResult, SnapshotsResult,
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

#[derive(Default)]
pub(super) struct ProjectCloudBoxState {
    /// The project the data below belongs to; another project resets it.
    project_id: String,
    settings: Option<ProjectCloudBoxSettings>,
    env_files: Vec<String>,
    settings_error: Option<String>,
    snapshots: Option<Vec<CloudSnapshot>>,
    snapshots_error: Option<String>,
    providers: Vec<CloudProvider>,
    sizes: Vec<CloudBoxSize>,
    /// This project's boxes (Update needs a running one).
    boxes: Vec<CloudBox>,
    /// Snapshot ids with an action in flight, and `settings` while a save is out.
    busy: HashSet<String>,
}

/// The files ticked for a box, until the row is saved.
pub(super) struct FileDraft {
    ticked: Vec<String>,
    seeded: Vec<String>,
}

/// The group's card, and what is said above the page's groups when new boxes can't start.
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
        .map_err(|error| format!("Unexpected answer: {error}"))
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
                    cx.notify();
                });
            },
            cx,
        );
    }

    fn load_cloud_box(&mut self, project_id: &str, cx: &mut Context<Self>) {
        self.cloud_box = ProjectCloudBoxState {
            project_id: project_id.to_string(),
            ..Default::default()
        };
        let id = project_id.to_string();
        self.cloud_rpc(
            "projectSettings",
            json!({ "projectId": id }),
            READ_TIMEOUT,
            move |page, result, _cx| {
                if page.cloud_box.project_id != id {
                    return;
                }
                match parse::<Value>(result) {
                    Ok(answer) => {
                        page.cloud_box.settings =
                            serde_json::from_value(answer["settings"].clone()).ok();
                        page.cloud_box.env_files = answer["envFiles"]
                            .as_array()
                            .map(|files| {
                                files
                                    .iter()
                                    .filter_map(Value::as_str)
                                    .map(str::to_string)
                                    .collect()
                            })
                            .unwrap_or_default();
                        page.cloud_box.settings_error = None;
                    }
                    Err(error) => page.cloud_box.settings_error = Some(error),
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
            |page, result, _cx| {
                if let Ok(answer) = parse::<ProvidersResult>(result) {
                    page.cloud_box.providers = answer.providers;
                }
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
                match parse::<SnapshotsResult>(result) {
                    Ok(answer) => {
                        page.cloud_box.snapshots = Some(answer.snapshots);
                        page.cloud_box.snapshots_error = None;
                    }
                    Err(error) => page.cloud_box.snapshots_error = Some(error),
                }
            },
            cx,
        );
    }

    /// Replaces the project's Cloud Box settings with `change` applied to the last read.
    fn save_cloud_box_settings(
        &mut self,
        change: impl FnOnce(&mut ProjectCloudBoxSettings),
        cx: &mut Context<Self>,
    ) {
        let Some(mut settings) = self.cloud_box.settings.clone() else {
            return;
        };
        change(&mut settings);
        self.cloud_box.settings = Some(settings.clone());
        self.cloud_box.busy.insert("settings".to_string());
        let id = self.cloud_box.project_id.clone();
        self.cloud_rpc(
            "projectSettings",
            json!({ "projectId": id, "settings": settings }),
            READ_TIMEOUT,
            move |page, result, cx| {
                page.cloud_box.busy.remove("settings");
                if let Err(error) = parse::<Value>(result) {
                    page.toast_error("Couldn't save the cloud box settings", &error, cx);
                    // Back to what is saved.
                    let project_id = page.cloud_box.project_id.clone();
                    page.load_cloud_box(&project_id, cx);
                }
            },
            cx,
        );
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
        let Some(settings) = self.cloud_box.settings.clone() else {
            let row = self.cloud_box_unread_row(p, cx);
            return CloudBoxBlocks {
                notice: None,
                section: cloud_box_section(p, None, vec![row]),
            };
        };
        let set_up = self.set_up_button(p, project, cx);
        let connected = self.connected_services().next().is_some();
        let untouched = settings.provider.is_none()
            && settings.size.is_none()
            && settings.secrets.files.is_empty()
            && settings.secrets.vars.is_empty()
            && self.cloud_box.snapshots.as_ref().is_some_and(Vec::is_empty);
        if untouched && !connected {
            let row = value_row(
                p,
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
                },
            );
            return CloudBoxBlocks {
                notice: None,
                section: cloud_box_section(p, None, vec![row]),
            };
        }
        let mut rows = vec![self.new_boxes_row(p, &settings, window, cx)];
        rows.extend(self.snapshot_rows(p, cx));
        rows.push(self.box_files_row(p, project, &settings, window, cx));
        CloudBoxBlocks {
            notice: self.service_notice(p, project, &settings, cx),
            section: cloud_box_section(p, Some(set_up), rows),
        }
    }

    /// The row while the settings are read, or when they couldn't be.
    fn cloud_box_unread_row(&mut self, p: &SettingsPalette, cx: &mut Context<Self>) -> AnyElement {
        let (value, full, controls) = match self.cloud_box.settings_error.clone() {
            Some(error) => (
                "Ghostex couldn't read this project's cloud box settings",
                Some(error),
                vec![row_button(
                    p,
                    "project-cloud-box-again".to_string(),
                    "Try again",
                    false,
                    |page, _window, cx| {
                        let project_id = page.cloud_box.project_id.clone();
                        page.load_cloud_box(&project_id, cx);
                        cx.notify();
                    },
                    cx,
                )],
            ),
            None => ("Reading…", None, Vec::new()),
        };
        value_row(
            p,
            ValueRow {
                key: "project-cloud-box-unread".into(),
                label: "Cloud box".into(),
                help: None,
                value: ghostex_i18n::tr(value).to_string(),
                full,
                state: None,
                controls,
            },
        )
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

    fn connected_services(&self) -> impl Iterator<Item = &CloudProvider> {
        self.cloud_box
            .providers
            .iter()
            .filter(|provider| provider.state == CloudProviderConnectionState::Connected)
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

    fn new_boxes_row(
        &mut self,
        p: &SettingsPalette,
        settings: &ProjectCloudBoxSettings,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mut provider_options = vec![SettingOption {
            label: "First connected".to_string(),
            value: String::new(),
        }];
        provider_options.extend(self.connected_services().map(|provider| SettingOption {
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
            self.connected_services()
                .next()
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
        let provider_select = settings_select(
            self,
            p,
            "project-cloud-box-provider",
            &provider_options,
            &provider,
            Some(210.0),
            false,
            None,
            |page: &mut Self, value, _window, cx| {
                page.save_cloud_box_settings(
                    |settings| {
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
            false,
            None,
            |page: &mut Self, value, _window, cx| {
                page.save_cloud_box_settings(
                    |settings| settings.size = (!value.is_empty()).then_some(value),
                    cx,
                )
            },
            window,
            cx,
        );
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
                        .child(provider_select)
                        .child(size_select)
                        .into_any_element(),
                ],
            },
        )
    }

    fn snapshot_rows(&mut self, p: &SettingsPalette, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let note = |label: &'static str, value: &str, full: Option<String>, controls| {
            value_row(
                p,
                ValueRow {
                    key: "project-cloud-box-snapshots".into(),
                    label: label.into(),
                    help: None,
                    value: ghostex_i18n::tr(value).to_string(),
                    full,
                    state: None,
                    controls,
                },
            )
        };
        let snapshots = match (
            self.cloud_box.snapshots.clone(),
            self.cloud_box.snapshots_error.clone(),
        ) {
            (_, Some(error)) => {
                let again = row_button(
                    p,
                    "project-cloud-box-snapshots-again".to_string(),
                    "Try again",
                    false,
                    |page, _window, cx| {
                        page.cloud_box.snapshots_error = None;
                        page.load_cloud_snapshots(cx);
                        cx.notify();
                    },
                    cx,
                );
                return vec![note(
                    "Snapshots",
                    "Ghostex couldn't read this project's snapshots",
                    Some(error),
                    vec![again],
                )];
            }
            (None, None) => return vec![note("Snapshots", "Reading…", None, Vec::new())],
            (Some(snapshots), None) => snapshots,
        };
        if snapshots.is_empty() {
            return vec![note(
                "No snapshot yet",
                "New boxes start empty. Set up cloud box installs the project once and saves it.",
                None,
                Vec::new(),
            )];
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
        let busy = self.cloud_box.busy.contains(&id);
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
                busy || running_box.is_none(),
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
            .enabled(!busy)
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
        const LABEL: &str = "Files and keys it gets";
        const HELP: &str = "The .env files and keys a cloud box of this project gets each time one starts, with the values on this computer. They are never saved in a snapshot.";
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
                false,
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
                    label: LABEL.into(),
                    help: Some(HELP.into()),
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
                let vars = key_names(&page.typed(&key).unwrap_or_default());
                let files = page
                    .file_drafts
                    .remove(&project_id)
                    .map(|draft| draft.ticked)
                    .unwrap_or_default();
                page.save_cloud_box_settings(
                    |settings| {
                        settings.secrets.files = files;
                        settings.secrets.vars = vars;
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
            false,
            save.clone(),
            cx,
        );
        edit_row(
            p,
            EditRow {
                key: key.into(),
                label: LABEL.into(),
                help: Some(HELP.into()),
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
