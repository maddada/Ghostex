//! The host Mac only. A fresh signed helper reports effective grants. The AppKit
//! guide never opens a pane for a permission the helper already has.
use super::*;
use crate::app::helpers::{
    GPUI_MACOS_ACCESSIBILITY_PREFERENCES_URL, GPUI_MACOS_SCREEN_RECORDING_PREFERENCES_URL,
};
use ghostex_gx_protocol::remote_screen::{RemoteScreenPermissions, ScreenPermission};
use std::{
    cell::Cell,
    ffi::{CString, c_char},
};

unsafe extern "C" {
    fn GhostexScreenGuideOpen() -> bool;
    fn GhostexScreenGuideShow(
        bundle: *const c_char,
        recording: bool,
        stale: bool,
        ready: bool,
        remote_desktop: bool,
    );
    fn GhostexScreenGuideClose();
}

thread_local! {
    static GENERATION: Cell<u64> = const { Cell::new(0) };
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct Probe {
    bundle: String,
    permissions: RemoteScreenPermissions,
    changed_signature: bool,
    /// GhostexScreen is signed for Privacy & Security > Remote Desktop (server permissions.rs);
    /// the "All set" card then asks to check that row and stays open until Done.
    #[serde(default)]
    persistent_content_capture: bool,
}

/// Ends the guide, so its next check never moves a card that is not its own any more.
pub(super) fn stop() {
    GENERATION.with(|v| v.set(v.get() + 1));
    // SAFETY: called on the main thread.
    unsafe { GhostexScreenGuideClose() }
}

pub(super) fn open(cx: &mut gpui::Context<GhostexGpuiApp>) {
    let id = GENERATION.with(|v| {
        v.set(v.get() + 1);
        v.get()
    });
    let bg = cx.background_executor().clone();
    cx.spawn(async move |this, cx| {
        let started = std::time::Instant::now();
        let mut pane = None;
        loop {
            let result = bg
                .spawn(async {
                    let value = post(
                        None,
                        "/api/remoteScreenAskPermissions",
                        &json!({"probeGuide":true}),
                    )
                    .ok()?;
                    serde_json::from_value::<Probe>(value).ok()
                })
                .await;
            // Main thread only. A later explicit reopen supersedes an outstanding probe.
            if GENERATION.with(Cell::get) != id
                || (pane.is_some() && !unsafe { GhostexScreenGuideOpen() })
            {
                return;
            }
            if started.elapsed() >= Duration::from_secs(600) {
                unsafe {
                    GhostexScreenGuideClose();
                }
                return;
            }
            if let Some(probe) = result {
                let p = probe.permissions;
                let next = p.next_missing().map(|permission| match permission {
                    ScreenPermission::Recording => GPUI_MACOS_SCREEN_RECORDING_PREFERENCES_URL,
                    ScreenPermission::Accessibility => GPUI_MACOS_ACCESSIBILITY_PREFERENCES_URL,
                });
                if next != pane {
                    let Ok(path) = CString::new(probe.bundle) else {
                        return;
                    };
                    let _ = this.update(cx, |app, cx| {
                        if let Some(url) = next {
                            app.open_gpui_macos_system_settings_url(
                                url,
                                "remoteScreenAskPermissions",
                                cx,
                            );
                        }
                        // SAFETY: AppKit copies the file URL synchronously on the main thread.
                        unsafe {
                            GhostexScreenGuideShow(
                                path.as_ptr(),
                                !p.screen_recording,
                                probe.changed_signature,
                                next.is_none(),
                                probe.persistent_content_capture,
                            );
                        }
                    });
                    pane = next;
                }
                if next.is_none() {
                    if probe.persistent_content_capture {
                        // The Remote Desktop row cannot be read; the card stays until Done.
                        return;
                    }
                    bg.timer(Duration::from_secs(3)).await;
                    if GENERATION.with(Cell::get) == id {
                        unsafe {
                            GhostexScreenGuideClose();
                        }
                    }
                    return;
                }
            } else if pane.is_none() {
                let _ = this.update(cx, |app, cx| {
                    app.dispatch_gpui_app_modal_toast(
                        "warning",
                        "Couldn't check screen access",
                        "Open Settings > System > Permissions and press Allow beside Remote screen.",
                        cx,
                    );
                });
                return;
            }
            bg.timer(Duration::from_millis(1400)).await;
        }
    })
    .detach();
}
