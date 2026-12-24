//! The Inbox row under New session, in the Project and the Unified sidebar alike: how many pings
//! wait across every project, and a click opens the page that lists them (app/native_inbox/).
//!
//! CDXC:Inbox 2026-12-23 DECISION:
//! User's picks on the options page: "Sidebar row" (a row under New session with the name, a
//! pink count and a play button that starts Catch up), and "Count only pings", so finished work never adds to the number. "Hide when
//! empty" was not picked: the row stays when nothing waits.
//! SEE-ALSO: packages/gx-core/src/inbox_list.rs (what counts), native_sidebar/render.rs and
//! selectors.rs (where the row goes), apps/mobile/app/src/screens/triage/TriageDock.tsx (the phone's card).

use gpui::prelude::FluentBuilder;
use gpui::{
    AnyElement, InteractiveElement, IntoElement, ParentElement, StatefulInteractiveElement, Styled,
    div, px, rgb,
};
use gpui_component::h_flex;

use super::appearance::SidebarAppearance;
use crate::GhostexGpuiApp;
use crate::app::helpers::*;

const LABEL: &str = "Inbox";

impl GhostexGpuiApp {
    pub(in crate::app::native_sidebar) fn render_native_sidebar_inbox_row(
        &self,
        appearance: &SidebarAppearance,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        let scale = appearance.scale;
        let showing = self.inbox_showing();
        let list = self.gx_store.inbox.list();
        let count = list.count();
        let waits = list.pings() + list.review() + list.finished() > 0;
        let insets = self.native_sidebar_side_insets(scale);
        let label = ghostex_i18n::tr(LABEL);
        let radius = px(super::navigation::SIDEBAR_TOP_ROW_BUTTON_RADIUS * scale);
        let row = h_flex()
            .id("native-sidebar-inbox")
            .role(gpui::Role::Button)
            .aria_label(match count {
                0 => label.to_string(),
                1 => format!("{label}, 1 needs you"),
                count => format!("{label}, {count} need you"),
            })
            .aria_selected(showing)
            .relative()
            .flex_1()
            .min_w_0()
            .h(px(super::navigation::SIDEBAR_TOP_ROW_BUTTON_HEIGHT * scale))
            .px(px(10.0 * scale))
            .gap(px(8.0 * scale))
            .rounded(radius)
            .text_size(px(13.0 * scale))
            .hover(|row| row.bg(appearance.session_hover))
            .child(titlebar_svg_icon(
                "titlebar/inbox.svg",
                15.0 * scale,
                appearance.chrome_icon,
            ))
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_color(titlebar_project_text_color())
                    .child(label),
            )
            .when(count > 0, |row| {
                row.child(crate::app::element::count_badge(
                    count.to_string(),
                    rgb(super::status::QUESTION_COLOR).into(),
                    scale,
                ))
            })
            .on_click(cx.listener(|app, _, window, cx| {
                cx.stop_propagation();
                app.toggle_inbox_page(window, cx);
            }));
        let play = waits.then(|| {
            let hover = appearance.session_hover;
            div()
                .id("native-sidebar-inbox-catch-up")
                .role(gpui::Role::Button)
                .aria_label("Catch up through every project")
                .flex_shrink_0()
                .size(px(super::navigation::SIDEBAR_TOP_ROW_BUTTON_HEIGHT * scale))
                .flex()
                .items_center()
                .justify_center()
                .rounded(radius)
                .cursor_pointer()
                .hover(move |button| button.bg(hover))
                .tooltip(|window, cx| {
                    crate::app::screenshot_mode::tooltip("Catch up through every project")
                        .build(window, cx)
                })
                .child(titlebar_svg_icon(
                    "titlebar/player-play.svg",
                    13.0 * scale,
                    appearance.chrome_icon,
                ))
                .on_click(cx.listener(|app, _, _, cx| {
                    cx.stop_propagation();
                    app.open_inbox_catch_up(cx);
                }))
        });
        let row = self.sidebar_focus_stop(
            row,
            "inbox",
            super::focus_order::SidebarStopPlace::Fixed,
            appearance,
            cx,
        );
        h_flex()
            .w_full()
            .flex_shrink_0()
            .pl(px(insets.left))
            .pr(px(insets.right))
            .child(
                h_flex()
                    .relative()
                    .w_full()
                    .rounded(radius)
                    .when(showing, |line| {
                        line.bg(appearance.selected)
                            .child(super::decorations::selected_outline(appearance))
                    })
                    .child(row)
                    .children(play),
            )
            .into_any_element()
    }
}
