//! Remote screen, the row at the bottom of Settings > Devices: its switch, then (only while it is
//! on) whether this computer can capture its screen, file transfers, agent access and the devices
//! that are always allowed. Also the Open screen row in a connected computer's dialog.
//!
//! CDXC:RemoteScreen 2026-12-06 DECISION:
//! The user picked a section inside Settings > Devices for Remote screen's controls (Q664, option A
//! of the controls page), with the rows as drawn there: Allow remote screen, Screen capture
//! permission, File transfers, Allow agents to use this screen and the always allowed devices with
//! Remove. The rows under the switch hide while it is off (the Settings dependent-row rule). A
//! connected computer's dialog shows "Remote screen" with Open screen while that computer has
//! Remote screen on (Q665), and with Turn on while it is off there (Q1513, CDXC:RemoteScreen
//! 2026-12-14 in app/remote_screen_state.rs).
//! SEE-ALSO: apps/desktop/src/app/remote_screen_state.rs, server/src/remote_screen/endpoint.rs,
//! packages/settings-catalog/src/pages/remote.rs (`remote_screen`).

use super::super::super::super::native_modal_kit::*;
use super::super::super::fields::{RowCardTone, row_card, settings_icon};
use super::RemoteTab;
use super::paired_devices::remote_row;
use super::style::*;
use ghostex_gx_protocol::remote_screen::{RemoteScreenAccessLevel, RemoteScreenStatus};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, anchored, deferred, div, px,
};
use gpui_component::{h_flex, v_flex};
use serde_json::{Value, json};
use std::time::Duration;

const TIMEOUT: Duration = Duration::from_secs(10);

pub(super) const ENABLED: &str = "remoteScreenEnabled";
const FILE_TRANSFER: &str = "remoteScreenFileTransfer";
const SOUND: &str = "remoteScreenSound";
const CLIPBOARD: &str = "remoteScreenClipboard";
const AGENT_ACCESS: &str = "remoteScreenAgentAccess";
const QUALITY: &str = "remoteScreenQuality";
const NOTIFICATION_TARGET: &str = "remoteScreenNotificationTarget";
const LOCK_ON_END: &str = "remoteScreenLockOnEnd";

/// What opening a window-linked to-do notification shows on the phone (`remoteScreenNotificationTarget`).
const NOTIFICATION_TARGETS: [(&str, &str, &str); 2] = [
    (
        "windowOnly",
        "That window",
        "For to-dos linked to a window on this computer: shows only that window and keeps the rest of the screen hidden. Approvals inside Ghostex still open the chat.",
    ),
    (
        "fullDisplayZoom",
        "Whole screen",
        "For to-dos linked to a window on this computer: shows the whole screen, zoomed to that window. Approvals inside Ghostex still open the chat.",
    ),
];

/// The Picture while things move choices: the setting's value, the segment's label and what the
/// row says it does (server/src/remote_screen/gate.rs `Quality`).
const QUALITIES: [(&str, &str, &str); 3] = [
    (
        "sharp",
        "Sharp",
        "Text stays readable while you scroll: the picture changes up to 15 times a second while things move.",
    ),
    (
        "balanced",
        "Balanced",
        "The picture changes up to 60 times a second while things move on a fast connection, and up to 30 on a slower one so text mostly stays readable.",
    ),
    (
        "smooth",
        "Smooth",
        "The picture changes up to 60 times a second while things move. Text can turn blocky on a slow connection.",
    ),
];

/// What the page keeps about Remote screen on this computer.
#[derive(Default)]
pub(crate) struct RemoteScreenView {
    /// `/api/remoteScreenStatus`, read with the page's slow refresh.
    pub(super) status: Option<RemoteScreenStatus>,
    /// The always allowed device whose Remove is on its way.
    pub(super) removing: Option<String>,
    /// The always allowed device whose access-level change is on its way.
    pub(super) updating_access: Option<String>,
    /// Which always allowed device currently has its View/Control menu open.
    pub(super) access_menu_device: Option<String>,
    pub(super) resetting: bool,
    /// The host is opening the shared permission guide.
    pub(super) asking: bool,
    pub(super) guide_error: Option<String>,
    /// Why the last Remove or access-level change did not work.
    pub(super) error: Option<String>,
    /// Why the last Reset permission did not work.
    pub(super) reset_error: Option<String>,
}

impl RemoteTab {
    /// A setting's switch, as the settings file has it (gxserver's default when unset: File
    /// transfers and Sound start on, server/src/remote_screen/gate.rs).
    fn remote_screen_switch(&self, key: &str, cx: &gpui::App) -> bool {
        self.store
            .read(cx)
            .value(key)
            .as_bool()
            .unwrap_or(matches!(key, FILE_TRANSFER | SOUND))
    }

