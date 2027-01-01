//! What a page says that can't draw. Islands draw their pages in the window whatever the setting
//! says, so the ways back to windowed pages (cef/windowless_pages.rs) don't apply here: today's
//! window has the page, drawn as it always is there, and a window whose pages ended the app opens
//! there (cef/start_guard.rs).

use std::time::Duration;

use gpui::{
    AnyElement, Context, FontWeight, InteractiveElement as _, IntoElement as _, MouseButton,
    ParentElement as _, Styled as _, Task, div, px,
};

use super::page_bar::PageWish;
use super::page_pane::PagePane;
use crate::GhostexGpuiApp;
use crate::app::helpers::chrome_palette::*;
use crate::app::helpers::titlebar::tooltips_and_popup_geometry::*;
use crate::app::model::TitlebarMode;
use crate::app::render::sleeping_card::{view_card_button, view_card_frame};
use crate::app::window::toast::{GpuiAppToast, GpuiAppToastLevel};
use crate::cef::browser_pane_background;

const LOOK: Duration = Duration::from_secs(1);
/// How many looks a page on screen has for its first picture: as long as pages have together before
/// today's window goes back to windowed ones.
const PATIENCE: u32 = 20;

/// Whether the page draws, from when it runs until its first picture.
#[derive(Default)]
pub(super) struct FirstPicture {
    waited: u32,
    _watch: Option<Task<()>>,
}

impl FirstPicture {
    fn missing(&self) -> bool {
        self.waited >= PATIENCE
    }
}

impl PagePane {
    pub(super) fn watch_first_picture(&mut self, cx: &mut Context<Self>) {
        self.first_picture = FirstPicture::default();
        if self.page().is_none() {
            return;
        }
        self.first_picture._watch = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(LOOK).await;
                let drew = this.update(cx, |this, cx| this.look_for_picture(cx));
                if drew.unwrap_or(true) {
                    return;
                }
            }
        }));
    }

    /// `true` once it has drawn. Only the time counts in which it could: loaded, on screen, and
    /// asked for frames, which a page in a hidden window is not.
    fn look_for_picture(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(page) = self.page() else {
            return true;
        };
        let page = page.read(cx);
        if crate::cef::gpu_pages_paused() {
            let was_missing = self.first_picture.missing();
            self.first_picture.waited = 0;
            if was_missing {
                cx.notify();
            }
            return true;
        }
        let Some(browser) = page.browser() else {
            let was_missing = self.first_picture.missing();
            self.first_picture.waited = 0;
            if was_missing {
                cx.notify();
            }
            return true;
        };
        let view = browser.offscreen_view();
        let was_missing = self.first_picture.missing();
        if view.frames().drew_page() {
            self.first_picture.waited = 0;
            if was_missing {
                cx.notify();
            }
            return true;
        }
        if page.is_visible() && view.frame_rate().asked_within(LOOK) && !self.loading(cx) {
            self.first_picture.waited += 1;
            if self.first_picture.missing() != was_missing {
                cx.notify();
            }
        }
        false
    }

    fn loading(&self, cx: &Context<Self>) -> bool {
        let app = self.app.upgrade();
        app.is_some_and(|app| app.read(cx).island_page_loading(self.content))
    }

    pub(super) fn render_missing_picture(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.first_picture.missing() || crate::cef::gpu_pages_paused() {
            return None;
        }
        let ink = chrome_ink();
        let open = cx.listener(|this, _, _, cx| {
            cx.stop_propagation();
            let content = this.content;
            let _ = this.app.update(cx, |app, cx| {
                app.ask_island_page(content, PageWish::OpenInClassic, cx);
            });
        });
        let card = view_card_frame()
            .text_center()
            .child(titlebar_svg_icon(
                TitlebarMode::Browser.tab_icon(),
                34.0,
                ink.opacity(0.8).into(),
            ))
            .child(
                div()
                    .mt(px(8.0))
                    .text_size(px(15.0))
                    .line_height(px(21.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(ink.opacity(0.9))
                    .child("This page isn't showing"),
            )
            .child(
                div()
                    .mt(px(6.0))
                    .text_size(px(12.5))
                    .line_height(px(18.0))
                    .text_color(ink.opacity(0.55))
                    .child("It loaded, but Ghostex Flow couldn't draw it. It may show in Classic."),
            )
            .child(
                view_card_button("Open in Classic")
                    .id(("island-page-classic", self.content.0))
                    .mt(px(20.0))
                    .on_mouse_down(MouseButton::Left, open),
            );
        Some(
            div()
                .absolute()
                .inset_0()
                .occlude()
                .flex()
                .items_center()
                .justify_center()
                .p(px(16.0))
                .bg(browser_pane_background())
                .child(card)
                .into_any_element(),
        )
    }
}

impl GhostexGpuiApp {
    /// The window was left in Flow and opened in Classic.
    pub(crate) fn islands_say_kept_out(&mut self, cx: &mut Context<Self>) {
        if !std::mem::take(&mut self.islands.kept_out) {
            return;
        }
        let notice = GpuiAppToast {
            id: "flow-pages-kept-out".to_string(),
            level: GpuiAppToastLevel::Warning,
            title: "Opened in Ghostex Classic".to_string(),
            description: Some(
                "Ghostex quit unexpectedly twice with a web page open in Flow. To go back to it, click Flow on the rail.".to_string(),
            ),
            copy_text: None,
            action: None,
            loading: false,
            persistent: true,
            duration_ms: 0,
            epoch: 0,
        };
        self.app_notice_push(notice, cx);
    }
}
