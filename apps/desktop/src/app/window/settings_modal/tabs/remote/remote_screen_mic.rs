//! Phone microphone settings row and the Ghostex Microphone row under it, for Settings > Devices >
//! Remote screen.
//!
//! Renders right after Sound while Remote screen is enabled:
//! - "Phone microphone" switch (`remoteScreenMic`, off by default).
//! - Indented "↳ Ghostex Microphone" dependent row, only while Phone microphone is on, or while the
//!   driver is still installed on a Mac (then with Remove alone):
//!   - macOS: Install / Restart sound (when installed on disk but Core Audio has not loaded it) / Ready + Remove
//!     / Update with spinner while the administrator prompt runs.
//!   - Linux: Ready (PipeWire source created automatically per session, no button).
//!   - Windows: Ready, or Set up opening the virtual audio cable link.
//!   - Warning or error card beneath the row if Core Audio still needs a reload or an action fails.

use super::super::super::super::native_modal_kit::*;
use super::super::super::fields::{RowCardTone, row_card};
use super::RemoteTab;
use super::remote_screen::remote_row_with_card;
use super::style::*;
use ghostex_gx_protocol::remote_screen::RemoteScreenMicDriver;
use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement as _, Styled as _,
    div, px,
};
use gpui_component::{h_flex, v_flex};
use serde::Deserialize;
use serde_json::json;
use std::time::Duration;

pub(super) const MIC_SETTING: &str = "remoteScreenMic";
const STATUS_TIMEOUT: Duration = Duration::from_secs(10);
/// Install/reload/uninstall waits on the user's macOS administrator password dialog.
const DRIVER_ACTION_TIMEOUT: Duration = Duration::from_secs(180);

const INSTALLED_NEEDS_RELOAD_LINE: &str =
    "Restart sound to finish. Calls and music stop for a moment.";
