//! The What's New button and what opens its window.
//!
//! CDXC:Updates 2026-12-30 DECISION:
//! User, instead of a yellow Downgrade button: "we can just make it a "What's New" button. This "What's New" button, if you click on it, it always stays there until you click on it. When you click on it, I want to show something like a panel that is a bit tall and has images at the top ... They can click on those images to expand them. They can go left and right ... they can actually read a summary of the changes, and then they can read the full changelog by clicking a button. It will give them the full changelog on that same page ... "Facing issues? Downgrade." That's basically the thing at the bottom."
//! From pictures they picked: directly right of the Update button, in blue with its word, and only as an icon in a narrow chat. Classic, Air and Web have it beside their own Update button. After the click it is gone until the next update; Settings > Updates always has What's New.
//! SEE-ALSO: islands/bar_signs.rs (where it is in the bar), whats_new/seen.rs (whether it is due), window/whats_new_modal.rs.

use crate::app::consts::*;
use crate::app::core::*;
use crate::app::helpers::titlebar::chrome_colors::*;
use crate::app::helpers::titlebar::tooltips_and_popup_geometry::*;
use crate::app::model::app_modal_kind::*;
use crate::app::window::whats_new_modal::*;
use crate::prelude::*;
use crate::whats_new;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, AppContext as _, InteractiveElement as _, IntoElement as _, MouseButton,
    MouseDownEvent, ParentElement as _, SharedString, Styled as _, div, px, svg,
};
use gpui_component::tooltip::{ManagedTooltipExt as _, ManagedTooltipPlacement};
use std::sync::Arc;

/// The button's icon at 100% zoom, and the space between it and the word.
const ICON: (f32, f32) = (14.0, 5.0);
/// The word's size.
pub(crate) const WHATS_NEW_WORD_SIZE: f32 = 12.0;
const WORD_PADDING: (f32, f32) = (8.0, 10.0);

/// "What's New" in the user's language.
pub(crate) fn whats_new_word() -> SharedString {
    ghostex_i18n::tr("What's New").to_string().into()
}

/// How wide the button is at 100% zoom: with its word, which is `word` wide, or as an icon.
pub(crate) fn whats_new_button_width(word: Option<f32>) -> f32 {
    match word {
        Some(word) => WORD_PADDING.0 + ICON.0 + ICON.1 + word + WORD_PADDING.1,
        None => TITLEBAR_CONTROL_HEIGHT,
    }
}

impl GhostexGpuiApp {
    /// The button at `scale` times its size, with its word or as an icon.
    pub(crate) fn render_whats_new_button(
        &self,
        with_word: bool,
        scale: f32,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        let accent = titlebar_ghostex_update_accent();
        let tooltip: SharedString = ghostex_i18n::tr_args(
            "What's new in {version}",
            &[("version", crate::go_back::THIS_VERSION)],
        )
        .into();
        let word = with_word.then(whats_new_word);
        let width = (!with_word).then_some(TITLEBAR_CONTROL_HEIGHT * scale);
        div()
            .id("ghostex-gpui-whats-new-button")
            .role(gpui::Role::Button)
            .aria_label(tooltip.clone())
            .flex()
            .flex_shrink_0()
            .h(px(TITLEBAR_CONTROL_HEIGHT * scale))
            .when_some(width, |this, width| this.w(px(width)).justify_center())
            .when(with_word, |this| {
                this.pl(px(WORD_PADDING.0 * scale))
                    .pr(px(WORD_PADDING.1 * scale))
            })
            .items_center()
            .gap(px(ICON.1 * scale))
            .rounded(px(TITLEBAR_BUTTON_RADIUS * scale))
            .bg(accent.opacity(0.16))
            .hover(move |this| this.bg(accent.opacity(0.26)))
            .text_color(accent)
            .text_size(px(WHATS_NEW_WORD_SIZE * scale))
            .font_weight(gpui::FontWeight::MEDIUM)
            .whitespace_nowrap()
            .cursor_default()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _: &MouseDownEvent, window, cx| {
                    window.prevent_default();
                    cx.stop_propagation();
                    this.open_whats_new(cx);
                }),
            )
            .managed_tooltip_with_placement(ManagedTooltipPlacement::Below, move |window, cx| {
                titlebar_tooltip(tooltip.clone(), window, cx)
            })
            .child(
                svg()
                    .path("titlebar/sparkles.svg")
                    .size(px(ICON.0 * scale))
                    .flex_shrink_0()
                    .text_color(accent),
            )
            .children(word)
            .into_any_element()
    }

    /// Opens What's New; the button in the bar has done its job then.
    pub(crate) fn open_whats_new(&mut self, cx: &mut gpui::Context<Self>) {
        whats_new::seen::note_clicked();
        let news = whats_new::news();
        let downgrades = crate::go_back::downgrade::downgrade_support().can_downgrade;
        let palette = self.gpui_native_dialog_palette();
        let host = self.native_app_modal_host(cx, |app, command, cx| match command {
            WhatsNewCommand::Close => app.leave_whats_new(cx),
            WhatsNewCommand::ShowBig { pictures, index } => {
                app.open_whats_new_picture(pictures, index, cx)
            }
            WhatsNewCommand::Downgrade => {
                app.leave_whats_new(cx);
                app.open_downgrade(true, cx);
            }
            WhatsNewCommand::Report => {
                app.leave_whats_new(cx);
                app.open_gpui_feedback_modal(true, cx);
            }
        });
        let (width, height) = self.gpui_native_modal_size_on_screen(
            gpui::size(px(WHATS_NEW_MODAL_WIDTH), px(WHATS_NEW_MODAL_HEIGHT)),
            cx,
        );
        self.open_native_app_modal(
            GpuiAppModalKind::WhatsNew,
            width,
            height,
            move |window, cx| {
                let version = crate::go_back::THIS_VERSION.to_string();
                let load = Arc::new(whats_new::pictures::load);
                cx.new(|cx| {
                    WhatsNewModalWindow::new(version, news, palette, load, host, window, cx)
                        .with_downgrade(downgrades)
                })
            },
            cx,
        );
        cx.notify();
    }

    /// The window has removed itself; a picture of it that is still big goes with it.
    fn leave_whats_new(&mut self, cx: &mut gpui::Context<Self>) {
        self.close_whats_new_picture(cx);
        self.release_native_app_modal_window(GpuiAppModalKind::WhatsNew, cx);
    }
}