    /// Raw saved `remoteScreenClipboard` setting (`None` when never explicitly saved on disk).
    fn remote_screen_clipboard_saved(&self, cx: &gpui::App) -> Option<bool> {
        self.store
            .read(cx)
            .raw_values()
            .map()
            .get(CLIPBOARD)
            .and_then(Value::as_bool)
    }

    /// The Picture while things move choice, as an index into [`QUALITIES`] (Balanced when unset).
    fn remote_screen_quality(&self, cx: &gpui::App) -> usize {
        let store = self.store.read(cx);
        let value = store.value(QUALITY);
        let value = value.as_str().unwrap_or("balanced");
        QUALITIES
            .iter()
            .position(|(key, _, _)| *key == value)
            .unwrap_or(1)
    }

    fn set_remote_screen_quality(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some((value, _, _)) = QUALITIES.get(index) else {
            return;
        };
        let mut patch = serde_json::Map::new();
        patch.insert(QUALITY.to_string(), json!(value));
        self.store.update(cx, |store, cx| {
            store.apply_patch(patch, "settings:control", cx)
        });
    }

    fn set_remote_screen_switch(&mut self, key: &'static str, on: bool, cx: &mut Context<Self>) {
        let mut patch = serde_json::Map::new();
        patch.insert(key.to_string(), json!(on));
        self.store.update(cx, |store, cx| {
            store.apply_patch(patch, "settings:control", cx)
        });
        if key == ENABLED {
            // Invalidate any pre-toggle `sharingEpoch` and refresh so changing a device's access
            // right after an off/on cycle uses the fresh epoch on the first try.
            if let Some(status) = self.remote_screen.status.as_mut() {
                status.sharing_epoch = None;
            }
            self.refresh_remote_screen(cx);
        }
    }

    /// Opened from a notification choice, as an index into [`NOTIFICATION_TARGETS`] (`windowOnly`
    /// when unset).
    fn remote_screen_notification_target(&self, cx: &gpui::App) -> usize {
        let store = self.store.read(cx);
        let value = store.value(NOTIFICATION_TARGET);
        let value = value.as_str().unwrap_or("windowOnly");
        NOTIFICATION_TARGETS
            .iter()
            .position(|(key, _, _)| *key == value)
            .unwrap_or(0)
    }

    fn set_remote_screen_notification_target(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some((value, _, _)) = NOTIFICATION_TARGETS.get(index) else {
            return;
        };
        let mut patch = serde_json::Map::new();
        patch.insert(NOTIFICATION_TARGET.to_string(), json!(value));
        self.store.update(cx, |store, cx| {
            store.apply_patch(patch, "settings:control", cx)
        });
    }

    fn set_remote_screen_device_access(
        &mut self,
        device_id: String,
        access_level: RemoteScreenAccessLevel,
        cx: &mut Context<Self>,
    ) {
        self.remote_screen.access_menu_device = None;
        self.remote_screen.updating_access = Some(device_id.clone());
        self.remote_screen.error = None;
        cx.notify();
        self.post_remote_screen_device_access(device_id, access_level, true, cx);
    }

    fn post_remote_screen_device_access(
        &mut self,
        device_id: String,
        access_level: RemoteScreenAccessLevel,
        allow_epoch_retry: bool,
        cx: &mut Context<Self>,
    ) {
        let sent_epoch = self
            .remote_screen
            .status
            .as_ref()
            .and_then(|s| s.sharing_epoch);
        let mut params = json!({ "deviceId": device_id, "accessLevel": access_level.as_str() });
        if let Some(epoch) = sent_epoch {
            params["sharingEpoch"] = json!(epoch);
        }
        self.rpc(
            "/api/remoteScreenApprove",
            params,
            TIMEOUT,
            cx,
            move |this, answer, cx| {
                if let Err(error) = answer {
                    if allow_epoch_retry && sent_epoch.is_some() {
                        // Sharing may have been switched off and back on since this page last read
                        // status: fetch the fresh epoch once and retry transparently if the device
                        // is still approved under the newer epoch.
                        this.rpc(
                            "/api/remoteScreenStatus",
                            json!({}),
                            TIMEOUT,
                            cx,
                            move |this, status_answer, cx| {
                                if let Ok(fresh) = status_answer.and_then(|value| {
                                    serde_json::from_value::<RemoteScreenStatus>(value)
                                        .map_err(|e| e.to_string())
                                }) {
                                    let retry = should_retry_device_access_after_epoch_change(
                                        sent_epoch, &fresh, &device_id,
                                    );
                                    this.remote_screen.status = Some(fresh);
                                    if retry {
                                        this.post_remote_screen_device_access(
                                            device_id,
                                            access_level,
                                            false,
                                            cx,
                                        );
                                        return;
                                    }
                                }
                                this.remote_screen.updating_access = None;
                                this.remote_screen.error = Some(error);
                                cx.notify();
                            },
                        );
                        return;
                    }
                    this.remote_screen.updating_access = None;
                    this.remote_screen.error = Some(error);
                    this.refresh_remote_screen(cx);
                    cx.notify();
                    return;
                }
                this.remote_screen.updating_access = None;
                this.refresh_remote_screen(cx);
                cx.notify();
            },
        );
    }

