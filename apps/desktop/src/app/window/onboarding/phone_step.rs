//! Ghostex on your phone: a picture of the phone app beside the computer, Get the app… and the
//! download sheet (a QR code for the App Store or the Android app on GitHub, both links, Done and
//! Pair…).
//!
//! CDXC:Onboarding 2026-12-10 DECISION:
//! User, on the reference flow page (steps 9 and 10, keep): the phone gets a step of its own, as the reference's "Install on iOS and iPadOS" step, with a sheet whose QR code downloads the app; an iPhone / Android switch picks what the code opens. On the new flow page (step 8) the user added: "the android app is from github should give apk cuz we didn't get it on the store just yet", so Android's code and link download the APK from GitHub (`GHOSTEX_ANDROID_INSTALL_URL`) and the sheet said it wasn't on Google Play yet; since the user's Q1866 (2026-12-18, the Docs checkup) the app is on Google Play and the sheet says so. Pair… queues Connect a phone to open as soon as setup closes (only one app dialog can be open at a time, so it cannot open over setup). Supersedes the 2026-12-06 "Pair my phone after my first reply" switch on You're all set (Q5 `phone_pairing_push`), which is gone.
use super::super::connect_device_modal::{GHOSTEX_ANDROID_INSTALL_URL, GHOSTEX_IPHONE_INSTALL_URL};
use super::super::native_modal_kit::words::tr_text;
use super::super::native_modal_kit::{
    ComputerGlyph, ModalButtonTone, ModalPalette, ModalSegmentedItem, bind_press, css_mix, hsla,
    modal_segmented_control, rgba_of,
};
use super::super::settings_modal::fields::qr::{QrGrid, qr_code};
use super::{GpuiOnboardingWindow, OnboardingCommand, Screen, footer_row, ui};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, div, px,
};

const QR_SIZE: f32 = 196.0;

#[derive(Default)]
pub(crate) struct PhoneState {
    pub(crate) sheet_open: bool,
    /// The sheet's code downloads the Android app (APK) instead of opening the App Store.
    pub(super) android: bool,
}

impl GpuiOnboardingWindow {
    fn open_phone_sheet(&mut self, cx: &mut Context<Self>) {
        self.phone.sheet_open = true;
        self.checkpoint();
        cx.notify();
    }

    fn close_phone_sheet(&mut self, cx: &mut Context<Self>) {
        self.phone.sheet_open = false;
        self.checkpoint();
        cx.notify();
    }

    /// Pair…: Connect a phone opens once setup closes; setup goes on to You're all set.
    fn pair_phone(&mut self, cx: &mut Context<Self>) {
        self.phone_queued = true;
        self.phone.sheet_open = false;
        self.go(Screen::Done, cx);
    }

    /// Preview: the sheet, for Android when `android`.
    #[allow(dead_code)]
    pub(crate) fn preview_phone_sheet(&mut self, android: bool, cx: &mut Context<Self>) {
        self.phone.sheet_open = true;
        self.phone.android = android;
        cx.notify();
    }

    pub(super) fn render_phone(&mut self, cx: &mut Context<Self>) -> (AnyElement, AnyElement) {
        let p = self.palette;
        let get = ui::big_button(
            &p,
            "onboarding-phone-get",
            "Get the app…",
            ModalButtonTone::Neutral,
            false,
            false,
            bind_press(cx, |this: &mut Self, _, cx| this.open_phone_sheet(cx)),
        );
        let body = div()
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .child(ui::title("Ghostex on your phone"))
            .child(
                ui::subtitle(&p, "Pick up your chats from your iPhone or Android phone.")
                    .mt(px(6.0)),
            )
            .child(div().mt(px(26.0)).child(phone_picture(&p)))
            .child(div().mt(px(46.0)).child(get))
            .when(self.phone_queued, |this| {
                this.child(
                    div()
                        .mt(px(10.0))
                        .text_size(px(13.0))
                        .text_color(hsla(p.muted))
                        .child(tr_text("Connect a phone opens when setup ends.")),
                )
            })
            .into_any_element();
        let back = ui::back_button(
            &p,
            "onboarding-phone-back",
            bind_press(cx, |this: &mut Self, _, cx| this.back(cx)),
        );
        let next = ui::continue_button(
            &p,
            "onboarding-phone-next",
            "Continue",
            false,
            false,
            bind_press(cx, |this: &mut Self, _, cx| this.go(Screen::Done, cx)),
        );
        (body, footer_row(Some(back), vec![next]))
    }

