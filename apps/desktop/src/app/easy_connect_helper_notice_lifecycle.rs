//! When the Linux Easy Connect helper notice opens, and what keeps it up to date
//! (window/easy_connect_helper_notice_modal.rs): when this computer's gxserver comes up and says the
//! notice is due (`/api/easyConnectHelperNotice`, server/src/tailcat/helper_notice.rs), it opens in
//! the middle of the window. While it is up, the rows are read every 3 seconds, so a device that
//! pairs again reads Reconnected, and once every one has it closes by itself. Reconnect opens
//! Connect a device on that device's tab in its place; when that closes, the notice comes back while
//! a device still waits.
use crate::app::core::*;
use crate::app::gx_store::gx_rpc;
use crate::app::model::app_modal_kind::*;
use crate::app::window::easy_connect_helper_notice_modal::*;
use crate::prelude::*;
use serde_json::{Value, json};
use std::time::Duration;

const ENDPOINT: &str = "/api/easyConnectHelperNotice";
const POLL_EVERY: Duration = Duration::from_secs(3);
/// How long every row shows Reconnected before the notice closes by itself.
const ALL_RECONNECTED_LINGER: Duration = Duration::from_secs(2);
/// Connect a device opens after a moment (it reads this computer's state first); until then no
/// dialog being up does not mean the user closed it.
const CONNECT_OPENS_WITHIN: Duration = Duration::from_secs(6);
/// How long the app keeps asking while the helper's new address is not known yet (a slow or
/// failed download); the notice then waits for the next run.
const PENDING_GIVES_UP_AFTER: Duration = Duration::from_secs(10 * 60);
/// How often a due notice looks again while another dialog is up.
const WAIT_FOR_OTHER_DIALOG: Duration = Duration::from_secs(5);

/// The notice's state for this run of the app.
#[derive(Default)]
pub(crate) struct HelperNoticeRun {
    /// Asked once per run; a failed ask is asked again at the next connection.
    checked: bool,
    /// Its rows are being read (one poll at a time).
    polling: bool,
    /// When Reconnect opened Connect a device in the notice's place; kept until the notice is
    /// closed, so a later Connect a device closing brings the notice back too.
    reconnect_clicked_at: Option<std::time::Instant>,
    /// Due while another app was in front: opened when the user comes back.
    held_for_return: Option<Value>,
}

/// "Last connected today", "Last connected yesterday", "Last connected Nov 28".
fn last_connected(at: &str, now: chrono::DateTime<chrono::Local>) -> Option<String> {
    let at = chrono::DateTime::parse_from_rfc3339(at)
        .ok()?
        .with_timezone(&chrono::Local);
    let days = (now.date_naive() - at.date_naive()).num_days();
    Some(match days {
        ..=0 => "Last connected today".to_string(),
        1 => "Last connected yesterday".to_string(),
        _ => format!("Last connected {}", at.format("%b %-d")),
    })
}

fn is_phone_platform(platform: &str) -> bool {
    matches!(
        platform.trim().to_lowercase().as_str(),
        "android" | "ios" | "iphone" | "ipad" | "ipados" | "mobile" | "phone"
    )
}

/// The rows of a `/api/easyConnectHelperNotice` answer.
pub(crate) fn helper_notice_devices(view: &Value) -> Vec<HelperNoticeDevice> {
    let now = chrono::Local::now();
    view["devices"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|row| {
            let text = |key: &str| row[key].as_str().unwrap_or_default().to_string();
            let reconnected = row["status"].as_str() == Some("paired");
            HelperNoticeDevice {
                id: text("id"),
                name: text("name"),
                phone: is_phone_platform(row["platform"].as_str().unwrap_or_default()),
                detail: if reconnected {
                    "Paired again".to_string()
                } else {
                    row["lastUsedAt"]
                        .as_str()
                        .and_then(|at| last_connected(at, now))
                        .unwrap_or_else(|| "Easy Connect".to_string())
                },
                reconnected,
            }
        })
        .collect()
}

