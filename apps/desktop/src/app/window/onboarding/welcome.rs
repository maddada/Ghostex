//! The Welcome screen: the Ghostex icon, "Get started with Ghostex", the intro video as a card,
//! Continue and Skip for now. The anonymous usage switch is on You're all set (finish_step.rs).
//!
//! CDXC:Onboarding 2026-12-10 DECISION:
//! User, on the Welcome options page: "we can still show the video there as call to action to click on to show it in a pop up". Q1183 picked the video card (the video's still with a play button between the line and Continue) and Q1184 the popup: pressing it plays the video in the system's own web view inside the setup window (WKWebView on macOS, WebView2 on Windows, intro_web_view.rs), with a Close button and Escape; Linux has no system web view, so the card opens the video in the browser.
use super::super::native_modal_kit::words::tr_text;
use super::super::native_modal_kit::{bind_press, hsla, modal_icon, rgba_of};
use super::intro_web_view::IntroWebView;
use super::{GpuiOnboardingWindow, OnboardingCommand, Screen, footer_row, ui};
use gpui::{
    AnyElement, AvailableSpace, Context, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _, Window, canvas,
    div, img, point, prelude::FluentBuilder as _, px,
};
use std::rc::Rc;

/// The Ghostex v10 launch video.
const INTRO_VIDEO_ID: &str = "QzjFB4J6-8E";
/// CDXC:Onboarding 2026-12-12 DECISION:
/// User, on the Welcome screen: "make the video here bigger please". The card is 576x324 (16:9, was 400x225), still under the 1600x900 still.
const CARD_WIDTH: f32 = 576.0;
const CARD_HEIGHT: f32 = 324.0;
/// The height the card keeps for its "Watch the 3-minute tour" beside the play button.
const CARD_LABEL_FROM: f32 = 150.0;
const POPUP_WIDTH: f32 = 768.0;
const POPUP_HEIGHT: f32 = 432.0;
/// What the popup needs around its video: its padding, its line with Close, and a margin.
const POPUP_AROUND: (f32, f32) = (60.0, 100.0);
/// A window lower than this has no room for the icon and a video card you can make out; the
/// icon goes, it is in the card's picture too.
pub(super) const ICON_FROM: f32 = 520.0;

fn embed_url() -> String {
    format!(
        "https://www.youtube-nocookie.com/embed/{INTRO_VIDEO_ID}?rel=0&playsinline=1&fs=0&autoplay=1"
    )
}

fn watch_url() -> String {
    format!("https://www.youtube.com/watch?v={INTRO_VIDEO_ID}")
}

/// CDXC:Onboarding 2026-10-07 WHY:
/// YouTube's player shows "Video player configuration error" (error 153) unless the embed request names the embedding site in its Referer. WebView2 drops a Referer header added to a top-level navigation, so the player sits in an iframe inside this small page, which the web view serves from a real https origin (intro_web_view.rs: `https://ghostex.localhost/` on Windows, `https://ghostex.dev/` as the WKWebView base URL on macOS). Never load the page from `data:`, `about:blank` or NavigateToString: those origins are opaque and send no Referer.
fn embed_page_html() -> String {
    format!(
        concat!(
            "<!doctype html><html><head><meta charset=\"utf-8\">",
            "<meta name=\"referrer\" content=\"strict-origin-when-cross-origin\"></head>",
            "<body style=\"margin:0;background:#000;overflow:hidden\">",
            "<iframe src=\"{}\" title=\"Ghostex intro video\" ",
            "referrerpolicy=\"strict-origin-when-cross-origin\" allow=\"autoplay; encrypted-media; picture-in-picture\" ",
            "style=\"position:fixed;inset:0;width:100%;height:100%;border:0\"></iframe>",
            "</body></html>"
        ),
        embed_url().replace('&', "&amp;")
    )
}

