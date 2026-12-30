//! "Your boxes": every box that exists, the ones that are awake first. A chat box (Q1017 "chip and
//! settings") goes by its chat, opens it, and stops and deletes here; one with unpushed work is not
//! deleted until the user picks Delete Anyway (D13 "keep and say"). The boxes agents run commands on
//! are in run_boxes.rs.
use super::super::super::fields::{
    ButtonVariant, FoldFrame, FoldRow, ListItemStatus, MenuRow, MoreMenu, ROW_PADDING_X,
    card_inset, settings_button, settings_fold_row, settings_more_menu, settings_note_row,
    settings_section, settings_section_heading, settings_section_unread, skeleton, skeleton_row,
    static_note, unread_line, unseen, waiting_bar,
};
use super::super::super::palette::SettingsPalette;
use super::super::super::store::post_store_message;
use super::CloudBoxesTab;
use super::cloud_prices::an_hour;
use super::cloud_spend::usd;
use super::last_answers::{ASLEEP_BOXES, AWAKE_BOXES};
use super::rows::{Line, Row, RowIcon, plain_title, row_info};
use crate::app::screenshot_mode::{masked_string, screenshot_mode_on};
use ghostex_gx_core::SessionKey;
use ghostex_gx_protocol::cloud_box::{
    BoxResult, CloudBox, CloudBoxSessionRow, CloudBoxState, CloudProviderId, CloudRunBox,
    cloud_box_machine_id,
};
use gpui::{
    AnyElement, Context, IntoElement, ParentElement as _, SharedString, Styled as _, div, px,
};
use gpui_component::{h_flex, v_flex};
use serde_json::json;
use std::time::Duration;

const ICON_TRASH: &str = "modals/settings/trash.svg";
const ICON_REFRESH: &str = "modals/settings/refresh.svg";

/// Stopping and deleting wait for the provider.
const CHANGE_TIMEOUT: Duration = Duration::from_secs(130);
/// Up to this many boxes all show; with more, the ones that are asleep fold.
const ALL_SHOW: usize = 8;
const NONE_YET: &str =
    "No boxes yet. Pick Cloud Box in a new chat; its first message starts the box.";

/// A box that waits for its first message has no machine yet.
fn chat_box_awake(row: &CloudBox) -> bool {
    row.state.is_reachable()
        || matches!(row.state, CloudBoxState::Creating | CloudBoxState::Booting)
}

/// One row of the list.
enum AnyBox {
    Chat(Box<CloudBox>),
    Run(CloudRunBox),
}

impl AnyBox {
    fn awake(&self) -> bool {
        match self {
            Self::Chat(row) => chat_box_awake(row),
            Self::Run(row) => super::run_boxes::awake(row),
        }
    }

    fn usd_per_hour(&self) -> f64 {
        match self {
            Self::Chat(row) => row.usd_per_hour.unwrap_or(0.0),
            Self::Run(row) => row.usd_per_hour,
        }
    }

    /// When it was last used, in milliseconds.
    fn last_used(&self) -> i64 {
        match self {
            Self::Chat(row) => (row.last_active_at.as_deref())
                .or(row.stopped_at.as_deref())
                .or(row.created_at.as_deref())
                .and_then(moment)
                .map_or(0, |at| at.timestamp_millis()),
            Self::Run(row) => row.last_used_ms,
        }
    }
}

fn moment(iso: &str) -> Option<chrono::DateTime<chrono::FixedOffset>> {
    chrono::DateTime::parse_from_rfc3339(iso).ok()
}

/// Whole minutes until then, at least one.
pub(super) fn minutes_until(at_ms: i64) -> i64 {
    let left = at_ms - chrono::Utc::now().timestamp_millis();
    ((left + 59_999) / 60_000).max(1)
}

/// The chat a box is known by: the one last used that is still open.
fn main_chat(row: &CloudBox) -> Option<&CloudBoxSessionRow> {
    (row.sessions.iter())
        .filter(|chat| !chat.archived && !chat.session_id.is_empty() && !chat.project_id.is_empty())
        .max_by_key(|chat| {
            (chat.last_active_at.as_deref())
                .and_then(moment)
                .map(|at| at.timestamp_millis())
        })
}

