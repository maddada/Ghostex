//! The paired device list (remote-paired-devices.tsx (deleted 2026-10-01)).
//!
//! CDXC:RemotePairing 2026-09-03:
//! The friendly face of the pairing registry: one row per device with its platform glyph, when it paired, and whether it checked in within the last three minutes. Remove asks for confirmation inline, naming the device, and then posts `/api/removePairedDevice`, which also drops the device's SSH key.
use super::super::super::super::native_modal_kit::*;
use super::super::super::fields::{
    settings_icon, skeleton, waiting_bar, waiting_name, waiting_words,
};
use super::RemoteTab;
use super::model::{
    PairedDevice, PendingDevice, format_paired_device_detail, is_paired_device_connected_now,
    is_phone_platform,
};
use super::style::*;
use super::your_devices::Answer;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, IntoElement, ParentElement as _, SharedString, Styled as _, div, px,
};
use gpui_component::{h_flex, v_flex};

/// `.settings-remote-rows`: a bordered list whose rows divide with hairlines.
pub(super) fn rows_frame(t: &RemoteTokens, rows: Vec<AnyElement>) -> AnyElement {
    let divider = t.edge(0.70);
    v_flex()
        .w_full()
        .min_w_0()
        .rounded(px(MODAL_RADIUS_CONTROL))
        .border_1()
        .border_color(hsla(t.edge(0.76)))
        .children(rows.into_iter().enumerate().map(|(index, row)| {
            div()
                .w_full()
                .when(index > 0, |this| {
                    this.border_t_1().border_color(hsla(divider))
                })
                .child(row)
        }))
        .into_any_element()
}

/// A device's row, as tall and as inset as every Settings row: the main text left and the value right, or
/// under the text when it would leave it too little room.
pub(super) fn remote_row(main: AnyElement, value: Option<AnyElement>) -> AnyElement {
    h_flex()
        .w_full()
        .min_w_0()
        .min_h(px(52.0))
        .px(px(20.0))
        .py(px(10.0))
        .flex_wrap()
        .gap_x(px(12.0))
        .gap_y(px(8.0))
        .items_center()
        // On a line of its own the value stays on the right.
        .justify_end()
        // A row with no value on its right takes the whole width, so a control in it (the Relay
        // picker) stretches across the card instead of sizing to its text.
        .child(
            div()
                .min_w_0()
                .flex_1()
                .when(value.is_some(), |this| this.flex_basis(px(150.0)))
                .child(main),
        )
        .children(value)
        .into_any_element()
}

/// A device's row, the shape every row of Your devices has: its icon, its name, one quiet line (with
/// a dot while it is connected or failing), and its buttons at the right edge.
pub(super) fn device_row(
    t: &RemoteTokens,
    glyph: AnyElement,
    name: AnyElement,
    dot: Option<gpui::Rgba>,
    line: impl Into<SharedString>,
    buttons: AnyElement,
) -> gpui::Div {
    let under = h_flex()
        .min_w_0()
        .gap(px(6.0))
        .items_center()
        .children(dot.map(|color| {
            div()
                .flex_shrink_0()
                .size(px(7.0))
                .rounded_full()
                .bg(hsla(color))
        }))
        .child(detail(t, line, false));
    device_row_with(t, glyph, name, under, buttons)
}

/// The row at `index` of a list of phones or computers that is still to come.
fn device_to_come(t: &RemoteTokens, index: usize, cx: &mut Context<RemoteTab>) -> AnyElement {
    let glyph = settings_icon(ICON_DEVICE_MOBILE, 18.0, t.foreground);
    let remove = row_button(
        t,
        SharedString::from(format!("remote-device-to-come-{index}-remove")),
        "Remove…",
        false,
        false,
        None,
        |_: &mut RemoteTab, _window, _cx| {},
        cx,
    );
    device_row_with(
        t,
        skeleton(&t.p, glyph).into_any_element(),
        waiting_name(&t.p, index, 20.0).into_any_element(),
        waiting_bar(&t.p, 180.0, 18.57),
        skeleton(&t.p, remove).into_any_element(),
    )
    .into_any_element()
}

fn device_row_with(
    t: &RemoteTokens,
    glyph: AnyElement,
    name: AnyElement,
    under: gpui::Div,
    buttons: AnyElement,
) -> gpui::Div {
    h_flex()
        .w_full()
        .min_w_0()
        .min_h(px(ROW_HEIGHT))
        .px(px(20.0))
        .py(px(8.0))
        .gap(px(12.0))
        .items_center()
        .child(super::machines::tile_frame(t).child(glyph))
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .gap(px(1.0))
                .child(name)
                .child(under),
        )
        .child(
            h_flex()
                .flex_shrink_0()
                .gap(px(8.0))
                .items_center()
                .child(buttons),
        )
}

