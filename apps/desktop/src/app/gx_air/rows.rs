//! The sidebar's rows: Ghostex AI, a project or GBot with what it folds out to, a coordinator and a
//! session.

use chrono::{TimeZone as _, Timelike as _};
use ghostex_gx_air_core::{AirChat, AirDot, AirProject, SESSIONS_SHOWN};
use ghostex_gx_core::CHIEF_TITLE;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, FontWeight, InteractiveElement as _, IntoElement as _, MouseButton,
    ParentElement as _, StatefulInteractiveElement as _, Styled as _, div, px, rgb,
};
use gpui_component::{ElementExt as _, h_flex, v_flex};
use serde_json::json;

use super::faces::{coordinator_face, gx_ai_face, project_face};
use super::list::{OpenChat, machine_id_of};
use super::sidebar::{ROW_RADIUS, gx_air_row_fill, label};
use crate::GhostexGpuiApp;
use crate::app::consts::{COMMAND_ICON_CHEVRON_DOWN, COMMAND_ICON_CHEVRON_RIGHT};
use crate::app::helpers::{chrome_ink, titlebar_svg_icon, workspace_background_color};
use crate::app::native_sidebar::appearance::SidebarAppearance;
use crate::app::native_sidebar::focus_order::SidebarStopPlace;
use crate::app::native_sidebar::gbots_rows::{GbotLook, gbot_menu};
use crate::app::native_sidebar::gbots_space::{gbot_face, row_tooltip};
use crate::app::native_sidebar::menus::{MenuOwner, record_menu_owner};
use crate::app::native_sidebar::sessions::name_with_id;
use crate::app::native_sidebar::status::QUESTION_COLOR;
use crate::app::native_sidebar::tooltips::sidebar_style_tooltip;
use crate::app::screenshot_mode::masked_string;

const FACE: f32 = 34.0;
const SMALL_FACE: f32 = 21.0;
/// How far what a project folds out to is set in.
pub(super) const INNER: f32 = 34.0;
/// "New" and not looked at yet.
const NEW_COLOR: u32 = 0x6ea8ff;

/// When something was, as a row's time: the clock today, then Yesterday, the weekday, the date.
fn time_label(at: i64) -> String {
    let Some(when) = chrono::Local.timestamp_millis_opt(at).single() else {
        return String::new();
    };
    let days = (chrono::Local::now().date_naive() - when.date_naive()).num_days();
    match days {
        ..=0 => crate::app::gx_chat::platform::clock_format().clock(when.hour(), when.minute()),
        1 => ghostex_i18n::tr("Yesterday").to_string(),
        2..7 => when.format("%A").to_string(),
        _ => when.format("%b %-d").to_string(),
    }
}

/// CDXC:GxAir 2026-12-26 DECISION: The user agreed to the drawn sidebar: one dot in a row, pink when the project asks them something and blue when something in it is new. Work that is going on has no dot.
pub(super) fn dot(dot: Option<AirDot>, scale: f32) -> Option<gpui::Div> {
    let color = match dot? {
        AirDot::NeedsYou => QUESTION_COLOR,
        AirDot::New => NEW_COLOR,
        AirDot::Working => return None,
    };
    Some(
        div()
            .size(px(8.0 * scale))
            .flex_shrink_0()
            .rounded_full()
            .bg(rgb(color)),
    )
}

/// What a screen reader says of the dot, and of work going on.
pub(super) fn dot_words(dot: Option<AirDot>) -> &'static str {
    match dot {
        Some(AirDot::NeedsYou) => ", needs you",
        Some(AirDot::New) => ", new",
        Some(AirDot::Working) => ", working",
        None => "",
    }
}

