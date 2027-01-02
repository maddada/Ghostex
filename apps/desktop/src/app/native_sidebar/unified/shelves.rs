//! The shelves: Drafts above the list, open; Working, Snoozed and Parked folded under it.

use gpui::prelude::FluentBuilder;
use gpui::{
    AnyElement, InteractiveElement, IntoElement, ParentElement, StatefulInteractiveElement, Styled,
    div, px,
};
use gpui_component::{h_flex, v_flex};
use serde_json::Value;

use ghostex_gx_core::unified_sidebar::{
    UnifiedShelf, unified_shelf_key, unified_shelf_label as shelf_label, unified_shelf_open,
};

use super::cards::{card_age, mark_active, now_ms, repo_tile, show_project_icons};
use super::model::{UnifiedCard, UnifiedShelfView};
use crate::GhostexGpuiApp;
use crate::app::helpers::chrome_color;
use crate::app::native_sidebar::appearance::SidebarAppearance;
use crate::app::native_sidebar::focus_order::SidebarStopPlace;
use crate::app::native_sidebar::sessions::name_with_id;

/// `in 12m`, `in 3h`, `in 2d`: when a snoozed session wakes; `Indefinitely` when only the user
/// wakes it (the shelf's own name says Snoozed).
fn wake_label(wake_at_ms: i64, now: i64) -> String {
    if ghostex_gx_protocol::snooze::is_indefinite(wake_at_ms) {
        return ghostex_i18n::tr("Indefinitely").to_string();
    }
    let minutes = ((wake_at_ms - now) / 60_000).max(1);
    match minutes {
        0..60 => format!("in {minutes}m"),
        60..1440 => format!("in {}h", minutes / 60),
        _ => format!("in {}d", minutes / 1440),
    }
}

impl GhostexGpuiApp {
    /// A shelf: its header, and its rows while open. Drafts and Working keep the full cards;
    /// Snoozed and Parked rows are one line. `project` is the repository whose group it sits in,
    /// which keeps its own open or folded state.
    pub(in crate::app::native_sidebar) fn render_native_unified_shelf(
        &self,
        shelf: &UnifiedShelfView,
        project: Option<&str>,
        hud: &Value,
        appearance: &SidebarAppearance,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        let scale = appearance.scale;
        let kind = shelf.shelf;
        // Drafts starts open and the rest folded, so the set holds whichever was toggled away
        // from that. A reveal opens it through the same key (gx-core `unified_sidebar/reveal.rs`).
        let key = unified_shelf_key(kind, project);
        let stop_key = key.clone();
        let open = unified_shelf_open(&self.gx_store.unified_sidebar.saved, kind, &key);
        v_flex()
            .w_full()
            .child(
                h_flex()
                    .id(format!("native-unified-shelf-{key}"))
                    .role(gpui::Role::Button)
                    .aria_label(format!("{}, {}", shelf_label(kind), shelf.cards.len()))
                    .aria_expanded(open)
                    .mx(px(3.0 * scale))
                    .h(px(30.0 * scale))
                    .px(px(6.0 * scale))
                    .gap(px(6.0 * scale))
                    .rounded(px(5.0 * scale))
                    .text_size(px(13.0 * scale))
                    .font_weight(gpui::FontWeight::NORMAL)
                    .text_color(appearance.muted)
                    .hover(|row| row.bg(appearance.hover))
                    .child(
                        gpui::svg()
                            .path(if open {
                                "titlebar/chevron-down.svg"
                            } else {
                                "titlebar/chevron-right.svg"
                            })
                            .size(px(13.0 * scale))
                            .text_color(appearance.muted),
                    )
                    .child(div().flex_1().child(shelf_label(kind)))
                    .child(
                        div()
                            .font_weight(gpui::FontWeight::LIGHT)
                            .child(shelf.cards.len().to_string()),
                    )
                    .on_click(cx.listener(move |app, _, _, cx| {
                        cx.stop_propagation();
                        app.note_native_sidebar_opening(false);
                        let host = &mut app.gx_store.unified_sidebar;
                        if !host.saved.toggled_shelves.remove(&key) {
                            host.saved.toggled_shelves.insert(key.clone());
                        }
                        host.persist();
                        cx.notify();
                    }))
                    .map(|header| {
                        self.sidebar_focus_stop(
                            header,
                            format!("unified-shelf:{stop_key}"),
                            SidebarStopPlace::List,
                            appearance,
                            cx,
                        )
                    }),
            )
            .when(open, |column| {
                let slim_shelf = (!matches!(
                    kind,
                    UnifiedShelf::Working | UnifiedShelf::Drafts | UnifiedShelf::Pinned
                ))
                .then_some(kind);
                column.child(self.render_native_unified_card_list(
                    &shelf.cards,
                    slim_shelf,
                    hud,
                    appearance,
                    cx,
                ))
            })
            .into_any_element()
    }

