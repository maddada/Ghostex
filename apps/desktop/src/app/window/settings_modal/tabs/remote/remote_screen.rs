//! Settings > Devices > Remote screen: its switch; under "When this screen is shared" (only while
//! it is on) whether this computer can capture its screen, file transfers, agent access and the
//! devices that are always allowed; under "When you control another computer" its keys, the
//! clipboard and scrolling. Also the Open screen row in a connected computer's dialog.
//!
//! CDXC:RemoteScreen 2026-12-06 DECISION:
//! The user picked a section inside Settings > Devices for Remote screen's controls (Q664, option A
//! of the controls page), with the rows as drawn there: the switch, Screen capture
//! permission, File transfers, Allow agents to use this screen and the always allowed devices with
//! Remove. The rows under the switch hide while it is off (the Settings dependent-row rule). A
//! connected computer's dialog shows "Remote screen" with Open screen while that computer has
//! Remote screen on (Q665), and with Turn on while it is off there (Q1513, CDXC:RemoteScreen
//! 2026-12-14 in app/remote_screen_state.rs).
//! SEE-ALSO: apps/desktop/src/app/remote_screen_state.rs, server/src/remote_screen/endpoint.rs,
//! packages/settings-catalog/src/pages/remote.rs (`remote_screen`).

use super::super::super::super::native_modal_kit::*;
use super::super::super::catalog::SettingOption;
use super::super::super::fields::{
    RowCardTone, RowSpec, editor_row, reset_key, row_card, segmented_field, settings_icon,
    skeleton, toggle_field_with, with_row_card,
};
use super::super::super::search::{SectionSearch, should_show_setting};
use super::super::mac_permissions::{mac_permissions_listed, open_mac_permission};
use super::RemoteTab;
use super::style::*;
use super::your_devices::Answer;
#[cfg(not(ghostex_web))]
use crate::app::helpers::gpui_macos_version;
use ghostex_gx_protocol::mac_permissions::MacPermissionId;
use ghostex_gx_protocol::remote_screen::{MacosVersion, RemoteScreenStatus, macos_privacy_names};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement as _, Styled as _,
    div, px,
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
const SHARE_CLIPBOARD: &str = "remoteScreenShareClipboard";
const REVERSE_MOUSE: &str = "remoteScreenReverseMouseScroll";
const REVERSE_TRACKPAD: &str = "remoteScreenReverseTrackpadScroll";
/// The always allowed devices, for their skeletons (`SettingsStore::skeleton_rows`).
const ALLOWED: &str = "remote screen/allowed";
/// How many permissions macOS didn't give, for the lines under Permissions while they are to come.
const NOT_GIVEN: &str = "remote screen/permissions not given";

/// What opening a window-linked to-do notification shows on the phone (`remoteScreenNotificationTarget`).
const NOTIFICATION_TARGETS: [(&str, &str); 2] = [
    ("That window", "windowOnly"),
    ("Whole screen", "fullDisplayZoom"),
];

/// The Picture while things move choices (server/src/remote_screen/gate.rs `Quality`).
const QUALITIES: [(&str, &str); 3] = [
    ("Sharp", "sharp"),
    ("Balanced", "balanced"),
    ("Smooth", "smooth"),
];

/// What the page keeps about Remote screen on this computer.
#[derive(Default)]
pub(crate) struct RemoteScreenView {
    /// `/api/remoteScreenStatus`, read with the page's slow refresh.
    pub(super) status: Option<RemoteScreenStatus>,
    /// Why it couldn't be read the last time.
    pub(super) unread: Option<String>,
    /// The always allowed device whose Remove is on its way.
    pub(super) removing: Option<String>,
    pub(super) resetting: bool,
    /// The host is opening the shared permission guide.
    pub(super) asking: bool,
    pub(super) guide_error: Option<String>,
    /// Why the last Remove did not work.
    pub(super) error: Option<String>,
    /// Why the last Reset permission did not work.
    pub(super) reset_error: Option<String>,
}