impl GpuiOnboardingWindow {
    /// The video card: the popup where the system has a web view, the browser otherwise (or when
    /// the web view could not be made).
    fn open_intro_video(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.video_popup && IntroWebView::SUPPORTED {
            match IntroWebView::new(window, &embed_page_html()) {
                Ok(view) => {
                    self.intro_view = Some(Rc::new(view));
                    self.video_open = true;
                    cx.notify();
                    return;
                }
                Err(error) => {
                    log::warn!("onboarding intro video web view failed: {error}");
                }
            }
        }
        self.send(OnboardingCommand::OpenExternalUrl(watch_url()), cx);
    }

    /// Closes the popup; dropping the web view removes it from the window.
    pub(super) fn close_intro_video(&mut self, cx: &mut Context<Self>) {
        if self.video_open || self.intro_view.is_some() {
            self.intro_view = None;
            self.video_open = false;
            cx.notify();
        }
    }

    /// The preview's `welcome-video` state: the popup without a web view (none headless).
    #[allow(dead_code)]
    pub(crate) fn preview_open_video(&mut self, cx: &mut Context<Self>) {
        self.video_open = true;
        cx.notify();
    }

    /// Links the player asked to open in a new window go to the browser.
    fn forward_video_links(&self, cx: &mut Context<Self>) {
        if let Some(view) = &self.intro_view {
            for url in view.take_opened_links() {
                self.send(OnboardingCommand::OpenExternalUrl(url), cx);
            }
        }
    }

