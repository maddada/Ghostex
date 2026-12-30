//! The rail's GBots space: a "GBots" header with New GBot, the pinned bots, the other bots, then
//! each department (gbots_departments.rs), as friendly rows: the bot's face, its name, the last
//! thing it said, the time and its unread count. A row opens the bot's main chat; its other chats
//! fold under it from the small count on its right.
//!
//! CDXC:GBots 2026-12-10 DECISION in packages/gx-core/src/sidebar_view/gbots.rs (the space, its
//! order) and server/src/gbots/look.rs (faces, main chat). User (Q1211 note): "show next run in
//! tooltip and other details like that", so the row stays two lines and its tooltip carries the
//! role, the next routine run, where it runs and whether it is paused.
//! SEE-ALSO: apps/mobile/app/src/components/sessions/GbotsRows.tsx (the phone's same rows).

use std::sync::Arc;

use gpui::prelude::FluentBuilder;
use gpui::{
    AnyElement, FontWeight, InteractiveElement, IntoElement, MouseButton, ParentElement,
    StatefulInteractiveElement, Styled, div, img, px, svg,
};
use gpui_component::{ElementExt as _, h_flex, v_flex};
use serde_json::{Value, json};

use super::appearance::SidebarAppearance;
pub(crate) use super::gbots_main_card::forget_main_computer;
use super::gbots_rows::{GbotLook, gbots_command};
use super::model::{NativeSidebarGroup, NativeSidebarSession, NativeSidebarSnapshot};
use crate::GhostexGpuiApp;
use crate::app::{consts::*, helpers::*};

/// A row's face, in points.
const FACE: f32 = 36.0;
/// The ink of a ghost's eyes, on every colour.
const FACE_INK: u32 = 0x161616;

/// The space header's menu: New GBot, and the team file.
pub(crate) fn space_menu() -> Value {
    json!([
        { "label": "New GBot…", "icon": "plus", "command": gbots_command("newGbot", json!({})) },
        { "separator": true },
        { "label": "Import Team…", "icon": "download", "command": gbots_command("importTeam", json!({})) },
        { "label": "Export Team…", "icon": "upload", "command": gbots_command("exportTeam", json!({})) },
    ])
}

/// A bot's face at `size` points: its ghost in its colour with its expression (asleep while it is
/// paused), its emoji on a soft circle of its colour, or its picture.
pub(crate) fn gbot_face(look: &GbotLook, size: f32) -> AnyElement {
    if look.face == "picture" {
        if let Some(image) = look
            .picture
            .as_deref()
            .and_then(super::images::sidebar_image)
        {
            return div()
                .size(px(size))
                .flex_shrink_0()
                .rounded_full()
                .overflow_hidden()
                .when(look.paused, |face| face.opacity(0.55))
                .child(img(image).size(px(size)))
                .into_any_element();
        }
    }
    if let Some(emoji) = look.face.strip_prefix("emoji:") {
        return div()
            .size(px(size))
            .flex_shrink_0()
            .rounded_full()
            .bg(look.color.opacity(0.22))
            .flex()
            .items_center()
            .justify_center()
            .text_size(px(size * 0.55))
            .line_height(px(size))
            .when(look.paused, |face| face.opacity(0.55))
            .child(emoji.to_string())
            .into_any_element();
    }
    let expression = if look.paused {
        "sleepy"
    } else {
        look.face
            .strip_prefix("ghost:")
            .filter(|expression| !expression.is_empty())
            .unwrap_or("eyes")
    };
    div()
        .relative()
        .size(px(size))
        .flex_shrink_0()
        .when(look.paused, |face| face.opacity(0.55))
        .child(
            svg()
                .absolute()
                .top_0()
                .left_0()
                .size(px(size))
                .path("gbots/ghost.svg")
                .text_color(look.color),
        )
        .child(
            svg()
                .absolute()
                .top_0()
                .left_0()
                .size(px(size))
                .path(format!("gbots/face-{expression}.svg"))
                .text_color(gpui::rgb(FACE_INK)),
        )
        .into_any_element()
}

