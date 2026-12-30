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

use super::super::super::fields::{
    Off, RowCardTone, RowSpec, editor_row, reset_key, row_card, toggle_field_with, with_row_card,
};
use super::RemoteTab;
use super::style::*;
use super::your_devices::Answer;
use ghostex_gx_protocol::remote_screen::RemoteScreenMicDriver;
use gpui::{
    AnyElement, Context, IntoElement as _, ParentElement as _, SharedString, Styled as _, px,
};
use gpui_component::h_flex;
use serde::Deserialize;
use serde_json::json;
use std::time::Duration;

pub(super) const MIC_SETTING: &str = "remoteScreenMic";
const STATUS_TIMEOUT: Duration = Duration::from_secs(10);
/// The row of a driver that is still installed while its switch is off, for its skeleton.
const LEFT_INSTALLED: &str = "remote screen/microphone left installed";
/// Install/reload/uninstall waits on the user's macOS administrator password dialog.
const DRIVER_ACTION_TIMEOUT: Duration = Duration::from_secs(180);

const INSTALLED_NEEDS_RELOAD_LINE: &str =
    "Restart sound to finish. Calls and music stop for a moment.";
const STILL_INSTALLED_LINE: &str =
    "Still installed on this computer. Remove it if you don't need it.";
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
    /// It was asked for since the page opened.
    asked: bool,
    /// Why it couldn't be read the last time.
    pub(super) unread: Option<String>,
}

impl RemoteScreenMicView {
    /// Whether the page can open with its row the next time: it is known, or there is none.
    pub(super) fn is_known(&self) -> bool {
        self.driver.is_some() || !self.asked
    }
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

    /// Whether Remote screen and Phone microphone are both on.
    fn microphone_is_used(&self, cx: &gpui::App) -> bool {
        let screen = self.store.read(cx).value(super::remote_screen::ENABLED);
        screen.as_bool().unwrap_or(false) && self.remote_screen_mic_switch(cx)
    }

    /// The page's slow refresh of the microphone row: only while the row shows. Reading it starts
    /// other programs (PowerShell on Windows, pactl on Linux). A Mac is read once with the switches
    /// off, to know whether the driver is still installed.
    pub(super) fn refresh_remote_screen_mic_if_shown(&mut self, cx: &mut Context<Self>) {
        let shown = self.microphone_is_used(cx);
        let mac = self
            .remote_screen
            .status
            .as_ref()
            .is_some_and(|status| status.platform == "macos");
        if shown || (mac && !self.is_fresh(Answer::Microphone)) {
            self.refresh_remote_screen_mic(cx);
        }
    }

