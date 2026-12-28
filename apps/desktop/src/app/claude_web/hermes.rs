//! Sign in to the local Hermes gateway in the embedded page.

use gpui_component::h_flex;

use super::place::WebPlace;
use super::view::HERMES_WEB_URL;
use crate::app::consts::*;
use crate::app::core::*;
use crate::app::helpers::chrome_palette::*;
use crate::app::helpers::titlebar::chrome_colors::*;
use crate::app::helpers::titlebar::tooltips_and_popup_geometry::*;
use crate::prelude::*;

/// The one-use sign-in link `hermes webapp --no-open` prints, when `text` is exactly one: the local
/// gateway's own address (`HERMES_WEB_URL`, so no other host or port), its launch path and a
/// non-empty ticket, all printable ASCII.
fn hermes_launch_link(text: &str) -> Option<&str> {
    let link = text.trim();
    let fragment = link
        .strip_prefix(HERMES_WEB_URL)?
        .strip_prefix("webapp/launch#ticket=")?;
    let ticket = fragment.split('&').next().unwrap_or_default();
    let ticket_ok = !ticket.is_empty()
        && ticket
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'));
    (ticket_ok && fragment.bytes().all(|b| b.is_ascii_graphic())).then_some(link)
}

impl GhostexGpuiApp {
    /// CDXC:Extensions 2026-12-13 WHY:
    /// Running Hermes Webapp can restart the user's gateway. Let the user launch it and supply the short-lived link explicitly. Keep the ticket out of the saved view definition.
    fn paste_hermes_launch_link(&mut self, cx: &mut gpui::Context<Self>) {
        let read = crate::app::helpers::clipboard_read::gpui_read_clipboard(cx, "hermesLaunchLink");
        cx.spawn(async move |this, cx| {
            let text = read.await.and_then(|item| item.text());
            let _ = this.update(cx, |this, cx| {
                let Some(link) = text.as_deref().and_then(hermes_launch_link) else {
                    this.dispatch_gpui_workspace_action_toast(
                        "warning",
                        "Copy a local Hermes sign-in link",
                        "Run hermes webapp --no-open and copy the one-use link for 127.0.0.1 on port 9120.",
                        cx,
                    );
                    return;
                };
                let Some(entry) = this.web_place_page(WebPlace::Hermes) else {
                    this.dispatch_gpui_workspace_action_toast(
                        "warning",
                        "Hermes Web is still opening",
                        "Try pasting the link again in a moment.",
                        cx,
                    );
                    return;
                };
                entry
                    .surface
                    .update(cx, |surface, _| surface.load_url(link));
                cx.notify();
            });
        })
        .detach();
    }

    /// The bar above the Hermes Web page: Hermes' logo and name, Paste sign-in link and the command
    /// that prints the link on the left, Reload on the right (the bar Codex Web shares).
    pub(super) fn render_hermes_web_bar(&self, cx: &mut gpui::Context<Self>) -> AnyElement {
        let muted: Hsla = chrome_color(0xb7b7b7, 0x525252).into();
        let leading = h_flex()
            .min_w_0()
            .gap(px(8.0))
            .text_size(px(12.0))
            .text_color(titlebar_active_text_color())
            .child(titlebar_svg_icon(
                WebPlace::Hermes.icon(),
                16.0,
                titlebar_icon_color(),
            ))
            .child("Hermes Web")
            .child(
                div()
                    .id("hermes-web-paste")
                    .role(gpui::Role::Button)
                    .aria_label("Paste sign-in link")
                    .flex()
                    .items_center()
                    .px(px(8.0))
                    .h(px(TITLEBAR_CONTROL_HEIGHT))
                    .rounded(px(TITLEBAR_BUTTON_RADIUS))
                    .cursor_default()
                    .hover(|this| this.bg(titlebar_button_hover_color()))
                    .child("Paste sign-in link")
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _: &MouseDownEvent, window, cx| {
                            window.prevent_default();
                            cx.stop_propagation();
                            this.paste_hermes_launch_link(cx);
                        }),
                    ),
            )
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_color(muted)
                    .child("hermes webapp --no-open"),
            );
        self.render_web_toolbar(
            WebPlace::Hermes,
            "hermes-web-bar",
            "hermes-web-reload",
            leading.into_any_element(),
            cx,
        )
    }
}