    /// Reads this computer's Remote screen status (the page's slow refresh and after a change).
    pub(super) fn refresh_remote_screen(&mut self, cx: &mut Context<Self>) {
        if !self.rpc_available(cx) {
            return;
        }
        self.refresh_remote_screen_mic(cx);
        self.rpc(
            "/api/remoteScreenStatus",
            json!({}),
            TIMEOUT,
            cx,
            |this, answer, cx| {
                // An older gxserver has no Remote screen: the row then shows its switch only.
                if let Ok(status) = answer
                    .and_then(|value| serde_json::from_value(value).map_err(|e| e.to_string()))
                {
                    this.remote_screen.status = Some(status);
                    // The preview binary's Remote screen states scroll to the row once its rows
                    // are laid out (mod.rs `apply_preview_state`).
                    if this
                        .store
                        .read(cx)
                        .request()
                        .preview_state
                        .as_deref()
                        .is_some_and(|state| state.starts_with("remote-screen"))
                    {
                        this.scroll_to_folds_after_layout();
                    }
                    cx.notify();
                }
            },
        );
    }

    fn remove_remote_screen_device(&mut self, device_id: String, cx: &mut Context<Self>) {
        self.remote_screen.removing = Some(device_id.clone());
        self.remote_screen.error = None;
        cx.notify();
        self.rpc(
            "/api/remoteScreenRevoke",
            json!({ "deviceId": device_id }),
            TIMEOUT,
            cx,
            |this, answer, cx| {
                this.remote_screen.removing = None;
                if let Err(error) = answer {
                    this.remote_screen.error = Some(error);
                }
                this.refresh_remote_screen(cx);
                cx.notify();
            },
        );
    }

    fn ask_remote_screen_permission(&mut self, cx: &mut Context<Self>) {
        self.remote_screen.asking = true;
        cx.notify();
        self.rpc(
            "/api/remoteScreenAskPermissions",
            json!({}),
            TIMEOUT,
            cx,
            move |this, answer, cx| {
                this.remote_screen.asking = false;
                this.remote_screen.guide_error = answer.err();
                this.refresh_remote_screen(cx);
                cx.notify();
            },
        );
    }

    fn reset_remote_screen_permission(&mut self, cx: &mut Context<Self>) {
        self.remote_screen.resetting = true;
        self.remote_screen.reset_error = None;
        cx.notify();
        self.rpc(
            "/api/remoteScreenResetPortalToken",
            json!({}),
            TIMEOUT,
            cx,
            |this, answer, cx| {
                this.remote_screen.resetting = false;
                if let Err(error) = answer {
                    this.remote_screen.reset_error = Some(error);
                }
                this.refresh_remote_screen(cx);
                cx.notify();
            },
        );
    }
}

/// The row's line under its title: Off, On, or who sees the screen now.
pub(super) fn remote_screen_summary(tab: &RemoteTab, cx: &gpui::App) -> String {
    if !tab.remote_screen_switch(ENABLED, cx) {
        return "Off. Lets your other computers and phone view and control this screen."
            .to_string();
    }
    match tab.remote_screen.status.as_ref() {
        Some(status) if status.running => {
            let primary = status
                .control_holder_name
                .clone()
                .or_else(|| status.viewer_name.clone())
                .filter(|name| !name.trim().is_empty())
                .unwrap_or_else(|| "another device".to_string());
            let others = (status.viewer_count as usize).saturating_sub(1);
            match others {
                0 => format!("On · Shared with {primary}"),
                1 => format!("On · Shared with {primary} and 1 other"),
                n => format!("On · Shared with {primary} and {n} others"),
            }
        }
        Some(status) if status.agent_active => "On · Shared with Agent".to_string(),
        _ => "On · Each new device asks first".to_string(),
    }
}

