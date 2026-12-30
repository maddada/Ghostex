//! The Tailscale path card (remote-tailscale-card.tsx (deleted 2026-10-01)).
//!
//! CDXC:RemotePairing 2026-09-03:
//! Four steps, the first two self-checking from `/api/remoteAccessStatus`, the last one a QR built from `/api/remotePairingCode.tailscale` that the app recognises by its prefix. Scanning only fills the form on the phone; the connection stays SSH over the tailnet with host, user, and password, so the typed values stay reachable behind "Or type these in".
//!
//! CDXC:RemotePairing 2026-09-03 DECISION:
//! User: "please add a toggle for tailscale. if tailscale is disabled …" (the sentence was cut off; the off behaviour below is the assumed reading).
//! The header switch sits in the same spot as Easy Connect's, beside the header button, so toggling never expands the card. It writes Settings.remoteTailscaleEnabled; nothing is sent to gxserver because Tailscale itself is not managed by Ghostex. Off: the card is collapsed and cannot be expanded (no chevron), it is dimmed like a hidden machine tile, the status badge reads Off, and no QR is rendered because the body never mounts.
//! (Revised 2026-10-24, then 2026-11-10: it sits behind the Remote page's Tailscale row, with the switch as the first row inside; switched off, the checklist and code are gone. Since 2026-12-27 what it is for sits behind the switch's info icon.)
//!
//! CDXC:RemotePairing 2026-10-24 DECISION:
//! User (about Easy Connect, applied here too): "let's please not show the real qr here", "this is so when im in settings we dont show my real QR until i click on "Show QR" which opens it in a pop up".
//! The card never encodes or draws the Tailscale pairing payload: it reuses Easy Connect's clickable placeholder tile (`easy_connect::hidden_qr`), which opens the shared Show QR dialog with this card's code, and Copy as text under them.
use super::super::super::super::native_modal_kit::*;
use super::super::super::fields::{
    RoomSide, RowSpec, card_inset, reset_key, room_for, settings_icon, toggle_field_with,
    waiting_words,
};
use super::easy_connect::{coming_qr, hidden_qr, pending_qr, qr_block, qr_meta};
use super::model::{AccessStatus, read_remote_access_status_result};
use super::style::*;
use super::{PathCard, RemoteTab};
use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, div, px,
};
use gpui_component::{h_flex, v_flex};

/// The second step's words once it is done.
const SSH_IS_ON: &str = "SSH access is on. Your phone signs in over SSH.";

/// What the Tailscale row says while Tailscale is switched off.
pub(crate) const TAILSCALE_OFF_NOTE: &str = "Tailscale is off. Turn it on to connect your phone over your tailnet; nothing is installed or changed on this machine.";

/// One line of the Tailscale checklist: its title, what it says now, and whether it is done.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct TailscaleCheck {
    pub(crate) title: &'static str,
    pub(crate) detail: String,
    pub(crate) done: bool,
}

/// The Tailscale checklist as it stands (`access`: `/api/remoteAccessStatus`, `None` until it is
/// read): Tailscale on this computer, SSH access, Tailscale on the phone, the code. The Tailscale
/// row draws it with its code under the last line; the Connect a Device window draws the same four
/// lines and sends the reader here for the code (window/connect_device_modal/tailscale_pane.rs).
pub(crate) fn tailscale_checklist(access: Option<&AccessStatus>) -> [TailscaleCheck; 4] {
    let tailscale = access.and_then(|access| access.tailscale.as_ref());
    let running = tailscale.is_some_and(|status| status.running);
    let ssh_on = access.is_some_and(|access| access.ssh.enabled);
    let running_detail = match tailscale {
        None => "Checking…".to_string(),
        Some(status) if status.running => format!(
            "{}{}",
            match status
                .account
                .clone()
                .map(crate::app::screenshot_mode::masked_string)
            {
                Some(account) =>
                    ghostex_i18n::tr_args("Signed in as {account}", &[("account", &account)]),
                None => ghostex_i18n::tr("Signed in as your account").to_string(),
            },
            if status.magic_dns_name.is_some() {
                format!(" · {}", ghostex_i18n::tr("MagicDNS on"))
            } else {
                String::new()
            }
        ),
        Some(status) if status.installed => {
            "Tailscale is installed but not connected. Open it and sign in.".to_string()
        }
        Some(_) => "Install Tailscale on this computer and sign in.".to_string(),
    };
    [
        TailscaleCheck {
            title: "Tailscale is running on this computer",
            detail: running_detail,
            done: running,
        },
        TailscaleCheck {
            title: "Turn on SSH access",
            detail: if ssh_on {
                SSH_IS_ON.to_string()
            } else {
                "Your phone signs in over SSH.".to_string()
            },
            done: ssh_on,
        },
        TailscaleCheck {
            title: "Install Tailscale on your phone",
            detail: "Sign in to the same account, then make sure it shows Connected.".to_string(),
            done: false,
        },
        TailscaleCheck {
            title: "In the Ghostex app, scan this code",
            detail: "Fills in the name, address and username. The app then asks for your computer password once and saves it on the phone.".to_string(),
            done: false,
        },
    ]
}