/// The bot's main chat: the one gxserver marks main, else (an older computer) its first row.
pub(crate) fn main_session(group: &NativeSidebarGroup) -> Option<&Arc<NativeSidebarSession>> {
    group
        .sessions
        .iter()
        .find(|session| session.details.get("gbotsMain") == Some(&Value::Bool(true)))
        .or_else(|| group.sessions.first())
}

/// What the row shows under the name: the main chat's last reply, else the newest of any chat's,
/// with when (epoch ms).
fn last_message(group: &NativeSidebarGroup) -> Option<(String, Option<i64>)> {
    let of = |session: &NativeSidebarSession| {
        let text = session
            .details
            .get("gbotsLastMessage")?
            .as_str()?
            .to_string();
        let at = session
            .details
            .get("gbotsLastMessageAt")
            .and_then(Value::as_i64)
            .or_else(|| {
                session
                    .details
                    .get("lastInteractionMs")
                    .and_then(Value::as_i64)
            });
        Some((text, at))
    };
    if let Some(found) = main_session(group).and_then(|main| of(main)) {
        return Some(found);
    }
    group
        .sessions
        .iter()
        .filter_map(|session| of(session))
        .max_by_key(|(_, at)| at.unwrap_or_default())
}

/// When a message was, as a row's time: the clock today, the weekday this week, else the date.
fn time_label(at: i64) -> String {
    use chrono::TimeZone as _;
    let Some(when) = chrono::Local.timestamp_millis_opt(at).single() else {
        return String::new();
    };
    let now = chrono::Local::now();
    let days = (now.date_naive() - when.date_naive()).num_days();
    if days <= 0 {
        when.format("%-H:%M").to_string()
    } else if days < 7 {
        when.format("%a").to_string()
    } else {
        when.format("%b %-d").to_string()
    }
}

/// When a routine runs next, in words ("in 3 h", "tomorrow"), from its ISO time.
fn next_run_words(at: &str) -> Option<String> {
    let when = chrono::DateTime::parse_from_rfc3339(at).ok()?;
    let minutes = (when.timestamp() - chrono::Utc::now().timestamp()) / 60;
    if minutes < 0 {
        return None;
    }
    Some(match minutes {
        0 => "now".to_string(),
        1..=59 => format!("in {minutes} min"),
        60..=1439 => format!("in {} h", minutes / 60),
        1440..=2879 => "tomorrow".to_string(),
        _ => format!("in {} days", minutes / 1440),
    })
}

/// The tooltip of a bot's heading among the projects, which has no second line: what it said last
/// first, then the row's.
pub(super) fn header_tooltip(look: &GbotLook, group: &NativeSidebarGroup) -> String {
    let more = row_tooltip(look);
    let Some((said, at)) = last_message(group) else {
        return more;
    };
    let said = crate::app::screenshot_mode::masked_string(&said);
    let when = at.map(|at| format!(" ({})", time_label(at)));
    format!("{said}{}\n{more}", when.unwrap_or_default())
}

/// The row's tooltip: name and role, then what else there is to know.
pub(crate) fn row_tooltip(look: &GbotLook) -> String {
    let mut lines = vec![if look.title.is_empty() {
        look.name.clone()
    } else {
        format!("{} · {}", look.name, look.title)
    }];
    if let Some((name, at, schedule)) = &look.next_run {
        let when = next_run_words(at).unwrap_or_default();
        let what = if name.is_empty() {
            "Next run"
        } else {
            name.as_str()
        };
        let mut line = format!("{what}: {when}")
            .trim_end_matches([':', ' '])
            .to_string();
        if !schedule.is_empty() {
            line.push_str(&format!(" ({schedule})"));
        }
        lines.push(line);
    }
    if look.paused {
        lines.push("Paused".to_string());
    }
    if look.is_lead {
        lines.push("Leads its department".to_string());
    }
    if let Some((_, name)) = &look.computer {
        lines.push(format!("Runs on {name}"));
    }
    if look.computer_use {
        lines.push("May use the screen and apps".to_string());
    }
    lines.join("\n")
}