    pub(super) fn render_phone_sheet(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let p = self.palette;
        let android = self.phone.android;
        let url = if android {
            GHOSTEX_ANDROID_INSTALL_URL
        } else {
            GHOSTEX_IPHONE_INSTALL_URL
        };
        let grid = QrGrid::encode(url);
        let platform = modal_segmented_control(
            &p,
            "onboarding-phone-platform",
            &[
                ModalSegmentedItem {
                    icon: Some(ComputerGlyph::bare("modals/settings/brand-apple.svg")),
                    label: "iPhone",
                },
                ModalSegmentedItem {
                    icon: None,
                    label: "Android",
                },
            ],
            usize::from(android),
            |this: &mut Self, index, _, cx| {
                this.phone.android = index == 1;
                this.checkpoint();
                cx.notify();
            },
            cx,
        );
        // The code on a white card (cameras read dark-on-light), with the Ghostex icon in the
        // middle; the code's error correction covers the icon.
        let code = div()
            .relative()
            .p(px(14.0))
            .rounded(px(16.0))
            .bg(hsla(gpui::rgb(0xffffff)))
            .child(qr_code(grid.as_ref(), QR_SIZE))
            .child(
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .size_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(
                        div()
                            .p(px(4.0))
                            .rounded(px(12.0))
                            .bg(hsla(gpui::rgb(0xffffff)))
                            .child(ui::app_icon(&p, 40.0, false)),
                    ),
            );
        let stores = div()
            .flex()
            .items_center()
            .gap(px(4.0))
            .text_size(px(13.0))
            .text_color(hsla(p.muted))
            .child(tr_text("Or get it on"))
            .child(ui::link_button(
                &p,
                "onboarding-phone-app-store",
                "the App Store",
                bind_press(cx, |this: &mut Self, _, cx| {
                    this.send(
                        OnboardingCommand::OpenExternalUrl(GHOSTEX_IPHONE_INSTALL_URL.to_string()),
                        cx,
                    )
                }),
            ))
            .child(tr_text("or"))
            .child(ui::link_button(
                &p,
                "onboarding-phone-android-apk",
                "GitHub for Android",
                bind_press(cx, |this: &mut Self, _, cx| {
                    this.send(
                        OnboardingCommand::OpenExternalUrl(GHOSTEX_ANDROID_INSTALL_URL.to_string()),
                        cx,
                    )
                }),
            ));
        let pair = ui::big_button(
            &p,
            "onboarding-phone-pair",
            "Pair…",
            ModalButtonTone::Neutral,
            false,
            false,
            bind_press(cx, |this: &mut Self, _, cx| this.pair_phone(cx)),
        );
        let done = ui::big_button(
            &p,
            "onboarding-phone-done",
            "Done",
            ModalButtonTone::Primary,
            false,
            false,
            bind_press(cx, |this: &mut Self, _, cx| this.close_phone_sheet(cx)),
        );
        let sheet = div()
            .id("onboarding-phone-sheet")
            .w(px(460.0))
            .p(px(24.0))
            .flex()
            .flex_col()
            .items_center()
            .gap(px(12.0))
            .rounded(px(16.0))
            .border_1()
            .border_color(hsla(p.hairline))
            .bg(hsla(css_mix(p.foreground, 0.03, p.solid_surface)))
            .on_click(|_, _, cx| cx.stop_propagation())
            .child(ui::app_icon(&p, 56.0, false))
            .child(ui::title("Ghostex for iPhone and Android"))
            // CDXC:Onboarding 2026-12-10 WHY: the subtitle and the Android note keep the same room on both platforms (two lines each), so switching iPhone/Android doesn't make the sheet and its Pair…/Done buttons jump (2nd-MacBook fresh-install smoke).
            .child(
                ui::subtitle(
                    &p,
                    if android {
                        "Point your phone's camera at this code to download the app from GitHub."
                    } else {
                        "Point your phone's camera at this code."
                    },
                )
                .min_h(px(40.0)),
            )
            .child(div().w(px(240.0)).child(platform))
            .child(code)
            .child(
                div()
                    .max_w(px(380.0))
                    .min_h(px(34.0))
                    .text_center()
                    .text_size(px(12.0))
                    .line_height(px(17.0))
                    .text_color(hsla(p.muted))
                    .when(android, |this| {
                        this.child(tr_text(
                            "It's on Google Play too. From GitHub, your phone asks once to allow installing apps from your browser.",
                        ))
                    }),
            )
            .child(stores)
            .child(
                div()
                    .mt(px(6.0))
                    .w_full()
                    .flex()
                    .justify_end()
                    .gap(px(10.0))
                    .child(pair)
                    .child(done),
            );
        div()
            .id("onboarding-phone-veil")
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .bg(hsla(rgba_of(gpui::rgb(0x000000), 0.45)))
            .on_click(cx.listener(|this, _, _, cx| this.close_phone_sheet(cx)))
            .child(sheet)
            .into_any_element()
    }
}