/// [`tailscale_checklist`] from a `/api/remoteAccessStatus` answer.
pub(crate) fn tailscale_checklist_of_status(
    answer: &serde_json::Value,
) -> Result<[TailscaleCheck; 4], String> {
    read_remote_access_status_result(answer).map(|access| tailscale_checklist(Some(&access)))
}

/// Tailscale's sections: its switch, then the checklist with its code (only while it is on).
pub(super) fn tailscale_sections(
    tab: &mut RemoteTab,
    t: &RemoteTokens,
    cx: &mut Context<RemoteTab>,
) -> Vec<AnyElement> {
    const KEY: &str = "remoteTailscaleEnabled";
    let enabled = tab.store.read(cx).bool(KEY);
    let toggle = toggle_field_with(
        &t.p,
        KEY,
        RowSpec::new("Offer Tailscale")
            .description("Another way in, if you already use it: your phone connects over your tailnet. Nothing is installed or changed on this machine.")
            .keyed(&tab.store.read(cx).values(), KEY),
        enabled,
        Some(reset_key(KEY)),
        |tab: &mut RemoteTab, checked, _window, cx| tab.set_tailscale_enabled(checked, cx),
        cx,
    );
    let steps = if enabled {
        tailscale_steps(tab, t, cx)
    } else {
        Vec::new()
    };
    [
        devices_section(t, "If you use Tailscale", None, None, vec![toggle]),
        devices_section(
            t,
            "Connect a phone over Tailscale",
            Some("Your phone joins your tailnet and connects over SSH.".into()),
            None,
            steps,
        ),
    ]
    .into_iter()
    .flatten()
    .collect()
}

/// `TailscaleStep`: the numbered (or checked) circle, the title, its detail and extra content.
fn step(
    t: &RemoteTokens,
    number: usize,
    done: bool,
    title: &'static str,
    line: AnyElement,
    children: Option<AnyElement>,
) -> AnyElement {
    let (background, border, color) = if done {
        (
            css_fade(gpui::rgb(0x6ee7b7), 0.18),
            css_fade(gpui::rgb(0x6ee7b7), 0.40),
            t.success,
        )
    } else {
        (t.card(0.58), t.edge(0.76), t.muted)
    };
    let row = h_flex()
        .w_full()
        .min_w_0()
        .items_start()
        .gap(px(10.0))
        .child(
            div()
                .flex_shrink_0()
                .mt(px(1.0))
                .size(px(20.0))
                .flex()
                .items_center()
                .justify_center()
                .rounded_full()
                .border_1()
                .border_color(hsla(border))
                .bg(hsla(background))
                .text_size(px(11.0))
                .line_height(px(15.71))
                .text_color(hsla(color))
                .child(if done {
                    settings_icon(ICON_CHECK, 12.0, color).into_any_element()
                } else {
                    div().child(format!("{number}")).into_any_element()
                }),
        )
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .gap(px(4.0))
                .child(
                    div()
                        .text_size(px(14.0))
                        .line_height(px(19.6))
                        .text_color(hsla(t.foreground))
                        .child(crate::app::window::native_modal_kit::tr_text(title)),
                )
                .child(line)
                .children(children),
        );
    card_inset(row)
}