impl GhostexGpuiApp {
    /// Asks this computer's gxserver whether the notice is due and opens it.
    pub(crate) fn check_easy_connect_helper_notice(&mut self, cx: &mut gpui::Context<Self>) {
        if self.easy_connect_helper_notice.checked {
            return;
        }
        self.easy_connect_helper_notice.checked = true;
        cx.spawn(async move |this, cx| {
            let asked_since = std::time::Instant::now();
            let view = loop {
                let Ok(view) = gx_rpc(None, ENDPOINT, json!({ "op": "read" })).await else {
                    // An older gxserver has no such notice; any other failure asks again next time.
                    let _ =
                        this.update(cx, |app, _| app.easy_connect_helper_notice.checked = false);
                    return;
                };
                if view["show"].as_bool() == Some(true) {
                    break view;
                }
                // On the first start after an update the helper is still downloading, so whether
                // its address changed is not known yet: ask again until it is.
                if view["pending"].as_bool() != Some(true)
                    || asked_since.elapsed() >= PENDING_GIVES_UP_AFTER
                {
                    return;
                }
                cx.background_executor().timer(POLL_EVERY).await;
            };
            // Another dialog is up (the 11.0.1 notice, onboarding, Settings): it waits its turn.
            loop {
                let opened = this.update(cx, |app, cx| {
                    if !crate::app::window_activation::may_take_keyboard(cx) {
                        crate::app::window_activation::log_held("Easy Connect helper notice");
                        app.easy_connect_helper_notice.held_for_return = Some(view.clone());
                        return true;
                    }
                    if app.native_app_modal_kind().is_some() {
                        return false;
                    }
                    app.open_easy_connect_helper_notice(&view, cx);
                    true
                });
                if opened.unwrap_or(true) {
                    return;
                }
                cx.background_executor().timer(WAIT_FOR_OTHER_DIALOG).await;
            }
        })
        .detach();
    }

    /// The user came back to Ghostex: the notice that came due while they were in another app.
    pub(crate) fn open_easy_connect_helper_notice_held_for_return(
        &mut self,
        cx: &mut gpui::Context<Self>,
    ) {
        if let Some(view) = self.easy_connect_helper_notice.held_for_return.take() {
            self.open_easy_connect_helper_notice(&view, cx);
        }
    }

    fn open_easy_connect_helper_notice(&mut self, view: &Value, cx: &mut gpui::Context<Self>) {
        let devices = helper_notice_devices(view);
        if devices.iter().all(|device| device.reconnected) {
            return;
        }
        let palette = self.gpui_native_dialog_palette();
        let host = self.native_app_modal_host(cx, |app, command, cx| {
            app.handle_easy_connect_helper_notice_command(command, cx);
        });
        self.open_native_app_modal(
            GpuiAppModalKind::EasyConnectHelperNotice,
            EASY_CONNECT_HELPER_NOTICE_WIDTH,
            EASY_CONNECT_HELPER_NOTICE_INITIAL_HEIGHT,
            move |window, cx| {
                cx.new(|cx| {
                    GpuiEasyConnectHelperNoticeWindow::new(palette, host, devices, window, cx)
                })
            },
            cx,
        );
        self.poll_easy_connect_helper_notice(cx);
    }

