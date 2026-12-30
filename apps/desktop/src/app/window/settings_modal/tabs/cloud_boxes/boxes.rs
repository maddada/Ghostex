//! "Your boxes": every agentbox box on this computer's account (`/api/agentbox list`), with Open
//! Web App, Stop and Destroy (after a confirmation row, since it deletes the box's work).
use super::super::super::fields::{
    ButtonVariant, ListItemStatus, settings_button, settings_list_item, settings_note_row,
    settings_section, skeleton, waiting_bar, waiting_name,
};
use super::super::super::palette::SettingsPalette;
use super::super::super::store::store_gxserver_rpc;
use super::cloud_state::AGENTBOX_BOXES;
use super::last_answers::AGENTBOX_ROWS;
use super::model::{BoxRow, agent_label, provider_label, state_label};
use super::rows::stale_note;
use super::{CloudBoxesTab, info_row, info_row_of};
use gpui::{
    AnyElement, Context, IntoElement, ParentElement as _, SharedString, Styled as _, div, px,
};
use gpui_component::h_flex;
use serde_json::{Value, json};
use std::time::Duration;

const ICON_BOX: &str = "modals/settings/box.svg";
const ICON_EXTERNAL: &str = "modals/settings/external-link.svg";
const ICON_STOP: &str = "modals/settings/player-pause.svg";
const ICON_TRASH: &str = "modals/settings/trash.svg";
const ICON_REFRESH: &str = "modals/settings/refresh.svg";

/// `agentbox url` may open an SSH forward first.
const OPEN_TIMEOUT: Duration = Duration::from_secs(70);
/// `agentbox stop` / `destroy` wait for the provider.
const STOP_TIMEOUT: Duration = Duration::from_secs(130);

fn is_running(row: &BoxRow) -> bool {
    matches!(row.state.as_deref(), Some("running") | Some("starting"))
}

impl CloudBoxesTab {
    /// Opens the box's web app on this computer. A box Ghostex launched asks gxserver for the URL
    /// (`agentbox url`, which also opens the SSH forward); another box uses the URL it reported.
    fn open_box_web_app(&mut self, row: BoxRow, cx: &mut Context<Self>) {
        let (Some(project_id), Some(session_id)) = (row.project_id.clone(), row.session_id.clone())
        else {
            if let Some(url) = &row.web_url {
                self.open_url(url, cx);
            }
            return;
        };
        self.busy_boxes.insert(row.name.clone());
        cx.notify();
        let this = cx.weak_entity();
        let name = row.name.clone();
        store_gxserver_rpc(
            &self.store.clone(),
            "/api/agentbox",
            json!({
                "action": "openTarget",
                "projectId": project_id,
                "sessionId": session_id,
                "target": "web",
            }),
            OPEN_TIMEOUT,
            move |result, cx| {
                let _ = this.update(cx, |page, cx| {
                    page.busy_boxes.remove(&name);
                    match result
                        .as_ref()
                        .ok()
                        .and_then(|answer| answer.get("url"))
                        .and_then(Value::as_str)
                        .filter(|url| !url.trim().is_empty())
                    {
                        Some(url) => page.open_url(url, cx),
                        None => page.toast(
                            "error",
                            "Couldn't open the box's web app",
                            result
                                .as_ref()
                                .err()
                                .map(String::as_str)
                                .unwrap_or("The box has no web app running."),
                            cx,
                        ),
                    }
                    cx.notify();
                });
            },
            cx,
        );
    }

    /// `stop` keeps the box's work; `destroy` removes the box.
    pub(super) fn change_box(
        &mut self,
        name: String,
        action: &'static str,
        cx: &mut Context<Self>,
    ) {
        self.busy_boxes.insert(name.clone());
        self.confirm_destroy = None;
        cx.notify();
        let this = cx.weak_entity();
        store_gxserver_rpc(
            &self.store.clone(),
            "/api/agentbox",
            json!({ "action": action, "boxName": name }),
            STOP_TIMEOUT,
            move |result, cx| {
                let _ = this.update(cx, |page, cx| {
                    page.busy_boxes.remove(&name);
                    let (done, failed) = if action == "destroy" {
                        (
                            ghostex_i18n::tr_args("{name} destroyed", &[("name", &name)]),
                            ghostex_i18n::tr_args("Couldn't destroy {name}", &[("name", &name)]),
                        )
                    } else {
                        (
                            ghostex_i18n::tr_args("{name} stopped", &[("name", &name)]),
                            ghostex_i18n::tr_args("Couldn't stop {name}", &[("name", &name)]),
                        )
                    };
                    match result {
                        Ok(answer) if answer["ok"] != false => {
                            page.show_changed_box(&name, action, cx);
                            page.toast("success", &done, "", cx)
                        }
                        Ok(answer) => page.toast(
                            "error",
                            &failed,
                            answer["output"]
                                .as_str()
                                .unwrap_or(ghostex_i18n::tr("agentbox reported a failure.")),
                            cx,
                        ),
                        Err(error) => page.toast("error", &failed, &error, cx),
                    }
                    page.boxes_overtaken = page.boxes_loading;
                    page.load_boxes(cx);
                    cx.notify();
                });
            },
            cx,
        );
    }

