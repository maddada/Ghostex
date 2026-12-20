//! Set up a hub's first step (`Pane::HubWizard`), opened by the CLIProxyAPI card's Set up: create a
//! new hub (Set up a hub, `hub_setup.rs`) or connect one you already run (Add a hub, `hubs.rs`).
//! Both second steps return here with Back.
//!
//! CDXC:AgentProviders 2026-12-13 DECISION: User, on the Hubs page: "the call to action is Setup and when they cick setup we need a simple wizard that asks if they have one or want to create one (create is recommended since most people dont use this yet)". They picked two cards side by side with Create a new hub picked from the start and a Continue button (Q1501 "Two cards").
use super::super::super::super::native_modal_kit::*;
use super::super::super::fields::{
    SizedButtonSize, SizedButtonVariant, settings_icon, settings_sized_button,
};
use super::super::super::palette::SettingsPalette;
use super::editor::DETAIL_INSET;
use super::widgets::{TagTone, status_tag};
use super::{AccountsTab, Pane};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, ClickEvent, Context, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement as _, StatefulInteractiveElement as _, Styled as _, div, px,
};
use gpui_component::{h_flex, v_flex};

/// "Step 1 of 2": the wizard's place, at the right of a pane's title.
pub(super) fn step_label(p: &SettingsPalette, text: &str) -> AnyElement {
    div()
        .flex_none()
        .text_size(px(11.5))
        .line_height(px(16.0))
        .text_color(hsla(p.muted))
        .child(ghostex_i18n::tr(text).to_string())
        .into_any_element()
}

impl AccountsTab {
    /// Opens the wizard's first step with Create a new hub picked.
    pub(crate) fn open_hub_wizard(&mut self, cx: &mut Context<Self>) {
        self.hub_wizard_have = false;
        self.select_pane(Pane::HubWizard, cx);
    }

    /// Continue: Set up a hub, or Add a hub (turning the CLIProxyAPI extension on first, which
    /// opens Add a hub once it is on).
    fn continue_hub_wizard(&mut self, cx: &mut Context<Self>) {
        if !self.hub_wizard_have {
            self.open_hub_setup(cx);
            return;
        }
        let hubs_listed = self
            .client
            .read(cx)
            .data
            .as_ref()
            .and_then(|data| data.hubs())
            .is_some();
        if hubs_listed {
            self.select_pane(Pane::AddHub, cx);
        } else {
            self.enable_cliproxy_extension(cx);
        }
    }

    pub(crate) fn render_hub_wizard_pane(
        &mut self,
        p: &SettingsPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let have = self.hub_wizard_have;
        let enabling = self.cliproxy_enabling;
        let choices = h_flex()
            .w_full()
            .items_stretch()
            .gap(px(12.0))
            .child(self.hub_wizard_choice(
                p,
                false,
                !have,
                "modals/settings/plus.svg",
                "Create a new hub",
                true,
                "Ghostex installs CLIProxyAPI on a computer that stays on and connects your computers to it. Most people start here.",
                cx,
            ))
            .child(self.hub_wizard_choice(
                p,
                true,
                have,
                "modals/settings/plug-connected.svg",
                "I already have one",
                false,
                "Connect Ghostex to a CLIProxyAPI hub you already run. You'll need its address and a client key.",
                cx,
            ));
        let continue_button = settings_sized_button(
            p,
            "accounts-hub-wizard-continue",
            if enabling {
                "Turning on CLIProxyAPI…"
            } else {
                "Continue"
            },
            None,
            None,
            SizedButtonVariant::Primary,
            SizedButtonSize::Sm,
            enabling,
            None,
            |page: &mut Self, _window, cx| page.continue_hub_wizard(cx),
            cx,
        );
        v_flex()
            .id("accounts-hub-wizard-pane")
            .w_full()
            .p(px(DETAIL_INSET))
            .gap(px(12.0))
            .child(
                h_flex()
                    .w_full()
                    .gap(px(10.0))
                    .items_center()
                    .child(settings_icon(
                        "modals/settings/server.svg",
                        20.0,
                        p.foreground,
                    ))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(px(16.0))
                            .line_height(px(22.0))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(hsla(p.foreground))
                            .child(ghostex_i18n::tr("Set up a hub")),
                    )
                    .child(step_label(p, "Step 1 of 2")),
            )
            .child(
                div()
                    .text_size(px(13.0))
                    .line_height(px(18.0))
                    .text_color(hsla(p.foreground))
                    .child(ghostex_i18n::tr("Do you already run a CLIProxyAPI hub?")),
            )
            .child(choices)
            .child(h_flex().w_full().justify_end().child(continue_button))
            .into_any_element()
    }

    /// One of the two answers: a card that picks itself when pressed.
    #[allow(clippy::too_many_arguments)]
    fn hub_wizard_choice(
        &self,
        p: &SettingsPalette,
        have: bool,
        selected: bool,
        icon: &'static str,
        title: &'static str,
        recommended: bool,
        detail: &'static str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let radio = div()
            .flex_none()
            .ml_auto()
            .size(px(14.0))
            .rounded_full()
            .when(selected, |dot| {
                dot.border_4().border_color(hsla(p.foreground))
            })
            .when(!selected, |dot| {
                dot.border_1().border_color(hsla(p.foreground_alpha(0.35)))
            });
        let top = h_flex()
            .w_full()
            .flex_wrap()
            .gap(px(8.0))
            .items_center()
            .child(settings_icon(icon, 18.0, p.foreground))
            .child(
                div()
                    .text_size(px(14.0))
                    .line_height(px(20.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(hsla(p.foreground))
                    .child(ghostex_i18n::tr(title)),
            )
            .when(recommended, |row| {
                row.child(status_tag(p, "Recommended", TagTone::Plain))
            })
            .child(radio);
        v_flex()
            .id(if have {
                "accounts-hub-wizard-have"
            } else {
                "accounts-hub-wizard-create"
            })
            .flex_1()
            .min_w_0()
            .gap(px(8.0))
            .p(px(14.0))
            .rounded(px(MODAL_RADIUS_SECTION))
            .border_1()
            .cursor_pointer()
            .when(selected, |card| {
                card.border_color(hsla(p.foreground_alpha(0.35)))
                    .bg(hsla(p.foreground_alpha(0.05)))
            })
            .when(!selected, |card| {
                card.border_color(hsla(p.hairline))
                    .bg(hsla(p.foreground_alpha(0.02)))
                    .hover(|card| card.bg(hsla(p.foreground_alpha(0.04))))
            })
            .on_click(cx.listener(move |page, _: &ClickEvent, _window, cx| {
                page.hub_wizard_have = have;
                cx.notify();
            }))
            .child(top)
            .child(
                div()
                    .text_size(px(12.5))
                    .line_height(px(18.5))
                    .text_color(hsla(p.muted))
                    .child(ghostex_i18n::tr(detail)),
            )
            .into_any_element()
    }
}
