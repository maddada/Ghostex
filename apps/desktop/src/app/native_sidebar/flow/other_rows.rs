//! The rows that are neither a lane nor a chat: a lane's Threads, Pinned and Chats, Ungrouped, Recent,
//! More chats, "12 older chats" and what an empty list says.

use gpui::prelude::FluentBuilder;
use gpui::{
    AnyElement, FontWeight, InteractiveElement, IntoElement, ParentElement,
    StatefulInteractiveElement, Styled, div, px,
};
use gpui_component::h_flex;

use ghostex_gx_core::flow_lanes::{FlowFold, FlowHeadingRow, FlowOlderRow};
use ghostex_i18n::{tr, tr_args};

use super::lane_row::flow_row_button;
use super::state::heading_row_id;
use crate::GhostexGpuiApp;
use crate::app::consts::{COMMAND_ICON_CHEVRON_DOWN, COMMAND_ICON_CHEVRON_RIGHT};
use crate::app::helpers::*;
use crate::app::native_sidebar::appearance::{
    SIDEBAR_NOTE_TEXT_SIZE, SIDEBAR_ROW_RADIUS, SidebarAppearance,
};
use crate::app::native_sidebar::focus_order::{SidebarStopPlace, session_stop_key};
use crate::app::native_sidebar::sections::SECTION_HEADING_HEIGHT;
use crate::app::native_sidebar::session_list::{SESSION_HEIGHT, SESSION_INSET_X};
use crate::app::native_sidebar::sessions::section_count_label;
use crate::app::native_sidebar::{decorations, status, threads};

/// What the line says that folds older chats away, with the ones the user put away.
fn older_label(older: &FlowOlderRow) -> String {
    if matches!(older.fold, FlowFold::ThreadsOlder(_)) && older.parked + older.snoozed == 0 {
        // Classic's own words for them.
        return threads::older_threads_label(older.shown, older.older as u64, older.finished);
    }
    if older.shown {
        return tr(match (older.older, older.parked, older.snoozed) {
            (0, _, 0) => "Hide parked chats",
            (0, 0, _) => "Hide snoozed chats",
            _ => "Hide older chats",
        })
        .to_string();
    }
    let count = |text: &'static str, count: usize| {
        (count > 0).then(|| tr_args(text, &[("count", &count.to_string())]))
    };
    // All three only fit the sidebar's usual width without the word they share.
    let older_ones = match older.older {
        many if older.parked > 0 && older.snoozed > 0 => count("{count} older", many),
        1 => Some(tr("1 older chat").to_string()),
        many => count("{count} older chats", many),
    };
    let parts = [
        older_ones,
        count("{count} parked", older.parked),
        count("{count} snoozed", older.snoozed),
    ];
    parts.into_iter().flatten().collect::<Vec<_>>().join(", ")
}