/// The checklist's rows, the code under the last one.
fn tailscale_steps(
    tab: &mut RemoteTab,
    t: &RemoteTokens,
    cx: &mut Context<RemoteTab>,
) -> Vec<AnyElement> {
    let access = tab.access.clone();
    let tailscale = access.as_ref().and_then(|access| access.tailscale.clone());
    let code = tab
        .pairing
        .as_ref()
        .and_then(|pairing| pairing.tailscale.clone());
    let host = code
        .as_ref()
        .and_then(|code| code.host.clone())
        .or_else(|| {
            tailscale
                .as_ref()
                .and_then(|status| status.magic_dns_name.clone())
        });
    let ip = code
        .as_ref()
        .and_then(|code| code.ip.clone())
        .or_else(|| tailscale.as_ref().and_then(|status| status.ip.clone()));
    let user = code
        .as_ref()
        .and_then(|code| code.user.clone())
        .or_else(|| access.as_ref().map(|access| access.username.clone()));
    let [running_check, ssh_check, phone_check, scan_check] = tailscale_checklist(access.as_ref());
    let line = |text: String| detail(t, text, true).into_any_element();
    // SSH access is set behind the This computer row; the step links there
    // (CDXC:RemotePairing 2026-11-08 in current_machine.rs). Its state stands where the step's
    // words do once it is on, so the steps under it keep their place.
    let ssh_line = if ssh_check.done {
        line(ssh_check.detail)
    } else {
        let state = super::current_machine::ssh_status_line(tab, t, "tailscale-ssh", cx);
        let on = line(SSH_IS_ON.to_string());
        room_for(RoomSide::Start, Some(state), vec![on]).into_any_element()
    };
    // What it says now comes with this computer's answers; the steps themselves are always the same.
    let coming = access.is_none();
    let running_line = if coming {
        let likely = line("Signed in as your account".to_string());
        waiting_words(&t.p, likely, 220.0, 18.57).into_any_element()
    } else {
        line(running_check.detail)
    };
    let qr_left = match &code {
        None if coming || tab.pairing.is_none() => coming_qr(t, cx),
        Some(_) => hidden_qr(
            tab,
            t,
            "remote-tailscale-show-qr",
            "remote-tailscale-copy-text",
            PathCard::Tailscale,
            cx,
        ),
        None => pending_qr(
            t,
            if running_check.done {
                "Waiting for the address…"
            } else {
                "Appears once Tailscale is running."
            },
            cx,
        ),
    };
    let mut meta = qr_meta(t)
        .child(
            div()
                .w_full()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .child(rich_text(
                    ghostex_i18n::tr("Open the app → {connect} → {scan}, then click the QR."),
                    &[("connect", "Connect your computer"), ("scan", "Scan code")],
                )),
        )
        .child(div().flex().child(compact_button(
            &t.p,
            "remote-tailscale-manual-toggle",
            "Or type these in",
            Some(chevron(tab.manual_open, 16.0, t.p.foreground)),
            Look::Filled,
            24.0,
            14.0,
            None,
            false,
            None,
            |tab: &mut RemoteTab, _window, cx| {
                tab.manual_open = !tab.manual_open;
                cx.notify();
            },
            cx,
        )));
    if tab.manual_open {
        let mut values = v_flex().w_full().gap(px(6.0));
        let has_host = host.is_some();
        if let Some(host) = host.clone() {
            values = values.child(manual_value_row(tab, t, "Host", host, cx));
        }
        if let Some(ip) = ip.clone() {
            values = values.child(manual_value_row(
                tab,
                t,
                if has_host {
                    ghostex_i18n::tr("or IP")
                } else {
                    "IP"
                },
                ip,
                cx,
            ));
        }
        if let Some(user) = user.filter(|user| !user.is_empty()) {
            values = values.child(manual_value_row(tab, t, "Username", user, cx));
        }
        values = values.child(
            h_flex()
                .w_full()
                .items_center()
                .justify_between()
                .gap(px(10.0))
                .child(div().flex_shrink_0().child(ghostex_i18n::tr("Password")))
                .child(detail(t, "Your login password", false)),
        );
        if host.is_none() && ip.is_none() {
            values = values.child(detail(
                t,
                "The host and IP appear once Tailscale is running on this computer.",
                false,
            ));
        }
        meta = meta.child(values);
    }
    vec![
        step(
            t,
            1,
            running_check.done,
            running_check.title,
            running_line,
            None,
        ),
        step(t, 2, ssh_check.done, ssh_check.title, ssh_line, None),
        step(
            t,
            3,
            phone_check.done,
            phone_check.title,
            line(phone_check.detail),
            None,
        ),
        step(
            t,
            4,
            scan_check.done,
            scan_check.title,
            line(scan_check.detail),
            Some(qr_block(qr_left, meta.into_any_element())),
        ),
    ]
}

