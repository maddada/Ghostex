//! What Settings > System > Permissions asks of SpaceO and Fast Computer Use
//! (app/mac_permissions/): SpaceO's own request to macOS, and the restarts that let a tool use
//! what macOS allowed after it started (helpers in helpers/os_cli/tool_permissions.rs).

use crate::app::core::*;
use crate::app::helpers::os_cli::cua_driver_status::*;
use crate::app::helpers::os_cli::process_and_constants::*;
use crate::app::helpers::os_cli::spaceo_status::*;
use crate::app::helpers::os_cli::tool_permissions::*;

impl GhostexGpuiApp {
    /// SpaceO asks macOS for what it is missing, so it is listed in System Settings, then the list
    /// for `permission` opens with the floating permission bar beside it (permission_guide/).
    /// macOS shows its own request only once, so without the list a second click would show
    /// nothing.
    pub(crate) fn ask_macos_for_gpui_spaceo(
        &mut self,
        permission: &'static str,
        cx: &mut gpui::Context<Self>,
    ) {
        let Some(path) = gpui_spaceo_executable_path() else {
            return;
        };
        let list_url = match permission {
            "accessibility" => GPUI_MACOS_ACCESSIBILITY_PREFERENCES_URL,
            _ => GPUI_MACOS_SCREEN_RECORDING_PREFERENCES_URL,
        };
        let guide_path = path.clone();
        let asked = cx
            .background_executor()
            .spawn(async move { gpui_spaceo_request_permissions(&path) });
        cx.spawn(async move |this, cx| {
            let asked = asked.await;
            let _ = this.update(cx, |this, cx| {
                if let Err(message) = asked {
                    this.dispatch_gpui_app_modal_toast(
                        "warning",
                        "SpaceO could not ask macOS for permission",
                        &message,
                        cx,
                    );
                }
                this.open_gpui_macos_system_settings_url(list_url, "askMacosForSpaceo", cx);
                this.open_gpui_permission_guide(guide_path, permission, cx);
            });
        })
        .detach();
    }

    /// Restart CuaDriver's daemon so it picks up what macOS allows now: the row's button, and
    /// by itself at the end of Allow.
    pub(crate) fn restart_gpui_cua_driver(&mut self, cx: &mut gpui::Context<Self>) {
        let Some(path) = gpui_cua_driver_executable_path() else {
            return;
        };
        let background = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            let restart = background.spawn(async move { gpui_cua_driver_restart_daemon(&path) });
            let result = restart.await;
            let _ = this.update(cx, |this, cx| {
                if let Some(Err(message)) = result {
                    this.dispatch_gpui_app_modal_toast(
                        "warning",
                        "Fast Computer Use did not restart",
                        if message.is_empty() {
                            "Try the Restart button again."
                        } else {
                            &message
                        },
                        cx,
                    );
                }
                this.read_mac_permissions(cx);
            });
        })
        .detach();
    }

    /// Restart SpaceO once its agents finish so its daemon picks up grants made after it started.
    pub(crate) fn restart_gpui_spaceo(&mut self, cx: &mut gpui::Context<Self>) {
        let Some(path) = gpui_spaceo_executable_path() else {
            return;
        };
        let background = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            let restart = background.spawn(async move { gpui_spaceo_restart_daemon(&path) });
            let result = restart.await;
            let _ = this.update(cx, |this, cx| {
                match result {
                    Some(Ok(())) => this.dispatch_gpui_app_modal_toast(
                        "success",
                        "SpaceO restarted",
                        "SpaceO now runs with the permissions you granted.",
                        cx,
                    ),
                    Some(Err(message)) => this.dispatch_gpui_app_modal_toast(
                        "warning",
                        "SpaceO did not restart",
                        if message.is_empty() {
                            "Try Restart SpaceO again."
                        } else {
                            &message
                        },
                        cx,
                    ),
                    None => {}
                }
                this.read_mac_permissions(cx);
            });
        })
        .detach();
    }
}