/// As tall as the app's computer rows (native_sidebar/device_checks/look.rs).
const ROW_HEIGHT: f32 = 60.0;

/// The name on a device's row.
pub(super) fn row_name(t: &RemoteTokens, name: impl Into<SharedString>) -> AnyElement {
    div()
        .min_w_0()
        .overflow_hidden()
        .whitespace_nowrap()
        .text_ellipsis()
        .text_size(px(14.0))
        .line_height(px(20.0))
        .text_color(hsla(t.foreground))
        .child(name.into())
        .into_any_element()
}

/// Every phone and computer that waits to be let in, whether Easy Connect is on or off: a phone that
/// signs in over Tailscale or SSH pairs too (06c0253b8, Gregg's report).
pub(super) fn waiting_rows(
    tab: &mut RemoteTab,
    t: &RemoteTokens,
    rpc: bool,
    cx: &mut Context<RemoteTab>,
) -> Vec<AnyElement> {
    tab.pending_devices
        .clone()
        .into_iter()
        .map(|device| {
            // Its own 12px and these make the rows' side space.
            div()
                .px(px(8.0))
                .child(pending_device_row(tab, t, rpc, device, cx))
                .into_any_element()
        })
        .collect()
}

/// The lists of this page's devices, for their skeletons (`SettingsStore::skeleton_rows`).
pub(super) const PHONES: &str = "devices/phones";
pub(super) const COMPUTERS: &str = "devices/computers let in";
const NO_PHONES: &str = "None yet. Press Connect a phone and scan the code with the Ghostex app.";

/// Keeps how many phones and computers this computer has let in, once it said so.
pub(super) fn remember_how_many(tab: &RemoteTab, cx: &mut Context<RemoteTab>) {
    let Some(devices) = tab
        .paired_devices
        .as_ref()
        .filter(|_| tab.is_fresh(Answer::Paired))
    else {
        return;
    };
    let phones = devices
        .iter()
        .filter(|device| is_phone_platform(&device.platform))
        .count();
    let computers = devices.len() - phones;
    tab.remember_rows(PHONES, phones, cx);
    tab.remember_rows(COMPUTERS, computers, cx);
}

/// The paired phones. The computers that can open this one are in the list of computers.
pub(super) fn phone_rows(
    tab: &mut RemoteTab,
    t: &RemoteTokens,
    rpc: bool,
    cx: &mut Context<RemoteTab>,
) -> Vec<AnyElement> {
    let line =
        |text: &'static str| vec![remote_row(detail(t, text, true).into_any_element(), None)];
    let mut rows = match tab.paired_devices.clone() {
        // One phone's row is as high as the line that says there are none.
        None => match tab.store.read(cx).skeleton_rows(PHONES, 1) {
            0 => {
                let line = waiting_words(&t.p, detail(t, NO_PHONES, true), 300.0, 18.57);
                vec![remote_row(line.into_any_element(), None)]
            }
            phones => (0..phones)
                .map(|index| device_to_come(t, index, cx))
                .collect(),
        },
        Some(devices) => {
            // A confirmation for a device that went away is dropped.
            if !devices
                .iter()
                .any(|device| Some(&device.id) == tab.confirming_device.as_ref())
            {
                tab.confirming_device = None;
            }
            // Its number in Broadcast mode is its place among all devices.
            let phones: Vec<(usize, PairedDevice)> = devices
                .into_iter()
                .enumerate()
                .filter(|(_, device)| is_phone_platform(&device.platform))
                .collect();
            if phones.is_empty() {
                line(NO_PHONES)
            } else {
                phones
                    .into_iter()
                    .map(|(index, device)| paired_row(tab, t, rpc, index, &device, cx))
                    .collect()
            }
        }
    };
    // Said where Remove was pressed, until those computers have followed.
    rows.extend(
        tab.still_open
            .iter()
            .map(|line| remote_row(detail(t, line.clone(), true).into_any_element(), None)),
    );
    rows
}

/// The computers that can open this one, where the app doesn't draw them into its list of computers
/// (the browser). Empty while there are none.
pub(super) fn computer_rows(
    tab: &RemoteTab,
    t: &RemoteTokens,
    rpc: bool,
    cx: &mut Context<RemoteTab>,
) -> Vec<AnyElement> {
    let Some(devices) = tab.paired_devices.clone() else {
        return (0..tab.store.read(cx).skeleton_rows(COMPUTERS, 0))
            .map(|index| device_to_come(t, index, cx))
            .collect();
    };
    devices
        .iter()
        .enumerate()
        .filter(|(_, device)| !is_phone_platform(&device.platform))
        .map(|(index, device)| paired_row(tab, t, rpc, index, device, cx))
        .collect()
}