const ACTION_FAILED_LINE: &str = "Ghostex couldn't finish changing the microphone. Try again.";
/// gxserver's answer while an earlier action still waits for the administrator password
/// (server/src/remote_screen/endpoint/microphone.rs), also shown when this page stops waiting.
const PASSWORD_WAITING_LINE: &str = "Already waiting for your password on this computer.";

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct MicActionResponse {
    outcome: String,
    message: String,
    status: Option<RemoteScreenMicDriver>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum MicDriverBusy {
    Installing,
    Reloading,
    Removing,
}

#[derive(Clone)]
pub(super) struct MicDriverNotice {
    pub(super) tone: RowCardTone,
    pub(super) title: String,
    pub(super) body: String,
    pub(super) detail: Option<String>,
}

/// View state owned by [`RemoteTab`] for the Phone microphone driver row.
#[derive(Default)]
pub(crate) struct RemoteScreenMicView {
    pub(super) driver: Option<RemoteScreenMicDriver>,
    pub(super) busy: Option<MicDriverBusy>,
    /// Inline warning or error card beneath the driver row.
    pub(super) notice: Option<MicDriverNotice>,
}

impl RemoteTab {
    fn remote_screen_mic_switch(&self, cx: &gpui::App) -> bool {
        self.store
            .read(cx)
            .value(MIC_SETTING)
            .as_bool()
            .unwrap_or(false)
    }

    fn set_remote_screen_mic_switch(&mut self, on: bool, cx: &mut Context<Self>) {
        let mut patch = serde_json::Map::new();
        patch.insert(MIC_SETTING.to_string(), json!(on));
        self.store.update(cx, |store, cx| {
            store.apply_patch(patch, "settings:control", cx)
        });
        if on {
            self.refresh_remote_screen_mic(cx);
        }
    }

    /// The page's slow refresh of the microphone row: only while the row shows. Reading it starts
    /// other programs (PowerShell on Windows, pactl on Linux). A Mac is read once with the switches
    /// off, to know whether the driver is still installed.
    pub(super) fn refresh_remote_screen_mic_if_shown(&mut self, cx: &mut Context<Self>) {
        let shown = self
            .store
            .read(cx)
            .value(super::remote_screen::ENABLED)
            .as_bool()
            .unwrap_or(false)
            && self.remote_screen_mic_switch(cx);
        let mac = self
            .remote_screen
            .status
            .as_ref()
            .is_some_and(|status| status.platform == "macos");
        if shown || (mac && self.remote_screen_mic.driver.is_none()) {
            self.refresh_remote_screen_mic(cx);
        }
    }

    /// Reads `/api/remoteScreenMicStatus` for the host computer.
    pub(super) fn refresh_remote_screen_mic(&mut self, cx: &mut Context<Self>) {
        if !self.rpc_available(cx) {
            return;
        }
        self.rpc(
            "/api/remoteScreenMicStatus",
            json!({}),
            STATUS_TIMEOUT,
            cx,
            |this, answer, cx| {
                if let Ok(driver) = answer.and_then(|value| {
                    serde_json::from_value::<RemoteScreenMicDriver>(value)
                        .map_err(|e| e.to_string())
                }) {
                    // Only clear an existing warning/error notice when the driver transitions from
                    // not-loaded to loaded; otherwise a failed Update/Remove over an already-loaded
                    // driver would have its error card immediately wiped by the post-action refresh.
                    let became_loaded = !this
                        .remote_screen_mic
                        .driver
                        .as_ref()
                        .is_some_and(|prev| prev.driver_loaded)
                        && driver.driver_loaded;
                    if became_loaded {
                        this.remote_screen_mic.notice = None;
                    }
                    this.remote_screen_mic.driver = Some(driver);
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

    fn run_mic_driver_action(
        &mut self,
        endpoint: &'static str,
        busy: MicDriverBusy,
        error_title: &'static str,
        cx: &mut Context<Self>,
    ) {
        if self.remote_screen_mic.busy.is_some() {
            return;
        }
        self.remote_screen_mic.busy = Some(busy);
        self.remote_screen_mic.notice = None;
        cx.notify();
        self.rpc(
            endpoint,
            json!({}),
            DRIVER_ACTION_TIMEOUT,
            cx,
            move |this, answer, cx| {
                this.remote_screen_mic.busy = None;
                match answer {
                    Ok(value) => match serde_json::from_value::<MicActionResponse>(value) {
                        Ok(resp) => {
                            if let Some(status) = resp.status {
                                this.remote_screen_mic.driver = Some(status);
                            }
                            if resp.outcome == "reloadNeeded" {
                                this.remote_screen_mic.notice = Some(MicDriverNotice {
                                    tone: RowCardTone::Warning,
                                    title: "Ghostex Microphone is installed".to_string(),
                                    body: "Restart this Mac to finish.".to_string(),
                                    detail: None,
                                });
                            } else if resp.outcome == "failed" {
                                this.remote_screen_mic.notice = Some(MicDriverNotice {
                                    tone: RowCardTone::Error,
                                    title: error_title.to_string(),
                                    body: ACTION_FAILED_LINE.to_string(),
                                    detail: (!resp.message.trim().is_empty())
                                        .then_some(resp.message),
                                });
                            }
                        }
                        Err(err) => {
                            this.remote_screen_mic.notice = Some(MicDriverNotice {
                                tone: RowCardTone::Error,
                                title: error_title.to_string(),
                                body: ACTION_FAILED_LINE.to_string(),
                                detail: Some(err.to_string()),
                            });
                        }
                    },
                    // The password dialog is still open, here or from an earlier click.
                    Err(err)
                        if err == PASSWORD_WAITING_LINE
                            || err.contains("sent no answer within")
                            || err.contains("timed out") =>
                    {
                        this.remote_screen_mic.notice = Some(MicDriverNotice {
                            tone: RowCardTone::Warning,
                            title: "Waiting for your password".to_string(),
                            body: PASSWORD_WAITING_LINE.to_string(),
                            detail: None,
                        });
                        this.refresh_remote_screen_mic(cx);
                    }
                    Err(err) => {
                        this.remote_screen_mic.notice = Some(MicDriverNotice {
                            tone: RowCardTone::Error,
                            title: error_title.to_string(),
                            body: ACTION_FAILED_LINE.to_string(),
                            detail: Some(err),
                        });
                    }
                }
                this.refresh_remote_screen(cx);
                cx.notify();
            },
        );
    }

    fn install_remote_screen_mic(&mut self, cx: &mut Context<Self>) {
        self.run_mic_driver_action(
            "/api/remoteScreenMicInstall",
            MicDriverBusy::Installing,
            "Couldn't install Ghostex Microphone",
            cx,
        );
    }

    fn reload_remote_screen_mic(&mut self, cx: &mut Context<Self>) {
        self.run_mic_driver_action(
            "/api/remoteScreenMicReload",
            MicDriverBusy::Reloading,
            "Couldn't restart sound",
            cx,
        );
    }

    fn uninstall_remote_screen_mic(&mut self, cx: &mut Context<Self>) {
        self.run_mic_driver_action(
            "/api/remoteScreenMicUninstall",
            MicDriverBusy::Removing,
            "Couldn't remove Ghostex Microphone",
            cx,
        );
    }
}

/// Renders the "Phone microphone" switch row and, while it is on, the dependent
/// "↳ Ghostex Microphone" driver status/install/reload/remove row.
pub(super) fn remote_screen_mic_rows(
    tab: &mut RemoteTab,
    t: &RemoteTokens,
    cx: &mut Context<RemoteTab>,
) -> Vec<AnyElement> {
    let mic_on = tab.remote_screen_mic_switch(cx);
    let mut rows = vec![mic_switch_row(t, mic_on, cx)];
    if !mic_on {
        rows.extend(installed_microphone_row(tab, t, cx));
        return rows;
    }
    rows.push(driver_row_with_notice(tab, t, false, cx));
    rows
}

/// The Ghostex Microphone row while Phone microphone or Remote screen is off, as long as the driver
/// is still installed on this Mac.
///
/// CDXC:RemoteScreen 2026-12-23 WHY: rows under a switch hide while it is off, but this one is a
/// system driver that stays on the Mac, and nothing else in Ghostex removes it.
pub(super) fn installed_microphone_row(
    tab: &RemoteTab,
    t: &RemoteTokens,
    cx: &mut Context<RemoteTab>,
) -> Option<AnyElement> {
    let view = &tab.remote_screen_mic;
    let installed = view.driver.as_ref().is_some_and(|driver| {
        driver.platform == "macos" && (driver.driver_installed || driver.driver_loaded)
    });
    (installed || view.busy.is_some() || view.notice.is_some())
        .then(|| driver_row_with_notice(tab, t, true, cx))
}

fn driver_row_with_notice(
    tab: &RemoteTab,
    t: &RemoteTokens,
    only_remove: bool,
    cx: &mut Context<RemoteTab>,
) -> AnyElement {
    let notice_card = tab.remote_screen_mic.notice.clone().map(|notice| {
        row_card("remote-screen-mic-notice", notice.tone, notice.title)
            .body(notice.body)
            .detail(notice.detail)
            .render(&t.p)
    });
    remote_row_with_card(driver_sub_row(tab, t, only_remove, cx), notice_card)
}

fn mic_switch_row(t: &RemoteTokens, on: bool, cx: &mut Context<RemoteTab>) -> AnyElement {
    const TITLE: &str = "Phone microphone";
    const LINE: &str =
        "Let a viewer talk into this computer. Apps here hear it as Ghostex Microphone.";
    h_flex()
        .id("remote-screen-mic")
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
                    tab.set_remote_screen_mic_switch(!on, cx);
                }),
                switch: Some(RowSwitchA11y {
                    label: TITLE.into(),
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
                        .child(TITLE),
                )
                .child(detail(t, LINE, true)),
        )
        .child(small_switch(&t.p, on))
        .into_any_element()
}

fn muted_status_text(t: &RemoteTokens, text: &'static str) -> AnyElement {
    div()
        .flex_shrink_0()
        .text_size(px(13.0))
        .line_height(px(18.57))
        .text_color(hsla(t.muted))
        .child(text)
        .into_any_element()
}

fn remove_button(
    t: &RemoteTokens,
    is_busy: bool,
    removing: bool,
    cx: &mut Context<RemoteTab>,
) -> AnyElement {
    compact_button(
        &t.p,
        "remote-screen-mic-remove",
        "Remove",
        removing.then(|| spinner("remote-screen-mic-remove-spinner", 12.0, t.muted, 800)),
        Look::Filled,
        24.0,
        12.0,
        None,
        is_busy,
        None,
        |tab: &mut RemoteTab, _window, cx| tab.uninstall_remote_screen_mic(cx),
        cx,
    )
    .into_any_element()
}

fn driver_sub_row(
    tab: &RemoteTab,
    t: &RemoteTokens,
    only_remove: bool,
    cx: &mut Context<RemoteTab>,
) -> AnyElement {
    let busy = tab.remote_screen_mic.busy;
    let driver = tab.remote_screen_mic.driver.clone();
    let platform = driver
        .as_ref()
        .map(|d| d.platform.as_str())
        .filter(|p| !p.is_empty())
        .unwrap_or(std::env::consts::OS);

    let (title, line, right): (&str, String, AnyElement) = match driver.as_ref() {
        None => (
            "↳ Ghostex Microphone",
            "Checking this computer.".to_string(),
            muted_status_text(t, ""),
        ),
        Some(d) if platform == "linux" => {
            if d.ready {
                (
                    "↳ Ghostex Microphone",
                    "Appears by itself when someone talks. Nothing to install.".to_string(),
                    muted_status_text(t, "Ready"),
                )
            } else {
                (
                    "↳ Ghostex Microphone",
                    d.install_hint.clone().unwrap_or_else(|| {
                        "Install PipeWire (pipewire-pulse) or PulseAudio with pactl.".to_string()
                    }),
                    muted_status_text(t, "Unavailable"),
                )
            }
        }
        Some(d) if platform == "windows" => {
            if d.ready {
                let device = d.device_name.as_deref().unwrap_or("virtual microphone");
                (
                    "↳ Ghostex Microphone",
                    format!("Using {device}. Pick its microphone input in your apps."),
                    muted_status_text(t, "Ready"),
                )
            } else {
                let setup_url = d
                    .setup_url
                    .clone()
                    .unwrap_or_else(|| "https://vb-audio.com/Cable/".to_string());
                let btn = compact_button(
                    &t.p,
                    "remote-screen-mic-setup",
                    "Set up",
                    None,
                    Look::Filled,
                    24.0,
                    12.0,
                    None,
                    false,
                    None,
                    move |_tab: &mut RemoteTab, _window, cx| {
                        cx.open_url(&setup_url);
                    },
                    cx,
                )
                .into_any_element();
                (
                    "↳ Ghostex Microphone",
                    "Windows needs a virtual microphone, such as VB-CABLE.".to_string(),
                    btn,
                )
            }
        }
        // macOS (GhostexMicrophone.driver)
        Some(d) => {
            let installing = busy == Some(MicDriverBusy::Installing);
            let reloading = busy == Some(MicDriverBusy::Reloading);
            let removing = busy == Some(MicDriverBusy::Removing);
            let is_busy = busy.is_some();
            if only_remove {
                (
                    "Ghostex Microphone",
                    "Still installed on this computer. Remove it if you don't need it.".to_string(),
                    remove_button(t, is_busy, removing, cx),
                )
            } else if d.driver_loaded {
                let mut controls = h_flex()
                    .flex_shrink_0()
                    .items_center()
                    .gap(px(8.0))
                    .child(muted_status_text(t, "Ready"));
                if d.update_available && d.driver_bundled {
                    controls = controls.child(compact_button(
                        &t.p,
                        "remote-screen-mic-update",
                        "Update",
                        installing.then(|| {
                            spinner("remote-screen-mic-update-spinner", 12.0, t.muted, 800)
                        }),
                        Look::Filled,
                        24.0,
                        12.0,
                        None,
                        is_busy,
                        None,
                        |tab: &mut RemoteTab, _window, cx| tab.install_remote_screen_mic(cx),
                        cx,
                    ));
                }
                controls = controls.child(remove_button(t, is_busy, removing, cx));
                (
                    "↳ Ghostex Microphone",
                    "Pick it as the microphone in your apps or System Settings > Sound."
                        .to_string(),
                    controls.into_any_element(),
                )
            } else if d.driver_installed {
                // Installed and valid on disk, but Core Audio has not loaded it yet:
                // offer Restart sound (and Update/Remove) rather than forcing a full reinstall.
                let mut controls =
                    h_flex()
                        .flex_shrink_0()
                        .items_center()
                        .gap(px(8.0))
                        .child(compact_button(
                            &t.p,
                            "remote-screen-mic-reload",
                            "Restart sound",
                            reloading.then(|| {
                                spinner("remote-screen-mic-reload-spinner", 12.0, t.muted, 800)
                            }),
                            Look::Filled,
                            24.0,
                            12.0,
                            None,
                            is_busy,
                            None,
                            |tab: &mut RemoteTab, _window, cx| tab.reload_remote_screen_mic(cx),
                            cx,
                        ));
                if d.update_available && d.driver_bundled {
                    controls = controls.child(compact_button(
                        &t.p,
                        "remote-screen-mic-update",
                        "Update",
                        installing.then(|| {
                            spinner("remote-screen-mic-update-spinner", 12.0, t.muted, 800)
                        }),
                        Look::Filled,
                        24.0,
                        12.0,
                        None,
                        is_busy,
                        None,
                        |tab: &mut RemoteTab, _window, cx| tab.install_remote_screen_mic(cx),
                        cx,
                    ));
                }
                controls = controls.child(remove_button(t, is_busy, removing, cx));
                let line = if let Some(fb) = d.fallback_device.as_deref() {
                    format!("Using {fb} for now. {INSTALLED_NEEDS_RELOAD_LINE}")
                } else {
                    INSTALLED_NEEDS_RELOAD_LINE.to_string()
                };
                ("↳ Ghostex Microphone", line, controls.into_any_element())
            } else {
                let line = if let Some(fb) = d.fallback_device.as_deref() {
                    format!("Using {fb} for now. Install Ghostex Microphone to use its own.")
                } else {
                    "macOS needs a small sound driver for this. It asks for your password and stops sound for a moment."
                        .to_string()
                };
                let btn = compact_button(
                    &t.p,
                    "remote-screen-mic-install",
                    "Install",
                    installing
                        .then(|| spinner("remote-screen-mic-install-spinner", 12.0, t.muted, 800)),
                    Look::Filled,
                    24.0,
                    12.0,
                    None,
                    is_busy || !d.driver_bundled,
                    (!d.driver_bundled)
                        .then(|| "This version of Ghostex doesn't include it.".into()),
                    |tab: &mut RemoteTab, _window, cx| tab.install_remote_screen_mic(cx),
                    cx,
                )
                .into_any_element();
                ("↳ Ghostex Microphone", line, btn)
            }
        }
    };

    h_flex()
        .id("remote-screen-mic-driver-row")
        .w_full()
        .min_w_0()
        .min_h(px(40.0))
        .pl(px(24.0))
        .pr(px(12.0))
        .py(px(8.0))
        .gap(px(12.0))
        .items_center()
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
        .child(right)
        .into_any_element()
}