/// This computer's Tailscale name, address and signed-in account, and its user name, for
/// Broadcast mode's screen mask (app/broadcast_known_values.rs).
pub(super) fn contribute_known_values(access: &AccessStatus) {
    let tailscale = access.tailscale.as_ref();
    let texts = [
        Some(access.username.as_str()),
        tailscale.and_then(|status| status.account.as_deref()),
        tailscale.and_then(|status| status.magic_dns_name.as_deref()),
        tailscale.and_then(|status| status.ip.as_deref()),
    ];
    crate::app::broadcast_known_values::contribute(
        "tailscale",
        crate::app::broadcast_known_values::values(texts.into_iter().flatten()),
    );
}

/// `ManualValueRow`: a muted key and the monospace value with its copy button. Broadcast mode
/// masks the value shown; its copy button still copies it.
fn manual_value_row(
    tab: &mut RemoteTab,
    t: &RemoteTokens,
    label: &'static str,
    value: String,
    cx: &mut Context<RemoteTab>,
) -> AnyElement {
    h_flex()
        .w_full()
        .items_center()
        .justify_between()
        .gap(px(10.0))
        .child(
            div()
                .flex_shrink_0()
                .child(crate::app::window::native_modal_kit::tr_text(label)),
        )
        .child(
            h_flex()
                .min_w_0()
                .items_center()
                .gap(px(4.0))
                .child(
                    div()
                        .min_w_0()
                        .font_family(MODAL_MONO_FONT)
                        .text_color(hsla(t.foreground))
                        .child(crate::app::screenshot_mode::masked_string(value.clone())),
                )
                .child(copy_icon_button(
                    tab,
                    t,
                    SharedString::from(format!(
                        "remote-copy-{}",
                        label.to_lowercase().replace(' ', "-")
                    )),
                    ghostex_i18n::tr(match label {
                        "Host" => "Copy host",
                        "Username" => "Copy username",
                        _ => "Copy IP",
                    })
                    .to_string(),
                    value,
                    t.foreground,
                    cx,
                )),
        )
        .into_any_element()
}

/// `RemoteCopyButton` at its default size: a 24px ghost icon button that copies `value` and shows
/// a check (and the "Copied" tooltip) for a moment.
pub(super) fn copy_icon_button(
    tab: &mut RemoteTab,
    t: &RemoteTokens,
    id: SharedString,
    label: String,
    value: String,
    color: gpui::Rgba,
    cx: &mut Context<RemoteTab>,
) -> AnyElement {
    let copied = tab.copied.contains(&id);
    let hover = if t.p.light {
        gpui::rgb(0xf1f1f1)
    } else {
        gpui::rgb(0x2a2a2a)
    };
    let click_id = id.clone();
    div()
        .id(id)
        .flex_shrink_0()
        .size(px(24.0))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(MODAL_RADIUS_CONTROL))
        .cursor_pointer()
        .hover(move |this| this.bg(hsla(hover)))
        .tooltip(super::super::super::fields::tooltip_text(if copied {
            "Copied".to_string()
        } else {
            label
        }))
        .on_click(cx.listener(move |tab, _: &gpui::ClickEvent, _window, cx| {
            tab.copy(click_id.clone(), value.clone(), cx);
        }))
        .child(settings_icon(
            if copied {
                ICON_CIRCLE_CHECK_FILLED
            } else {
                ICON_COPY
            },
            16.0,
            color,
        ))
        .into_any_element()
}