fn paired_row(
    tab: &RemoteTab,
    t: &RemoteTokens,
    rpc: bool,
    index: usize,
    device: &PairedDevice,
    cx: &mut Context<RemoteTab>,
) -> AnyElement {
    let name = shown_device_name(&device.name, &device.platform, Some(index));
    let connected = is_paired_device_connected_now(device, tab.now);
    let removing = tab.removing_device.as_deref() == Some(device.id.as_str());
    let off = tab.waits_for(Answer::Paired, cx).or(!rpc);
    let id: SharedString = device.id.clone().into();
    let mut line = format_paired_device_detail(device, tab.now);
    if device.all_computers {
        line = format!("{line} · {}", ghostex_i18n::tr("uses all your computers"));
    }
    let asked = device.id.clone();
    let remove = row_button(
        t,
        SharedString::from(format!("remote-device-{id}-remove")),
        "Remove…",
        removing,
        off,
        None,
        move |tab: &mut RemoteTab, _window, cx| {
            tab.confirming_device = Some(asked.clone());
            cx.notify();
        },
        cx,
    );
    let row = device_row(
        t,
        settings_icon(
            if is_phone_platform(&device.platform) {
                ICON_DEVICE_MOBILE
            } else {
                ICON_DEVICE_LAPTOP
            },
            18.0,
            t.foreground,
        )
        .into_any_element(),
        row_name(t, name.clone()),
        connected.then_some(t.success),
        line,
        remove,
    );
    if tab.confirming_device.as_deref() != Some(device.id.as_str()) {
        return row.into_any_element();
    }
    let remove_id = device.id.clone();
    v_flex()
        .w_full()
        .child(row)
        .child(
            h_flex()
                .w_full()
                .min_w_0()
                .flex_wrap()
                .justify_end()
                .items_center()
                .gap(px(8.0))
                .px(px(20.0))
                .pb(px(12.0))
                // Without `min_w_0` it takes the width of the sentence on one line and runs out of the
                // row at its left end.
                .child(div().flex_1().flex_basis(px(260.0)).min_w_0().child(detail(
                    t,
                    what_stops(device, &name),
                    true,
                )))
                .child(row_button(
                    t,
                    SharedString::from(format!("remote-device-{id}-cancel")),
                    "Keep",
                    false,
                    false,
                    None,
                    |tab: &mut RemoteTab, _window, cx| {
                        tab.confirming_device = None;
                        cx.notify();
                    },
                    cx,
                ))
                .child(compact_button(
                    &t.p,
                    SharedString::from(format!("remote-device-{id}-confirm")),
                    "Remove",
                    None,
                    Look::Destructive,
                    32.0,
                    14.0,
                    None,
                    removing,
                    None,
                    move |tab: &mut RemoteTab, _window, cx| {
                        tab.confirming_device = None;
                        tab.remove_paired_device(remove_id.clone(), cx);
                    },
                    cx,
                )),
        )
        .into_any_element()
}

/// What Remove ends for a phone or a computer, and what it can't.
fn what_stops(device: &PairedDevice, name: &str) -> String {
    let ends = if !is_phone_platform(&device.platform) {
        "{name} can’t open this computer any more. To come back, it has to be paired again. To take it out of your computers, use the Ghostex app."
    } else if device.out_everywhere {
        "{name} can’t open any of your computers any more: its sign-in, its notifications and its view of your screens end. To come back, it has to be paired again."
    } else {
        "{name} can’t open this computer any more: its sign-in, its notifications and its view of this screen end. To come back, it has to be paired again."
    };
    let ends = ghostex_i18n::tr_args(ends, &[("name", name)]);
    if device.over_ssh || device.keeps_own_ssh {
        format!("{ends} {}", ghostex_i18n::tr("Its own SSH login stays."))
    } else {
        ends
    }
}