impl RemoteTab {
    /// A setting's switch, as the settings file has it (gxserver's default when unset: File
    /// transfers, Sound and Share the clipboard start on, server/src/remote_screen/gate.rs).
    fn remote_screen_switch(&self, key: &str, cx: &gpui::App) -> bool {
        self.store
            .read(cx)
            .value(key)
            .as_bool()
            .unwrap_or(matches!(key, FILE_TRANSFER | SOUND | SHARE_CLIPBOARD))
    }

    /// A choice's saved value, or `unset` while it holds none this version knows.
    fn remote_screen_choice(
        &self,
        key: &str,
        choices: &[(&str, &str)],
        unset: &str,
        cx: &gpui::App,
    ) -> String {
        let value = self.store.read(cx).value(key);
        value
            .as_str()
            .filter(|value| choices.iter().any(|(_, known)| known == value))
            .unwrap_or(unset)
            .to_string()
    }

    fn set_remote_screen_choice(
        &mut self,
        key: &'static str,
        value: String,
        cx: &mut Context<Self>,
    ) {
        let mut patch = serde_json::Map::new();
        patch.insert(key.to_string(), json!(value));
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
    }

    /// Reads this computer's Remote screen status (the page's slow refresh and after a change).
    pub(super) fn refresh_remote_screen(&mut self, cx: &mut Context<Self>) {
        if !self.rpc_available(cx) {
            return;
        }
        self.rpc(
            "/api/remoteScreenStatus",
            json!({}),
            TIMEOUT,
            cx,
            |this, answer, cx| {
                let status: Result<RemoteScreenStatus, String> = answer
                    .and_then(|value| serde_json::from_value(value).map_err(|e| e.to_string()));
                this.remote_screen.unread = status.as_ref().err().cloned();
                if status.is_err() {
                    this.unread.insert(Answer::Screen);
                }
                if let Ok(status) = status {
                    this.remember_rows(ALLOWED, status.approved_devices.len(), cx);
                    if let Some(given) = status.permissions {
                        let given = [given.screen_recording, given.accessibility];
                        let missing = given.iter().filter(|given| !**given).count();
                        this.remember_rows(NOT_GIVEN, missing, cx);
                    }
                    this.remote_screen.status = Some(status);
                    this.answered(Answer::Screen);
                    this.refresh_remote_screen_mic_if_shown(cx);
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
                        this.scroll_to("remoteScreen", cx);
                    }
                }
                cx.notify();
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

    fn download_remote_screen_helper(&mut self, cx: &mut Context<Self>) {
        self.rpc(
            "/api/remoteScreenDownloadHelper",
            json!({}),
            TIMEOUT,
            cx,
            |this, _answer, cx| this.refresh_remote_screen(cx),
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

/// What the page may remember of `status`: the fields it draws and no others. `None` while somebody
/// uses the screen, which may be over the next time. The page then waits for the answer.
pub(super) fn status_to_keep(status: &RemoteScreenStatus) -> Option<RemoteScreenStatus> {
    let in_use = status.running || status.agent_active;
    (!in_use).then(|| RemoteScreenStatus {
        enabled: status.enabled,
        helper_installed: status.helper_installed,
        helper_download: status.helper_download.clone(),
        platform: status.platform.clone(),
        portal_token_saved: status.portal_token_saved,
        permissions: status.permissions,
        macos_version: status.macos_version.clone(),
        approved_devices: status.approved_devices.clone(),
        ..Default::default()
    })
}

/// Who sees or uses the screen right now, under its switch; `None` while nobody does.
fn in_use_line(tab: &RemoteTab) -> Option<String> {
    let status = tab.remote_screen.status.as_ref()?;
    if status.running {
        let primary = status
            .viewer_name
            .clone()
            .filter(|name| !name.trim().is_empty())
            .unwrap_or_else(|| ghostex_i18n::tr("another device").to_string());
        let others = (status.viewer_count as usize).saturating_sub(1);
        return Some(match others {
            0 => ghostex_i18n::tr_args("Shared with {name}", &[("name", &primary)]),
            1 => ghostex_i18n::tr_args("Shared with {name} and 1 other", &[("name", &primary)]),
            n => ghostex_i18n::tr_args(
                "Shared with {name} and {count} others",
                &[("name", &primary), ("count", &n.to_string())],
            ),
        });
    }
    status
        .agent_active
        .then(|| "An agent is using it".to_string())
}

/// The page's groups: the switch, then what counts when this screen is shared (only while it is
/// on), then what counts when this computer controls another one.
///
/// CDXC:Settings 2026-12-27 DECISION: the user asked for this page to look "nicer like rest of settings"; the main switch comes first, and what only matters when this screen is shared sits apart from what matters when you control another computer.
pub(super) fn remote_screen_sections(
    tab: &mut RemoteTab,
    t: &RemoteTokens,
    search: &SectionSearch,
    cx: &mut Context<RemoteTab>,
) -> Vec<AnyElement> {
    let enabled = tab.remote_screen_switch(ENABLED, cx);
    // Always there, also when a search finds a row that hides while this is off.
    let mut main = RowSpec::new(SCREEN_SWITCH).description(SCREEN_SWITCH_INFO);
    // Beside the title: somebody can start or stop at any time, and a line of its own would push
    // the page each time.
    if let Some(line) = in_use_line(tab).filter(|_| enabled) {
        main = main.readout(on_screen(line));
    }
    let mut main_rows = vec![switch_row(tab, t, ENABLED, main, cx)];
    // The rows under the switch hide while it is off (AGENTS.md, dependent Settings rows).
    let shared_rows = if enabled {
        shared_rows(tab, t, search, cx)
    } else {
        main_rows.extend(super::remote_screen_mic::installed_microphone_row(
            tab, t, cx,
        ));
        Vec::new()
    };
    let viewing_rows = viewing_rows(tab, t, search, cx);
    [
        devices_section(t, "", None, None, main_rows),
        devices_section(t, "When this screen is shared", None, None, shared_rows),
        devices_section(
            t,
            "When you control another computer",
            None,
            None,
            viewing_rows,
        ),
    ]
    .into_iter()
    .flatten()
    .collect()
}

/// Whether this computer is a Mac: as it says itself, and until then as the app knows. The preview
/// program shows a Mac's page anywhere.
pub(super) fn on_a_mac(tab: &RemoteTab, cx: &gpui::App) -> bool {
    if let Some(status) = &tab.remote_screen.status {
        return status.platform == "macos";
    }
    let preview = tab.store.read(cx).request().preview_state.as_deref();
    let of_another = |state: &str| state.ends_with("-linux") || state.ends_with("-windows");
    cfg!(target_os = "macos")
        || preview.is_some_and(|state| {
            state == "remote-screen"
                || state.starts_with("remote-screen-mac")
                || (state.starts_with("remote-screen-mic-") && !of_another(state))
        })
}

/// The one name of the switch, on Your devices and on this page.
const SCREEN_SWITCH: &str = "Show this screen on my other devices";
const SCREEN_SWITCH_INFO: &str = "Your other computers and phone can view and control this screen. It turns on by itself when one of your computers connects to this one, unless you turned it off. A new phone asks first.";

/// The switch on Your devices, which turns the page above on and off.
pub(super) fn screen_switch(
    tab: &RemoteTab,
    t: &RemoteTokens,
    cx: &mut Context<RemoteTab>,
) -> AnyElement {
    let line = match in_use_line(tab) {
        _ if !tab.remote_screen_switch(ENABLED, cx) => {
            "Once it’s on, its settings get a page of their own at the left.".into()
        }
        Some(line) => on_screen(line),
        None => "Its settings are under Remote screen at the left.".into(),
    };
    let spec = RowSpec::new(SCREEN_SWITCH)
        .description(SCREEN_SWITCH_INFO)
        .hint(line);
    switch_row(tab, t, ENABLED, spec, cx)
}

/// The rows that count while this screen is shared.
fn shared_rows(
    tab: &mut RemoteTab,
    t: &RemoteTokens,
    search: &SectionSearch,
    cx: &mut Context<RemoteTab>,
) -> Vec<AnyElement> {
    let shown = |key: &str| should_show_setting(search, key, None);
    let mut rows = Vec::new();
    if shown("remoteScreenCapture") {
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
        if let Some(row) = capture_row(tab, t, cx) {
            rows.push(with_row_card(row, guide_card.or(reset_card)));
        }
    }
    if shown(QUALITY) {
        rows.push(choice_row(
            tab,
            t,
            QUALITY,
            RowSpec::new("Picture while things move").description(
                "How viewers see this screen while you scroll or move a window. Sharp keeps text readable at up to 15 frames a second. Balanced goes up to 60 on a fast connection and 30 on a slower one. Smooth always goes up to 60, but text can turn blocky on a slow connection.",
            ),
            &QUALITIES,
            "balanced",
            cx,
        ));
    }
    if shown(SOUND) {
        rows.push(switch_row(
            tab,
            t,
            SOUND,
            RowSpec::new("Sound").description(
                "Viewers can hear this computer. Nothing is captured until one turns sound on.",
            ),
            cx,
        ));
    }
    if shown(super::remote_screen_mic::MIC_SETTING) || shown("remoteScreenMicDriver") {
        rows.extend(super::remote_screen_mic::remote_screen_mic_rows(tab, t, cx));
    }
    if shown(CLIPBOARD) {
        rows.push(switch_row(
            tab,
            t,
            CLIPBOARD,
            RowSpec::new("Clipboard on phones").description(
                "Phones can copy and paste with this computer. The phone shows the text and asks each time.",
            ),
            cx,
        ));
    }
    if shown(FILE_TRANSFER) {
        rows.push(switch_row(
            tab,
            t,
            FILE_TRANSFER,
            RowSpec::new("File transfers")
                .description("Viewers can send and download files while connected."),
            cx,
        ));
    }
    if shown(AGENT_ACCESS) {
        rows.push(switch_row(
            tab,
            t,
            AGENT_ACCESS,
            RowSpec::new("Allow agents to use this screen")
                .description("Agents can take screenshots and click when you ask."),
            cx,
        ));
    }
    // One window can be shown alone only on a Mac (server/src/remote_screen/windows.rs).
    if on_a_mac(tab, cx) && shown(NOTIFICATION_TARGET) {
        rows.push(choice_row(
            tab,
            t,
            NOTIFICATION_TARGET,
            RowSpec::new("Opened from a notification").description(
                "What your phone shows when you tap a to-do about one window: only that window, or the whole screen zoomed to it.",
            ),
            &NOTIFICATION_TARGETS,
            "windowOnly",
            cx,
        ));
    }
    if shown(LOCK_ON_END) {
        rows.push(switch_row(
            tab,
            t,
            LOCK_ON_END,
            RowSpec::new("Lock this computer when sharing ends")
                .description("Locks the screen when the last viewer leaves."),
            cx,
        ));
    }
    if shown("remoteScreenApprovedDevices") {
        rows.extend(approved_device_rows(tab, t, cx));
    }
    rows
}

/// The rows about viewing another computer from this one. The switch is about sharing
/// this one, so they show while it is off too (CDXC:RemoteScreen 2026-12-24 in
/// app/window/remote_screen/scroll_direction.rs, 2026-12-27 in key_map.rs beside it).
fn viewing_rows(
    tab: &RemoteTab,
    t: &RemoteTokens,
    search: &SectionSearch,
    cx: &mut Context<RemoteTab>,
) -> Vec<AnyElement> {
    let shown = |key: &str| should_show_setting(search, key, None);
    let mut rows = Vec::new();
    // A web page is not where the keys are chosen: they belong to the computer viewed from.
    #[cfg(not(ghostex_web))]
    if shown("remoteScreenKeys") {
        rows.push(super::remote_screen_keys::keys_row(tab, t, cx));
    }
    for (key, title, help) in [
        (
            SHARE_CLIPBOARD,
            "Share the clipboard",
            "Copy on one computer, paste on the other, while a screen is open. Off on either computer turns it off for both.",
        ),
        (
            REVERSE_MOUSE,
            "Reverse mouse scrolling",
            "Flips the mouse wheel on the computer you control.",
        ),
        (
            REVERSE_TRACKPAD,
            "Reverse trackpad scrolling",
            "Flips two-finger scrolling on the computer you control. A Magic Mouse counts as a trackpad.",
        ),
    ] {
        if shown(key) {
            let spec = RowSpec::new(title).description(help);
            rows.push(switch_row(tab, t, key, spec, cx));
        }
    }
    rows
}

/// A Remote screen setting's switch, pressed anywhere on the row.
fn switch_row(
    tab: &RemoteTab,
    t: &RemoteTokens,
    key: &'static str,
    spec: RowSpec,
    cx: &mut Context<RemoteTab>,
) -> AnyElement {
    let on = tab.remote_screen_switch(key, cx);
    toggle_field_with(
        &t.p,
        key,
        spec.keyed(&tab.store.read(cx).values(), key),
        on,
        Some(reset_key(key)),
        move |tab: &mut RemoteTab, next, _window, cx| tab.set_remote_screen_switch(key, next, cx),
        cx,
    )
}

/// A Remote screen setting with a few named choices (`(label, saved value)`).
#[allow(clippy::too_many_arguments)]
fn choice_row(
    tab: &RemoteTab,
    t: &RemoteTokens,
    key: &'static str,
    spec: RowSpec,
    choices: &[(&str, &str)],
    unset: &str,
    cx: &mut Context<RemoteTab>,
) -> AnyElement {
    let selected = tab.remote_screen_choice(key, choices, unset, cx);
    let options: Vec<SettingOption> = choices
        .iter()
        .map(|(label, value)| SettingOption {
            label: label.to_string(),
            value: value.to_string(),
        })
        .collect();
    segmented_field(
        &t.p,
        key,
        spec.keyed(&tab.store.read(cx).values(), key),
        Some(reset_key(key)),
        &options,
        Some(&selected),
        None,
        move |tab: &mut RemoteTab, value, _window, cx| tab.set_remote_screen_choice(key, value, cx),
        cx,
    )
}

/// The title and line of a panel in a connected computer's dialog.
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
                .child(crate::app::window::native_modal_kit::tr_text(title)),
        )
        .child(detail(t, line, true))
        .into_any_element()
}

/// Whether this computer can capture its screen, in the words of its platform. `None` until the part
/// that does it is asked for (`helper_part_row`).
fn capture_row(
    tab: &RemoteTab,
    t: &RemoteTokens,
    cx: &mut Context<RemoteTab>,
) -> Option<AnyElement> {
    const ID: &str = "remoteScreenCapture";
    const TITLE: &str = "Screen capture permission";
    const DIRECTLY: &str = "The screen is captured directly.";
    let Some(status) = tab.remote_screen.status.as_ref() else {
        if on_a_mac(tab, cx) {
            return Some(mac_permissions_row(tab, t, None, cx));
        }
        let spec = RowSpec::new(TITLE).description(DIRECTLY).coming(true);
        let value = value_text(t, "Ready").into_any_element();
        return Some(editor_row(&t.p, ID, spec, value));
    };
    if let Some(download) = status.helper_download.as_ref() {
        // A failure from before sharing was switched off is no fault of a feature that is off.
        let shown = match download.phase.as_str() {
            "waiting" => false,
            "failed" => status.enabled,
            _ => true,
        };
        return shown.then(|| helper_part_row(t, download, cx));
    }
    if !status.helper_installed {
        return Some(editor_row(
            &t.p,
            ID,
            RowSpec::new(TITLE).hint(
                "The screen helper is missing from this install. Install Ghostex again to add it.",
            ),
            value_text(t, "Missing").into_any_element(),
        ));
    }
    let (help, value, reset) = match status.platform.as_str() {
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
        "macos" => {
            if let Some(permissions) = status.permissions {
                return Some(mac_permissions_row(tab, t, Some(permissions), cx));
            }
            // An older gxserver can't check.
            let names = macos_privacy_names(macos_here(tab));
            let both = rows_in_words(&[names.screen_recording, names.accessibility])?;
            let help = ghostex_i18n::tr_args(
                "macOS asks for {permission}, under System Settings > Privacy & Security.",
                &[("permission", &both)],
            );
            let value = value_text(t, "Needs permission").into_any_element();
            return Some(info_row(t, ID, TITLE, help, value));
        }
        "windows" => (DIRECTLY, "Ready", false),
        _ => ("This computer can share its screen.", "Ready", false),
    };
    let value = h_flex()
        .flex_shrink_0()
        .items_center()
        .gap(px(12.0))
        .child(value_text(t, value))
        .when(reset, |this| {
            this.child(row_button(
                t,
                "remote-screen-reset-permission",
                "Reset permission",
                tab.remote_screen.resetting,
                tab.waits_for(Answer::Screen, cx),
                None,
                |tab: &mut RemoteTab, _window, cx| tab.reset_remote_screen_permission(cx),
                cx,
            ))
        })
        .into_any_element();
    Some(info_row(t, ID, TITLE, help, value))
}

/// The macOS of the computer whose page this is. Before its first answer the app knows its own.
fn macos_here(tab: &RemoteTab) -> Option<MacosVersion> {
    let status = tab.remote_screen.status.as_ref();
    status
        .and_then(|status| MacosVersion::parse(status.macos_version.as_deref()?))
        .or_else(gpui_macos_version)
}

/// A browser can't read it.
#[cfg(ghostex_web)]
fn gpui_macos_version() -> Option<MacosVersion> {
    None
}

/// Rows of Privacy & Security in the app's language; `None` without any.
fn rows_in_words(rows: &[&str]) -> Option<String> {
    let (last, first) = rows.split_last()?;
    let last = ghostex_i18n::tr(last);
    Some(match first {
        [] => last.to_string(),
        [first, ..] => {
            let first = ghostex_i18n::tr(first);
            ghostex_i18n::tr_args("{a} and {b}", &[("a", first), ("b", last)])
        }
    })
}

/// The line beside another computer's Open screen while its macOS doesn't let GhostexScreen do
/// everything, in the app's language.
#[cfg(not(ghostex_web))]
pub(crate) fn still_needs(
    permissions: ghostex_gx_protocol::remote_screen::RemoteScreenPermissions,
    macos: Option<MacosVersion>,
    name: &str,
) -> Option<String> {
    let permission = rows_in_words(&permissions.missing_rows(macos))?;
    let named = [("name", name), ("permission", permission.as_str())];
    Some(if permissions.screen_recording {
        ghostex_i18n::tr_args(
            "{name} still needs {permission} turned on for GhostexScreen, in System Settings > Privacy & Security on {name}. Until then you can see it but not control it.",
            &named,
        )
    } else {
        ghostex_i18n::tr_args(
            "{name} still needs {permission} turned on for GhostexScreen, in System Settings > Privacy & Security on {name}. Until then you can't see its screen.",
            &named,
        )
    })
}

/// How the screen sharing part of this computer is doing, in the app's language.
fn part_says(download: &ghostex_gx_protocol::remote_screen::RemoteScreenHelperDownload) -> String {
    use ghostex_gx_protocol::download_failure::DownloadFailureReason;
    match download.phase.as_str() {
        "downloading" => ghostex_i18n::tr_args(
            "The screen sharing part is loading on this computer ({percent}%).",
            &[("percent", &download.percent.unwrap_or(0).to_string())],
        ),
        "installing" => {
            ghostex_i18n::tr("The screen sharing part is loading on this computer.").to_string()
        }
        "failed" => ghostex_i18n::tr_args(
            "The screen sharing part didn't download on this computer. {reason}",
            &[(
                "reason",
                ghostex_i18n::tr(
                    DownloadFailureReason::from_code(download.reason.as_deref())
                        .sentence_without_details(),
                ),
            )],
        ),
        _ => ghostex_i18n::tr(
            "The screen sharing part loads on this computer the first time its screen is opened.",
        )
        .to_string(),
    }
}

/// The part of Ghostex that shares the screen, while it is on its way or didn't come (it loads on
/// first use: CDXC:FirstUseParts 2026-12-26 in packages/first-use/src/lib.rs).
fn helper_part_row(
    t: &RemoteTokens,
    download: &ghostex_gx_protocol::remote_screen::RemoteScreenHelperDownload,
    cx: &mut Context<RemoteTab>,
) -> AnyElement {
    let view = cx.entity().downgrade();
    let mark = part_mark(
        "remote-screen-helper-part",
        &PartMark {
            says: part_says(download),
            failed: download.phase == "failed",
        },
        16.0,
        hsla(t.muted),
        hsla(t.p.destructive),
        move |_, cx| {
            let _ = view.update(cx, |tab, cx| tab.download_remote_screen_helper(cx));
        },
    );
    editor_row(
        &t.p,
        "remoteScreenCapture",
        RowSpec::new("Screen sharing part"),
        mark,
    )
}

/// What macOS lets GhostexScreen do, with Open on Settings > System > Permissions, where it is
/// allowed (CDXC:MacPermissions 2026-12-24 in packages/gx-protocol/src/mac_permissions.rs).
/// `permissions`: none while they are still to come.
fn mac_permissions_row(
    tab: &RemoteTab,
    t: &RemoteTokens,
    permissions: Option<ghostex_gx_protocol::remote_screen::RemoteScreenPermissions>,
    cx: &mut Context<RemoteTab>,
) -> AnyElement {
    let comes = permissions.is_none();
    let likely = permissions.unwrap_or_else(|| {
        let missing = tab.store.read(cx).skeleton_rows(NOT_GIVEN, 0);
        ghostex_gx_protocol::remote_screen::RemoteScreenPermissions {
            screen_recording: missing < 2,
            accessibility: missing < 1,
        }
    });
    let missing = rows_in_words(&likely.missing_rows(macos_here(tab)));
    let spec = RowSpec::new("Permissions");
    let (spec, value) = match &missing {
        Some(missing) => {
            let hint = ghostex_i18n::tr_args(
                "macOS doesn't allow {permission} for GhostexScreen yet.",
                &[("permission", missing)],
            );
            let value = value_text(t, "Not allowed");
            if comes {
                (spec.hint_coming(hint), skeleton(&t.p, value))
            } else {
                (spec.hint(hint), value)
            }
        }
        None if comes => (spec, skeleton(&t.p, value_text(t, "Allowed"))),
        None => (
            spec.description(
                "macOS lets GhostexScreen record the screen and use the mouse and keyboard.",
            ),
            value_text(t, "Allowed"),
        ),
    };
    let button = if mac_permissions_listed(tab.store.read(cx)) {
        Some(row_button(
            t,
            "remote-screen-mac-permissions",
            "Open",
            false,
            false,
            None,
            |tab: &mut RemoteTab, _window, cx| {
                open_mac_permission(&tab.store, MacPermissionId::RemoteScreen, cx)
            },
            cx,
        ))
    } else {
        // A web page of this Mac has no Permissions page; the steps open on the Mac itself.
        missing.is_some().then(|| {
            let button = row_button(
                t,
                "remote-screen-setup",
                "Set up permissions",
                false,
                tab.remote_screen.asking,
                None,
                |tab: &mut RemoteTab, _window, cx| tab.ask_remote_screen_permission(cx),
                cx,
            );
            if comes {
                skeleton(&t.p, button).into_any_element()
            } else {
                button
            }
        })
    };
    let end = h_flex()
        .flex_shrink_0()
        .items_center()
        .gap(px(12.0))
        .child(value)
        .children(button);
    editor_row(&t.p, "remoteScreenCapture", spec, end.into_any_element())
}

/// Always allowed devices, then each device answered with Always allow, with Remove.
fn approved_device_rows(
    tab: &RemoteTab,
    t: &RemoteTokens,
    cx: &mut Context<RemoteTab>,
) -> Vec<AnyElement> {
    let status = tab.remote_screen.status.as_ref();
    let to_come = match status {
        Some(_) => 0,
        None => tab.store.read(cx).skeleton_rows(ALLOWED, 0),
    };
    let devices = status
        .map(|status| status.approved_devices.clone())
        .unwrap_or_default();
    let count = match devices.len() {
        0 if to_come > 0 => to_come.to_string(),
        0 => "None yet".to_string(),
        count => count.to_string(),
    };
    let count = value_text(t, count);
    let count = if status.is_some() {
        count
    } else {
        skeleton(&t.p, count)
    };
    let remove_card = tab.remote_screen.error.clone().map(|error| {
        row_card(
            "remote-screen-remove-error",
            RowCardTone::Error,
            "Couldn't remove the device",
        )
        .body("Ghostex couldn't remove it from the always allowed devices. Try again.")
        .detail(Some(error))
        .render(&t.p)
    });
    let mut rows = vec![with_row_card(
        info_row(
            t,
            "remoteScreenApprovedDevices",
            "Always allowed devices",
            "The devices you answered Always allow. They open the screen without asking; remove one and it asks again.",
            count.into_any_element(),
        ),
        remove_card,
    )];
    for index in 0..to_come {
        let remove = row_button(
            t,
            format!("remote-screen-remove-to-come-{index}"),
            "Remove",
            false,
            false,
            None,
            |_: &mut RemoteTab, _window, _cx| {},
            cx,
        );
        let id = format!("remote-screen-device-to-come-{index}");
        rows.push(editor_row(
            &t.p,
            id,
            RowSpec::coming_row(index).dependent(),
            remove,
        ));
    }
    for device in devices {
        let removing = tab.remote_screen.removing.as_deref() == Some(device.device_id.as_str());
        let name = if device.device_name.trim().is_empty() {
            device.device_id.clone()
        } else {
            device.device_name.clone()
        };
        let device_id = device.device_id.clone();
        rows.push(editor_row(
            &t.p,
            format!("remote-screen-device-{}", device.device_id),
            RowSpec::new(on_screen(name)).dependent(),
            row_button(
                t,
                format!("remote-screen-remove-{}", device.device_id),
                "Remove",
                removing,
                tab.waits_for(Answer::Screen, cx),
                None,
                move |tab: &mut RemoteTab, _window, cx| {
                    tab.remove_remote_screen_device(device_id.clone(), cx)
                },
                cx,
            ),
        ));
    }
    rows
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

#[cfg(test)]
mod remembered_tests {
    use super::*;

    #[test]
    fn only_what_the_page_draws_is_remembered_and_nothing_of_a_running_view() {
        let mut status: RemoteScreenStatus = serde_json::from_value(json!({
            "enabled":true,"helperInstalled":true,"platform":"macos","viewerDeviceId":"device-1",
            "viewers":[{"leaseId":"lease-1","deviceName":"Phone","startedAtMs":1,"expiresAtMs":2}],
            "approvedDevices":[{"deviceId":"device-2","deviceName":"Tablet","approvedAtMs":1}],
        }))
        .unwrap();
        let kept = status_to_keep(&status).unwrap();
        assert_eq!(kept.approved_devices[0].device_name, "Tablet");
        assert_eq!(kept.platform, "macos");
        let all = serde_json::to_string(&kept).unwrap();
        assert!(!all.contains("lease-1") && !all.contains("device-1"));
        status.running = true;
        assert!(status_to_keep(&status).is_none());
    }
}