/// How many chats fold under a GBot's row, a coordinator with its workers as one
/// (CDXC:Sidebar 2026-12-27 in gx-core sidebar_view/own_rows.rs). The main chat is the row itself,
/// so what sits right under it counts, as under a lane's Threads heading.
fn other_chat_count(group: &NativeSidebarGroup) -> usize {
    let main = main_session(group).map(|main| &main.session_id);
    let mut own_depth = 0.0;
    group
        .sessions
        .iter()
        .filter(|session| {
            let depth = super::threads::thread_depth(session);
            if depth == 0.0 {
                let is_main = Some(&session.session_id) == main;
                own_depth = if is_main { 1.0 } else { 0.0 };
                return !is_main;
            }
            depth == own_depth
        })
        .count()
}

impl GhostexGpuiApp {
    /// The whole GBots space, drawn in place of the projects while the rail's GBots button is on.
    pub(crate) fn render_native_gbots_space(
        &self,
        snapshot: &NativeSidebarSnapshot,
        appearance: &SidebarAppearance,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        let scale = appearance.scale;
        let section = snapshot.gbots.first();
        // The main computer every GBot lives on: the header's pill and the card under it
        // (gbots_main_card.rs).
        let main = self.native_gbots_main_status(cx);
        let mut column = v_flex()
            .w_full()
            .pl(px(10.0 * scale))
            .pr(px(6.0 * scale))
            .child(self.render_native_gbots_space_header(main.as_ref(), appearance, cx))
            .children(self.render_native_gbots_main_card(main.as_ref(), appearance, cx));
        let Some(section) = section else {
            return column
                .child(self.render_native_gbots_space_empty(appearance, cx))
                .into_any_element();
        };
        let labelled = !section.pinned_group_ids.is_empty();
        if labelled {
            column = column
                .child(space_label(
                    "Pinned",
                    section.pinned_group_ids.len(),
                    appearance,
                ))
                .children(self.render_native_gbot_blocks(
                    &section.pinned_group_ids,
                    snapshot,
                    appearance,
                    cx,
                ));
        }
        if !section.loose_group_ids.is_empty() {
            if labelled {
                column = column.child(space_label(
                    "All bots",
                    section.loose_group_ids.len(),
                    appearance,
                ));
            }
            column = column.children(self.render_native_gbot_blocks(
                &section.loose_group_ids,
                snapshot,
                appearance,
                cx,
            ));
        }
        column
            .children(section.departments.iter().map(|department| {
                self.render_native_gbots_department(department, snapshot, appearance, cx)
            }))
            .child(div().h(px(12.0 * scale)))
            .into_any_element()
    }