    /// One line: the greyed project tile, the title, and when it wakes or was last active.
    pub(super) fn render_native_unified_slim_row(
        &self,
        card: &UnifiedCard,
        shelf: UnifiedShelf,
        hud: &Value,
        appearance: &SidebarAppearance,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        let scale = appearance.scale;
        let now = now_ms();
        let wake = (shelf == UnifiedShelf::Snoozed)
            .then_some(card.row.timing.snoozed_until_ms)
            .flatten();
        let (focused, _) = self.gx_store_sidebar_row_focus(
            &card.session.session_id,
            false,
            card.session.is_focused,
            card.session.is_visible,
        );
        let focused = focused || card.crew.as_ref().is_some_and(|crew| crew.contains_active);
        let hovered =
            self.native_sidebar.hovered_session.as_deref() == Some(&card.session.session_id);
        let action = hovered
            .then(|| self.render_unified_shelf_row_action(card, shelf, appearance, cx))
            .flatten();
        let mut label = card.session.title().to_owned();
        let short_id = self.sidebar_short_id(
            &card.session.session_id,
            card.session.is_chief || action.is_some(),
            &mut label,
            appearance,
        );
        let trailing = match wake {
            Some(wake_at) => h_flex()
                .flex_shrink_0()
                .gap(px(4.0 * scale))
                .text_size(px(12.5 * scale))
                .text_color(chrome_color(0x95d7f6, 0x2f8fd0))
                .child(
                    gpui::svg()
                        .path("titlebar/alarm.svg")
                        .size(px(13.0 * scale))
                        .text_color(chrome_color(0x95d7f6, 0x2f8fd0)),
                )
                .child(wake_label(wake_at, now))
                .into_any_element()
                .into(),
            None => card_age(card, hud, now, scale, short_id.is_some()),
        };
        let row = h_flex()
            .id(format!("native-unified-slim-{}", card.session.session_id))
            .role(gpui::Role::TreeItem)
            .aria_label(label)
            .aria_selected(focused)
            .h(px(34.0 * scale))
            .px(px(8.0 * scale))
            .gap(px(8.0 * scale))
            .rounded(px(5.0 * scale))
            .relative()
            .when(!focused, |row| {
                row.hover(|row| row.bg(appearance.session_hover))
            })
            // A coordinator's hat first, or a Lead's fold chevron when it has linked workers.
            .when_some(
                {
                    let coordinator =
                        crate::app::native_sidebar::threads::is_coordinator(&card.session);
                    let lead_fold = (!coordinator)
                        .then(|| {
                            crate::app::native_sidebar::threads::coordinator_fold_state(
                                &card.session,
                            )
                        })
                        .flatten();
                    (coordinator || lead_fold.is_some()).then_some((coordinator, lead_fold))
                },
                |row, (_, lead_fold)| {
                    let base_icon = if let Some(collapsed) = lead_fold {
                        crate::app::native_sidebar::threads::coordinator_fold_chevron(
                            collapsed, appearance,
                        )
                    } else {
                        crate::app::native_sidebar::icons::session_icon(
                            &card.session,
                            hud,
                            appearance,
                            false,
                            hovered,
                        )
                    };
                    row.child(self.render_native_session_identity(
                        &card.session,
                        base_icon,
                        hovered,
                        appearance,
                        cx,
                    ))
                },
            )
            .child(repo_tile(card, appearance, show_project_icons(hud), true))
            .child({
                let title = div().flex_1().min_w_0().truncate().opacity(0.8);
                let text = crate::app::screenshot_mode::masked_string(card.session.title());
                title
                    .child(text)
                    .map(|name| name_with_id(name, short_id, px(8.0 * scale)))
            })
            .children(self.render_unified_crew_count(&card.session, appearance, cx))
            .children(super::threads::folded_slot(
                self,
                card,
                action.is_some(),
                appearance,
                cx,
            ))
            .children(action.or(trailing))
            .when(focused, |row| {
                mark_active(
                    row,
                    appearance.session_selected,
                    crate::app::native_sidebar::decorations::session_outline(appearance),
                )
            });
        // The first thread's tree line rises to the hat, centred in the 34px row.
        let hat = crate::app::native_sidebar::threads::TreeAnchor { icon_to_top: 17.0 };
        let threads = self.render_unified_thread_lines(card, hat, hud, appearance, cx);
        div()
            .w_full()
            .pb(px(1.0 * scale))
            .px(px(3.0 * scale))
            .child(self.unified_row_interactions(row, card, appearance, cx))
            .children(threads)
            .into_any_element()
    }
}