    /// The video card, `width` wide.
    fn intro_card(&self, width: f32, cx: &mut Context<Self>) -> AnyElement {
        let p = self.palette;
        let height = width * CARD_HEIGHT / CARD_WIDTH;
        let play = (height * 0.4).min(64.0);
        div()
            .id("onboarding-intro-video")
            .role(gpui::Role::Button)
            .aria_label(SharedString::from("Watch the intro video"))
            .accessibility_id("onboarding-intro-video")
            .relative()
            .w(px(width))
            .h(px(height))
            .rounded(px(14.0))
            .overflow_hidden()
            .border_1()
            .border_color(hsla(p.hairline))
            .bg(hsla(gpui::rgb(0x000000)))
            .cursor_pointer()
            .focusable()
            .tab_stop(true)
            .on_click(cx.listener(|this, _, window, cx| this.open_intro_video(window, cx)))
            .child(
                img("onboarding/intro-video.webp")
                    .absolute()
                    .top_0()
                    .left_0()
                    .w(px(width))
                    .h(px(height)),
            )
            .child(
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .size_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .bg(hsla(rgba_of(gpui::rgb(0x000000), 0.18)))
                    .hover(|this| this.bg(hsla(rgba_of(gpui::rgb(0x000000), 0.05))))
                    .child(
                        div()
                            .size(px(play))
                            .rounded_full()
                            .flex()
                            .items_center()
                            .justify_center()
                            .bg(hsla(rgba_of(gpui::rgb(0xffffff), 0.92)))
                            .shadow_lg()
                            .child(modal_icon(
                                "modals/settings/player-play.svg",
                                play * 28.0 / 64.0,
                                gpui::rgb(0x111111),
                            )),
                    ),
            )
            .when(height >= CARD_LABEL_FROM, |card| {
                card.child(
                    div()
                        .absolute()
                        .left(px(12.0))
                        .bottom(px(10.0))
                        .px(px(8.0))
                        .py(px(2.0))
                        .rounded(px(6.0))
                        .bg(hsla(rgba_of(gpui::rgb(0x000000), 0.6)))
                        .text_size(px(12.0))
                        .line_height(px(17.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(hsla(gpui::rgb(0xffffff)))
                        .child(tr_text("Watch the 3-minute tour")),
                )
            })
            .into_any_element()
    }

    pub(super) fn render_welcome(&mut self, cx: &mut Context<Self>) -> (AnyElement, AnyElement) {
        let p = self.palette;
        let this = cx.entity().downgrade();
        // The card takes the room between the line above and the buttons, so it never reaches
        // under them in the small window of a small or scaled-up screen.
        let card = canvas(
            move |room, window, cx| {
                let width = f32::from(room.size.width)
                    .min(f32::from(room.size.height) * CARD_WIDTH / CARD_HEIGHT)
                    .min(CARD_WIDTH)
                    .floor();
                let mut card = this
                    .update(cx, |this, cx| this.intro_card(width, cx))
                    .ok()?;
                let left = (room.size.width - px(width)) / 2.0;
                card.prepaint_as_root(
                    room.origin + point(left, px(0.0)),
                    room.size.map(AvailableSpace::Definite),
                    window,
                    cx,
                );
                Some(card)
            },
            |_, card, window, cx| {
                if let Some(mut card) = card {
                    card.paint(window, cx);
                }
            },
        )
        .w_full()
        .flex_1()
        .min_h_0();
        let body = div()
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .child(ui::title("Get started with Ghostex"))
            .child(
                ui::subtitle(
                    &p,
                    "Run your coding agents side by side, from your computer or your phone.",
                )
                .mt(px(6.0)),
            )
            .child(card.mt(px(24.0)))
            .into_any_element();
        let next = ui::continue_button(
            &p,
            "onboarding-welcome-next",
            "Continue",
            false,
            false,
            bind_press(cx, |this: &mut Self, _, cx| this.go(Screen::Look, cx)),
        );
        let skip = ui::link_button(
            &p,
            "onboarding-welcome-skip",
            "Skip for now",
            bind_press(cx, |this: &mut Self, _, cx| {
                this.finish(super::FinishTarget::None, cx)
            }),
        );
        let footer = div()
            .w_full()
            .flex()
            .flex_col()
            .items_center()
            .gap(px(8.0))
            .child(footer_row(None, vec![next]))
            .child(skip)
            .into_any_element();
        (body, footer)
    }

    /// The popup the video plays in: the system web view on the popup's video rect, a Close above.
    pub(super) fn render_video_popup(
        &mut self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        self.forward_video_links(cx);
        let room = window.viewport_size();
        let width = (f32::from(room.width) - POPUP_AROUND.0)
            .min((f32::from(room.height) - POPUP_AROUND.1) * POPUP_WIDTH / POPUP_HEIGHT)
            .min(POPUP_WIDTH)
            .floor();
        let height = width * POPUP_HEIGHT / POPUP_WIDTH;
        let p = self.palette;
        let web_view = self.intro_view.clone();
        let close = ui::link_button(
            &p,
            "onboarding-video-close",
            "Close",
            bind_press(cx, |this: &mut Self, _, cx| this.close_intro_video(cx)),
        );
        let video = div()
            .relative()
            .w(px(width))
            .h(px(height))
            .rounded(px(12.0))
            .overflow_hidden()
            .bg(hsla(gpui::rgb(0x000000)))
            .child(
                img("onboarding/intro-video.webp")
                    .absolute()
                    .top_0()
                    .left_0()
                    .w(px(width))
                    .h(px(height)),
            )
            .child(
                canvas(
                    move |bounds, window, _| {
                        if let Some(web_view) = &web_view {
                            web_view.place(bounds);
                        }
                        window.occlude_native_region(bounds);
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .left_0()
                .top_0()
                .size_full(),
            );
        let dialog = div()
            .id("onboarding-video-popup")
            .flex()
            .flex_col()
            .gap(px(10.0))
            .p(px(14.0))
            .rounded(px(16.0))
            .border_1()
            .border_color(hsla(p.hairline))
            .bg(hsla(p.solid_surface))
            .on_click(|_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .flex()
                    .items_center()
                    .child(
                        div()
                            .flex_1()
                            .text_size(px(15.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(tr_text("Ghostex in three minutes")),
                    )
                    .child(close),
            )
            .child(video);
        div()
            .id("onboarding-video-veil")
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .bg(hsla(rgba_of(gpui::rgb(0x000000), 0.6)))
            .on_click(cx.listener(|this, _, _, cx| this.close_intro_video(cx)))
            .child(dialog)
            .into_any_element()
    }
}