fn state_words(row: &CloudBox) -> String {
    let word = match &row.state {
        CloudBoxState::Pending => "Waiting for the first message",
        CloudBoxState::Creating | CloudBoxState::Booting => "Starting",
        CloudBoxState::Running => "Running",
        CloudBoxState::Idle => {
            let ends = row.idle_stops_at.as_deref().and_then(moment);
            return match ends {
                Some(at) => {
                    let minutes = minutes_until(at.timestamp_millis()).to_string();
                    let args = [("minutes", minutes.as_str())];
                    if row.provider == CloudProviderId::Boat {
                        ghostex_i18n::tr_args("Idle, stops in {minutes} min", &args)
                    } else {
                        ghostex_i18n::tr_args("Idle, pauses in {minutes} min", &args)
                    }
                }
                None => ghostex_i18n::tr("Idle").to_string(),
            };
        }
        CloudBoxState::Paused => "Paused",
        CloudBoxState::Stopped => "Stopped",
        CloudBoxState::Deleting => "Deleting",
        CloudBoxState::Deleted => "Deleted",
        CloudBoxState::Failed => "Failed",
        CloudBoxState::Other(other) => return other.clone(),
    };
    ghostex_i18n::tr(word).to_string()
}

fn dot(state: &CloudBoxState) -> ListItemStatus {
    match state {
        CloudBoxState::Running => ListItemStatus::Success,
        CloudBoxState::Idle | CloudBoxState::Failed => ListItemStatus::Warning,
        _ => ListItemStatus::Neutral,
    }
}

/// "$0.034 an hour".
pub(super) fn rate(usd_per_hour: f64) -> String {
    ghostex_i18n::tr_args("{price} an hour", &[("price", &an_hour(usd_per_hour))])
}

/// "3 awake now, about $0.14 an hour together."
fn awake_words(boxes: &[AnyBox]) -> String {
    let awake: Vec<&AnyBox> = boxes.iter().filter(|row| row.awake()).collect();
    let together: f64 = awake.iter().map(|row| row.usd_per_hour()).sum();
    let count = awake.len().to_string();
    let price = usd(together);
    let args = [("count", count.as_str()), ("price", price.as_str())];
    match awake.len() {
        0 => ghostex_i18n::tr("None is awake now.").to_string(),
        _ if together < 0.005 || screenshot_mode_on() => {
            ghostex_i18n::tr_args("{count} awake now.", &args)
        }
        1 => ghostex_i18n::tr_args("1 awake now, about {price} an hour.", &args),
        _ => ghostex_i18n::tr_args("{count} awake now, about {price} an hour together.", &args),
    }
}

impl CloudBoxesTab {
    /// The project name a box's sessions are listed under (`projectSettingsProjects`), else the
    /// last part of its project key.
    fn box_project_name(&self, row: &CloudBox, cx: &Context<Self>) -> Option<String> {
        let named = row.home_project_id.as_deref().and_then(|project_id| {
            self.store
                .read(cx)
                .hud()
                .and_then(|hud| hud.get("projectSettingsProjects"))
                .and_then(serde_json::Value::as_array)?
                .iter()
                .find(|project| project["projectId"] == project_id)
                .and_then(|project| project["name"].as_str())
                .filter(|name| !name.is_empty())
                .map(str::to_string)
        });
        named.or_else(|| {
            row.project_key
                .trim_end_matches('/')
                .rsplit('/')
                .next()
                .filter(|name| !name.is_empty())
                .map(str::to_string)
        })
    }

