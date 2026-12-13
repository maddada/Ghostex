//! The intro card at the top of Settings > Accounts > Hubs (`render_hubs_intro`): what CLIProxyAPI
//! and a hub are, a picture of your computers without and with a hub, when one is worth it, and
//! that the hub computer stays on.
//!
//! CDXC:AgentProviders 2026-12-13 DECISION: User: "for the hub setting page we need a nice card at the top explaining what is CLIProxyAPI and what is a hub and why the user might configure one, and say it's advanced, and explain it needs a machine always on, and it's useful when you have multiple machines and many Codex and Claude accounts and don't want to keep logging in on those multiple machines". It sits above the CLIProxyAPI card, explains only, and has no button of its own (the card below holds Set up). Of the first, plain version: "this design is bland, i want something nicer". They picked "Good for and needs" (Q1499) with the hub picture ("i like this graphic ... we need one like it exactly but when not using hub"), and the two pictures in a row above the columns (Q1500).
use super::super::super::super::native_modal_kit::*;
use super::super::super::fields::settings_icon;
use super::super::super::palette::SettingsPalette;
use super::super::agents::logos::agent_logo;
use super::widgets::{TagTone, status_tag};
use gpui::{
    AnyElement, Div, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _,
    Styled as _, div, px,
};
use gpui_component::{h_flex, v_flex};

/// The computers both pictures draw, left to right.
const COMPUTERS: [(&str, &str); 3] = [
    ("modals/settings/device-laptop.svg", "Laptop"),
    ("modals/settings/device-desktop.svg", "Desktop"),
    ("modals/settings/device-laptop.svg", "Work"),
];
/// One computer's column in a picture; the wires below line up with their centres.
const NODE_WIDTH: f32 = 68.0;
const NODE_GAP: f32 = 4.0;

const GOOD_FOR: [&str; 3] = [
    "You work on several computers",
    "You have many Claude and Codex accounts",
    "You're tired of signing in again on each one",
];
const NEEDS: [&str; 2] = [
    "One computer that stays on as the hub",
    "While it's off or asleep, sessions on the hub can't reach their accounts",
];

fn wire(p: &SettingsPalette) -> Div {
    div().bg(hsla(p.foreground_alpha(0.14)))
}

fn small_text(p: &SettingsPalette, text: &str) -> Div {
    div()
        .text_size(px(11.0))
        .line_height(px(15.0))
        .text_color(hsla(p.muted))
        .child(ghostex_i18n::tr(text).to_string())
}

/// The Claude and Codex logos: the sign-ins a computer or the hub holds.
fn sign_ins(p: &SettingsPalette) -> Div {
    h_flex()
        .gap(px(4.0))
        .children(agent_logo("claude", 13.0, p))
        .children(agent_logo("codex", 13.0, p))
}

/// A small tile with a hairline edge, the way the pictures draw what holds sign-ins.
fn tile(p: &SettingsPalette) -> Div {
    h_flex()
        .items_center()
        .rounded(px(MODAL_RADIUS_CONTROL))
        .border_1()
        .border_color(hsla(p.foreground_alpha(0.14)))
        .bg(hsla(p.raised))
}

/// A computer: its icon and name, with `below` under them.
fn computer(p: &SettingsPalette, icon: &'static str, name: &str, below: Option<Div>) -> Div {
    let mut node = v_flex()
        .w(px(NODE_WIDTH))
        .flex_none()
        .items_center()
        .gap(px(4.0))
        .child(settings_icon(icon, 22.0, p.muted))
        .child(small_text(p, name));
    if let Some(below) = below {
        node = node.child(below);
    }
    node
}

/// "Always on" or "Signed in on each", under a picture.
fn state(p: &SettingsPalette, text: &str, on: bool) -> Div {
    h_flex()
        .mt(px(9.0))
        .gap(px(5.0))
        .items_center()
        .child(div().size(px(6.0)).rounded_full().bg(hsla(if on {
            modal_rgba(0x34d399, 0.95)
        } else {
            p.foreground_alpha(0.35)
        })))
        .child(small_text(p, text))
}

fn picture(p: &SettingsPalette, caption: &str) -> Div {
    v_flex()
        .flex_1()
        .min_w_0()
        .items_center()
        .pt(px(10.0))
        .pb(px(12.0))
        .px(px(8.0))
        .rounded(px(MODAL_RADIUS_SECTION))
        .border_1()
        .border_color(hsla(p.hairline))
        .bg(hsla(p.foreground_alpha(0.025)))
        .child(
            small_text(p, caption)
                .font_weight(FontWeight::MEDIUM)
                .mb(px(10.0)),
        )
}

