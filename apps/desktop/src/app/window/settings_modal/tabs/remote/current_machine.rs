//! The computer you're on, titled by its name: what belongs to it (its name, its icon, its SSH
//! access), behind its row on the Remote page, and the one-line SSH status the Tailscale steps show
//! instead of their own SSH controls.
//!
//! The 2026-11-08 "Current machine" card above the tabs (Q1970 to Q1973) became this row on
//! 2026-11-10 (CDXC:RemotePairing 2026-11-10 in mod.rs). What it holds stays as the user decided
//! then: the name read-only from the OS, the short name (an icon since 2026-11-12, computer_icon.rs), SSH access; the Tailscale steps show "SSH
//! access is on", or "SSH access is off" with a link that opens this row and highlights its SSH
//! access row.
use super::super::super::super::native_modal_kit::*;
use super::super::super::fields::settings_icon;
use super::super::super::search::{SectionSearch, should_show_setting};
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

/// The controls' width on this page.
const FIELD_WIDTH: f32 = 240.0;

/// A field at a row's right end.
fn field(content: AnyElement) -> AnyElement {
    div()
        .w(px(FIELD_WIDTH))
        .max_w_full()
        .flex_shrink_0()
        .child(content)
        .into_any_element()
}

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

/// The page's rows: its name, its short name, its icon with its letters and SSH access; a search
/// keeps the ones it finds.
pub(super) fn this_computer_rows(
    tab: &mut RemoteTab,
    t: &RemoteTokens,
    search: &SectionSearch,
    window: &mut Window,
    cx: &mut Context<RemoteTab>,
) -> Vec<AnyElement> {
    let shown = |key: &str| should_show_setting(search, key, None);
    let local = ghostex_gx_core::LOCAL_MACHINE_ID;
    let mut rows = Vec::new();
    if shown("computerName") {
        rows.push(info_row(
            t,
            "computerName",
            "Name",
            "Set by the system. Your phone and other computers show this name.",
            value_text(t, computer_name(tab)).into_any_element(),
        ));
    }
    // Kept on this computer by its gxserver, so the phone and other computers read it too
    // (CDXC:RemoteMachines 2026-12-05 in gx-core computer_short_names.rs).
    if shown("computerShortName") {
        let short_name = super::computer_icon::computer_short_name_field(tab, t, local, window, cx);
        rows.push(info_row(
            t,
            "computerShortName",
            "Short name",
            "What this computer's Ghostex AI and Autopilot rows say, on every device. Leave it empty to use the name shown greyed.",
            field(short_name),
        ));
    }
    // Kept the same way (CDXC:RemoteMachines 2026-11-12 in gx-core computer_icons.rs).
    if shown("computerIcon") {
        let icon = super::computer_icon::computer_icon_picker(tab, t, local, window, cx);
        rows.push(info_row(
            t,
            "computerIcon",
            "Icon",
            "Marks this computer in the sidebar while more than one computer is there, on every device that reaches it.",
            field(icon),
        ));
    }
    if shown("computerLetters") {
        let letters = super::computer_letters::computer_letters_field(tab, t, local, window, cx);
        rows.push(info_row(
            t,
            "computerLetters",
            "Letters",
            "Up to two characters on its icon, on every device, such as 14 and 16 for two Macs. Leave it empty for none.",
            field(letters),
        ));
    }
    if shown("sshAccess") {
        rows.push(ssh_row(tab, t, window, cx));
    }
    rows
}

/// SSH access: "On", "Checking…", or off with Turn on SSH access and the by-hand steps under it.
fn ssh_row(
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
        "SSH access",
        "Lets your phone and other computers sign in to this machine. Easy Connect and Tailscale need it.",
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

/// The setup steps' SSH line: "SSH access is on", or "SSH access is off" with a link that opens
/// This computer.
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
                .child("turn it on in This computer")
                .on_click(cx.listener(|tab: &mut RemoteTab, _, _window, cx| {
                    tab.show_current_machine_ssh(cx);
                })),
        )
        .into_any_element()
}