    fn change_cloud_box(
        &mut self,
        box_id: String,
        action: &'static str,
        force: bool,
        cx: &mut Context<Self>,
    ) {
        self.cloud.busy.insert(box_id.clone());
        self.cloud.confirm_delete = None;
        self.cloud.failed = None;
        cx.notify();
        let params = if action == "delete" {
            json!({ "boxId": box_id, "force": force })
        } else {
            json!({ "boxId": box_id })
        };
        self.cloud_rpc(
            action,
            params,
            CHANGE_TIMEOUT,
            move |page, result, cx| {
                page.cloud.busy.remove(&box_id);
                match result.and_then(|value| {
                    serde_json::from_value::<BoxResult>(value).map_err(|error| {
                        ghostex_i18n::tr_args("Unexpected answer: {error}", &[("error", &error)])
                    })
                }) {
                    Ok(answer) => {
                        page.cloud.needs_force.remove(&box_id);
                        if let Some(boxes) = page.cloud.boxes.as_mut() {
                            if answer.cloud_box.state == CloudBoxState::Deleted {
                                boxes.retain(|row| row.box_id != box_id);
                            } else if let Some(row) =
                                boxes.iter_mut().find(|row| row.box_id == box_id)
                            {
                                *row = answer.cloud_box;
                            }
                        }
                    }
                    // A delete refused for unpushed work offers Delete Anyway (D13); the
                    // refusal's own sentence says what is left.
                    Err(error) if action == "delete" && !force => {
                        page.cloud.needs_force.insert(box_id.clone(), error);
                    }
                    Err(error) => {
                        let title = if action == "delete" {
                            ghostex_i18n::tr("Couldn't delete the box")
                        } else {
                            ghostex_i18n::tr("Couldn't stop the box")
                        };
                        page.fail(&box_id, title, &error, cx);
                    }
                }
                page.read_after_change("list", cx);
            },
            cx,
        );
    }

    /// Reads the boxes and their costs again, from the services themselves.
    fn refresh_boxes(&mut self, cx: &mut Context<Self>) {
        self.cloud.failed = None;
        self.load_cloud_boxes(true, cx);
        self.load_run_boxes(cx);
        self.load_cloud_spend(true, cx);
    }

    /// CDXC:CloudBoxes 2026-12-28 DECISION:
    /// User, asked on the page "Settings: a clearer Cloud Boxes page" whether the boxes agents run builds and tests on belong in this list: "list them". It supersedes their 2026-12-25 "i dont want ui for it" for those boxes: each is a row beside the chat boxes with its state, what it cost today, Stop and Delete.
    pub(super) fn cloud_box_list_section(
        &mut self,
        p: &SettingsPalette,
        show: impl Fn(&str) -> bool,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !show("cloudBoxesBoxes") {
            return None;
        }
        let refresh = settings_button(
            p,
            "cloud-boxes-cloud-list-refresh",
            "Refresh",
            Some(ICON_REFRESH),
            ButtonVariant::Ghost,
            self.cloud.refresh_off(cx).or(!self.rpc_available(cx)),
            Some("Reading your boxes…".into()),
            |page: &mut Self, _window, cx| page.refresh_boxes(cx),
            cx,
        );
        if self.to_come("list", cx) {
            return Some(self.boxes_to_come(p, refresh, cx));
        }
        let mut rows: Vec<AnyElement> = Vec::new();
        let failed = (self.cloud.boxes_error.as_ref()).or(self.cloud.runs_error.as_ref());
        let failed = failed.map(|error| {
            ghostex_i18n::tr_args(
                "Ghostex could not read your boxes: {error}",
                &[("error", error)],
            )
        });
        let read = self.cloud.boxes.is_some();
        let mut boxes: Vec<AnyBox> = (self.cloud.boxes.iter().flatten().cloned())
            .map(|row| AnyBox::Chat(Box::new(row)))
            .chain((self.cloud.run_boxes.iter().flatten().cloned()).map(AnyBox::Run))
            .collect();
        // The awake ones keep their order, so a row stays where it is from one read to the next.
        boxes.sort_by_key(|row| (!row.awake(), if row.awake() { 0 } else { -row.last_used() }));
        let description = (!boxes.is_empty()).then(|| SharedString::from(awake_words(&boxes)));
        // Why the rows are old stands in the room of the line over them.
        let unread = failed.filter(|_| !boxes.is_empty()).map(|failed| {
            unread_line(
                p,
                "cloud-boxes-list-unread",
                &failed,
                self.cloud.loading.contains("list"),
                |page: &mut Self, _window, cx| page.refresh_boxes(cx),
                cx,
            )
        });
        if boxes.is_empty() {
            let words = if read {
                NONE_YET
            } else {
                "Server not reachable"
            };
            rows.push(settings_note_row(p, words));
        }
        let folds = boxes.len() > ALL_SHOW;
        let asleep = boxes.iter().filter(|row| !row.awake()).count();
        let open = self.cloud.asleep_open;
        let mut heading = false;
        for row in &boxes {
            if folds && !row.awake() {
                if !heading {
                    heading = true;
                    rows.push(settings_fold_row(
                        p,
                        FoldRow {
                            id: "cloud-boxes-asleep-fold".into(),
                            label: ghostex_i18n::tr_args(
                                "Asleep ({count})",
                                &[("count", &asleep.to_string())],
                            )
                            .into(),
                            open,
                            frame: FoldFrame::ListRow,
                            trailing: None,
                            held_open: None,
                        },
                        move |page: &mut Self, _window, cx| {
                            page.cloud.asleep_open = !open;
                            cx.notify();
                        },
                        cx,
                    ));
                }
                if !open {
                    break;
                }
            }
            match row {
                AnyBox::Run(row) => rows.push(self.run_box_row(p, row, cx)),
                AnyBox::Chat(row) => {
                    rows.push(self.cloud_box_row(p, row, cx));
                    if self.cloud.confirm_delete.as_deref() == Some(row.box_id.as_str())
                        || self.cloud.needs_force.contains_key(&row.box_id)
                    {
                        rows.push(self.cloud_delete_confirmation(p, row, cx));
                    }
                }
            }
        }
        settings_section_unread(p, "Your boxes", description, unread, Some(refresh), rows)
            .map(IntoElement::into_any_element)
    }