    /// Reads the rows while the notice (or the Connect a device its Reconnect opened) is up.
    fn poll_easy_connect_helper_notice(&mut self, cx: &mut gpui::Context<Self>) {
        if self.easy_connect_helper_notice.polling {
            return;
        }
        self.easy_connect_helper_notice.polling = true;
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(POLL_EVERY).await;
                let view = gx_rpc(None, ENDPOINT, json!({ "op": "read" })).await;
                let next = this
                    .update(cx, |app, cx| {
                        app.easy_connect_helper_notice_round(view.ok(), cx)
                    })
                    .unwrap_or(Round::Stop);
                match next {
                    Round::Again => continue,
                    Round::Stop => break,
                    Round::AllReconnected => {
                        cx.background_executor().timer(ALL_RECONNECTED_LINGER).await;
                        let _ = this.update(cx, |app, cx| {
                            app.close_easy_connect_helper_notice_window(cx);
                        });
                        let _ = gx_rpc(None, ENDPOINT, json!({ "op": "done" })).await;
                        break;
                    }
                }
            }
            let _ = this.update(cx, |app, _| {
                app.easy_connect_helper_notice.polling = false;
                app.easy_connect_helper_notice.reconnect_clicked_at = None;
            });
        })
        .detach();
    }

    fn easy_connect_helper_notice_round(
        &mut self,
        view: Option<Value>,
        cx: &mut gpui::Context<Self>,
    ) -> Round {
        let kind = self.native_app_modal_kind();
        let Some(view) = view else {
            // gxserver is away for a moment: keep the notice as it is.
            return if kind == Some(GpuiAppModalKind::EasyConnectHelperNotice)
                || self
                    .easy_connect_helper_notice
                    .reconnect_clicked_at
                    .is_some()
            {
                Round::Again
            } else {
                Round::Stop
            };
        };
        let devices = helper_notice_devices(&view);
        let all_reconnected =
            !devices.is_empty() && devices.iter().all(|device| device.reconnected);
        match kind {
            Some(GpuiAppModalKind::EasyConnectHelperNotice) => {
                self.update_native_app_modal(
                    GpuiAppModalKind::EasyConnectHelperNotice,
                    cx,
                    |modal: &mut GpuiEasyConnectHelperNoticeWindow, _window, cx| {
                        modal.set_devices(devices, cx)
                    },
                );
                if all_reconnected {
                    Round::AllReconnected
                } else {
                    Round::Again
                }
            }
            // Connect a device, opened by Reconnect, is still up.
            Some(GpuiAppModalKind::RemoteSetup)
                if self
                    .easy_connect_helper_notice
                    .reconnect_clicked_at
                    .is_some() =>
            {
                Round::Again
            }
            // Connect a device closed: the notice comes back while anything still waits.
            None if self
                .easy_connect_helper_notice
                .reconnect_clicked_at
                .is_some() =>
            {
                if self
                    .easy_connect_helper_notice
                    .reconnect_clicked_at
                    .is_some_and(|at| at.elapsed() < CONNECT_OPENS_WITHIN)
                {
                    return Round::Again;
                }
                if view["show"].as_bool() == Some(true) {
                    // This poll goes on reading for it (`polling` is still set).
                    self.open_easy_connect_helper_notice(&view, cx);
                    return Round::Again;
                }
                if all_reconnected {
                    cx.spawn(async move |_, _| {
                        let _ = gx_rpc(None, ENDPOINT, json!({ "op": "done" })).await;
                    })
                    .detach();
                }
                Round::Stop
            }
            // Closed, or put aside for another dialog: the notice stays due for the next run.
            _ => Round::Stop,
        }
    }

    /// Removes the notice's window (never another dialog that took its place).
    fn close_easy_connect_helper_notice_window(&mut self, cx: &mut gpui::Context<Self>) {
        if self.native_app_modal_kind() == Some(GpuiAppModalKind::EasyConnectHelperNotice) {
            self.close_native_app_modal_from_bridge(cx);
        }
    }

    fn handle_easy_connect_helper_notice_command(
        &mut self,
        command: HelperNoticeCommand,
        cx: &mut gpui::Context<Self>,
    ) {
        match command {
            HelperNoticeCommand::Reconnect { phone } => {
                self.easy_connect_helper_notice.reconnect_clicked_at =
                    Some(std::time::Instant::now());
                self.open_app_modal_from_bridge(
                    json!({
                        "type": "open",
                        "modal": "remoteSetup",
                        "device": if phone { "phone" } else { "computer" },
                    }),
                    cx,
                );
            }
            HelperNoticeCommand::Close => {
                self.easy_connect_helper_notice.reconnect_clicked_at = None;
                self.close_easy_connect_helper_notice_window(cx);
                cx.spawn(async move |_, _| {
                    let _ = gx_rpc(None, ENDPOINT, json!({ "op": "done" })).await;
                })
                .detach();
            }
        }
    }
}

/// What the poll does after a round.
enum Round {
    Again,
    Stop,
    AllReconnected,
}
