//! The host's side of onboarding's newer steps: macOS's permission states and requests
//! (Integrations & Permissions), a built-in theme applied from Customize how Ghostex looks, Copy
//! prompt, and the setup chat Bring your setup to Ghostex runs once setup closes.
//! SEE-ALSO: apps/desktop/src/app/window/onboarding/integrations.rs (CDXC:Onboarding 2026-12-10, the sheet), apps/desktop/src/app/window/onboarding/migrate.rs (the prompt), apps/desktop/src/app/window/settings_modal/tabs/theme/prompt_gallery.rs (`apply_gallery_theme`, which a theme tile runs).
use crate::app::helpers::*;
use crate::app::window::onboarding::{MacPermission, MacPermissionState, MigrateRun};
use crate::app::window::settings_modal::tabs::theme::prompt_gallery::gallery_themes;
use crate::*;
use serde_json::json;
use std::time::Duration;

#[cfg(target_os = "macos")]
const FULL_DISK_ACCESS_PREFERENCES_URL: &str =
    "x-apple.systempreferences:com.apple.preference.security?Privacy_AllFiles";

/// What macOS says about each permission (blocking: call it off the main thread). Empty off macOS.
pub(crate) fn read_mac_permissions() -> Vec<(MacPermission, MacPermissionState)> {
    #[cfg(target_os = "macos")]
    {
        vec![
            (MacPermission::FullDiskAccess, mac::full_disk_access()),
            (MacPermission::ScreenRecording, mac::screen_recording(false)),
            (MacPermission::Notifications, mac::notifications(false)),
        ]
    }
    #[cfg(not(target_os = "macos"))]
    Vec::new()
}

#[cfg(target_os = "macos")]
mod mac {
    use super::*;

    unsafe extern "C" {
        fn GhostexGpuiCaptureScreenAccess(request: bool) -> bool;
        fn GhostexGpuiGetNotificationAuthorizationStatus() -> i32;
    }

    /// CDXC:Onboarding 2026-12-10 WHY: macOS has no call that says whether an app has Full Disk
    /// Access; reading the system's privacy database (`TCC.db`) succeeds only with it, which is how
    /// apps that ask for it check.
    pub(super) fn full_disk_access() -> MacPermissionState {
        let Some(home) = std::env::var_os("HOME") else {
            return MacPermissionState::Unknown;
        };
        let database =
            std::path::Path::new(&home).join("Library/Application Support/com.apple.TCC/TCC.db");
        if std::fs::File::open(database).is_ok() {
            MacPermissionState::Granted
        } else {
            MacPermissionState::NotGranted
        }
    }

    /// `request` shows macOS's own prompt once, which also lists Ghostex in the pane.
    pub(super) fn screen_recording(request: bool) -> MacPermissionState {
        // SAFETY: a plain call into the capture shim.
        if unsafe { GhostexGpuiCaptureScreenAccess(request) } {
            MacPermissionState::Granted
        } else {
            MacPermissionState::NotGranted
        }
    }

    pub(super) fn notifications(request: bool) -> MacPermissionState {
        let status = if request {
            gpui_request_macos_notification_permission()
        } else {
            // SAFETY: a plain call into the notifications shim.
            GpuiMacOSNotificationAuthorizationStatus::from_native_code(unsafe {
                GhostexGpuiGetNotificationAuthorizationStatus()
            })
        };
        match status {
            GpuiMacOSNotificationAuthorizationStatus::Authorized
            | GpuiMacOSNotificationAuthorizationStatus::Provisional => MacPermissionState::Granted,
            GpuiMacOSNotificationAuthorizationStatus::Denied => MacPermissionState::Denied,
            GpuiMacOSNotificationAuthorizationStatus::NotDetermined => {
                MacPermissionState::NotGranted
            }
            _ => MacPermissionState::Unknown,
        }
    }
}

