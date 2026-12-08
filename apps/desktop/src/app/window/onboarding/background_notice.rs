//! The Agents step's heads-up that macOS will show a background activity notice for Ghostex.

use super::GpuiOnboardingWindow;
use super::primitives::*;
use super::stage::*;
use gpui::prelude::*;
use gpui::{AnyElement, div};

impl GpuiOnboardingWindow {
    /// CDXC:Onboarding 2026-12-08 DECISION:
    /// User picked "Warn in onboarding": the first time Ghostex starts, macOS shows a notice that software from Ghostex's developer can run in the background (gxserver's LaunchAgent and the login recovery helper, CDXC:BackgroundItems). The first screen of the automatic first run on macOS says this is coming and why, so the notice reads as expected. Copy only; the notice itself can't be turned off.
    pub(super) fn render_background_notice(
        &self,
        s: S,
        connect_failed: bool,
    ) -> Option<AnyElement> {
        // It sits under the sign-in line, so it steps aside while that line grows (a sign-in in
        // progress, its code box, a long error) and while the failed-connect note uses the space.
        let sign_in = &self.sign_in;
        if !self.background_notice
            || connect_failed
            || sign_in.signing_in
            || sign_in.sign_in_error.is_some()
            || sign_in.needs_update.is_some()
        {
            return None;
        }
        Some(
            glass(s)
                .absolute()
                .left(s.px(48.0))
                .top(s.px(736.0))
                .w(s.px(706.0))
                .flex()
                .items_start()
                .gap(s.px(16.0))
                .py(s.px(12.0))
                .pl(s.px(22.0))
                .pr(s.px(18.0))
                .child(
                    div()
                        .pt(s.px(1.0))
                        .child(icon(s, "monitor", 18.0, 1.6, hex(0xd6dbe5))),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(s.px(3.0))
                        .child(
                            sans(s, 14.5, 600.0, hex(0xeef1f7))
                                .line_height(s.px(19.0))
                                .child(ghostex_i18n::tr(
                                    "Agents keep running when you close the window",
                                )),
                        )
                        .child(
                            sans(s, 13.0, 400.0, hex(0xb9c0cc))
                                .line_height(s.px(18.0))
                                .child(ghostex_i18n::tr(
                                    "macOS will show a notice that software from Ghostex's developer can run in the background. That's Ghostex's server. You can turn it off any time in Login Items.",
                                )),
                        ),
                )
                .into_any_element(),
        )
    }
}
