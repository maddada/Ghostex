//! The host's side of onboarding's newer steps: macOS's permission states and requests
//! (Integrations & Permissions), a built-in theme applied from Customize how Ghostex looks, and
//! Bring your chats to Ghostex's scan and import (Import Chats' own routes).
//! SEE-ALSO: apps/desktop/src/app/window/onboarding/integrations.rs (CDXC:Onboarding 2026-12-10, the sheet), apps/desktop/src/app/window/onboarding/migrate.rs (the chats step), apps/desktop/src/app/window/settings_modal/tabs/theme/prompt_gallery.rs (`apply_gallery_theme`, which a theme tile runs).
use crate::app::helpers::*;
use crate::app::window::onboarding::{MacPermission, MacPermissionState};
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
        MacPermission::ALL
            .into_iter()
            .map(|permission| {
                (
                    permission,
                    match permission {
                        MacPermission::Notifications => mac::notifications(false),
                        MacPermission::FullDiskAccess => mac::full_disk_access(),
                        MacPermission::ScreenRecording => mac::screen_recording(false),
                    },
                )
            })
            .collect()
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
        match std::fs::File::open(database) {
            Ok(_) => MacPermissionState::Granted,
            Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => {
                MacPermissionState::NotGranted
            }
            Err(_) => MacPermissionState::Unknown,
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
    pub(crate) fn read_onboarding_mac_permissions(
        &mut self,
        id: u64,
        cx: &mut gpui::Context<Self>,
    ) {
        let background = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            let states = background.spawn(async { read_mac_permissions() }).await;
            let _ = this.update(cx, |app, cx| {
                app.update_gpui_onboarding(cx, move |view, cx| {
                    view.receive_mac_permissions(id, states, cx)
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
                background
                    .spawn(async move {
                        match permission {
                            MacPermission::FullDiskAccess => {
                                let _ = gpui_open_url(FULL_DISK_ACCESS_PREFERENCES_URL);
                            }
                            MacPermission::ScreenRecording => {
                                let state = mac::screen_recording(true);
                                if state != MacPermissionState::Granted {
                                    let _ =
                                        gpui_open_url(GPUI_MACOS_SCREEN_RECORDING_PREFERENCES_URL);
                                }
                            }
                            MacPermission::Notifications => {
                                // Turned down before: only System Settings can turn them on.
                                if mac::notifications(false) == MacPermissionState::Denied {
                                    let _ = gpui_open_url(GPUI_MACOS_NOTIFICATION_SETTINGS_URL);
                                } else {
                                    mac::notifications(true);
                                }
                            }
                        }
                    })
                    .await;
                let _ = this.update(cx, |app, cx| {
                    app.update_gpui_onboarding(cx, move |view, cx| {
                        if view.on_permissions_screen() {
                            view.enter_integrations(cx);
                        }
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

    /// A built-in theme of Settings > Themes, applied the way its tile applies it, with
    /// `background` (one of its backgrounds; None: the one it starts with) and `overrides` over
    /// what it changes (the look screen's Artwork switch).
    pub(crate) fn apply_onboarding_theme(
        &mut self,
        id: String,
        background: Option<String>,
        overrides: serde_json::Map<String, serde_json::Value>,
        cx: &mut gpui::Context<Self>,
    ) {
        let Some(theme) = gallery_themes().into_iter().find(|theme| theme.id == id) else {
            return;
        };
        let background = background
            .filter(|background| theme.backgrounds.contains(background))
            .or_else(|| theme.default_background.clone());
        let snapshot = shared_settings::shared_sidebar_settings_snapshot();
        let mut changes = ghostex_settings_catalog::setups::setup_changes(
            &theme.apply_changes_with(background.as_deref()),
            !theme.dark,
            snapshot.object(),
        );
        // The colour scheme stays what the look screen's own switch says.
        changes.remove("sidebarTheme");
        changes.extend(overrides);
        self.set_onboarding_theme_changes(changes, cx);
    }

    /// `/api/theme` `set` with `changes` for the onboarding's look screen (a failure shows as its
    /// toast).
    pub(crate) fn set_onboarding_theme_changes(
        &mut self,
        changes: serde_json::Map<String, serde_json::Value>,
        cx: &mut gpui::Context<Self>,
    ) {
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

    /// Bring your chats to Ghostex: `path` (`/api/scanImportableChats` or `/api/startChatImport`)
    /// with `params`, answered to the onboarding window by `receive`.
    pub(crate) fn onboarding_chats_rpc(
        &mut self,
        path: &'static str,
        params: serde_json::Value,
        receive: fn(
            &mut crate::app::window::onboarding::GpuiOnboardingWindow,
            Result<serde_json::Value, String>,
            &mut gpui::Context<crate::app::window::onboarding::GpuiOnboardingWindow>,
        ),
        cx: &mut gpui::Context<Self>,
    ) {
        let request = cx
            .background_executor()
            .spawn(async move { gpui_gxserver_rpc_result(path, &params, Duration::from_secs(60)) });
        cx.spawn(async move |this, cx| {
            let result = request.await;
            let _ = this.update(cx, |app, cx| {
                app.update_gpui_onboarding(cx, move |view, cx| receive(view, result, cx));
            });
        })
        .detach();
    }
}