impl GhostexGpuiApp {
    /// Reads the permissions and hands them to the open onboarding.
    pub(crate) fn read_onboarding_mac_permissions(&mut self, cx: &mut gpui::Context<Self>) {
        let background = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            let states = background.spawn(async { read_mac_permissions() }).await;
            let _ = this.update(cx, |app, cx| {
                app.update_gpui_onboarding(cx, move |view, cx| {
                    view.receive_mac_permissions(states, cx)
                });
            });
        })
        .detach();
    }

    /// Grant… on a permission row.
    pub(crate) fn grant_onboarding_mac_permission(
        &mut self,
        permission: MacPermission,
        cx: &mut gpui::Context<Self>,
    ) {
        #[cfg(target_os = "macos")]
        {
            let background = cx.background_executor().clone();
            cx.spawn(async move |this, cx| {
                let state = background
                    .spawn(async move {
                        match permission {
                            MacPermission::FullDiskAccess => {
                                let _ = gpui_open_url(FULL_DISK_ACCESS_PREFERENCES_URL);
                                mac::full_disk_access()
                            }
                            MacPermission::ScreenRecording => {
                                let state = mac::screen_recording(true);
                                if state != MacPermissionState::Granted {
                                    let _ =
                                        gpui_open_url(GPUI_MACOS_SCREEN_RECORDING_PREFERENCES_URL);
                                }
                                state
                            }
                            MacPermission::Notifications => {
                                // Turned down before: only System Settings can turn them on.
                                if mac::notifications(false) == MacPermissionState::Denied {
                                    let _ = gpui_open_url(GPUI_MACOS_NOTIFICATION_SETTINGS_URL);
                                    MacPermissionState::Denied
                                } else {
                                    mac::notifications(true)
                                }
                            }
                        }
                    })
                    .await;
                let _ = this.update(cx, |app, cx| {
                    app.update_gpui_onboarding(cx, move |view, cx| {
                        view.receive_mac_permissions(vec![(permission, state)], cx);
                        if permission == MacPermission::Notifications {
                            view.notifications_answered(cx);
                        }
                    });
                });
            })
            .detach();
        }
        #[cfg(not(target_os = "macos"))]
        let _ = (permission, cx);
    }

    /// A built-in theme of Settings > Themes, applied the way its tile applies it.
    pub(crate) fn apply_onboarding_theme(&mut self, id: String, cx: &mut gpui::Context<Self>) {
        let Some(theme) = gallery_themes().into_iter().find(|theme| theme.id == id) else {
            return;
        };
        let snapshot = shared_settings::shared_sidebar_settings_snapshot();
        let mut changes = ghostex_settings_catalog::setups::setup_changes(
            &theme.apply_changes(),
            !theme.dark,
            snapshot.object(),
        );
        // The colour scheme stays what the look screen's own switch says.
        changes.remove("sidebarTheme");
        let request = cx.background_executor().spawn(async move {
            gpui_gxserver_rpc_result(
                "/api/theme",
                &json!({ "op": "set", "changes": changes }),
                Duration::from_secs(10),
            )
        });
        cx.spawn(async move |this, cx| {
            if let Err(error) = request.await {
                let _ = this.update(cx, |app, cx| {
                    app.show_gpui_onboarding_app_toast("warning", "Theme not applied", &error, cx)
                });
            }
        })
        .detach();
    }

    /// Bring your setup to Ghostex's Run in a chat: a chat in Main Hub with the picked agent,
    /// started on the prompt, while the user goes on.
    pub(crate) fn run_onboarding_setup_chat(
        &mut self,
        run: MigrateRun,
        cx: &mut gpui::Context<Self>,
    ) {
        let request = cx.background_executor().spawn(async move {
            let timeout = Duration::from_secs(30);
            let created = gpui_gxserver_rpc_result(
                "/api/createAgentSession",
                &json!({
                    "projectId": "no-project",
                    "agentId": run.agent_id,
                    "title": "Bring my setup to Ghostex",
                    "runtimeSettings": { "titleSource": "user" },
                }),
                timeout,
            )?;
            let session = created
                .get("session")
                .cloned()
                .ok_or_else(|| "Ghostex couldn't create the chat.".to_string())?;
            let reference = json!({
                "globalRef": session["globalRef"],
                "projectId": session["projectId"],
                "sessionId": session["sessionId"],
            });
            gpui_gxserver_rpc_result("/api/startSessionProvider", &reference, timeout)?;
            let mut message = reference;
            message["text"] = json!(run.prompt);
            message["sendRequestId"] = json!(uuid::Uuid::new_v4().to_string());
            message["startupSend"] = json!(true);
            gpui_gxserver_rpc_result("/api/sendSessionChatMessage", &message, timeout)
        });
        cx.spawn(async move |this, cx| {
            if let Err(error) = request.await {
                let _ = this.update(cx, |app, cx| {
                    app.dispatch_gpui_app_modal_toast(
                        "warning",
                        "Setup chat didn't start",
                        &error,
                        cx,
                    )
                });
            }
        })
        .detach();
    }
}
