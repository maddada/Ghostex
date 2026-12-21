//! You're all set: the Ghostex icon with a check, three keys from the user's keymap, the anonymous
//! usage switch, Start chatting (or Add a project) and a Back link. Also the switch row it is drawn
//! with.
//!
//! CDXC:Onboarding 2026-12-12 DECISION:
//! User, pointing at Share anonymous usage data on the Welcome screen: "please move this toggle to the last page of the onboarding". The switch sits under the keys on You're all set, with the same setting (`analyticsEnabled`) and default. Supersedes the 2026-12-10 move to Welcome below.
//! Then, on the switch: "add lines speaking about how anonymous data really helps the developer make ghostex better and the data is fully anonymous and doesn't include any prompts or anything sensitive at all". So its explanation shows as visible lines under the switch, not behind an info icon: the one exception to the 2026-12-09 less-text rule (ui.rs `info_icon`).
//!
//! CDXC:Onboarding 2026-12-10 DECISION:
//! User, on the reference flow page (step 11, keep): You're all set follows the reference: "A few keys worth knowing, from your keymap" with Quick Access, Recent sessions and New chat read from the user's own hotkeys, one main button and a Back link. The usage switch moved to Welcome (back here on 2026-12-12, above), the phone switch to Ghostex on your phone, and More settings stays in the sidebar's menu. Supersedes the 2026-12-09 More settings button on this screen.
//!
//! CDXC:Onboarding 2026-12-06 DECISION:
//! User (approved `finish_in_live_chat`): finishing setup never ends on an empty app. With a
//! project (Main Hub counts), Start chatting closes setup and opens a new Native Chat with the
//! picked agent in it, composer focused; without one, Add a project leads on to Add Project.

use super::super::native_modal_kit::words::tr_text;
use super::super::native_modal_kit::{
    RowSwitchA11y, RowToggle, SwitchRowExt as _, bind_press, hsla, modal_panel, modal_switch,
    ui_hover_wash,
};
use super::{FinishTarget, GpuiOnboardingWindow, footer_row, ui};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _,
    SharedString, Styled as _, div, px,
};
use serde_json::Value;

impl GpuiOnboardingWindow {
    pub(super) fn toggle_analytics(&mut self, cx: &mut Context<Self>) {
        let next = !self.settings.analytics_enabled;
        self.update_one("analyticsEnabled", Value::Bool(next), cx);
    }

    /// Start chatting (a project exists) or Add a project.
    pub(super) fn start_chatting(&mut self, cx: &mut Context<Self>) {
        // With every agent left out, the first one picked: its chat shows how to install it.
        let agent = self
            .chat_agent()
            .or(self.picked.first().map(String::as_str));
        let target = match agent {
            Some(agent_id) if self.has_projects => FinishTarget::Chat(agent_id.to_string()),
            _ => FinishTarget::None,
        };
        self.finish(target, cx);
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn switch_row(
        &self,
        id: &'static str,
        label: &'static str,
        info: Option<&'static str>,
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
            .children(info.map(|info| ui::info_icon(&p, format!("{id}-info"), group, info)))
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
        let rows: Vec<AnyElement> = KEYS
            .iter()
            .enumerate()
            .map(|(index, (action, label))| {
                let _ = action;
                let keys = self
                    .done_keys
                    .get(index)
                    .cloned()
                    .flatten()
                    .unwrap_or_else(|| "—".to_string());
                div()
                    .w_full()
                    .h(px(52.0))
                    .px(px(18.0))
                    .flex()
                    .items_center()
                    .when(index > 0, |this| {
                        this.border_t_1().border_color(hsla(p.hairline))
                    })
                    .child(
                        div()
                            .flex_1()
                            .text_size(px(15.0))
                            .font_weight(FontWeight::MEDIUM)
                            .child(tr_text(*label)),
                    )
                    .child(keycaps(&p, &keys))
                    .into_any_element()
            })
            .collect();
        let body = div()
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .child(ui::title("You're all set"))
            .child(ui::subtitle(&p, "A few keys worth knowing, from your keymap.").mt(px(6.0)))
            .child(
                div()
                    .mt(px(26.0))
                    .w(px(460.0))
                    .child(modal_panel(&p).children(rows)),
            )
            .child(
                div()
                    .mt(px(14.0))
                    .w(px(460.0))
                    .child(
                        modal_panel(&p)
                            .child(self.switch_row(
                                "onboarding-analytics",
                                "Share anonymous usage data",
                                None,
                                self.settings.analytics_enabled,
                                false,
                                |this, cx| this.toggle_analytics(cx),
                                cx,
                            ))
                            .child(
                                div()
                                    .px(px(16.0))
                                    .pb(px(14.0))
                                    .flex()
                                    .flex_col()
                                    .gap(px(6.0))
                                    .text_size(px(13.0))
                                    .line_height(px(19.0))
                                    .text_color(hsla(p.muted))
                                    .child(tr_text(
                                        "This really helps the developer make Ghostex better: it shows which features get used and what breaks.",
                                    ))
                                    .child(tr_text(
                                        "It's fully anonymous and never includes your prompts, code, files or anything sensitive.",
                                    )),
                            ),
                    ),
            )
            .children((!self.has_projects).then(|| {
                ui::subtitle(&p, "Add a project folder to start chatting.")
                    .mt(px(16.0))
                    .into_any_element()
            }))
            .into_any_element();
        let start = ui::continue_button(
            &p,
            "onboarding-done-start",
            if self.has_projects {
                "Start chatting"
            } else {
                "Add a project"
            },
            false,
            false,
            bind_press(cx, |this: &mut Self, _, cx| this.start_chatting(cx)),
        );
        let back = ui::link_button(
            &p,
            "onboarding-done-back",
            "← Back",
            bind_press(cx, |this: &mut Self, _, cx| this.back(cx)),
        );
        let footer = div()
            .w_full()
            .flex()
            .flex_col()
            .items_center()
            .gap(px(8.0))
            .child(footer_row(None, vec![start]))
            .child(back)
            .into_any_element();
        (body, footer)
    }
}

/// The three keys You're all set shows, by hotkey action (`OnboardingConfig::done_keys` holds their
/// labels from the user's keymap, in this order).
pub(crate) const KEYS: [(&str, &str); 3] = [
    ("openCommandPalette", "Quick Access"),
    ("openSessionSearchPalette", "Recent sessions"),
    ("createAgentSession", "New chat"),
];

/// A formatted accelerator (`⇧⌘P`, `Ctrl+Shift+P`) as one keycap per key.
fn keycaps(p: &super::super::native_modal_kit::ModalPalette, label: &str) -> AnyElement {
    let keys: Vec<String> = if label.contains('+') && label.chars().count() > 1 {
        label
            .split('+')
            .filter(|part| !part.is_empty())
            .map(str::to_string)
            .collect()
    } else {
        label.chars().map(|key| key.to_string()).collect()
    };
    div()
        .flex()
        .gap(px(4.0))
        .children(keys.into_iter().map(|key| {
            div()
                .min_w(px(26.0))
                .h(px(26.0))
                .px(px(7.0))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(6.0))
                .border_1()
                .border_color(hsla(p.hairline))
                .bg(hsla(p.raised))
                .text_size(px(13.0))
                .font_weight(FontWeight::MEDIUM)
                .child(key)
        }))
        .into_any_element()
}
