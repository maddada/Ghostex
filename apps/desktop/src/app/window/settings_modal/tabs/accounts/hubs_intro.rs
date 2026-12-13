//! The intro card at the top of Settings > Accounts > Hubs (`render_hubs_intro`): what CLIProxyAPI
//! and a hub are, when one is worth it, and that the hub computer stays on.
//!
//! CDXC:AgentProviders 2026-12-13 DECISION: User: "for the hub setting page we need a nice card at the top explaining what is CLIProxyAPI and what is a hub and why the user might configure one, and say it's advanced, and explain it needs a machine always on, and it's useful when you have multiple machines and many Codex and Claude accounts and don't want to keep logging in on those multiple machines". It sits above the CLIProxyAPI card, explains only, and has no button of its own (the card below holds Set up for me and Setup instructions).
use super::super::super::super::native_modal_kit::*;
use super::super::super::fields::settings_icon;
use super::super::super::palette::SettingsPalette;
use super::widgets::{TagTone, status_tag};
use gpui::{
    AnyElement, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _, Styled as _,
    div, px,
};
use gpui_component::{h_flex, v_flex};

/// What each line explains, then the line.
const LINES: &[(&str, &str)] = &[
    (
        "CLIProxyAPI",
        "A small program that holds your Claude and Codex sign-ins and lets your agents use them.",
    ),
    (
        "A hub",
        "One computer running CLIProxyAPI. Your other computers connect to it instead of signing in themselves.",
    ),
    (
        "When it's worth it",
        "You use several computers and many Claude and Codex accounts, and you're tired of signing in again on each one.",
    ),
    (
        "What it needs",
        "The hub computer stays on. While it's off or asleep, sessions on the hub can't reach their accounts.",
    ),
];

pub(crate) fn render_hubs_intro(p: &SettingsPalette) -> AnyElement {
    let header = h_flex()
        .w_full()
        .gap(px(10.0))
        .items_center()
        .child(settings_icon(
            "modals/settings/server.svg",
            16.0,
            p.foreground,
        ))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_size(px(14.0))
                .line_height(px(20.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(hsla(p.foreground))
                .child(ghostex_i18n::tr("Sign in once for all your computers")),
        )
        .child(status_tag(p, "Advanced", TagTone::Plain));
    let lines = LINES.iter().map(|(term, text)| {
        h_flex()
            .w_full()
            .items_start()
            .gap(px(12.0))
            .child(
                div()
                    .w(px(130.0))
                    .flex_none()
                    .text_size(px(12.5))
                    .line_height(px(18.5))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(hsla(p.foreground))
                    .child(ghostex_i18n::tr(term)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_size(px(12.5))
                    .line_height(px(18.5))
                    .text_color(hsla(p.muted))
                    .child(ghostex_i18n::tr(text)),
            )
            .into_any_element()
    });
    v_flex()
        .id("accounts-hubs-intro")
        .w_full()
        .gap(px(10.0))
        .px(px(14.0))
        .py(px(12.0))
        .rounded(px(MODAL_RADIUS_SECTION))
        .border_1()
        .border_color(hsla(p.hairline))
        .bg(hsla(p.raised))
        .child(header)
        .child(v_flex().w_full().gap(px(6.0)).children(lines))
        .into_any_element()
}
