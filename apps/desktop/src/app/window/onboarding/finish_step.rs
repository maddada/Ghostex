//! Screen 4, You're all set: two switches (pair the phone after the first reply, anonymous usage
//! data), More settings, and Start chatting.
//!
//! CDXC:Onboarding 2026-12-06 DECISION:
//! User (approved `finish_in_live_chat`): finishing setup never ends on an empty app. With a
//! project (Main Hub counts), Start chatting closes setup and opens a new Native Chat with the
//! picked agent in it, composer focused; without one, Add a project leads on to Add Project.
//!
//! CDXC:Onboarding 2026-12-09 DECISION:
//! User (onboarding v2 brief): "Going to Settings must not close onboarding (it does today). Onboarding stays open or resumes where you were." More settings opens Settings and onboarding comes back on this screen when Settings closes (app/native_app_modal_lifecycle.rs).
use super::super::native_modal_kit::words::tr_text;
use super::super::native_modal_kit::{
    ModalButtonTone, RowSwitchA11y, RowToggle, SwitchRowExt as _, bind_press, hsla, modal_panel,
    modal_switch, ui_hover_wash,
};
use super::{FinishTarget, GpuiOnboardingWindow, OnboardingCommand, footer_row, ui};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _,
    SharedString, Styled as _, div, px,
};
use serde_json::Value;

impl GpuiOnboardingWindow {
    fn toggle_pair_phone(&mut self, cx: &mut Context<Self>) {
        self.phone_queued = !self.phone_queued;
        cx.notify();
    }

    fn toggle_analytics(&mut self, cx: &mut Context<Self>) {
        let next = !self.settings.analytics_enabled;
        self.update_one("analyticsEnabled", Value::Bool(next), cx);
    }

    /// Start chatting (a project exists) or Add a project.
    pub(super) fn start_chatting(&mut self, cx: &mut Context<Self>) {
        let target = if self.has_projects {
            FinishTarget::Chat(self.chat_agent().unwrap_or("claude").to_string())
        } else {
            FinishTarget::None
        };
        self.finish(target, cx);
    }

    fn switch_row(
        &self,
        id: &'static str,
        label: &'static str,
        info: &'static str,
        on: bool,
        divider: bool,
        toggle: impl Fn(&mut Self, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = self.palette;
        let group = SharedString::from(id);
        div()
            .id(id)
            .group(group.clone())
            .w_full()
            .h(px(56.0))
            .px(px(16.0))
            .flex()
            .items_center()
            .gap(px(10.0))
            .when(divider, |this| {
                this.border_t_1().border_color(hsla(p.hairline))
            })
            .child(
                div()
                    .text_size(px(15.0))
                    .line_height(px(21.0))
                    .font_weight(FontWeight::MEDIUM)
                    .child(tr_text(label)),
            )
            .child(ui::info_icon(&p, format!("{id}-info"), group, info))
            .child(div().flex_1())
            .child(modal_switch(&p, on, false))
            .switch_row_press(
                ui_hover_wash(p.foreground),
                false,
                RowToggle {
                    press: bind_press(cx, move |this: &mut Self, _, cx| toggle(this, cx)),
                    switch: Some(RowSwitchA11y {
                        label: tr_text(label),
                        checked: on,
                        accessibility_id: Some(SharedString::from(id)),
                    }),
                },
            )
            .into_any_element()
    }

    pub(super) fn render_done(&mut self, cx: &mut Context<Self>) -> (AnyElement, AnyElement) {
        let p = self.palette;
        let rows = modal_panel(&p)
            .child(self.switch_row(
                "onboarding-pair-phone",
                "Pair my phone after my first reply",
                "Once your agent first replies, Ghostex shows a code to connect the Ghostex phone app, so you can follow and answer your agents from your phone.",
                self.phone_queued,
                false,
                |this, cx| this.toggle_pair_phone(cx),
                cx,
            ))
            .child(self.switch_row(
                "onboarding-analytics",
                "Share anonymous usage data",
                "Counts of which features get used and what breaks. Never your prompts, code, files or anything personal. Ghostex is open source, so you can check.",
                self.settings.analytics_enabled,
                true,
                |this, cx| this.toggle_analytics(cx),
                cx,
            ));
        let body = div()
            .size_full()
            .flex()
            .flex_col()
            .child(ui::title("You're all set"))
            .child(
                ui::subtitle(
                    &p,
                    if self.has_projects {
                        "Start chatting, or change a few things first."
                    } else {
                        "Add a project folder to start chatting."
                    },
                )
                .mt(px(6.0)),
            )
            .child(div().mt(px(28.0)).w_full().child(rows))
            .into_any_element();
        let back = ui::big_button(
            &p,
            "onboarding-done-back",
            "Back",
            ModalButtonTone::Neutral,
            false,
            false,
            bind_press(cx, |this: &mut Self, _, cx| this.back(cx)),
        );
        let settings = ui::big_button(
            &p,
            "onboarding-done-settings",
            "More settings",
            ModalButtonTone::Neutral,
            false,
            false,
            bind_press(cx, |this: &mut Self, _, cx| {
                this.send(OnboardingCommand::OpenSettings, cx)
            }),
        );
        let start = ui::big_button(
            &p,
            "onboarding-done-start",
            if self.has_projects {
                "Start chatting"
            } else {
                "Add a project"
            },
            ModalButtonTone::Primary,
            false,
            false,
            bind_press(cx, |this: &mut Self, _, cx| this.start_chatting(cx)),
        );
        (body, footer_row(Some(back), vec![settings, start]))
    }
}
