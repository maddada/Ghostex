//! What opens the What's New window: Flow by itself, once after an update, and the button of the
//! other layouts.
//!
//! CDXC:Updates 2026-12-30 DECISION:
//! User, instead of a yellow Downgrade button: "we can just make it a "What's New" button. This "What's New" button, if you click on it, it always stays there until you click on it. When you click on it, I want to show something like a panel that is a bit tall and has images at the top ... They can click on those images to expand them. They can go left and right ... they can actually read a summary of the changes, and then they can read the full changelog by clicking a button. It will give them the full changelog on that same page ... "Facing issues? Downgrade." That's basically the thing at the bottom."
//! From pictures they picked: in blue with its word, and only as an icon in a narrow chat.
//!
//! CDXC:Updates 2026-12-30 DECISION:
//! User, of six places (Q3899), picked "It opens by itself, once". So Flow has no button for it any more: after an update the window is there by itself, and closing it is all there is to do. Classic, Air and Web keep the button beside their own Update button, with a × that puts it away unread. What's New is always in the sidebar's menu > Ghostex, first there (the user's words: "top one there"), and in Settings > Updates.
//! SEE-ALSO: whats_new/seen.rs (whether it is due), window/whats_new_modal.rs, packages/gx-core/src/app_lifecycle.rs (the menu's row).

use crate::app::consts::*;
use crate::app::core::*;
use crate::app::helpers::titlebar::chrome_colors::*;
use crate::app::helpers::titlebar::tooltips_and_popup_geometry::*;
use crate::app::model::app_modal_kind::*;
use crate::app::window::whats_new_modal::*;
use crate::app::workspace_windows::any_workspace_window_has_modal;
use crate::prelude::*;
use crate::whats_new;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, AppContext as _, InteractiveElement as _, IntoElement as _, MouseButton,
    MouseDownEvent, ParentElement as _, SharedString, Styled as _, div, px, svg,
};
use gpui_component::tooltip::{ManagedTooltipExt as _, ManagedTooltipPlacement};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

/// The button's icon at 100% zoom, and the space between it and the word.
const ICON: (f32, f32) = (14.0, 5.0);
const WORD_SIZE: f32 = 12.0;
/// Left of the button's icon and right of its ×.
const PADDING: (f32, f32) = (8.0, 4.0);
/// The × that puts the button away: its own box, and the cross in it.
const DISMISS: (f32, f32) = (18.0, 10.0);
/// Lets the main window draw first.
const OPENS_AFTER: Duration = Duration::from_millis(1500);
/// Another window (first-run setup, a crash report) goes first.
const LOOKS_AGAIN: Duration = Duration::from_secs(3);
/// It already waits for its moment; every switch into Flow asks again.
static OPENS_SOON: AtomicBool = AtomicBool::new(false);

impl GhostexGpuiApp {
    /// The button, with its word or as an icon, and the × that puts it away.
    pub(crate) fn render_whats_new_button(
        &self,
        with_word: bool,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        let accent = titlebar_ghostex_update_accent();
        let tooltip: SharedString = ghostex_i18n::tr_args(
            "What's new in {version}",
            &[("version", crate::go_back::THIS_VERSION)],
        )
        .into();
        let word: Option<SharedString> =
            with_word.then(|| ghostex_i18n::tr("What's New").to_string().into());
        let dismiss: SharedString = ghostex_i18n::tr("Dismiss").to_string().into();
        let dismiss = div()
            .id("ghostex-gpui-whats-new-dismiss")
            .role(gpui::Role::Button)
            .aria_label(dismiss.clone())
            .size(px(DISMISS.0))
            .flex()
            .flex_shrink_0()
            .items_center()
            .justify_center()
            .rounded(px(TITLEBAR_BUTTON_RADIUS))
            .hover(move |this| this.bg(accent.opacity(0.26)))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|_, _: &MouseDownEvent, window, cx| {
                    window.prevent_default();
                    cx.stop_propagation();
                    whats_new::seen::note_clicked();
                    cx.notify();
                }),
            )
            .managed_tooltip_with_placement(ManagedTooltipPlacement::Below, move |window, cx| {
                titlebar_tooltip(dismiss.clone(), window, cx)
            })
            .child(
                svg()
                    .path("titlebar/x.svg")
                    .size(px(DISMISS.1))
                    .text_color(accent),
            );
        div()
            .id("ghostex-gpui-whats-new-button")
            .role(gpui::Role::Button)
            .aria_label(tooltip.clone())
            .flex()
            .flex_shrink_0()
            .h(px(TITLEBAR_CONTROL_HEIGHT))
            .pl(px(PADDING.0))
            .pr(px(PADDING.1))
            .items_center()
            .gap(px(ICON.1))
            .rounded(px(TITLEBAR_BUTTON_RADIUS))
            .bg(accent.opacity(0.16))
            .hover(move |this| this.bg(accent.opacity(0.26)))
            .text_color(accent)
            .text_size(px(WORD_SIZE))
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
                    .size(px(ICON.0))
                    .flex_shrink_0()
                    .text_color(accent),
            )
            .children(word)
            .child(dismiss)
            .into_any_element()
    }

    /// In Flow after an update: What's New opens by itself, once.
    pub(crate) fn show_whats_new_once(&mut self, cx: &mut gpui::Context<Self>) {
        let due = |app: &Self| {
            whats_new::seen::button_due()
                && app.islands_on()
                && !app.gx_air_on()
                && !app.claude_on()
        };
        if !due(self) || OPENS_SOON.swap(true, Ordering::Relaxed) {
            return;
        }
        cx.spawn(async move |this, cx| {
            let mut wait = OPENS_AFTER;
            loop {
                cx.background_executor().timer(wait).await;
                wait = LOOKS_AGAIN;
                let elsewhere = cx.update(|cx| any_workspace_window_has_modal(cx));
                let done = this.update(cx, |app, cx| {
                    // Another layout has its button.
                    if !due(app) {
                        return true;
                    }
                    // Not over another app, nor over a window that is already up.
                    let free = crate::app::window_activation::may_take_keyboard(cx) && !elsewhere;
                    if free {
                        app.open_whats_new(cx);
                    }
                    free
                });
                if !matches!(done, Ok(false)) {
                    OPENS_SOON.store(false, Ordering::Relaxed);
                    return;
                }
            }
        })
        .detach();
    }

    /// Opens What's New, which counts as seen then.
    pub(crate) fn open_whats_new(&mut self, cx: &mut gpui::Context<Self>) {
        whats_new::seen::note_clicked();
        let pages = whats_new::pages();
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
                let load = Arc::new(whats_new::pictures::load);
                let all = Arc::new(whats_new::all_pages);
                cx.new(|cx| {
                    WhatsNewModalWindow::new(pages, palette, load, all, host, window, cx)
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