/// A name over a quieter line.
fn two_lines(
    title: String,
    line: Option<String>,
    title_size: f32,
    line_size: f32,
    appearance: &SidebarAppearance,
) -> gpui::Div {
    let scale = appearance.scale;
    v_flex()
        .flex_1()
        .min_w_0()
        .gap(px(1.0 * scale))
        .child(
            div()
                .min_w_0()
                .truncate()
                .line_height(gpui::relative(1.3))
                .text_size(px(title_size * scale))
                .font_weight(FontWeight::MEDIUM)
                .text_color(appearance.foreground)
                .child(title),
        )
        .children(line.map(|line| {
            div()
                .min_w_0()
                .truncate()
                .line_height(gpui::relative(1.3))
                .text_size(px(line_size * scale))
                .text_color(appearance.muted)
                .child(line)
        }))
}

impl GhostexGpuiApp {
    /// The chat with Ghostex itself, by the name the normal sidebar gives it.
    pub(super) fn render_gx_air_ai_row(
        &self,
        open: &OpenChat,
        appearance: &SidebarAppearance,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let scale = appearance.scale;
        let ai = self.gx_air.sidebar.list.ai.as_ref();
        let id = ai.map(|chat| chat.row_id.as_str());
        let selected = id.is_some() && id == open.row_id.as_deref();
        let row_dot = ai.and_then(|chat| chat.dot);
        let line = ai
            .and_then(|chat| chat.last_message.clone())
            .unwrap_or_else(|| ghostex_i18n::tr("Ask anything about your projects").to_string());
        let row = h_flex()
            .id("gx-air-ai")
            .role(gpui::Role::Button)
            .aria_label(format!("{CHIEF_TITLE}{}", dot_words(row_dot)))
            .aria_selected(selected)
            .w_full()
            .h(px(56.0 * scale))
            .pl(px(12.0 * scale))
            .pr(px(6.0 * scale))
            .gap(px(14.0 * scale))
            .rounded(px(ROW_RADIUS * scale))
            .map(|row| gx_air_row_fill(row, selected, appearance))
            .child(gx_ai_face(
                appearance.foreground,
                workspace_background_color(),
                FACE * scale,
            ))
            .child(two_lines(
                CHIEF_TITLE.into(),
                Some(masked_string(line)),
                14.5,
                13.0,
                appearance,
            ))
            // The room of the other rows' fold button, so all dots stand in one line.
            .child(
                h_flex()
                    .flex_shrink_0()
                    .gap(px(4.0 * scale))
                    .children(dot(row_dot, scale))
                    .child(div().size(px(24.0 * scale))),
            )
            .on_click(cx.listener(|app, _, window, cx| {
                cx.stop_propagation();
                app.gx_air_keep_started_draft();
                app.run_native_sidebar_chief_command(
                    &json!({ "type": "chief", "op": "open", "machineId": ghostex_gx_core::LOCAL_MACHINE_ID }),
                    window,
                    cx,
                );
            }));
        self.sidebar_focus_stop(row, "gx-air-ai", SidebarStopPlace::List, appearance, cx)
            .into_any_element()
    }