    /// How many boxes are awake and how many asleep, once both kinds are known.
    pub(super) fn box_counts(&self) -> Option<(usize, usize)> {
        let (chats, runs) = (self.cloud.boxes.as_ref()?, self.cloud.run_boxes.as_ref()?);
        let awake = chats.iter().filter(|row| chat_box_awake(row)).count()
            + (runs.iter().filter(|row| super::run_boxes::awake(row))).count();
        Some((awake, chats.len() + runs.len() - awake))
    }

    /// The group while its boxes are still to come: as many rows as there were the last time.
    fn boxes_to_come(
        &self,
        p: &SettingsPalette,
        refresh: AnyElement,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let awake = self.rows_to_come(AWAKE_BOXES, 0, cx);
        let asleep = self.rows_to_come(ASLEEP_BOXES, 0, cx);
        let mut rows: Vec<AnyElement> = Vec::new();
        let folds = awake + asleep > ALL_SHOW && asleep > 0;
        let shown = if folds { awake } else { awake + asleep };
        for index in 0..shown {
            let row = self.likely_box_row(p, cx);
            rows.push(skeleton_row(p, index, row).into_any_element());
        }
        if folds {
            let fold = settings_fold_row(
                p,
                FoldRow {
                    id: "cloud-boxes-asleep-to-come".into(),
                    label: ghostex_i18n::tr("Asleep").into(),
                    open: false,
                    frame: FoldFrame::ListRow,
                    trailing: None,
                    held_open: None,
                },
                |_: &mut Self, _, _| {},
                cx,
            );
            let bar = h_flex()
                .absolute()
                .inset_0()
                .px(px(ROW_PADDING_X))
                .child(waiting_bar(p, 90.0, 18.9));
            let row = div().relative().w_full().child(unseen(fold)).child(bar);
            rows.push(row.into_any_element());
        }
        let some = !rows.is_empty();
        if !some {
            let none_yet = skeleton(p, static_note(p, NONE_YET, false));
            rows.push(card_inset(h_flex().w_full().child(none_yet)));
        }
        // The line under the heading, which says how many are awake, is there when there is a box.
        let line = some.then(|| SharedString::from("\u{a0}"));
        let bar = (some && !p.narrow).then(|| {
            div()
                .absolute()
                .left(px(2.0))
                .bottom_0()
                .child(waiting_bar(p, 220.0, 18.85))
        });
        let heading = settings_section_heading(p, "Your boxes", line, Some(refresh));
        v_flex()
            .w_full()
            .gap(px(12.0))
            .child(div().relative().w_full().child(heading).children(bar))
            .children(settings_section(p, "", None, None, rows))
            .into_any_element()
    }