/// A drawn picture of the phone app beside a Ghostex window: the same chats on both.
fn phone_picture(p: &ModalPalette) -> AnyElement {
    let line = |width: f32, alpha: f32| {
        div()
            .w(px(width))
            .h(px(6.0))
            .rounded_full()
            .bg(hsla(rgba_of(p.foreground, alpha)))
    };
    let session = |selected: bool, width: f32| {
        div()
            .w_full()
            .px(px(8.0))
            .py(px(7.0))
            .rounded(px(7.0))
            .flex()
            .items_center()
            .gap(px(7.0))
            .when(selected, |this| this.bg(hsla(rgba_of(p.foreground, 0.08))))
            .child(
                div()
                    .size(px(10.0))
                    .rounded_full()
                    .bg(hsla(rgba_of(p.success, 0.9))),
            )
            .child(line(width, 0.32))
    };
    let window = div()
        .w(px(360.0))
        .h(px(214.0))
        .rounded(px(12.0))
        .border_1()
        .border_color(hsla(p.hairline))
        .bg(hsla(p.panel))
        .overflow_hidden()
        .flex()
        .child(
            div()
                .w(px(116.0))
                .h_full()
                .p(px(8.0))
                .flex()
                .flex_col()
                .gap(px(3.0))
                .border_r_1()
                .border_color(hsla(p.hairline))
                .child(div().flex().gap(px(4.0)).mb(px(8.0)).children(
                    [0xff5f57, 0xfebc2e, 0x28c840].map(|colour| {
                        div()
                            .size(px(7.0))
                            .rounded_full()
                            .bg(hsla(gpui::rgb(colour)))
                    }),
                ))
                .child(session(true, 60.0))
                .child(session(false, 48.0))
                .child(session(false, 66.0))
                .child(session(false, 40.0)),
        )
        .child(
            div()
                .flex_1()
                .p(px(14.0))
                .flex()
                .flex_col()
                .gap(px(8.0))
                .child(line(170.0, 0.22))
                .child(line(130.0, 0.22))
                .child(
                    div().flex().justify_end().child(
                        div()
                            .w(px(110.0))
                            .h(px(22.0))
                            .rounded(px(11.0))
                            .bg(hsla(rgba_of(p.foreground, 0.16))),
                    ),
                )
                .child(line(150.0, 0.22))
                .child(div().flex_1())
                .child(
                    div()
                        .h(px(26.0))
                        .rounded(px(8.0))
                        .border_1()
                        .border_color(hsla(p.hairline)),
                ),
        );
    let phone = div()
        .absolute()
        .right(px(-34.0))
        .bottom(px(-22.0))
        .w(px(118.0))
        .h(px(232.0))
        .p(px(6.0))
        .rounded(px(22.0))
        .bg(hsla(css_mix(p.foreground, 0.18, p.surface)))
        .child(
            div()
                .size_full()
                .rounded(px(17.0))
                .bg(hsla(p.panel))
                .p(px(8.0))
                .flex()
                .flex_col()
                .gap(px(3.0))
                .child(
                    div()
                        .mx_auto()
                        .mb(px(8.0))
                        .w(px(34.0))
                        .h(px(8.0))
                        .rounded_full()
                        .bg(hsla(rgba_of(p.foreground, 0.2))),
                )
                .child(
                    div()
                        .mb(px(4.0))
                        .text_size(px(11.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child("Chats"),
                )
                .child(session(true, 50.0))
                .child(session(false, 38.0))
                .child(session(false, 56.0))
                .child(session(false, 30.0)),
        );
    div()
        .relative()
        .mr(px(34.0))
        .child(window)
        .child(phone)
        .into_any_element()
}