/// The rows behind the Remote screen row, under hairlines.
pub(super) fn remote_screen_rows(
    tab: &mut RemoteTab,
    t: &RemoteTokens,
    cx: &mut Context<RemoteTab>,
) -> Vec<AnyElement> {
    let enabled = tab.remote_screen_switch(ENABLED, cx);
    let mut rows = vec![switch_row(
        t,
        "remote-screen-enabled",
        "Allow remote screen",
        "Starts the screen helper only while a connected device is watching. Each new device asks you first.",
        enabled,
        ENABLED,
        cx,
    )];
    // The rows under the switch hide while it is off (AGENTS.md, dependent Settings rows).
    if !enabled {
        return rows;
    }
    let reset_card = tab.remote_screen.reset_error.clone().map(|error| {
        row_card(
            "remote-screen-reset-error",
            RowCardTone::Error,
            "Couldn't reset the permission",
        )
        .body("Ghostex couldn't reset the screen sharing permission. Try again.")
        .detail(Some(error))
        .render(&t.p)
    });
    let guide_card = tab.remote_screen.guide_error.clone().map(|error| {
        row_card(
            "remote-screen-guide-error",
            RowCardTone::Error,
            "Couldn't open the guide",
        )
        .body("Try Set up permissions again.")
        .detail(Some(error))
        .render(&t.p)
    });
    rows.push(remote_row_with_card(
        capture_row(tab, t, cx),
        guide_card.or(reset_card),
    ));
    rows.push(quality_row(tab, t, cx));
    rows.push(switch_row(
        t,
        "remote-screen-sound",
        "Sound",
        "Let viewers hear this computer. Nothing is captured until one turns sound on.",
        tab.remote_screen_switch(SOUND, cx),
        SOUND,
        cx,
    ));
    rows.extend(super::remote_screen_mic::remote_screen_mic_rows(tab, t, cx));
    let (clipboard_line, clipboard_on) = clipboard_row_state(tab.remote_screen_clipboard_saved(cx));
    rows.push(switch_row(
        t,
        "remote-screen-clipboard",
        "Clipboard",
        clipboard_line,
        clipboard_on,
        CLIPBOARD,
        cx,
    ));
    rows.push(switch_row(
        t,
        "remote-screen-file-transfer",
        "File transfers",
        "Allow viewers to send and download files while connected.",
        tab.remote_screen_switch(FILE_TRANSFER, cx),
        FILE_TRANSFER,
        cx,
    ));
    rows.push(switch_row(
        t,
        "remote-screen-agent-access",
        "Allow agents to use this screen",
        "Off by default. Lets agents take screenshots and click when you ask.",
        tab.remote_screen_switch(AGENT_ACCESS, cx),
        AGENT_ACCESS,
        cx,
    ));
    rows.push(notification_target_row(tab, t, cx));
    rows.push(switch_row(
        t,
        "remote-screen-lock-on-end",
        "Lock this computer when sharing ends",
        "Locks the screen once the last viewer leaves after control was used. A viewer with control can also choose it when ending.",
        tab.remote_screen_switch(LOCK_ON_END, cx),
        LOCK_ON_END,
        cx,
    ));
    let remove_card = tab.remote_screen.error.clone().map(|error| {
        row_card(
            "remote-screen-remove-error",
            RowCardTone::Error,
            "Couldn't update the device",
        )
        .body("Ghostex couldn't save that change for the always allowed device. Try again.")
        .detail(Some(error))
        .render(&t.p)
    });
    rows.push(remote_row_with_card(
        approved_devices_row(tab, t, cx),
        remove_card,
    ));
    rows
}

/// Whether a failed device-access change from Settings should transparently retry once with the
/// fresh `sharingEpoch` after an off/on cycle. Never retries when sharing is off, when the epoch
/// did not advance, or when the device is no longer in `approved_devices`.
fn should_retry_device_access_after_epoch_change(
    sent_epoch: Option<u64>,
    fresh: &RemoteScreenStatus,
    device_id: &str,
) -> bool {
    let Some(sent) = sent_epoch else {
        return false;
    };
    fresh.enabled
        && fresh.sharing_epoch.is_some_and(|now| now != sent)
        && fresh
            .approved_devices
            .iter()
            .any(|dev| dev.device_id == device_id)
}

/// Truthful description and switch state for the Clipboard row (`remoteScreenClipboard`): when
/// never saved (`None`), clipboard stays on between computers and off for phones until turned on
/// (`server/src/remote_screen/gate.rs` `remote_screen_clipboard_for_viewer`).
fn clipboard_row_state(saved: Option<bool>) -> (&'static str, bool) {
    match saved {
        None => (
            "On between computers; off for phones until turned on. The phone shows the text and asks before each transfer.",
            false,
        ),
        Some(true) => (
            "On for computers and phones. The phone shows the text and asks before each transfer.",
            true,
        ),
        Some(false) => (
            "Off for both computers and phones. Turn on to let viewers send and copy text.",
            false,
        ),
    }
}

/// A Remote row with its warning or error card under it, as one child of its frame, lined up with
/// the row's 12px inset (the Remote page's own rows; fields/row_card.rs `with_row_card` is the
/// same for the 20px setting rows).
pub(super) fn remote_row_with_card(row: AnyElement, card: Option<AnyElement>) -> AnyElement {
    let Some(card) = card else {
        return row;
    };
    v_flex()
        .w_full()
        .min_w_0()
        .child(row)
        .child(
            div()
                .w_full()
                .px(px(12.0))
                .pt(px(2.0))
                .pb(px(12.0))
                .child(card),
        )
        .into_any_element()
}