    /// A row with its likely content, which gives its skeleton the right size.
    fn likely_box_row(&self, p: &SettingsPalette, cx: &mut Context<Self>) -> AnyElement {
        let id = "cloud-box-to-come";
        let mut button = |label: &'static str| {
            settings_button(
                p,
                SharedString::from(format!("{id}-{label}")),
                label,
                None,
                ButtonVariant::Outline,
                false,
                None,
                |_: &mut Self, _, _| {},
                cx,
            )
        };
        let mut line = Line::new(ListItemStatus::Neutral, ghostex_i18n::tr("Running"));
        line.facts.push("cake-shop".to_string());
        line.facts
            .push(CloudProviderId::Instabox.label().to_string());
        if !screenshot_mode_on() {
            line.facts.push(rate(0.034));
            line.strong = Some(ghostex_i18n::tr_args(
                "{cost} so far",
                &[("cost", &usd(1.0))],
            ));
        }
        Row {
            id,
            icon: RowIcon::Agent(None),
            title: plain_title("name"),
            info: Some(row_info(p, id, "name")),
            line,
            controls: vec![
                button("Open Chat"),
                button("Stop"),
                div().size(px(32.0)).into_any_element(),
            ],
        }
        .render(p)
    }

    fn cloud_box_row(
        &mut self,
        p: &SettingsPalette,
        row: &CloudBox,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let held = self.cloud.held("list");
        let waits = self.cloud.off("list", cx);
        let off = waits.or(self.cloud.busy.contains(&row.box_id));
        let hidden = screenshot_mode_on();
        let chat = main_chat(row);
        let title = (chat.map(|chat| chat.title.trim()))
            .filter(|title| !title.is_empty())
            .map_or_else(|| row.name.clone(), masked_string);
        let mut line = Line::new(dot(&row.state), state_words(row));
        if row.state != CloudBoxState::Idle
            && let Some(detail) = row.state_detail.as_ref().filter(|text| !text.is_empty())
        {
            line.facts.push(ghostex_i18n::tr_sent(detail));
        }
        if let Some(project) = self.box_project_name(row, cx) {
            line.facts.push(masked_string(project));
        }
        line.facts.push(row.provider.label().to_string());
        let awake = chat_box_awake(row);
        if let Some(usd_per_hour) = row.usd_per_hour.filter(|_| awake && !hidden) {
            line.facts.push(rate(usd_per_hour));
        }
        let chats = row.sessions.iter().filter(|chat| !chat.archived).count();
        if chats > 1 {
            line.facts.push(ghostex_i18n::tr_args(
                "{count} chats",
                &[("count", &chats.to_string())],
            ));
        }
        if row.has_unpushed_work == Some(true) {
            line.facts
                .push(ghostex_i18n::tr("Work not pushed yet").to_string());
        }
        line.strong = row.cost_total_usd.filter(|_| !hidden).map(|cost| {
            let about = if row.cost_estimated { "≈" } else { "" };
            ghostex_i18n::tr_args(
                "{cost} so far",
                &[("cost", &format!("{about}{}", usd(cost)))],
            )
        });
        if let Some(failed) = self.failed_line(&row.box_id) {
            line = failed;
        }
        let mut controls: Vec<AnyElement> = Vec::new();
        let box_id = row.box_id.clone();
        if let Some(chat) = chat {
            let session = SessionKey::remote(
                cloud_box_machine_id(&row.box_id),
                chat.project_id.clone(),
                chat.session_id.clone(),
            )
            .to_sidebar_session_id();
            controls.push(settings_button(
                p,
                SharedString::from(format!("cloud-box-open-{box_id}")),
                "Open Chat",
                None,
                ButtonVariant::Outline,
                waits,
                held.map(Into::into),
                move |page: &mut Self, _window, cx| {
                    post_store_message(
                        &page.store,
                        json!({ "type": "focusSession", "sessionId": session }),
                        cx,
                    );
                },
                cx,
            ));
        }
        if row.state.is_reachable() && row.provider_box_id.is_some() {
            let id = box_id.clone();
            controls.push(settings_button(
                p,
                SharedString::from(format!("cloud-box-stop-{box_id}")),
                "Stop",
                None,
                ButtonVariant::Outline,
                off,
                Some(held.unwrap_or("Working…").into()),
                move |page: &mut Self, _window, cx| {
                    page.change_cloud_box(id.clone(), "stop", false, cx)
                },
                cx,
            ));
        }
        if row.state != CloudBoxState::Deleting {
            let id = box_id.clone();
            controls.push(settings_more_menu(
                self,
                p,
                MoreMenu {
                    page: "cloud-boxes",
                    key: &box_id,
                    tooltip: "More".into(),
                    size: 32.0,
                },
                vec![
                    MenuRow::action("Delete…", move |page: &mut Self, cx| {
                        page.cloud.confirm_delete = Some(id.clone());
                        page.cloud.needs_force.remove(&id);
                        cx.notify();
                    })
                    .destructive()
                    .off(off),
                ],
                cx,
            ));
        }
        let place = match &row.size {
            Some(size) => format!("{} · {size} · {}", row.name, row.provider.label()),
            None => format!("{} · {}", row.name, row.provider.label()),
        };
        let about =
            ghostex_i18n::tr("Stop keeps its work. A message in one of its chats wakes it.");
        let id = format!("cloud-box-{box_id}");
        Row {
            id: &id,
            icon: RowIcon::Agent(chat.and_then(|chat| chat.agent_id.as_deref())),
            title: plain_title(title),
            info: Some(row_info(p, &id, format!("{place}. {about}"))),
            line,
            controls,
        }
        .render(p)
    }

    fn cloud_delete_confirmation(
        &mut self,
        p: &SettingsPalette,
        row: &CloudBox,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let refused = self.cloud.needs_force.get(&row.box_id).cloned();
        let text = match &refused {
            Some(reason) => reason.clone(),
            None => ghostex_i18n::tr(
                "Delete this box? Its machine and disk go; work you pushed stays on its branch.",
            )
            .to_string(),
        };
        let cancel_id = row.box_id.clone();
        let cancel = settings_button(
            p,
            SharedString::from(format!("cloud-box-delete-cancel-{}", row.box_id)),
            "Cancel",
            None,
            ButtonVariant::Ghost,
            false,
            None,
            move |page: &mut Self, _window, cx| {
                page.cloud.confirm_delete = None;
                page.cloud.needs_force.remove(&cancel_id);
                cx.notify();
            },
            cx,
        );
        let id = row.box_id.clone();
        let force = refused.is_some();
        let confirm = settings_button(
            p,
            SharedString::from(format!("cloud-box-delete-confirm-{}", row.box_id)),
            if force { "Delete Anyway" } else { "Delete" },
            Some(ICON_TRASH),
            ButtonVariant::Destructive,
            self.cloud.busy.contains(&row.box_id),
            Some("Deleting…".into()),
            move |page: &mut Self, _window, cx| {
                page.change_cloud_box(id.clone(), "delete", force, cx)
            },
            cx,
        );
        h_flex()
            .w_full()
            .px(px(20.0))
            .py(px(12.0))
            .items_center()
            .justify_between()
            .gap(px(12.0))
            .child(
                div()
                    .min_w_0()
                    .whitespace_normal()
                    .text_size(px(13.0))
                    .text_color(gpui::Hsla::from(if force {
                        p.destructive
                    } else {
                        p.muted
                    }))
                    .child(crate::app::window::native_modal_kit::tr_text(text)),
            )
            .child(
                h_flex()
                    .flex_shrink_0()
                    .items_center()
                    .gap(px(8.0))
                    .child(cancel)
                    .child(confirm),
            )
            .into_any_element()
    }
}