    /// What a `stop` or `destroy` that worked did shows at once: the list that says so too can take
    /// AgentBox many seconds.
    fn show_changed_box(&mut self, name: &str, action: &str, cx: &mut Context<Self>) {
        let Some(boxes) = self.boxes.as_mut() else {
            return;
        };
        if action == "destroy" {
            boxes.retain(|row| row.name != name);
        } else if let Some(row) = boxes.iter_mut().find(|row| row.name == name) {
            row.state = Some("stopped".to_string());
        }
        self.remember_answers(cx);
    }

    pub(super) fn boxes_section(
        &mut self,
        p: &SettingsPalette,
        show: impl Fn(&str) -> bool,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !show("agentboxBoxes") {
            return None;
        }
        let refresh = settings_button(
            p,
            "cloud-boxes-list-refresh",
            "Refresh",
            Some(ICON_REFRESH),
            ButtonVariant::Ghost,
            self.boxes_wait.off(!self.boxes_loading, false, cx),
            Some("Reading your boxes…".into()),
            |page: &mut Self, _window, cx| page.load_boxes(cx),
            cx,
        );
        let mut rows: Vec<AnyElement> = Vec::new();
        // Rows from before, or their skeletons, stay, with why beside the heading.
        let stale = self.boxes_error.as_ref().map(|error| {
            let why = ghostex_i18n::tr_args(
                "Ghostex could not read your boxes: {error}",
                &[("error", &error)],
            );
            stale_note(p, "cloud-boxes-list-stale", why)
        });
        match &self.boxes {
            None if !self.rpc_available(cx) => {
                rows.push(settings_note_row(p, "Server not reachable"))
            }
            None => rows.extend(self.agentbox_rows_to_come(p, cx)),
            Some(boxes) if boxes.is_empty() => rows.push(info_row(
                p,
                "boxes-empty",
                None,
                ICON_BOX,
                "No boxes yet",
                "Start a new chat and pick a box under More providers in the setup bar, or choose Run in a Box in a project header's chat menu.",
                None,
                Vec::new(),
            )),
            Some(boxes) => {
                for row in boxes.clone() {
                    let confirming = self.confirm_destroy.as_deref() == Some(row.name.as_str());
                    rows.push(self.box_row(p, &row, cx));
                    if confirming {
                        rows.push(self.destroy_confirmation(p, &row, cx));
                    }
                }
            }
        }
        let actions = h_flex()
            .items_center()
            .gap(px(8.0))
            .children(stale)
            .child(refresh);
        let actions = Some(actions.into_any_element());
        settings_section(p, "Your agentbox boxes", None, actions, rows)
            .map(IntoElement::into_any_element)
    }

    /// As many rows as there were the last time, or the one that says there are none.
    fn agentbox_rows_to_come(
        &self,
        p: &SettingsPalette,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let boxes = self.rows_to_come(AGENTBOX_ROWS, 0, cx).saturating_sub(1);
        if boxes == 0 {
            let title = waiting_bar(p, 90.0, 18.9).into_any_element();
            let id = "boxes-to-come";
            return vec![info_row_of(p, id, None, ICON_BOX, title, None, Vec::new())];
        }
        (0..boxes)
            .map(|index| {
                let id = format!("boxes-to-come-{index}");
                let mut button = |label: &'static str, icon: &'static str| {
                    let button = settings_button(
                        p,
                        SharedString::from(format!("{id}-{label}")),
                        label,
                        Some(icon),
                        ButtonVariant::Outline,
                        false,
                        None,
                        |_: &mut Self, _, _| {},
                        cx,
                    );
                    skeleton(p, button).into_any_element()
                };
                let controls = vec![
                    button("Open Web App", ICON_EXTERNAL),
                    button("Destroy", ICON_TRASH),
                ];
                info_row_of(
                    p,
                    &id,
                    Some(ListItemStatus::Neutral),
                    ICON_BOX,
                    waiting_name(p, index, 18.9).into_any_element(),
                    Some(waiting_bar(p, 200.0, 18.2).into_any_element()),
                    controls,
                )
            })
            .collect()
    }

