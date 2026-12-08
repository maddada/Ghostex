//! A failed setup step's card at the top of the onboarding: what failed, why in plain words, and
//! Retry and Copy details (CDXC:Onboarding 2026-12-08 in helpers/os_cli/setup_failure.rs). It
//! takes the toast's place and stays until the user closes it or presses Retry.

use super::interact;
use super::primitives::*;
use super::stage::*;
use super::{GpuiOnboardingWindow, OnboardingCommand, Toast};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, ClipboardItem, Context, InteractiveElement as _, IntoElement, ParentElement as _,
    SharedString, Styled as _, div,
};
use std::time::{Duration, Instant};

/// What a failed setup step's card adds to the toast.
pub(super) struct SetupFailureCard {
    pub(super) title: String,
    pub(super) details: Option<String>,
    /// The Settings command Retry sends again.
    pub(super) retry: Option<&'static str>,
    pub(super) copied: bool,
}

const CARD_WIDTH: f32 = 560.0;

impl GpuiOnboardingWindow {
    /// A failed setup step: its plain reason, with Retry and Copy details, until the user answers.
    pub(crate) fn receive_setup_failure(
        &mut self,
        title: &str,
        reason: &str,
        details: Option<String>,
        retry: Option<&'static str>,
        cx: &mut Context<Self>,
    ) {
        self.toast = Some(Toast {
            message: reason.trim().to_string(),
            shown_at: Instant::now(),
            warning: true,
            failure: Some(SetupFailureCard {
                title: title.trim().to_string(),
                details: details.filter(|details| !details.trim().is_empty()),
                retry,
                copied: false,
            }),
        });
        cx.notify();
    }

    /// Retry: the step's own Settings command again.
    fn retry_setup_step(&mut self, command: &'static str, cx: &mut Context<Self>) {
        self.toast = None;
        self.send(OnboardingCommand::RetrySetupStep(command), cx);
        cx.notify();
    }

    fn copy_setup_failure_details(&mut self, cx: &mut Context<Self>) {
        if let Some(failure) = self.toast.as_mut().and_then(|toast| toast.failure.as_mut())
            && let Some(details) = &failure.details
        {
            cx.write_to_clipboard(ClipboardItem::new_string(details.clone()));
            failure.copied = true;
            cx.notify();
        }
    }

    pub(super) fn render_setup_failure_card(
        &self,
        s: S,
        now: Instant,
        toast: &Toast,
        failure: &SetupFailureCard,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let divider = self.divider_x();
        let center = if divider >= STAGE_WIDTH {
            STAGE_WIDTH / 2.0
        } else {
            divider + (STAGE_WIDTH - divider) / 2.0
        };
        let t = progress(
            toast.shown_at,
            now,
            Duration::from_millis(250),
            Ease::EaseOut,
        );
        let button = |id: &'static str, label: &str| {
            ghost(s, id, label, 13.0, false)
                .h(s.px(30.0))
                .px(s.px(12.0))
                .rounded(s.px(ONBOARDING_RADIUS_SMALL))
                .border_1()
                .border_color(white(0.14))
                .bg(white(0.04))
        };
        let retry = failure.retry.map(|command| {
            self.control(
                s,
                button("setup-failure-retry", "Retry"),
                "setup-failure-retry",
                interact::Ring::new(9.0, 1.0),
                interact::Keys::EnterSpace,
                cx,
                move |this, _, cx| this.retry_setup_step(command, cx),
            )
        });
        let copy = failure.details.is_some().then(|| {
            self.control(
                s,
                button(
                    "setup-failure-copy",
                    if failure.copied {
                        "Copied"
                    } else {
                        "Copy details"
                    },
                ),
                "setup-failure-copy",
                interact::Ring::new(9.0, 1.0),
                interact::Keys::EnterSpace,
                cx,
                |this, _, cx| this.copy_setup_failure_details(cx),
            )
        });
        let close = self.control(
            s,
            icon_button(s, "setup-failure-close", "x", 14.0),
            "setup-failure-close",
            interact::Ring::new(7.0, 0.0),
            interact::Keys::EnterSpace,
            cx,
            |this, _, cx| {
                this.toast = None;
                cx.notify();
            },
        );
        abs(
            s,
            center - CARD_WIDTH / 2.0,
            22.0 - 8.0 * (1.0 - t),
            Some(CARD_WIDTH),
            None,
        )
        .opacity(t)
        .child(
            div()
                .id("setup-failure-card")
                .flex()
                .items_start()
                .gap(s.px(11.0))
                .pt(s.px(14.0))
                .pb(s.px(12.0))
                .pl(s.px(16.0))
                .pr(s.px(10.0))
                .rounded(s.px(ONBOARDING_RADIUS_PANEL))
                .bg(rgba(14, 18, 30, 0.97))
                .border_1()
                .border_color(white(0.12))
                .shadow(vec![shadow(black(0.45), 0.0, 12.0, 30.0, 0.0, s)])
                .child(
                    div()
                        .pt(s.px(2.0))
                        .child(icon(s, "warn", 16.0, 1.6, hex(0xffc46b))),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(s.px(4.0))
                        .child(sans(s, 14.5, 600.0, hex(0xeef1f7)).child(failure.title.clone()))
                        .child(
                            sans(s, 13.0, 400.0, hex(0xb9c0cc))
                                .line_height(s.px(18.0))
                                .child(SharedString::from(toast.message.clone())),
                        )
                        .when(retry.is_some() || copy.is_some(), |column| {
                            column.child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(s.px(8.0))
                                    .pt(s.px(8.0))
                                    .children(retry)
                                    .children(copy),
                            )
                        }),
                )
                .child(close),
        )
        .into_any_element()
    }
}