/// A title, its line and a switch, pressed anywhere on the row (AGENTS.md, switch rows).
fn switch_row(
    t: &RemoteTokens,
    id: &'static str,
    title: &'static str,
    line: &'static str,
    on: bool,
    key: &'static str,
    cx: &mut Context<RemoteTab>,
) -> AnyElement {
    h_flex()
        .id(id)
        .w_full()
        .min_w_0()
        .min_h(px(40.0))
        .px(px(12.0))
        .py(px(8.0))
        .gap(px(12.0))
        .items_center()
        .switch_row_press(
            switch_row_wash(t.p.foreground),
            false,
            RowToggle {
                press: bind_press(cx, move |tab: &mut RemoteTab, _window, cx| {
                    tab.set_remote_screen_switch(key, !on, cx);
                }),
                switch: Some(RowSwitchA11y {
                    label: title.into(),
                    checked: on,
                    accessibility_id: None,
                }),
            },
        )
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .gap(px(3.0))
                .child(
                    div()
                        .text_size(px(14.0))
                        .line_height(px(20.0))
                        .text_color(hsla(t.foreground))
                        .child(title),
                )
                .child(detail(t, line, true)),
        )
        .child(small_switch(&t.p, on))
        .into_any_element()
}

/// Picture while things move: Sharp, Balanced or Smooth, with what the chosen one does under the
/// title (CDXC:RemoteScreen 2026-12-18 in server/src/remote_screen/gate.rs).
fn quality_row(tab: &RemoteTab, t: &RemoteTokens, cx: &mut Context<RemoteTab>) -> AnyElement {
    let selected = tab.remote_screen_quality(cx);
    let items: Vec<ModalSegmentedItem> = QUALITIES
        .iter()
        .map(|(_, label, _)| ModalSegmentedItem { icon: None, label })
        .collect();
    let picker = modal_segmented_control(
        &t.p.modal,
        "remote-screen-quality",
        &items,
        selected,
        |tab: &mut RemoteTab, index, _window, cx| tab.set_remote_screen_quality(index, cx),
        cx,
    );
    h_flex()
        .id("remote-screen-quality-row")
        .w_full()
        .min_w_0()
        .min_h(px(40.0))
        .px(px(12.0))
        .py(px(8.0))
        .gap(px(12.0))
        .items_center()
        .child(titled(
            t,
            "Picture while things move",
            QUALITIES[selected].2.to_string(),
        ))
        .child(div().flex_shrink_0().w(px(260.0)).child(picker))
        .into_any_element()
}

/// Opened from a notification: That window (`windowOnly`) or Whole screen (`fullDisplayZoom`).
fn notification_target_row(
    tab: &RemoteTab,
    t: &RemoteTokens,
    cx: &mut Context<RemoteTab>,
) -> AnyElement {
    let selected = tab.remote_screen_notification_target(cx);
    let items: Vec<ModalSegmentedItem> = NOTIFICATION_TARGETS
        .iter()
        .map(|(_, label, _)| ModalSegmentedItem { icon: None, label })
        .collect();
    let picker = modal_segmented_control(
        &t.p.modal,
        "remote-screen-notification-target",
        &items,
        selected,
        |tab: &mut RemoteTab, index, _window, cx| {
            tab.set_remote_screen_notification_target(index, cx)
        },
        cx,
    );
    h_flex()
        .id("remote-screen-notification-target-row")
        .w_full()
        .min_w_0()
        .min_h(px(40.0))
        .px(px(12.0))
        .py(px(8.0))
        .gap(px(12.0))
        .items_center()
        .child(titled(
            t,
            "Opened from a notification",
            NOTIFICATION_TARGETS[selected].2.to_string(),
        ))
        .child(div().flex_shrink_0().w(px(260.0)).child(picker))
        .into_any_element()
}

/// One option row inside [`device_access_menu`].
fn device_access_menu_item(
    t: &RemoteTokens,
    device_id: &str,
    current: RemoteScreenAccessLevel,
    level: RemoteScreenAccessLevel,
    title: &'static str,
    line: &'static str,
    cx: &mut Context<RemoteTab>,
) -> AnyElement {
    let picked = current == level;
    let pick_device_id = device_id.to_string();
    let item_id = SharedString::from(format!(
        "remote-screen-access-{}-{}",
        device_id,
        level.as_str()
    ));
    let hover_bg = hsla(t.p.popup_hover);
    h_flex()
        .id(item_id.clone())
        .role(gpui::Role::Button)
        .aria_label(title)
        .aria_toggled(a11y_toggled(picked))
        .accessibility_id(item_id)
        .w_full()
        .items_center()
        .gap(px(10.0))
        .px(px(8.0))
        .py(px(6.0))
        .rounded(px(UI_RADIUS_SMALL))
        .cursor_pointer()
        .when(picked, |this| this.bg(hsla(t.p.popup_selected)))
        .hover(move |this| this.bg(hover_bg))
        .on_bound_press(stopping_press(bind_press(
            cx,
            move |tab: &mut RemoteTab, _window, cx| {
                if picked {
                    tab.remote_screen.access_menu_device = None;
                    cx.notify();
                } else {
                    tab.set_remote_screen_device_access(pick_device_id.clone(), level, cx);
                }
            },
        )))
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .child(
                    div()
                        .text_size(px(13.0))
                        .line_height(px(18.0))
                        .text_color(hsla(t.foreground))
                        .child(title),
                )
                .child(
                    div()
                        .text_size(px(12.0))
                        .line_height(px(16.0))
                        .text_color(hsla(css_fade(t.foreground, 0.66)))
                        .child(line),
                ),
        )
        .child(div().w(px(14.0)).children(
            picked.then(|| settings_icon("modals/settings/check.svg", 14.0, t.foreground)),
        ))
        .into_any_element()
}