/// Each computer wired to its own Claude and Codex sign-ins.
fn without_hub(p: &SettingsPalette) -> AnyElement {
    let row = h_flex()
        .gap(px(NODE_GAP))
        .children(COMPUTERS.iter().map(|(icon, name)| {
            let below = v_flex()
                .items_center()
                .child(wire(p).w(px(1.0)).h(px(13.0)).mt(px(2.0)))
                .child(tile(p).px(px(7.0)).py(px(6.0)).child(sign_ins(p)));
            computer(p, icon, name, Some(below))
        }));
    picture(p, "Without a hub")
        .child(row)
        .child(state(p, "Signed in on each", false))
        .into_any_element()
}

/// The computers wired to one hub that holds the sign-ins and stays on.
fn with_hub(p: &SettingsPalette) -> AnyElement {
    let row = h_flex().gap(px(NODE_GAP)).children(
        COMPUTERS
            .iter()
            .map(|(icon, name)| computer(p, icon, name, None)),
    );
    // Wires from each computer's centre down to a bar, and from the bar's middle to the hub.
    let step = NODE_WIDTH + NODE_GAP;
    let span = step * 2.0;
    let wires = div()
        .relative()
        .w(px(span + 1.0))
        .h(px(26.0))
        .child(
            wire(p)
                .absolute()
                .left(px(0.0))
                .top(px(0.0))
                .w(px(1.0))
                .h(px(13.0)),
        )
        .child(
            wire(p)
                .absolute()
                .left(px(step))
                .top(px(0.0))
                .w(px(1.0))
                .h(px(26.0)),
        )
        .child(
            wire(p)
                .absolute()
                .left(px(span))
                .top(px(0.0))
                .w(px(1.0))
                .h(px(13.0)),
        )
        .child(
            wire(p)
                .absolute()
                .left(px(0.0))
                .top(px(13.0))
                .w(px(span + 1.0))
                .h(px(1.0)),
        );
    let hub = tile(p)
        .gap(px(8.0))
        .px(px(10.0))
        .py(px(7.0))
        .child(settings_icon(
            "modals/settings/server.svg",
            20.0,
            p.foreground,
        ))
        .child(
            div()
                .text_size(px(12.5))
                .line_height(px(18.0))
                .text_color(hsla(p.foreground))
                .child(ghostex_i18n::tr("Hub")),
        )
        .child(sign_ins(p));
    picture(p, "With a hub")
        .child(row)
        .child(wires)
        .child(hub)
        .child(state(p, "Always on", true))
        .into_any_element()
}

/// A column of the card: its heading over lines with a leading icon.
fn column(
    p: &SettingsPalette,
    heading: &str,
    icon: &'static str,
    icon_color: gpui::Rgba,
    lines: &[&str],
) -> AnyElement {
    v_flex()
        .flex_1()
        .min_w_0()
        .gap(px(7.0))
        .px(px(14.0))
        .py(px(12.0))
        .rounded(px(MODAL_RADIUS_SECTION))
        .border_1()
        .border_color(hsla(p.hairline))
        .bg(hsla(p.foreground_alpha(0.025)))
        .child(
            div()
                .mb(px(1.0))
                .text_size(px(12.0))
                .line_height(px(16.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(hsla(p.muted))
                .child(ghostex_i18n::tr(heading).to_string()),
        )
        .children(lines.iter().map(|line| {
            h_flex()
                .w_full()
                .items_start()
                .gap(px(8.0))
                .child(
                    div()
                        .pt(px(2.0))
                        .child(settings_icon(icon, 14.0, icon_color)),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_size(px(12.5))
                        .line_height(px(18.0))
                        .text_color(hsla(p.foreground))
                        .child(ghostex_i18n::tr(line).to_string()),
                )
        }))
        .into_any_element()
}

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
    let lede = div()
        .text_size(px(12.5))
        .line_height(px(18.5))
        .text_color(hsla(p.muted))
        .child(ghostex_i18n::tr("A hub is one computer running CLIProxyAPI, a small program that holds your Claude and Codex sign-ins. Your other computers use them instead of signing in themselves."));
    let pictures = h_flex()
        .w_full()
        .items_stretch()
        .gap(px(12.0))
        .child(without_hub(p))
        .child(with_hub(p));
    let columns = h_flex()
        .w_full()
        .items_stretch()
        .gap(px(12.0))
        .child(column(
            p,
            "Good for you if",
            "modals/settings/check.svg",
            modal_rgba(0x34d399, 0.95),
            &GOOD_FOR,
        ))
        .child(column(
            p,
            "What it needs",
            "modals/settings/power.svg",
            p.muted,
            &NEEDS,
        ));
    v_flex()
        .id("accounts-hubs-intro")
        .w_full()
        .gap(px(14.0))
        .px(px(18.0))
        .py(px(16.0))
        .rounded(px(MODAL_RADIUS_SECTION))
        .border_1()
        .border_color(hsla(p.hairline))
        .bg(hsla(p.raised))
        .child(v_flex().w_full().gap(px(6.0)).child(header).child(lede))
        .child(pictures)
        .child(columns)
        .into_any_element()
}