    fn box_row(&mut self, p: &SettingsPalette, row: &BoxRow, cx: &mut Context<Self>) -> AnyElement {
        // Why nothing can be pressed.
        let wait: Option<SharedString> = if self.busy_boxes.contains(&row.name) {
            Some("Working…".into())
        } else {
            self.cloud.held(AGENTBOX_BOXES).map(SharedString::from)
        };
        let working = self.busy_boxes.contains(&row.name);
        let off = self.cloud.off(AGENTBOX_BOXES, cx).or(working);
        let running = is_running(row);
        let mut facts: Vec<String> = Vec::new();
        if let Some(agent) = &row.agent {
            facts.push(agent_label(agent));
        }
        if let Some(provider) = &row.provider {
            facts.push(provider_label(provider));
        }
        if let Some(state) = &row.state {
            facts.push(ghostex_i18n::tr(&state_label(state)).to_string());
        }
        if row.session_id.is_some() {
            facts.push(match &row.session_title {
                Some(title) => ghostex_i18n::tr_args("Session: {title}", &[("title", &title)]),
                None => ghostex_i18n::tr("Linked to a Ghostex session").to_string(),
            });
        }
        let name = row.name.clone();
        let has_web_app = row.session_id.is_some() || row.web_url.is_some();
        let open_row = row.clone();
        let mut controls = vec![settings_button(
            p,
            SharedString::from(format!("cloud-boxes-box-{name}-open")),
            "Open Web App",
            Some(ICON_EXTERNAL),
            ButtonVariant::Outline,
            off.or(!has_web_app),
            Some((wait.clone()).unwrap_or_else(|| "This box has no web app.".into())),
            move |page: &mut Self, _window, cx| page.open_box_web_app(open_row.clone(), cx),
            cx,
        )];
        if running {
            let stop_name = name.clone();
            controls.push(settings_button(
                p,
                SharedString::from(format!("cloud-boxes-box-{name}-stop")),
                "Stop",
                Some(ICON_STOP),
                ButtonVariant::Ghost,
                off,
                wait.clone(),
                move |page: &mut Self, _window, cx| page.change_box(stop_name.clone(), "stop", cx),
                cx,
            ));
        }
        let destroy_name = name.clone();
        controls.push(settings_button(
            p,
            SharedString::from(format!("cloud-boxes-box-{name}-destroy")),
            "Destroy",
            Some(ICON_TRASH),
            ButtonVariant::Ghost,
            off,
            wait,
            move |page: &mut Self, _window, cx| {
                page.confirm_destroy = if page.confirm_destroy.as_deref() == Some(&destroy_name) {
                    None
                } else {
                    Some(destroy_name.clone())
                };
                cx.notify();
            },
            cx,
        ));
        info_row(
            p,
            &format!("box-{name}"),
            Some(if running {
                ListItemStatus::Success
            } else {
                ListItemStatus::Neutral
            }),
            ICON_BOX,
            name.clone(),
            ghostex_i18n::tr_args(
                "The agentbox box {name}. Open Web App opens the app it serves on this computer. Stop keeps its work; Destroy deletes it, and a cloud box stops billing.",
                &[("name", &name)],
            ),
            Some(facts.join(" · ")),
            controls,
        )
    }

    fn destroy_confirmation(
        &mut self,
        p: &SettingsPalette,
        row: &BoxRow,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let name = row.name.clone();
        let cancel = settings_button(
            p,
            SharedString::from(format!("cloud-boxes-box-{name}-destroy-cancel")),
            "Cancel",
            None,
            ButtonVariant::Ghost,
            false,
            None,
            |page: &mut Self, _window, cx| {
                page.confirm_destroy = None;
                cx.notify();
            },
            cx,
        );
        let confirm_name = name.clone();
        let confirm = settings_button(
            p,
            SharedString::from(format!("cloud-boxes-box-{name}-destroy-confirm")),
            "Destroy",
            Some(ICON_TRASH),
            ButtonVariant::Destructive,
            false,
            None,
            move |page: &mut Self, _window, cx| {
                page.change_box(confirm_name.clone(), "destroy", cx)
            },
            cx,
        );
        settings_list_item(
            p,
            Some(ListItemStatus::Warning),
            None,
            ghostex_i18n::tr_args("Destroy {name}?", &[("name", &name)]),
            Some(
                div()
                    .whitespace_normal()
                    .child(ghostex_i18n::tr(
                        "Deletes the box and any work in it that was not pushed.",
                    ))
                    .into_any_element(),
            ),
            Some(
                h_flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(cancel)
                    .child(confirm)
                    .into_any_element(),
            ),
        )
    }
}