/// Per-device access level menu ("View and control" / "View only") on an always allowed device.
fn device_access_menu(
    tab: &RemoteTab,
    t: &RemoteTokens,
    device_id: &str,
    current: RemoteScreenAccessLevel,
    cx: &mut Context<RemoteTab>,
) -> AnyElement {
    let open = tab.remote_screen.access_menu_device.as_deref() == Some(device_id);
    let busy = tab.remote_screen.updating_access.as_deref() == Some(device_id);
    let label = match current {
        RemoteScreenAccessLevel::Control => "View and control",
        RemoteScreenAccessLevel::View => "View only",
    };
    let toggle_id = device_id.to_string();
    let trigger_id = SharedString::from(format!("remote-screen-access-trigger-{device_id}"));
    let fills = neutral_button_fills(t.p.light);
    let trigger = h_flex()
        .id(trigger_id.clone())
        .role(gpui::Role::Button)
        .aria_label(label)
        .accessibility_id(trigger_id)
        .flex_shrink_0()
        .h(px(24.0))
        .pl(px(10.0))
        .pr(px(6.0))
        .gap(px(4.0))
        .items_center()
        .rounded(px(MODAL_RADIUS_CONTROL))
        .bg(hsla(fills.rest))
        .text_size(px(12.0))
        .line_height(px(16.0))
        .text_color(hsla(t.p.foreground))
        .whitespace_nowrap()
        .when(!busy, |this| {
            this.cursor_pointer()
                .hover(move |this| this.bg(hsla(fills.hover)))
                .on_bound_press(stopping_press(bind_press(
                    cx,
                    move |tab: &mut RemoteTab, _window, cx| {
                        if tab.remote_screen.access_menu_device.as_deref()
                            == Some(toggle_id.as_str())
                        {
                            tab.remote_screen.access_menu_device = None;
                        } else {
                            tab.remote_screen.access_menu_device = Some(toggle_id.clone());
                        }
                        cx.notify();
                    },
                )))
        })
        .children(busy.then(|| spinner("remote-screen-access-spinner", 12.0, t.muted, 800)))
        .child(label)
        .child(settings_icon(
            "modals/settings/chevron-down.svg",
            12.0,
            t.muted,
        ));

    let popup = open.then(|| {
        let control_item = device_access_menu_item(
            t,
            device_id,
            current,
            RemoteScreenAccessLevel::Control,
            "View and control",
            "Move the pointer, type, use files",
            cx,
        );
        let view_item = device_access_menu_item(
            t,
            device_id,
            current,
            RemoteScreenAccessLevel::View,
            "View only",
            "See the screen, nothing else",
            cx,
        );
        div().absolute().top_full().right_0().child(
            deferred(
                anchored()
                    .anchor(gpui::Anchor::TopRight)
                    .snap_to_window_with_margin(px(8.0))
                    .child(
                        super::super::super::fields::settings_menu_panel(&t.p, v_flex())
                            .id(SharedString::from(format!(
                                "remote-screen-access-menu-{device_id}"
                            )))
                            .occlude()
                            .mt(px(4.0))
                            .w(px(264.0))
                            .p(px(6.0))
                            .gap(px(2.0))
                            .on_mouse_down_out(cx.listener(
                                |tab, _: &gpui::MouseDownEvent, _window, cx| {
                                    tab.remote_screen.access_menu_device = None;
                                    cx.notify();
                                },
                            ))
                            .child(control_item)
                            .child(view_item),
                    ),
            )
            .with_priority(3),
        )
    });

    div()
        .relative()
        .flex_shrink_0()
        .child(trigger)
        .children(popup)
        .into_any_element()
}

/// A row's title and line, with the muted value at its right end.
fn titled(t: &RemoteTokens, title: &'static str, line: String) -> AnyElement {
    v_flex()
        .flex_1()
        .min_w_0()
        .gap(px(3.0))
        .child(
            div()
                .text_size(px(14.0))
                .line_height(px(20.0))
                .text_color(hsla(t.foreground))
                .child(title),
        )
        .child(detail(t, line, true))
        .into_any_element()
}

fn value_text(t: &RemoteTokens, text: &'static str) -> AnyElement {
    div()
        .flex_shrink_0()
        .text_size(px(13.0))
        .line_height(px(18.57))
        .text_color(hsla(t.muted))
        .child(text)
        .into_any_element()
}