    /// "GBots" with its New GBot button; right-click for the team file.
    fn render_native_gbots_space_header(
        &self,
        main: Option<&Value>,
        appearance: &SidebarAppearance,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        let scale = appearance.scale;
        let owner = super::menus::MenuOwner::default();
        let menu_owner = owner.clone();
        h_flex()
            .id("native-sidebar-gbots-space-header")
            .on_prepaint(super::menus::record_menu_owner(&owner))
            .h(px(36.0 * scale))
            .mb(px(4.0 * scale))
            .pl(px(2.0 * scale))
            .gap(px(8.0 * scale))
            .items_center()
            // The way back: the Spaces' tiles are not here.
            .child(
                div()
                    .id("native-sidebar-gbots-space-back")
                    .role(gpui::Role::Button)
                    .aria_label(ghostex_i18n::tr("Back to projects"))
                    .size(px(26.0 * scale))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(super::appearance::SIDEBAR_ROW_RADIUS * scale))
                    .hover(|button| button.bg(chrome_ink().opacity(0.08)))
                    .child(titlebar_svg_icon(
                        "titlebar/arrow-left.svg",
                        15.0 * scale,
                        appearance.muted,
                    ))
                    .tooltip(|window, cx| {
                        let says = ghostex_i18n::tr("Back to projects").to_string();
                        super::tooltips::sidebar_style_tooltip(says, window, cx)
                    })
                    .on_click(cx.listener(|app, _, _, cx| {
                        cx.stop_propagation();
                        app.show_native_sidebar_gbots(false, cx);
                    })),
            )
            .child(
                div()
                    .flex_1()
                    .text_size(px(15.0 * scale))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(appearance.foreground)
                    .child(ghostex_i18n::tr("All GBots")),
            )
            .children(self.render_native_gbots_main_pill(main, appearance, cx))
            .child(
                div()
                    .id("native-sidebar-gbots-space-new")
                    .role(gpui::Role::Button)
                    .aria_label("New GBot")
                    .size(px(26.0 * scale))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_full()
                    .bg(chrome_ink().opacity(0.08))
                    .hover(|button| button.bg(chrome_ink().opacity(0.14)))
                    .child(titlebar_svg_icon(
                        "titlebar/plus.svg",
                        14.0 * scale,
                        appearance.foreground,
                    ))
                    .tooltip(|window, cx| {
                        super::tooltips::sidebar_style_tooltip("New GBot".to_string(), window, cx)
                    })
                    .on_click(cx.listener(|app, _, window, cx| {
                        cx.stop_propagation();
                        app.run_native_sidebar_gbots_command(
                            &gbots_command("newGbot", json!({})),
                            window,
                            cx,
                        );
                    })),
            )
            .on_mouse_down(MouseButton::Right, move |event, window, cx| {
                cx.stop_propagation();
                Self::show_native_sidebar_context_menu(
                    &space_menu(),
                    menu_owner.get(),
                    event.position,
                    scale,
                    window,
                    cx,
                );
            })
            .into_any_element()
    }

    /// No GBot yet: a ghost, one line and New GBot.
    fn render_native_gbots_space_empty(
        &self,
        appearance: &SidebarAppearance,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        let scale = appearance.scale;
        v_flex()
            .mt(px(24.0 * scale))
            .items_center()
            .gap(px(10.0 * scale))
            .child(
                svg()
                    .size(px(44.0 * scale))
                    .path("gbots/ghost.svg")
                    .text_color(appearance.muted.opacity(0.6)),
            )
            .child(
                div()
                    .text_size(px(super::appearance::SIDEBAR_NOTE_TEXT_SIZE * scale))
                    .text_color(appearance.muted)
                    .child(ghostex_i18n::tr("Your bots live here.")),
            )
            .child(
                div()
                    .id("native-sidebar-gbots-space-empty-new")
                    .role(gpui::Role::Button)
                    .px(px(12.0 * scale))
                    .py(px(6.0 * scale))
                    .rounded(px(8.0 * scale))
                    .bg(chrome_ink().opacity(0.08))
                    .hover(|button| button.bg(chrome_ink().opacity(0.14)))
                    .text_size(px(13.0 * scale))
                    .text_color(appearance.foreground)
                    .child(ghostex_i18n::tr("New GBot"))
                    .on_click(cx.listener(|app, _, window, cx| {
                        app.run_native_sidebar_gbots_command(
                            &gbots_command("newGbot", json!({})),
                            window,
                            cx,
                        );
                    })),
            )
            .into_any_element()
    }

    /// One bot's friendly row: face, name, last message, time and unread; a click opens its main
    /// chat, the count on its right folds its other chats.
    pub(super) fn render_native_gbot_friendly_row(
        &self,
        group: &NativeSidebarGroup,
        appearance: &SidebarAppearance,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        let scale = appearance.scale;
        let Some(look) = group.gbot() else {
            return div().into_any_element();
        };
        let machine_id = group.machine_id();
        let menu = super::gbots_rows::gbot_menu(&look, &machine_id);
        let main = main_session(group).cloned();
        let selected = main.as_ref().is_some_and(|main| main.is_focused);
        let others = other_chat_count(group);
        let count = |key: &str| group.summary[key].as_u64().unwrap_or_default();
        let unread = count("attentionCount");
        let waiting = count("questionCount") + count("approvalCount") > 0;
        let working = count("workingCount") > 0;
        let (preview, at) = match last_message(group) {
            Some((text, at)) => (text, at),
            None => (look.quiet_line(), None),
        };
        let time = at.map(time_label).unwrap_or_default();
        let unread_line = (unread > 0)
            .then(|| ghostex_gx_protocol::plural(unread as usize, "unread chat", "unread chats"));
        let mut tooltip = row_tooltip(&look);
        if let Some(line) = &unread_line {
            tooltip.push_str(&format!("\n{line}"));
        }
        let stop_key = format!("gbot:{}", group.group_id);
        let fold_id = group.group_id.clone();
        let bot_id = look.bot_id.clone();
        let main_id = main.as_ref().map(|main| main.session_id.clone());
        let owner = super::menus::MenuOwner::default();
        let menu_owner = owner.clone();
        let text_area = v_flex()
            .flex_1()
            .min_w_0()
            .child(
                h_flex()
                    .gap(px(5.0 * scale))
                    .items_center()
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_size(px(14.0 * scale))
                            .text_color(appearance.foreground)
                            .child(crate::app::screenshot_mode::masked_string(
                                look.name.clone(),
                            )),
                    )
                    .when(look.is_lead, |row| {
                        row.child(
                            svg()
                                .flex_shrink_0()
                                .size(px(12.0 * scale))
                                .path("titlebar/crown-filled.svg")
                                .text_color(appearance.muted),
                        )
                    }),
            )
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_size(px(12.5 * scale))
                    .text_color(appearance.muted)
                    .child(crate::app::screenshot_mode::masked_string(preview)),
            );
        let meta = v_flex()
            .flex_shrink_0()
            .items_end()
            .gap(px(4.0 * scale))
            .text_size(px(11.0 * scale))
            .text_color(appearance.muted)
            .child(div().child(time))
            .child(
                h_flex()
                    .gap(px(4.0 * scale))
                    .items_center()
                    .when(working, |row| {
                        row.child(
                            div()
                                .size(px(7.0 * scale))
                                .rounded_full()
                                .bg(gpui::rgb(super::status::WORKING_COLOR)),
                        )
                    })
                    .when(waiting, |row| {
                        row.child(
                            div()
                                .size(px(7.0 * scale))
                                .rounded_full()
                                .bg(gpui::rgb(super::status::QUESTION_COLOR)),
                        )
                    })
                    .when(unread > 0, |row| {
                        row.child(
                            // The blue dot of every other row (CDXC:Sessions 2026-12-28 in
                            // decorations.rs); the tooltip has the count.
                            div()
                                .size(px(7.0 * scale))
                                .rounded_full()
                                .bg(gpui::rgb(super::status::ATTENTION_COLOR)),
                        )
                    })
                    // Its other chats: a small count that folds them under the row.
                    .when(others > 0, |row| {
                        let fold = fold_id.clone();
                        row.child(
                            h_flex()
                                .id(format!("native-sidebar-gbot-chats-{}", group.group_id))
                                .role(gpui::Role::Button)
                                .aria_label(format!("{others} more chats"))
                                .aria_expanded(!group.collapsed)
                                .gap(px(2.0 * scale))
                                .px(px(4.0 * scale))
                                .rounded(px(5.0 * scale))
                                .hover(|pill| pill.bg(chrome_ink().opacity(0.1)))
                                .child(others.to_string())
                                .child(titlebar_svg_icon(
                                    if group.collapsed {
                                        COMMAND_ICON_CHEVRON_RIGHT
                                    } else {
                                        COMMAND_ICON_CHEVRON_DOWN
                                    },
                                    10.0 * scale,
                                    appearance.muted,
                                ))
                                .tooltip(move |window, cx| {
                                    super::tooltips::sidebar_style_tooltip(
                                        format!(
                                            "{others} more {}",
                                            if others == 1 { "chat" } else { "chats" }
                                        ),
                                        window,
                                        cx,
                                    )
                                })
                                .on_click(cx.listener(move |app, _, _, cx| {
                                    cx.stop_propagation();
                                    app.dispatch_native_sidebar_ui(
                                        json!({"type": "toggleGroup", "groupId": fold}),
                                        cx,
                                    );
                                })),
                        )
                    }),
            );
        h_flex()
            .id(format!("native-sidebar-gbot-{}", group.group_id))
            .on_prepaint(super::menus::record_menu_owner(&owner))
            .role(gpui::Role::Button)
            .aria_label(look.name.clone())
            .when_some(unread_line, |row, line| row.aria_description(line))
            .w_full()
            .min_h(px(52.0 * scale))
            .px(px(8.0 * scale))
            .py(px(7.0 * scale))
            .gap(px(11.0 * scale))
            .items_center()
            .rounded(px(12.0 * scale))
            .when(selected, |row| row.bg(appearance.selected))
            .when(!selected, |row| row.hover(|row| row.bg(appearance.hover)))
            .child(gbot_face(&look, FACE * scale))
            .child(text_area)
            .child(meta)
            .tooltip(move |window, cx| {
                super::tooltips::sidebar_style_tooltip(tooltip.clone(), window, cx)
            })
            .on_click(cx.listener(move |app, _, window, cx| {
                cx.stop_propagation();
                app.close_sidebar_extension_view(window, cx);
                match &main_id {
                    Some(session_id) => app.focus_native_sidebar_gbot_chat(session_id, cx),
                    None => app.open_native_sidebar_gbot_main(&machine_id, bot_id.clone(), cx),
                }
            }))
            .on_mouse_down(MouseButton::Right, move |event, window, cx| {
                cx.stop_propagation();
                Self::show_native_sidebar_context_menu(
                    &menu,
                    menu_owner.get(),
                    event.position,
                    scale,
                    window,
                    cx,
                );
            })
            .map(|row| {
                self.sidebar_focus_stop(
                    row,
                    stop_key,
                    super::focus_order::SidebarStopPlace::List,
                    appearance,
                    cx,
                )
            })
            .into_any_element()
    }

    /// Focuses a GBot chat's row and opens it, like a click on the row.
    pub(crate) fn focus_native_sidebar_gbot_chat(
        &mut self,
        session_id: &str,
        cx: &mut gpui::Context<Self>,
    ) {
        self.note_row_click(session_id, false);
        self.dispatch_native_sidebar_ui(
            json!({ "type": "selectSession", "sessionId": session_id, "mode": "focus" }),
            cx,
        );
        #[cfg(not(ghostex_web))]
        {
            let _ = self.react_to_native_sidebar_session_click(session_id, cx);
        }
    }
}

/// A small label over part of the list ("Pinned", "All bots") with its count.
fn space_label(label: &'static str, count: usize, appearance: &SidebarAppearance) -> AnyElement {
    let scale = appearance.scale;
    h_flex()
        .h(px(26.0 * scale))
        .mt(px(4.0 * scale))
        .px(px(8.0 * scale))
        .text_size(px(12.0 * scale))
        .text_color(appearance.muted)
        .child(div().flex_1().child(ghostex_i18n::tr(label)))
        .child(count.to_string())
        .into_any_element()
}