/*
CDXC:RemotePairing 2026-11-08 DECISION:
User (GitHub #495, Q1721): a phone that scanned the QR is Pending until the owner compares three words shown on both screens and approves with Touch ID, Windows Hello or the system password. The row shows the words; Approve here (or on the approval card) runs Touch ID, Windows Hello or the system password and signs the approval (`owner_security`), so an agent driving the GUI can't click it through. Deny needs no approval: it only closes a door.
*/
pub(super) fn pending_device_row(
    tab: &RemoteTab,
    t: &RemoteTokens,
    rpc: bool,
    device: PendingDevice,
    cx: &mut Context<RemoteTab>,
) -> AnyElement {
    // The same request reads the same everywhere on the computer: the device, its code,
    // one sentence, Not my phone beside Approve (CDXC:RemotePairing 2026-11-10 in
    // window/connect_device_modal.rs).
    let phone = is_phone_platform(&device.platform);
    let glyph = if phone {
        ICON_DEVICE_MOBILE
    } else {
        ICON_DEVICE_LAPTOP
    };
    let kind_label = pending_kind_label(&device.platform);
    let removing = tab.removing_device.as_deref() == Some(device.id.as_str());
    let id: SharedString = device.id.clone().into();
    let deny_id = device.approval_id.clone();
    let approving = tab.approving_device.as_deref() == Some(device.approval_id.as_str());
    let approve_id = device.approval_id.clone();
    let approve = compact_button(
        &t.p,
        SharedString::from(format!("remote-pending-{id}-approve")),
        "Approve",
        approving.then(|| {
            spinner(
                SharedString::from(format!("remote-pending-{id}-approve-spinner")),
                14.0,
                t.muted,
                900,
            )
        }),
        Look::Filled,
        28.0,
        14.0,
        None,
        !rpc || tab.approving_device.is_some() || removing,
        None,
        move |tab: &mut RemoteTab, _window, cx| {
            tab.approve_pending_device(approve_id.clone(), cx);
        },
        cx,
    );
    let deny = compact_button(
        &t.p,
        SharedString::from(format!("remote-pending-{id}-deny")),
        pairing_deny_label(phone),
        removing.then(|| {
            spinner(
                SharedString::from(format!("remote-pending-{id}-spinner")),
                14.0,
                t.muted,
                900,
            )
        }),
        Look::Filled,
        28.0,
        14.0,
        Some(t.muted),
        !rpc || removing || tab.approving_device.is_some(),
        None,
        move |tab: &mut RemoteTab, _window, cx| {
            tab.deny_pending_device(deny_id.clone(), cx);
        },
        cx,
    );
    v_flex()
        .w_full()
        .min_w_0()
        .gap(px(10.0))
        .px(px(12.0))
        .py(px(12.0))
        .child(
            h_flex()
                .items_center()
                .gap(px(6.0))
                .text_size(px(14.0))
                .line_height(px(20.0))
                .text_color(hsla(t.foreground))
                .child(settings_icon(glyph, 15.0, t.foreground))
                .child(shown_device_name(&device.name, &device.platform, None))
                .child(detail(
                    t,
                    if device.over_ssh {
                        format!(
                            "· {} · {}",
                            ghostex_i18n::tr(&kind_label),
                            ghostex_i18n::tr("signs in over SSH")
                        )
                    } else {
                        format!("· {kind_label}")
                    },
                    false,
                ))
                .child(div().flex_1())
                .child(detail(
                    t,
                    pairing_question_named(phone, &device.name),
                    false,
                )),
        )
        .child(pairing_code_boxes(
            &t.p.modal,
            device.pin.as_deref(),
            &device.words,
            CodeSize::Row,
        ))
        .children(
            crate::app::owner_security::pairing_also_lets(&device.approval_id)
                .map(|also| detail(t, also, true)),
        )
        .child(
            h_flex()
                .w_full()
                .min_w_0()
                .items_center()
                .gap(px(12.0))
                .child(
                    div().flex_1().min_w_0().child(detail(
                        t,
                        pairing_check_sentence(
                            phone,
                            device
                                .pin
                                .as_deref()
                                .is_some_and(|pin| !pin.trim().is_empty()),
                        ),
                        true,
                    )),
                )
                .child(
                    h_flex()
                        .flex_shrink_0()
                        .gap(px(6.0))
                        .child(deny)
                        .child(approve),
                ),
        )
        .into_any_element()
}

/// What a waiting device says it is, in the user's words.
fn pending_kind_label(platform: &str) -> &'static str {
    match platform.trim().to_lowercase().as_str() {
        "ios" | "iphone" => "iPhone",
        "ipad" => "iPad",
        "android" => "Android",
        "mobile" | "phone" => "phone",
        _ => "computer",
    }
}

/// A paired or waiting device's name as the list draws it: in Broadcast mode its kind and place
/// ("Phone 2"), since the name is the owner's ("Jordan's iPhone") and the screen mask can't tell
/// (CDXC:ScreenshotMode 2026-12-16 in app/screenshot_mode.rs; the plan's inventory #6).
pub(super) fn shown_device_name(name: &str, platform: &str, index: Option<usize>) -> String {
    if !crate::app::screenshot_mode::screenshot_mode_on() {
        return name.to_string();
    }
    let kind = if is_phone_platform(platform) {
        "Phone"
    } else {
        "Computer"
    };
    match index {
        Some(index) => format!("{} {}", ghostex_i18n::tr(kind), index + 1),
        None => ghostex_i18n::tr(if kind == "Phone" {
            "New phone"
        } else {
            "New computer"
        })
        .to_string(),
    }
}