/// Whether this computer can capture its screen, in the words of its platform.
fn capture_row(tab: &RemoteTab, t: &RemoteTokens, cx: &mut Context<RemoteTab>) -> AnyElement {
    const TITLE: &str = "Screen capture permission";
    let Some(status) = tab.remote_screen.status.as_ref() else {
        return remote_row(
            titled(t, TITLE, "Checking this computer.".to_string()),
            None,
        );
    };
    if !status.helper_installed {
        return remote_row(
            titled(
                t,
                TITLE,
                "The screen helper is missing from this install. Install Ghostex again to add it."
                    .to_string(),
            ),
            Some(value_text(t, "Missing")),
        );
    }
    let (line, value, reset) = match status.platform.as_str() {
        "linux-wayland-wlroots" => (
            "Hyprland or Sway: the screen is captured directly.",
            "Ready",
            false,
        ),
        "linux-wayland-portal" if status.portal_token_saved => (
            "Your desktop's screen sharing permission is saved. Reset it to be asked again.",
            "Saved",
            true,
        ),
        "linux-wayland-portal" => (
            "Your desktop asks for screen sharing the first time a device connects.",
            "Asks on first connect",
            false,
        ),
        "linux-x11" => ("X11: the screen is captured directly.", "Ready", false),
        "macos" => match status.permissions {
            Some(permissions) => return mac_permissions_row(tab, t, permissions, cx),
            // An older gxserver can't check.
            None => (
                "macOS asks for Screen & System Audio Recording and Accessibility (Device Control and Data Access on macOS 27), under System Settings > Privacy & Security.",
                "Needs permission",
                false,
            ),
        },
        "windows" => ("The screen is captured directly.", "Ready", false),
        _ => ("This computer can share its screen.", "Ready", false),
    };
    let resetting = tab.remote_screen.resetting;
    let value = h_flex()
        .flex_shrink_0()
        .items_center()
        .gap(px(8.0))
        .child(value_text(t, value))
        .when(reset, |this| {
            this.child(compact_button(
                &t.p,
                "remote-screen-reset-permission",
                "Reset permission",
                resetting.then(|| spinner("remote-screen-reset-spinner", 12.0, t.muted, 800)),
                Look::Filled,
                24.0,
                12.0,
                None,
                resetting,
                None,
                |tab: &mut RemoteTab, _window, cx| tab.reset_remote_screen_permission(cx),
                cx,
            ))
        })
        .into_any_element();
    remote_row(titled(t, TITLE, line.to_string()), Some(value))
}

/// One entry back into the floating guide, even after the user closes it.
fn mac_permissions_row(
    tab: &RemoteTab,
    t: &RemoteTokens,
    permissions: ghostex_gx_protocol::remote_screen::RemoteScreenPermissions,
    cx: &mut Context<RemoteTab>,
) -> AnyElement {
    const TITLE: &str = "Screen capture permission";
    let Some(missing) = permissions.missing_words() else {
        return remote_row(
            titled(
                t,
                TITLE,
                "GhostexScreen may record the screen and use the mouse and keyboard.".to_string(),
            ),
            Some(value_text(t, "Ready")),
        );
    };
    let line = format!(
        "GhostexScreen needs {missing}. Drag its icon from the floating window into System Settings."
    );
    let button = compact_button(
        &t.p,
        "remote-screen-setup",
        "Set up permissions",
        None,
        Look::Filled,
        24.0,
        12.0,
        None,
        tab.remote_screen.asking,
        None,
        |tab: &mut RemoteTab, _window, cx| tab.ask_remote_screen_permission(cx),
        cx,
    );
    remote_row(titled(t, TITLE, line), Some(button.into_any_element()))
}

/// The devices answered with Always allow, each with Remove.
fn approved_devices_row(
    tab: &RemoteTab,
    t: &RemoteTokens,
    cx: &mut Context<RemoteTab>,
) -> AnyElement {
    let devices = tab
        .remote_screen
        .status
        .as_ref()
        .map(|status| status.approved_devices.clone())
        .unwrap_or_default();
    let mut list = v_flex().w_full().min_w_0().gap(px(6.0)).child(titled(
        t,
        "Always allowed devices",
        if devices.is_empty() {
            "None yet. A device you answer Always allow shows here.".to_string()
        } else {
            "These open the screen without asking. Remove one and it asks again.".to_string()
        },
    ));
    for device in devices {
        let removing = tab.remote_screen.removing.as_deref() == Some(device.device_id.as_str());
        let name = if device.device_name.trim().is_empty() {
            device.device_id.clone()
        } else {
            device.device_name.clone()
        };
        let device_id = device.device_id.clone();
        let access_menu = device_access_menu(tab, t, &device.device_id, device.access_level, cx);
        list = list.child(
            h_flex()
                .w_full()
                .min_w_0()
                .items_center()
                .gap(px(8.0))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .text_size(px(13.0))
                        .line_height(px(18.57))
                        .text_color(hsla(t.foreground))
                        .child(name),
                )
                .child(access_menu)
                .child(compact_button(
                    &t.p,
                    SharedString::from(format!("remote-screen-remove-{}", device.device_id)),
                    "Remove",
                    removing.then(|| spinner("remote-screen-remove-spinner", 12.0, t.muted, 800)),
                    Look::Filled,
                    24.0,
                    12.0,
                    None,
                    removing,
                    None,
                    move |tab: &mut RemoteTab, _window, cx| {
                        tab.remove_remote_screen_device(device_id.clone(), cx)
                    },
                    cx,
                )),
        );
    }
    div()
        .w_full()
        .px(px(12.0))
        .py(px(10.0))
        .child(list)
        .into_any_element()
}

