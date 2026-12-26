//! What Gx Air has in the header's row over a chat: its name in the middle, and on the right only
//! what the user must not miss.

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, FontWeight, InteractiveElement as _, IntoElement as _, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, div, px,
};
use gpui_component::h_flex;

use super::details::OpenFace;
use crate::GhostexGpuiApp;
use crate::app::consts::{TITLEBAR_CONTROL_HEIGHT, WORKAREA_HEADER_EDGE_PADDING};
use crate::app::helpers::{
    chrome_ink, chrome_uses_light_appearance, titlebar_project_text_color, titlebar_tooltip,
    workspace_background_color,
};
use crate::app::screenshot_mode::masked_string;

const PILL_HEIGHT: f32 = 30.0;
const PILL_FACE: f32 = 18.0;

impl GhostexGpuiApp {
    pub(crate) fn render_gx_air_header(&self, compact: bool, cx: &mut Context<Self>) -> AnyElement {
        let update = self.update_available
            || self.update_downloading
            || !self.updates_badge_items().is_empty();
        let side = || {
            h_flex()
                .flex_1()
                .flex_basis(px(0.0))
                .h_full()
                .items_center()
        };
        h_flex()
            .id("gx-air-header")
            .size_full()
            .min_w_0()
            .items_center()
            .px(px(WORKAREA_HEADER_EDGE_PADDING))
            .child(side())
            // The Inbox says its own name.
            .children(
                (!self.claude_on())
                    .then(|| self.render_gx_air_name_pill(cx))
                    .flatten(),
            )
            .child(
                side()
                    .justify_end()
                    .gap(px(6.0))
                    .children(self.render_workarea_header_broadcast_pill(compact, cx))
                    .children(self.render_workarea_header_jobs_button(cx))
                    .children(self.render_approvals_waiting_pill(compact, cx))
                    .when(update, |side| {
                        side.child(self.render_titlebar_update_button(cx))
                    }),
            )
            .into_any_element()
    }

    /// The chat's name with its face; a click shows the chat's details.
    fn render_gx_air_name_pill(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let OpenFace { name, face, .. } = self.gx_air_open_face()?;
        let face = face.map(|face| {
            face(
                workspace_background_color(),
                chrome_uses_light_appearance(),
                PILL_FACE,
            )
        });
        let session = self.session_details_target_session();
        let details = session.is_some_and(|session| {
            self.native_chat_view_for_shell_session(session)
                .is_some_and(|chat| chat.read(cx).session_details_available())
        });
        let open = session.is_some_and(|session| self.session_details_open(session));
        let name = masked_string(name);
        Some(
            h_flex()
                .id("gx-air-chat-name")
                .role(gpui::Role::Button)
                .aria_label(name.clone())
                .flex_shrink(1.0)
                .min_w_0()
                .max_w(px(420.0))
                .h(px(PILL_HEIGHT.max(TITLEBAR_CONTROL_HEIGHT)))
                .pl(px(12.0))
                .pr(px(14.0))
                .gap(px(10.0))
                .rounded_full()
                .border_1()
                .border_color(chrome_ink().opacity(0.14))
                .bg(chrome_ink().opacity(if open { 0.12 } else { 0.03 }))
                .occlude()
                .children(face)
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .text_size(px(14.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(titlebar_project_text_color())
                        .child(name),
                )
                .when(details, |pill| {
                    pill.hover(|pill| pill.bg(chrome_ink().opacity(0.08)))
                        .active(|pill| pill.bg(chrome_ink().opacity(0.14)))
                        .tooltip(move |window, cx| {
                            let text = match open {
                                true => "Hide details",
                                false => "Show details",
                            };
                            titlebar_tooltip(text, window, cx)
                        })
                        .on_click(cx.listener(|app, _, _, cx| {
                            cx.stop_propagation();
                            app.toggle_session_details(cx);
                        }))
                })
                .into_any_element(),
        )
    }
}
