//! The boxes agents run builds, tests and other commands on (`ghostex cloud run`), as rows of
//! "Your boxes". They hold only a copy of a project's files, so Delete doesn't ask twice; one that
//! works is stopped first (`runDrop` in server/src/cloud_boxes/runs/endpoint.rs refuses it too).
use super::super::super::fields::{
    ButtonVariant, ListItemStatus, MenuRow, MoreMenu, settings_button, settings_more_menu,
};
use super::super::super::palette::SettingsPalette;
use super::CloudBoxesTab;
use super::cloud_box_list::{minutes_until, rate};
use super::cloud_spend::usd;
use super::rows::{Line, Row, RowIcon, plain_title, row_info};
use crate::app::screenshot_mode::{masked_string, screenshot_mode_on};
use ghostex_gx_protocol::cloud_box::{CloudRunBox, CloudRunBoxState};
use gpui::{AnyElement, Context, SharedString};
use serde::Deserialize;
use serde_json::{Value, json};
use std::time::Duration;

const ICON_TOOLS: &str = "modals/settings/tools.svg";
/// Stopping and deleting wait for the provider.
const CHANGE_TIMEOUT: Duration = Duration::from_secs(130);
/// The name of a worktree's first box.
const MAIN: &str = "main";

/// The part of `runs` the page shows.
#[derive(Deserialize)]
pub(super) struct RunsAnswer {
    pub(super) boxes: Vec<CloudRunBox>,
}

/// It fell asleep since it was read when its time passed.
fn state(row: &CloudRunBox) -> CloudRunBoxState {
    match (&row.state, row.sleeps_at_ms) {
        (CloudRunBoxState::Awake, Some(at)) if at <= chrono::Utc::now().timestamp_millis() => {
            CloudRunBoxState::Asleep
        }
        (state, _) => state.clone(),
    }
}

pub(super) fn awake(row: &CloudRunBox) -> bool {
    state(row) != CloudRunBoxState::Asleep
}

impl CloudBoxesTab {
    pub(super) fn load_run_boxes(&mut self, cx: &mut Context<Self>) {
        self.cloud_read::<RunsAnswer>(
            "runs",
            // Its list of past commands isn't shown here.
            json!({ "limit": 1 }),
            |cloud, result| match result {
                Ok(answer) => {
                    cloud.run_boxes = Some(answer.boxes);
                    cloud.runs_error = None;
                }
                Err(error) => cloud.runs_error = Some(error),
            },
            cx,
        );
    }

    pub(super) fn change_run_box(
        &mut self,
        box_id: String,
        action: &'static str,
        params: Value,
        failed: &'static str,
        cx: &mut Context<Self>,
    ) {
        if !self.cloud.busy.insert(box_id.clone()) {
            return;
        }
        self.cloud.failed = None;
        cx.notify();
        self.cloud_rpc(
            action,
            params,
            CHANGE_TIMEOUT,
            move |page, result, cx| {
                page.cloud.busy.remove(&box_id);
                match result {
                    Ok(_) => page.show_changed_run_box(&box_id, action),
                    Err(error) => page.fail(&box_id, ghostex_i18n::tr(failed), &error, cx),
                }
                page.read_after_change("runs", cx);
            },
            cx,
        );
    }

    /// What a `runStop` or `runDrop` that worked did shows at once, before the next read.
    fn show_changed_run_box(&mut self, id: &str, action: &str) {
        let Some(boxes) = self.cloud.run_boxes.as_mut() else {
            return;
        };
        if action == "runDrop" {
            boxes.retain(|row| row.id != id);
        } else if let Some(row) = boxes.iter_mut().find(|row| row.id == id) {
            // When it goes to sleep, the read says.
            row.state = CloudRunBoxState::Awake;
            row.run_id = None;
        }
    }

    pub(super) fn run_box_row(
        &mut self,
        p: &SettingsPalette,
        row: &CloudRunBox,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let held = self.cloud.held("runs");
        let off = self
            .cloud
            .off("runs", cx)
            .or(self.cloud.busy.contains(&row.id));
        let hidden = screenshot_mode_on();
        let state = state(row);
        let words = match (&state, row.sleeps_at_ms) {
            (CloudRunBoxState::Working, _) => ghostex_i18n::tr("Running").to_string(),
            (CloudRunBoxState::Asleep, _) => ghostex_i18n::tr("Asleep").to_string(),
            (_, Some(at)) => ghostex_i18n::tr_args(
                "Idle, sleeps in {minutes} min",
                &[("minutes", &minutes_until(at).to_string())],
            ),
            // One of AgentBox's, which doesn't go to sleep.
            _ => ghostex_i18n::tr("Awake").to_string(),
        };
        let dot = match state {
            CloudRunBoxState::Working => ListItemStatus::Success,
            CloudRunBoxState::Asleep => ListItemStatus::Neutral,
            _ => ListItemStatus::Warning,
        };
        let mut line = Line::new(dot, words);
        line.facts.push(masked_string(row.project.clone()));
        line.facts.push(row.provider.label().to_string());
        if awake(row) && row.usd_per_hour > 0.0 && !hidden {
            line.facts.push(rate(row.usd_per_hour));
        }
        line.strong = (row.today_usd > 0.0 && !hidden).then(|| {
            ghostex_i18n::tr_args(
                "{cost} today",
                &[("cost", &format!("≈{}", usd(row.today_usd)))],
            )
        });
        if let Some(failed) = self.failed_line(&row.id) {
            line = failed;
        }
        let mut controls = Vec::new();
        if let Some(run) = &row.run_id {
            let (id, run) = (row.id.clone(), run.clone());
            controls.push(settings_button(
                p,
                SharedString::from(format!("run-box-stop-{}", row.id)),
                "Stop",
                None,
                ButtonVariant::Outline,
                off,
                Some(held.unwrap_or("Working…").into()),
                move |page: &mut Self, _window, cx| {
                    page.change_run_box(
                        id.clone(),
                        "runStop",
                        json!({ "runId": run }),
                        "Couldn't stop the command",
                        cx,
                    )
                },
                cx,
            ));
        }
        let working = row.run_id.is_some();
        let id = row.id.clone();
        let delete = MenuRow::action("Delete", move |page: &mut Self, cx| {
            page.change_run_box(
                id.clone(),
                "runDrop",
                json!({ "boxId": id }),
                "Couldn't delete the box",
                cx,
            )
        })
        .detail(if working {
            "Stop it first."
        } else {
            "It holds only a copy of your files."
        })
        .destructive()
        .off(off.or(working));
        controls.push(settings_more_menu(
            self,
            p,
            MoreMenu {
                page: "cloud-boxes",
                key: &row.id,
                tooltip: "More".into(),
                size: 32.0,
            },
            vec![delete],
            cx,
        ));
        let title = ghostex_i18n::tr("Builds and tests");
        let title = if row.name.is_empty() || row.name == MAIN {
            title.to_string()
        } else {
            format!("{title} ({})", row.name)
        };
        let about = ghostex_i18n::tr(
            "Agents run commands on it. It goes to sleep 5 minutes after the last one, and is deleted after 45 minutes without one.",
        );
        let place = [row.label.as_str(), row.worktree.as_str()]
            .into_iter()
            .filter(|part| !part.is_empty())
            .collect::<Vec<_>>()
            .join(" · ");
        let id = format!("run-box-{}", row.id);
        Row {
            id: &id,
            icon: RowIcon::Plain(ICON_TOOLS),
            title: plain_title(title),
            info: Some(row_info(p, &id, format!("{place}. {about}"))),
            line,
            controls,
        }
        .render(p)
    }
}
