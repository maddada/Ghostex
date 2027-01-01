//! The small notices about one permission, outside Settings: something you just used needs it, or
//! macOS turned it off.
//!
//! CDXC:MacPermissions 2026-12-24 DECISION: the user picked "One small notice, once" for a
//! permission that was on and goes away (Q2567): it stays until it is answered or closed and does
//! not come back for the same loss. Using something that is not allowed offers Allow right there.
//! Both are the app's small toast with its action behind a divider (CDXC:AppModal 2026-12-22 in
//! window/toast.rs), never the notice in the middle of the window.

use std::rc::Rc;

use ghostex_gx_protocol::mac_permissions::{MacPermissionId, MacPermissionState};
use gpui::WeakEntity;
use serde_json::json;

use super::{WalkFrom, read_rows};
use crate::GhostexGpuiApp;
use crate::app::window::toast::{
    GPUI_APP_TOAST_DEFAULT_DURATION_MS, GpuiAppToast, GpuiAppToastAction, GpuiAppToastLevel,
    GpuiChatUndoToast,
};

const TOAST_ID: &str = "mac-permissions";

/// What the notice's one action does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Does {
    Allow(MacPermissionId),
    Restart(MacPermissionId),
    OpenPage,
}

/// The notice when you use something that isn't allowed yet.
fn needed_words(id: MacPermissionId) -> (&'static str, &'static str) {
    match id {
        MacPermissionId::Screenshots => {
            ("Allow screenshots first", "macOS blocks them until you do.")
        }
        MacPermissionId::Microphone => (
            "Allow the microphone first",
            "macOS blocks it until you do.",
        ),
        _ => ("macOS blocks this", "Allow it once and it works."),
    }
}

impl GhostexGpuiApp {
    /// Something the user just did needs `id`: offers Allow, or the restart that is all it still
    /// takes.
    pub(crate) fn offer_mac_permission(
        &mut self,
        id: MacPermissionId,
        cx: &mut gpui::Context<Self>,
    ) {
        if !cfg!(target_os = "macos") {
            return;
        }
        cx.spawn(async move |this, cx| {
            let state = read_rows(&this, vec![id], cx)
                .await
                .and_then(|readings| readings.first().map(|reading| reading.row.state));
            let _ = this.update(cx, |app, cx| match state {
                Some(MacPermissionState::NeedsRestart | MacPermissionState::Allowed) => {
                    app.offer_restart_for_mac_permission(id, cx);
                }
                _ => {
                    let (title, line) = needed_words(id);
                    app.show_mac_permission_notice(
                        title.to_string(),
                        line,
                        Some(("Allow", Does::Allow(id))),
                        false,
                        cx,
                    );
                }
            });
        })
        .detach();
    }

    /// These were allowed and no longer are.
    pub(super) fn tell_mac_permissions_went_away(
        &mut self,
        gone: &[MacPermissionId],
        cx: &mut gpui::Context<Self>,
    ) {
        match gone {
            [] => {}
            [id] => self.show_mac_permission_notice(
                id.stopped_title().to_string(),
                id.stopped_detail(),
                Some(("Turn back on", Does::Allow(*id))),
                true,
                cx,
            ),
            several => self.show_mac_permission_notice(
                format!("{} permissions are off", several.len()),
                "macOS turned them off for Ghostex.",
                Some(("Show them", Does::OpenPage)),
                true,
                cx,
            ),
        }
    }

    fn offer_restart_for_mac_permission(
        &mut self,
        id: MacPermissionId,
        cx: &mut gpui::Context<Self>,
    ) {
        self.show_mac_permission_notice(
            "Restart Ghostex to finish".to_string(),
            "Your agents keep working.",
            Some(("Restart", Does::Restart(id))),
            true,
            cx,
        );
    }

    /// A walk that began on a notice ended with the permission on.
    pub(super) fn tell_mac_permission_allowed(
        &mut self,
        id: MacPermissionId,
        cx: &mut gpui::Context<Self>,
    ) {
        // Its helper only sees what it was allowed when it starts.
        if self.freefall.waits_for_macos() {
            self.retry_freefall(cx);
        }
        let needs_restart = super::STATE.with(|state| {
            let state = state.borrow();
            state.now.as_ref().is_some_and(|now| now.needs_restart(id))
        });
        if needs_restart && id.held_by_ghostex() {
            self.offer_restart_for_mac_permission(id, cx);
            return;
        }
        let title = match id {
            MacPermissionId::Screenshots => "Screenshots work now".to_string(),
            MacPermissionId::Freefall => "Freefall works now".to_string(),
            _ => format!("{} is on", id.title()),
        };
        self.show_mac_permission_notice(title, "", None, false, cx);
    }

    /// Ghostex restarted for a permission a notice asked for: says so once it is really there.
    pub(super) fn check_mac_permission_after_restart(
        &mut self,
        id: MacPermissionId,
        cx: &mut gpui::Context<Self>,
    ) {
        cx.spawn(async move |this, cx| {
            let state = read_rows(&this, vec![id], cx)
                .await
                .and_then(|readings| readings.first().map(|reading| reading.row.state));
            if state == Some(MacPermissionState::Allowed) {
                let _ = this.update(cx, |app, cx| app.tell_mac_permission_allowed(id, cx));
            }
        })
        .detach();
    }

    fn show_mac_permission_notice(
        &mut self,
        title: String,
        line: &str,
        button: Option<(&str, Does)>,
        stays: bool,
        cx: &mut gpui::Context<Self>,
    ) {
        let app = cx.weak_entity();
        let level = if button.is_some() {
            GpuiAppToastLevel::Warning
        } else {
            GpuiAppToastLevel::Success
        };
        let action = button.map(|(label, does)| {
            GpuiAppToastAction::ChatUndo(Box::new(GpuiChatUndoToast {
                chat: WeakEntity::new_invalid(),
                command: json!({ "macPermissions": label }),
                label: Some(label.to_string()),
                clock: Default::default(),
                run: Some(Rc::new(move |cx| {
                    let _ = app.update(cx, |app, cx| match does {
                        Does::Allow(id) => {
                            app.allow_mac_permissions(vec![id], WalkFrom::Notice(id), cx);
                        }
                        Does::Restart(id) => app.restart_for_mac_permissions(Some(id), cx),
                        Does::OpenPage => app.open_mac_permissions_page(None, cx),
                    });
                })),
            }))
        });
        self.upsert_gpui_app_toast(
            GpuiAppToast {
                id: TOAST_ID.to_string(),
                level,
                title,
                description: (!line.is_empty()).then(|| line.to_string()),
                copy_text: None,
                action,
                loading: false,
                persistent: stays,
                duration_ms: 2 * GPUI_APP_TOAST_DEFAULT_DURATION_MS,
                epoch: 0,
            },
            cx,
        );
    }
}