    /// Reads `/api/remoteScreenMicStatus` for the host computer.
    pub(super) fn refresh_remote_screen_mic(&mut self, cx: &mut Context<Self>) {
        if !self.rpc_available(cx) {
            return;
        }
        self.remote_screen_mic.asked = true;
        self.rpc(
            "/api/remoteScreenMicStatus",
            json!({}),
            STATUS_TIMEOUT,
            cx,
            |this, answer, cx| {
                let driver = answer.and_then(|value| {
                    serde_json::from_value::<RemoteScreenMicDriver>(value)
                        .map_err(|e| e.to_string())
                });
                this.remote_screen_mic.unread = driver.as_ref().err().cloned();
                if driver.is_err() {
                    this.unread.insert(Answer::Microphone);
                }
                if let Ok(driver) = driver {
                    this.answered(Answer::Microphone);
                    let left = !this.microphone_is_used(cx) && still_installed(&driver);
                    this.remember_rows(LEFT_INSTALLED, usize::from(left), cx);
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
                        this.scroll_to("remoteScreen", cx);
                    }
                }
                cx.notify();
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
    let mut rows = vec![mic_switch_row(tab, t, mic_on, cx)];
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
    if view.driver.is_none() {
        let left = tab.store.read(cx).skeleton_rows(LEFT_INSTALLED, 0) > 0;
        return left.then(|| two_lines_coming(t, driver_sub_row(tab, t, true, cx)));
    }
    let installed = view.driver.as_ref().is_some_and(still_installed);
    (installed || view.busy.is_some() || view.notice.is_some())
        .then(|| driver_row_with_notice(tab, t, true, cx))
}

/// Whether the driver is on this Mac.
fn still_installed(driver: &RemoteScreenMicDriver) -> bool {
    driver.platform == "macos" && (driver.driver_installed || driver.driver_loaded)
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
    with_row_card(driver_sub_row(tab, t, only_remove, cx), notice_card)
}

fn mic_switch_row(
    tab: &RemoteTab,
    t: &RemoteTokens,
    on: bool,
    cx: &mut Context<RemoteTab>,
) -> AnyElement {
    toggle_field_with(
        &t.p,
        MIC_SETTING,
        RowSpec::new("Phone microphone")
            .description(
                "A viewer can talk into this computer. Apps here hear it as Ghostex Microphone.",
            )
            .keyed(&tab.store.read(cx).values(), MIC_SETTING),
        on,
        Some(reset_key(MIC_SETTING)),
        |tab: &mut RemoteTab, next, _window, cx| tab.set_remote_screen_mic_switch(next, cx),
        cx,
    )
}

/// What the Ghostex Microphone row says: help behind its info icon, or a line that stays in sight
/// because there is something to do.
enum DriverLine {
    Help(String),
    ToDo(String),
}

/// The Ghostex Microphone row's button.
fn driver_button(
    t: &RemoteTokens,
    id: &'static str,
    label: &'static str,
    running: bool,
    disabled: Off,
    reason: Option<SharedString>,
    press: fn(&mut RemoteTab, &mut Context<RemoteTab>),
    cx: &mut Context<RemoteTab>,
) -> AnyElement {
    row_button(
        t,
        id,
        label,
        running,
        disabled,
        reason,
        move |tab: &mut RemoteTab, _window, cx| press(tab, cx),
        cx,
    )
}

fn driver_sub_row(
    tab: &RemoteTab,
    t: &RemoteTokens,
    only_remove: bool,
    cx: &mut Context<RemoteTab>,
) -> AnyElement {
    let busy = tab.remote_screen_mic.busy;
    // Nothing is changed from what was remembered of the last time.
    let off = tab.waits_for(Answer::Microphone, cx).or(busy.is_some());
    let driver = tab.remote_screen_mic.driver.as_ref();
    let platform = driver
        .map(|driver| driver.platform.as_str())
        .filter(|platform| !platform.is_empty())
        .unwrap_or(if super::remote_screen::on_a_mac(tab, cx) {
            "macos"
        } else {
            std::env::consts::OS
        });
    let mut value: Option<&'static str> = None;
    let mut buttons: Vec<AnyElement> = Vec::new();
    let remove = |cx: &mut Context<RemoteTab>| {
        driver_button(
            t,
            "remote-screen-mic-remove",
            "Remove",
            busy == Some(MicDriverBusy::Removing),
            off,
            None,
            RemoteTab::uninstall_remote_screen_mic,
            cx,
        )
    };
    let update = |cx: &mut Context<RemoteTab>| {
        driver_button(
            t,
            "remote-screen-mic-update",
            "Update",
            busy == Some(MicDriverBusy::Installing),
            off,
            None,
            RemoteTab::install_remote_screen_mic,
            cx,
        )
    };
    let line = match driver {
        // Still to come: the likely one, for the size of its skeleton.
        None if only_remove => {
            buttons.push(remove(cx));
            Some(DriverLine::ToDo(STILL_INSTALLED_LINE.into()))
        }
        None => {
            value = Some("Ready");
            if platform == "macos" {
                buttons.push(remove(cx));
            }
            None
        }
        Some(driver) if platform == "linux" => Some(if driver.ready {
            value = Some("Ready");
            DriverLine::Help("Appears by itself when someone talks. Nothing to install.".into())
        } else {
            value = Some("Unavailable");
            DriverLine::ToDo(driver.install_hint.clone().unwrap_or_else(|| {
                "Install PipeWire (pipewire-pulse) or PulseAudio with pactl.".to_string()
            }))
        }),
        Some(driver) if platform == "windows" => Some(if driver.ready {
            value = Some("Ready");
            let device = driver
                .device_name
                .as_deref()
                .unwrap_or(ghostex_i18n::tr("virtual microphone"));
            DriverLine::Help(ghostex_i18n::tr_args(
                "Using {device}. Pick its microphone input in your apps.",
                &[("device", &device)],
            ))
        } else {
            let setup_url = driver
                .setup_url
                .clone()
                .unwrap_or_else(|| "https://vb-audio.com/Cable/".to_string());
            buttons.push(row_button(
                t,
                "remote-screen-mic-setup",
                "Set up",
                false,
                false,
                None,
                move |_tab: &mut RemoteTab, _window, cx| cx.open_url(&setup_url),
                cx,
            ));
            DriverLine::ToDo("Windows needs a virtual microphone, such as VB-CABLE.".into())
        }),
        // macOS (GhostexMicrophone.driver)
        Some(_) if only_remove => {
            buttons.push(remove(cx));
            Some(DriverLine::ToDo(STILL_INSTALLED_LINE.into()))
        }
        Some(driver) => {
            let updatable = driver.update_available && driver.driver_bundled;
            let fallback = driver.fallback_device.as_deref();
            Some(if driver.driver_loaded {
                value = Some("Ready");
                if updatable {
                    buttons.push(update(cx));
                }
                buttons.push(remove(cx));
                DriverLine::Help(
                    "Pick it as the microphone in your apps or System Settings > Sound.".into(),
                )
            } else if driver.driver_installed {
                // Installed and valid on disk, but Core Audio has not loaded it yet:
                // offer Restart sound (and Update/Remove) rather than forcing a full reinstall.
                buttons.push(driver_button(
                    t,
                    "remote-screen-mic-reload",
                    "Restart sound",
                    busy == Some(MicDriverBusy::Reloading),
                    off,
                    None,
                    RemoteTab::reload_remote_screen_mic,
                    cx,
                ));
                if updatable {
                    buttons.push(update(cx));
                }
                buttons.push(remove(cx));
                DriverLine::ToDo(match fallback {
                    Some(device) => {
                        format!(
                            "{} {}",
                            ghostex_i18n::tr_args(
                                "Using {device} for now.",
                                &[("device", &device)]
                            ),
                            ghostex_i18n::tr(INSTALLED_NEEDS_RELOAD_LINE)
                        )
                    }
                    None => INSTALLED_NEEDS_RELOAD_LINE.to_string(),
                })
            } else {
                buttons.push(driver_button(
                    t,
                    "remote-screen-mic-install",
                    "Install",
                    busy == Some(MicDriverBusy::Installing),
                    off.or(!driver.driver_bundled),
                    (!driver.driver_bundled)
                        .then(|| "This version of Ghostex doesn't include it.".into()),
                    RemoteTab::install_remote_screen_mic,
                    cx,
                ));
                DriverLine::ToDo(match fallback {
                    Some(device) => ghostex_i18n::tr_args("Using {device} for now. Install Ghostex Microphone to use its own.", &[("device", &device)]),
                    None => "macOS needs a small sound driver for this. It asks for your password and stops sound for a moment.".to_string(),
                })
            })
        }
    };
    let mut spec = RowSpec::new("Ghostex Microphone").coming(driver.is_none());
    if !only_remove {
        spec = spec.dependent();
    }
    spec = match line {
        Some(DriverLine::Help(text)) => spec.description(text),
        Some(DriverLine::ToDo(text)) => spec.hint(text),
        None => spec,
    };
    let end = h_flex()
        .flex_shrink_0()
        .items_center()
        .gap(px(8.0))
        .children(value.map(|value| value_text(t, value).mr(px(4.0))))
        .children(buttons);
    editor_row(&t.p, "remoteScreenMicDriver", spec, end.into_any_element())
}
