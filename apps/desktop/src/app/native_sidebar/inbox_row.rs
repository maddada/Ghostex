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
use gpui::{AnyElement, IntoElement, ParentElement, StatefulInteractiveElement, Styled, rgb};

use super::appearance::SidebarAppearance;
use crate::GhostexGpuiApp;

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
        let top_row = self.inbox_top_row(appearance, showing);
        let row = top_row
            .button("native-sidebar-inbox", "titlebar/inbox.svg", waits)
            .role(gpui::Role::Button)
            .aria_label(match count {
                0 => label.to_string(),
                1 => format!("{label}, 1 needs you"),
                count => format!("{label}, {count} need you"),
            })
            .aria_selected(showing)
            .child(top_row.label(label).text_ellipsis())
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
            top_row
                .end_button(
                    "native-sidebar-inbox-catch-up",
                    "titlebar/player-play.svg",
                    13.0,
                    false,
                )
                .role(gpui::Role::Button)
                .aria_label("Catch up through every project")
                .cursor_pointer()
                .tooltip(|window, cx| {
                    crate::app::screenshot_mode::tooltip("Catch up through every project")
                        .build(window, cx)
                })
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
        let line = top_row
            .line()
            .when(showing, |line| {
                line.bg(appearance.selected)
                    .child(super::decorations::selected_outline(appearance))
            })
            .child(row)
            .children(play);
        super::top_rows::top_row_in_sidebar(insets, line).into_any_element()
    }
}
