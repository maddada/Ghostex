//! The computer you're on: its name (its window is in your_devices.rs), and its SSH access, a group of
//! Ways to connect. The Tailscale steps show one line about SSH, "SSH access is on", or "SSH access
//! is off" with a link that highlights that group's row.
use super::super::super::super::native_modal_kit::*;
use super::super::super::fields::settings_icon;
use super::RemoteTab;
use super::style::*;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, Window, div, px,
};
use gpui_component::{h_flex, v_flex};
use std::time::Duration;

/// How long the SSH access row stays highlighted after a setup step's link brought you to it.
pub(super) const SSH_HIGHLIGHT: Duration = Duration::from_millis(2000);

/// SSH access's state at the row's right end.
fn state(t: &RemoteTokens, mark: AnyElement, text: &'static str) -> AnyElement {
    h_flex()
        .flex_shrink_0()
        .items_center()
        .gap(px(6.0))
        .child(mark)
        .child(value_text(t, text))
        .into_any_element()
}

/// The computer's name: the one gxserver reports (the one phones and computers pair with), else
/// this app's.
pub(super) fn computer_name(tab: &RemoteTab) -> String {
    tab.access
        .as_ref()
        .map(|access| access.computer_name.clone())
        .filter(|name| !name.trim().is_empty())
        .unwrap_or_else(crate::host_name::local_computer_name)
}

/// SSH access: "On", "Checking…", or off with Turn on SSH access and the by-hand steps under it.
pub(super) fn ssh_row(
    tab: &mut RemoteTab,
    t: &RemoteTokens,
    window: &mut Window,
    cx: &mut Context<RemoteTab>,
) -> AnyElement {
    let ssh = tab.access.as_ref().map(|access| access.ssh.enabled);
    let highlighted = tab
        .ssh_highlight
        .is_some_and(|since| since.elapsed() < SSH_HIGHLIGHT);
    let value = match ssh {
        None => state(
            t,
            spinner("current-machine-ssh-checking", 14.0, t.muted, 900),
            "Checking\u{2026}",
        ),
        Some(true) => state(
            t,
            settings_icon(ICON_CIRCLE_CHECK_FILLED, 14.0, t.success).into_any_element(),
            "On",
        ),
        Some(false) => state(
            t,
            settings_icon(ICON_ALERT, 14.0, t.warn).into_any_element(),
            "Off",
        ),
    };
    let row = info_row(
        t,
        "sshAccess",
        "This computer’s own sign-in (SSH)",
        "Lets your phone and other computers sign in to this computer. Easy Connect and Tailscale need it.",
        value,
    );
    let turn_on = (ssh == Some(false)).then(|| {
        inset(super::ssh_row::ssh_access_row(
            tab,
            t,
            "current-machine-ssh",
            "",
            "",
            true,
            window,
            cx,
        ))
    });
    v_flex()
        .id("remote-current-machine-ssh")
        .w_full()
        .min_w_0()
        .when(highlighted, |this| {
            this.bg(hsla(css_fade(t.foreground, 0.08)))
        })
        .child(row)
        .children(turn_on)
        .into_any_element()
}

/// The setup steps' SSH line: "SSH access is on", or "SSH access is off" with a link to its row.
pub(super) fn ssh_status_line(
    tab: &RemoteTab,
    t: &RemoteTokens,
    id: &'static str,
    cx: &mut Context<RemoteTab>,
) -> AnyElement {
    let line = h_flex()
        .w_full()
        .min_w_0()
        .flex_wrap()
        .items_center()
        .gap(px(6.0))
        .text_size(px(13.0))
        .line_height(px(18.57))
        .text_color(hsla(t.muted));
    let Some(enabled) = tab.access.as_ref().map(|access| access.ssh.enabled) else {
        return line
            .child(spinner(
                SharedString::from(format!("{id}-checking")),
                14.0,
                t.muted,
                900,
            ))
            .child(ghostex_i18n::tr("Checking SSH access…"))
            .into_any_element();
    };
    if enabled {
        return line
            .child(settings_icon(ICON_CIRCLE_CHECK_FILLED, 14.0, t.success))
            .child(ghostex_i18n::tr("SSH access is on"))
            .into_any_element();
    }
    let link_color = t.foreground;
    line.child(settings_icon(ICON_ALERT, 14.0, t.warn))
        .child(ghostex_i18n::tr("SSH access is off:"))
        .child(
            div()
                .id(SharedString::from(format!("{id}-link")))
                .cursor_pointer()
                .text_color(hsla(link_color))
                .underline()
                .child("turn it on")
                .on_click(cx.listener(|tab: &mut RemoteTab, _, _window, cx| {
                    tab.show_current_machine_ssh(cx);
                })),
        )
        .into_any_element()
}