    pub(super) fn render_gx_air_project(
        &self,
        project: &AirProject,
        open: &OpenChat,
        appearance: &SidebarAppearance,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let scale = appearance.scale;
        let folded_out = self.gx_air.sidebar.open.contains(&project.group_id);
        let main = project.opens().map(|chat| chat.row_id.as_str());
        // Folded in, the project stands for every chat in it.
        let row_dot = project.row_dot(folded_out);
        let shows = |row_id: &str| match folded_out {
            true => project
                .main
                .as_ref()
                .is_some_and(|main| main.row_id == row_id),
            false => project.holds(row_id),
        };
        let selected = open.starting.as_ref() == Some(&project.group_id)
            || open.row_id.as_deref().is_some_and(shows);
        let bot = project.bot.as_deref().map(GbotLook::of);
        let title = masked_string(project.title.clone());
        let line = match (&project.computer, project.out_of_reach) {
            (Some(computer), true) => Some(format!("{computer} is not connected")),
            _ => project.line().map(str::to_string).or_else(|| {
                let bot = bot.as_ref()?;
                Some(bot.quiet_line())
            }),
        };
        let mut tooltip = match &bot {
            Some(bot) => masked_string(row_tooltip(bot)),
            None => title.clone(),
        };
        if let Some(computer) = &project.computer {
            tooltip.push_str(&format!("\nOn {computer}"));
        }
        if let Some(line) = &line {
            tooltip.push_str(&format!("\n{line}"));
        }
        let stop = match main {
            Some(row_id) => format!("session:{row_id}"),
            None => format!("gx-air-project:{}", project.group_id),
        };
        let owner = MenuOwner::default();
        let menu_owner = owner.clone();
        let bot_menu = bot
            .as_ref()
            .map(|bot| gbot_menu(bot, &machine_id_of(&project.group_id)));
        let groups = &self.gx_store.unified_sidebar;
        let has_menu = bot.is_some() || groups.has_machine_group(&project.group_id);
        // A GBot has no coordinators to add, so without another chat it folds nothing out.
        let folds = bot.is_none() || !project.sessions.is_empty();
        let group_id = project.group_id.clone();
        let menu_group_id = project.group_id.clone();
        let fold_id = project.group_id.clone();
        let hover = chrome_ink().opacity(0.1);
        let row = h_flex()
            .id(format!("gx-air-project-{}", project.group_id))
            .on_prepaint(record_menu_owner(&owner))
            .role(gpui::Role::Button)
            .aria_label(format!("{title}{}", dot_words(row_dot)))
            .aria_selected(selected)
            .w_full()
            .flex_shrink_0()
            .h(px(56.0 * scale))
            .pl(px(12.0 * scale))
            .pr(px(6.0 * scale))
            .gap(px(14.0 * scale))
            .rounded(px(ROW_RADIUS * scale))
            .map(|row| gx_air_row_fill(row, selected, appearance))
            .when(project.out_of_reach, |row| row.opacity(0.55))
            .child(match &bot {
                Some(bot) => gbot_face(bot, FACE * scale),
                None => project_face(
                    project,
                    self.gx_air.big_face,
                    appearance.light,
                    FACE * scale,
                ),
            })
            .child(two_lines(
                title,
                line.map(masked_string),
                14.5,
                13.0,
                appearance,
            ))
            .child(
                h_flex()
                    .flex_shrink_0()
                    .gap(px(4.0 * scale))
                    .children(dot(row_dot, scale))
                    .child(div().size(px(24.0 * scale)).when(folds, |room| {
                        room.child(
                            div()
                                .id(format!("gx-air-fold-{}", project.group_id))
                                .role(gpui::Role::Button)
                                .aria_label(match project.bot {
                                    Some(_) => "More chats",
                                    None => "Coordinators and sessions",
                                })
                                .aria_expanded(folded_out)
                                .size(px(24.0 * scale))
                                .flex()
                                .items_center()
                                .justify_center()
                                .rounded(px(7.0 * scale))
                                .hover(move |button| button.bg(hover))
                                .child(titlebar_svg_icon(
                                    match folded_out {
                                        true => COMMAND_ICON_CHEVRON_DOWN,
                                        false => COMMAND_ICON_CHEVRON_RIGHT,
                                    },
                                    15.0 * scale,
                                    appearance.muted,
                                ))
                                .on_click(cx.listener(move |app, _, _, cx| {
                                    cx.stop_propagation();
                                    app.gx_air_fold_project(&fold_id, cx);
                                })),
                        )
                    })),
            )
            .tooltip(move |window, cx| sidebar_style_tooltip(tooltip.clone(), window, cx))
            .on_click(cx.listener(move |app, _, _, cx| {
                cx.stop_propagation();
                app.gx_air_open_project(&group_id, cx);
            }))
            .when(has_menu, |row| {
                row.on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |app, event: &gpui::MouseDownEvent, window, cx| {
                        cx.stop_propagation();
                        let menu = (bot_menu.clone())
                            .or_else(|| app.gx_store_machine_group_menu(&menu_group_id));
                        if let Some(menu) = menu {
                            Self::show_native_sidebar_context_menu(
                                &menu,
                                menu_owner.get(),
                                event.position,
                                scale,
                                window,
                                cx,
                            );
                        }
                    }),
                )
            });
        let row = self.sidebar_focus_stop(row, stop, SidebarStopPlace::List, appearance, cx);
        v_flex()
            .w_full()
            .flex_shrink_0()
            .child(row)
            .when(folded_out && folds, |block| {
                block.child(self.render_gx_air_inside(project, open, appearance, cx))
            })
            .into_any_element()
    }

    /// What a project folds out to.
    fn render_gx_air_inside(
        &self,
        project: &AirProject,
        open: &OpenChat,
        appearance: &SidebarAppearance,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let scale = appearance.scale;
        let heading = |text: &str| {
            label(ghostex_i18n::tr(text), appearance)
                .px(px(8.0 * scale))
                .pt(px(8.0 * scale))
                .pb(px(3.0 * scale))
        };
        let group_id = project.group_id.clone();
        let add = h_flex()
            .id(format!("gx-air-add-coordinator-{}", project.group_id))
            .role(gpui::Role::Button)
            .aria_label("Add a coordinator")
            .w_full()
            .h(px(36.0 * scale))
            .px(px(8.0 * scale))
            .gap(px(12.0 * scale))
            .rounded(px(9.0 * scale))
            .text_size(px(13.0 * scale))
            .text_color(appearance.muted)
            .map(|row| gx_air_row_fill(row, false, appearance))
            .child(
                div()
                    .size(px(SMALL_FACE * scale))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(titlebar_svg_icon(
                        "titlebar/plus.svg",
                        15.0 * scale,
                        appearance.muted,
                    )),
            )
            .child(ghostex_i18n::tr("Add a coordinator"))
            .on_click(cx.listener(move |app, _, _, cx| {
                cx.stop_propagation();
                app.start_new_coordinator_draft(Some(group_id.clone()), cx);
            }));
        let add = self.sidebar_focus_stop(
            add,
            format!("gx-air-add-coordinator:{}", project.group_id),
            SidebarStopPlace::List,
            appearance,
            cx,
        );
        let all = self.gx_air.sidebar.all_sessions.contains(&project.group_id);
        let shown = match all {
            true => project.sessions.len(),
            false => project.sessions.len().min(SESSIONS_SHOWN),
        };
        let more = project.sessions.len() - shown;
        let coordinators = project
            .coordinators
            .iter()
            .map(|chat| {
                let line = chat.last_message.clone();
                self.render_gx_air_chat(
                    chat,
                    Some(coordinator_face(project, &chat.row_id, SMALL_FACE * scale)),
                    line,
                    open,
                    appearance,
                    cx,
                )
            })
            .collect::<Vec<_>>();
        let sessions = project.sessions[..shown]
            .iter()
            .map(|chat| self.render_gx_air_chat(chat, None, None, open, appearance, cx))
            .collect::<Vec<_>>();
        let bot = project.bot.is_some();
        v_flex()
            .w_full()
            .pl(px(INNER * scale))
            .pb(px(10.0 * scale))
            .when(!bot, |column| {
                column
                    .child(heading("Coordinators"))
                    .children(coordinators)
                    .child(add)
            })
            .when(!bot && !project.sessions.is_empty(), |column| {
                column.child(heading("Sessions"))
            })
            .children(sessions)
            .when(more > 0, |column| {
                column.child(self.render_gx_air_show_more(&project.group_id, more, appearance, cx))
            })
            .into_any_element()
    }

    fn render_gx_air_show_more(
        &self,
        group_id: &str,
        more: usize,
        appearance: &SidebarAppearance,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let scale = appearance.scale;
        let id = group_id.to_string();
        let row = h_flex()
            .id(format!("gx-air-more-{group_id}"))
            .role(gpui::Role::Button)
            .aria_label(format!("Show {more} more"))
            .w_full()
            .h(px(30.0 * scale))
            .px(px(8.0 * scale))
            .rounded(px(9.0 * scale))
            .text_size(px(12.5 * scale))
            .font_weight(FontWeight::MEDIUM)
            .map(|row| gx_air_row_fill(row, false, appearance))
            .child(format!("Show {more} more"))
            .on_click(cx.listener(move |app, _, _, cx| {
                cx.stop_propagation();
                app.gx_air.sidebar.all_sessions.insert(id.clone());
                cx.notify();
            }));
        self.sidebar_focus_stop(
            row,
            format!("gx-air-more:{group_id}"),
            SidebarStopPlace::List,
            appearance,
            cx,
        )
        .into_any_element()
    }

    /// A coordinator (with its face and what it said last) or a session (with its time).
    pub(super) fn render_gx_air_chat(
        &self,
        chat: &AirChat,
        face: Option<AnyElement>,
        line: Option<String>,
        open: &OpenChat,
        appearance: &SidebarAppearance,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let scale = appearance.scale;
        let selected = open.row_id.as_deref() == Some(chat.row_id.as_str());
        let title = masked_string(chat.title.clone());
        let coordinator = face.is_some();
        let owner = MenuOwner::default();
        let menu_owner = owner.clone();
        let menu_id = chat.row_id.clone();
        let row_id = chat.row_id.clone();
        let tooltip = title.clone();
        let time = chat.last_at_ms.map(time_label).unwrap_or_default();
        let mut label = format!("{title}{}", dot_words(chat.dot));
        let short_id = self.sidebar_short_id(&chat.row_id, false, &mut label, appearance);
        let show_time = !coordinator && (short_id.is_none() || !time.is_empty());
        let row = h_flex()
            .id(format!("gx-air-chat-{}", chat.row_id))
            .on_prepaint(record_menu_owner(&owner))
            .role(gpui::Role::Button)
            .aria_label(label)
            .aria_selected(selected)
            .w_full()
            .h(px(match coordinator {
                true => 43.0 * scale,
                false => 31.0 * scale,
            }))
            .px(px(8.0 * scale))
            .gap(px(12.0 * scale))
            .rounded(px(9.0 * scale))
            .map(|row| gx_air_row_fill(row, selected, appearance))
            .map(|row| match face {
                Some(face) => row.child(face).child(
                    two_lines(title, line.map(masked_string), 13.5, 12.5, appearance)
                        .map(|name| name_with_id(name, short_id, px(12.0 * scale))),
                ),
                None => row
                    .text_size(px(13.0 * scale))
                    .text_color(match selected {
                        true => appearance.foreground,
                        false => appearance.muted,
                    })
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .child(title)
                            .map(|name| name_with_id(name, short_id, px(12.0 * scale))),
                    ),
            })
            .children(dot(chat.dot, scale))
            .when(show_time, |row| {
                row.child(
                    div()
                        .flex_shrink_0()
                        .text_size(px(12.0 * scale))
                        .text_color(appearance.muted)
                        .child(time),
                )
            })
            .tooltip(move |window, cx| sidebar_style_tooltip(tooltip.clone(), window, cx))
            .on_click(cx.listener(move |app, _, _, cx| {
                cx.stop_propagation();
                app.gx_air_open_chat(&row_id, cx);
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |app, event: &gpui::MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    let items = app.gx_store_session_menu_rows(&menu_id, None, cx);
                    Self::show_native_sidebar_context_menu(
                        &serde_json::Value::Array(items),
                        menu_owner.get(),
                        event.position,
                        scale,
                        window,
                        cx,
                    );
                }),
            );
        self.sidebar_focus_stop(
            row,
            format!("session:{}", chat.row_id),
            SidebarStopPlace::List,
            appearance,
            cx,
        )
        .into_any_element()
    }
}