impl GhostexGpuiApp {
    pub(super) fn render_flow_heading_row(
        &self,
        heading: &FlowHeadingRow,
        appearance: &SidebarAppearance,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        let scale = appearance.scale;
        let row_id = heading_row_id(&heading.fold);
        let hovered = self.native_sidebar.hovered_session.as_deref() == Some(row_id.as_str())
            && !cx.has_active_drag();
        let top = heading.fold == FlowFold::Ungrouped;
        // Threads counts the current ones, as Classic does, and older ones can be all it has.
        let empty = top && heading.count == 0;
        let (label, height, ink) = match heading.fold {
            FlowFold::Ungrouped => ("Ungrouped", SESSION_HEIGHT, 1.0),
            FlowFold::Threads(_) => ("Threads", SECTION_HEADING_HEIGHT, 0.34),
            FlowFold::LanePinned(_) => ("Pinned", SECTION_HEADING_HEIGHT, 0.34),
            FlowFold::LaneChats(_) => ("Chats", SECTION_HEADING_HEIGHT, 0.34),
            FlowFold::Recent => ("Recent", SECTION_HEADING_HEIGHT, 0.34),
            _ => ("More chats", SECTION_HEADING_HEIGHT, 0.34),
        };
        let label = tr(label);
        let chevron = || {
            titlebar_svg_icon(
                match heading.open {
                    true => COMMAND_ICON_CHEVRON_DOWN,
                    false => COMMAND_ICON_CHEVRON_RIGHT,
                },
                14.0 * scale,
                appearance.muted,
            )
        };
        let (fold, open) = (heading.fold.clone(), heading.open);
        let ink_color = chrome_color(0xd8d8d8, 0x292929);
        let row = h_flex()
            .id(gpui::SharedString::from(row_id.clone()))
            .role(gpui::Role::Button)
            .aria_label(label)
            .aria_expanded(open)
            // As wide as a lane's, with its button where theirs are.
            .when(top, |row| row.relative().flex_1().min_w_0())
            .h(px(height * scale))
            .pl(px(5.0 * scale))
            .pr(px(6.0 * scale))
            .gap(px(6.0 * scale))
            .rounded(px(SIDEBAR_ROW_RADIUS * scale))
            .font_weight(FontWeight::LIGHT)
            .text_color(ink_color.opacity(ink))
            .when(empty, |row| row.text_color(ink_color.opacity(0.34)))
            .when(!empty, |row| {
                row.hover(|row| {
                    row.bg(chrome_ink().opacity(0.06))
                        .text_color(ink_color.opacity(if top { 1.0 } else { 0.58 }))
                })
            })
            // Ungrouped has its arrow where the lanes have their crowns; the other headings stand
            // where the chats' icons do.
            .when(top, |row| {
                row.child(
                    div()
                        .size(px(15.0 * scale))
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .justify_center()
                        .children(match heading.holds_focus && !hovered {
                            _ if empty => None,
                            true => Some(threads::contains_active_marker(appearance)),
                            false => Some(chevron().into_any_element()),
                        }),
                )
            })
            .when(!top, |row| {
                row.pl(px((5.0 + threads::THREAD_INDENT) * scale))
            })
            .child(label)
            .when(top && heading.draft, |row| {
                row.child(decorations::composer_draft_dot(0.0, scale))
            })
            .when(!top && heading.draft, |row| {
                row.child(decorations::draft_dot(scale))
            })
            .when(!top, |row| {
                row.children(match (hovered, heading.holds_focus) {
                    (true, _) => Some(chevron().into_any_element()),
                    (false, true) => Some(threads::contains_active_marker(appearance)),
                    _ => None,
                })
            })
            .child(div().flex_1())
            .when_some(heading.crew, |row, badge| {
                row.child(threads::crew_badge(
                    u64::from(badge.count),
                    threads::crew_tint(badge.tone, appearance),
                    appearance,
                ))
            })
            .when(!open && heading.count > 0, |row| {
                match heading.status.any() && !hovered {
                    true => row.child(status::folded_status_indicator(
                        heading.status.working,
                        heading.status.attention,
                        heading.status.background_work,
                        heading.status.question,
                        heading.status.approval,
                        scale,
                        titlebar_background(),
                    )),
                    false if heading.crew.is_some() => row,
                    false => row.child(section_count_label(heading.count, scale)),
                }
            })
            .when(top && hovered, |row| {
                row.child(
                    flow_row_button("New chat here", "titlebar/plus.svg", &row_id, appearance)
                        .on_click(cx.listener(|app, _, _, cx| {
                            cx.stop_propagation();
                            app.gx_store_start_loose_flow_chat(cx);
                        })),
                )
            })
            .on_click(cx.listener(move |app, _, _, cx| {
                cx.stop_propagation();
                if !empty {
                    app.gx_store_set_flow_fold(fold.clone(), !open, cx);
                }
            }))
            .map(|row| {
                self.sidebar_focus_stop(
                    row,
                    session_stop_key(&row_id),
                    SidebarStopPlace::List,
                    appearance,
                    cx,
                )
            });
        h_flex()
            .w_full()
            .px(px(SESSION_INSET_X * scale))
            .child(row)
            .into_any_element()
    }

    /// A lane's, or a coordinator's, older ones.
    pub(super) fn render_flow_older_row(
        &self,
        older: &FlowOlderRow,
        appearance: &SidebarAppearance,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        let label = older_label(older);
        let (fold, shown) = (older.fold.clone(), older.shown);
        // A lane's own row lines up with its chats, a coordinator's with the threads under it.
        let level = f32::from(older.depth) + f32::from(u8::from(older.under.is_some()));
        let row = self.render_older_rows_row(
            older.fold.key(),
            label.clone(),
            div().min_w_0().truncate().child(label),
            level,
            u64::from(older.passing_lines),
            1.0,
            move |app, cx| app.gx_store_set_flow_fold(fold.clone(), !shown, cx),
            appearance,
            cx,
        );
        // In a block of its own it is as wide as the list, not as its words.
        div().child(row).into_any_element()
    }

    pub(super) fn render_flow_nothing_row(&self, appearance: &SidebarAppearance) -> AnyElement {
        let scale = appearance.scale;
        h_flex()
            .h(px(SESSION_HEIGHT * scale))
            .px(px((SESSION_INSET_X + 5.0) * scale))
            .text_size(px(SIDEBAR_NOTE_TEXT_SIZE * scale))
            .font_weight(FontWeight::NORMAL)
            .text_color(appearance.muted)
            .child(ghostex_i18n::tr("Nothing here yet"))
            .into_any_element()
    }
}