/// The connected computers whose Open screen shows (`remoteMachineConnectStates`'s `remoteScreen`).
pub(super) fn read_open_machines(message: &Value) -> std::collections::HashSet<String> {
    read_machine_ids(message, "remoteScreen")
}

/// A list of machine ids in the app's `remoteMachineConnectStates` message.
pub(super) fn read_machine_ids(message: &Value, key: &str) -> std::collections::HashSet<String> {
    message
        .get(key)
        .and_then(Value::as_array)
        .map(|ids| {
            ids.iter()
                .filter_map(|id| id.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

/// "Remote screen" with Open screen in a connected computer's dialog, while that computer has
/// Remote screen on (Q665), or with Turn on while it is off there and lets you turn it on from here
/// (Q1513, CDXC:RemoteScreen 2026-12-14 in app/remote_screen_state.rs).
pub(super) fn open_screen_panel(
    tab: &RemoteTab,
    t: &RemoteTokens,
    machine_id: &str,
    name: &str,
    cx: &mut Context<RemoteTab>,
) -> Option<AnyElement> {
    if tab.connect_states.get(machine_id).map(String::as_str) != Some("connected") {
        return None;
    }
    if !tab.remote_screen_machines.contains(machine_id) {
        return turn_on_panel(tab, t, machine_id, cx);
    }
    let open_id = machine_id.to_string();
    Some(
        h_flex()
            .id("remote-machine-open-screen")
            .w_full()
            .min_w_0()
            .gap(px(12.0))
            .p(px(12.0))
            .items_center()
            .rounded(px(MODAL_RADIUS_CONTROL))
            .border_1()
            .border_color(hsla(t.edge(0.76)))
            .child(titled(
                t,
                "Remote screen",
                crate::app::remote_screen_state::remote_screen_permission_hint(machine_id, name)
                    .unwrap_or_else(|| {
                        "Opens this computer's screen in its own window.".to_string()
                    }),
            ))
            .child(compact_button(
                &t.p,
                "remote-machine-open-screen-button",
                "Open screen",
                Some(settings_icon(ICON_DEVICE_DESKTOP, 14.0, t.p.foreground).into_any_element()),
                Look::Filled,
                28.0,
                13.0,
                None,
                false,
                None,
                move |tab: &mut RemoteTab, _window, cx| {
                    tab.post(
                        json!({ "type": "openRemoteScreen", "machineId": open_id }),
                        cx,
                    );
                },
                cx,
            ))
            .into_any_element(),
    )
}

/// "Remote screen" with Turn on in a connected computer's dialog while it is off there.
fn turn_on_panel(
    tab: &RemoteTab,
    t: &RemoteTokens,
    machine_id: &str,
    cx: &mut Context<RemoteTab>,
) -> Option<AnyElement> {
    if !tab.remote_screen_off_machines.contains(machine_id) {
        return None;
    }
    let turning_on = tab.remote_screen_turning_on.contains(machine_id);
    let turn_on_id = machine_id.to_string();
    Some(
        h_flex()
            .id("remote-machine-turn-on-screen")
            .w_full()
            .min_w_0()
            .gap(px(12.0))
            .p(px(12.0))
            .items_center()
            .rounded(px(MODAL_RADIUS_CONTROL))
            .border_1()
            .border_color(hsla(t.edge(0.76)))
            .child(titled(
                t,
                "Remote screen",
                "Off on that computer. Turn it on to see and control its screen from here."
                    .to_string(),
            ))
            .child(compact_button(
                &t.p,
                "remote-machine-turn-on-screen-button",
                if turning_on {
                    "Turning on…"
                } else {
                    "Turn on"
                },
                Some(settings_icon(ICON_DEVICE_DESKTOP, 14.0, t.p.foreground).into_any_element()),
                Look::Filled,
                28.0,
                13.0,
                None,
                turning_on,
                None,
                move |tab: &mut RemoteTab, _window, cx| {
                    tab.post(
                        json!({ "type": "turnOnRemoteScreen", "machineId": turn_on_id }),
                        cx,
                    );
                },
                cx,
            ))
            .into_any_element(),
    )
}
