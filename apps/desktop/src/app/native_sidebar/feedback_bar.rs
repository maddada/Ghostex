//! Feedback or Bug at the sidebar's bottom (getting_started/): what it opens, and what hiding it
//! does.
//!
//! CDXC:Feedback 2026-12-27 DECISION:
//! User: "we need to add a new bar that allows the user to submit bugs/feedback", then "let the user dismiss it. When dismissed, open the sidebar's menu and highlight its Send Bug / Feedback row, with a short note there asking them to please report any issues they find, and saying we aim to resolve bugs and feedback within a very short time. Show that highlight once on dismiss, then the bar stays gone (remember it)" (2026-12-09). Since 2026-12-27 it is no bar of its own but the "Feedback or Bug" button in the Getting started card's last row (CDXC:Achievements 2026-12-27 in getting_started/mod.rs), so it can be hidden only once that card's steps are gone. Hidden is for good on this computer (one small file in Ghostex's state folder; the web build forgets on reload).
//! SEE-ALSO: packages/gx-core/src/sidebar_menu/navigation.rs (the ☰ row), apps/mobile/app/src/screens/FeedbackScreen.tsx (the phone's form).

use crate::GhostexGpuiApp;
use std::sync::Mutex;

/// What the menu row says when the × points it out.
const MENU_NOTE: &str =
    "Please report any issue you find. We aim to fix bugs and feedback very quickly.";

/// `None` until first read.
static DISMISSED: Mutex<Option<bool>> = Mutex::new(None);

#[cfg(not(ghostex_web))]
fn state_path() -> Option<std::path::PathBuf> {
    Some(
        crate::shared_settings::ghostex_storage_paths()
            .state_dir
            .join("feedback-bar.json"),
    )
}

#[cfg(ghostex_web)]
fn state_path() -> Option<std::path::PathBuf> {
    None
}

pub(super) fn dismissed() -> bool {
    let mut held = DISMISSED
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    *held.get_or_insert_with(|| {
        state_path()
            .and_then(|path| std::fs::read(path).ok())
            .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).ok())
            .is_some_and(|state| state["dismissed"] == true)
    })
}

fn dismiss() {
    *DISMISSED
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(true);
    let Some(path) = state_path() else {
        return;
    };
    let written = path
        .parent()
        .map_or(Ok(()), std::fs::create_dir_all)
        .and_then(|()| std::fs::write(&path, br#"{ "dismissed": true }"#));
    if let Err(error) = written {
        log::warn!("Could not save that Feedback or Bug is hidden: {error}");
    }
}

impl GhostexGpuiApp {
    /// Opens the Send Bug / Feedback pop-up, the way the ☰ menu's row does.
    pub(super) fn open_native_sidebar_feedback(&mut self, cx: &mut gpui::Context<Self>) {
        self.dispatch_native_sidebar_ui(
            serde_json::json!({ "type": "sidebarAction", "action": "feedback" }),
            cx,
        );
    }

    /// Hides the button for good and shows, once, where it still is.
    pub(super) fn dismiss_native_sidebar_feedback(
        &self,
        press: gpui::Point<gpui::Pixels>,
        window: &mut gpui::Window,
        cx: &mut gpui::Context<Self>,
    ) {
        dismiss();
        let scale = self
            .native_sidebar
            .snapshot
            .as_ref()
            .map_or(1.0, |snapshot| {
                super::appearance::SidebarAppearance::from_hud(&snapshot.hud, window).scale
            });
        self.point_out_menu_row("feedback", MENU_NOTE, press, scale, window, cx);
    }

    /// Opens the ☰ menu with the row of `action` pointed out and `note` under it, as the button that
    /// did the same goes.
    pub(super) fn point_out_menu_row(
        &self,
        action: &str,
        note: &str,
        press: gpui::Point<gpui::Pixels>,
        scale: f32,
        window: &mut gpui::Window,
        cx: &mut gpui::Context<Self>,
    ) {
        let Some(snapshot) = self.native_sidebar.snapshot.as_ref() else {
            return;
        };
        let mut items = self.native_sidebar_more_menu_now(
            &snapshot.more_menu,
            true,
            snapshot.commands_shortcut.as_deref(),
            cx,
        );
        let Some(row) = items.as_array_mut().and_then(|rows| {
            rows.iter_mut()
                .find(|row| row["command"]["action"] == action)
        }) else {
            return;
        };
        row["detail"] = serde_json::Value::String(note.to_string());
        row["callout"] = serde_json::Value::Bool(true);
        Self::toggle_native_sidebar_more_menu(
            &items,
            self.native_sidebar
                .more_button_bounds
                .get()
                .unwrap_or_else(|| gpui::Bounds {
                    origin: press,
                    size: gpui::size(gpui::px(1.0), gpui::px(1.0)),
                }),
            press,
            scale,
            window,
            cx,
        );
    }
}
