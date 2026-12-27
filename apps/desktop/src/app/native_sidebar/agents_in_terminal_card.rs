//! The sidebar's one notice after the update for people whose agents in the terminal were hidden by
//! themselves, because they run none (shared_settings/agents_in_terminal_default.rs, which queues it
//! and has the user's words). It comes before the other cards of the spot, stays until one of its
//! buttons is pressed, then never comes back. The web build reads nothing of this computer.

use super::appearance::SidebarAppearance;
use crate::GhostexGpuiApp;
use ghostex_settings_catalog::agents_in_terminal::{self, Answer};
use gpui::{AnyElement, StatefulInteractiveElement};
use std::sync::Mutex;

/// Whether the notice waits, read once per app run.
static PENDING: Mutex<Option<bool>> = Mutex::new(None);

pub(super) fn pending() -> bool {
    *PENDING
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_or_insert_with(read_pending)
}

#[cfg(not(ghostex_web))]
fn read_pending() -> bool {
    std::fs::read_to_string(crate::shared_settings::agents_in_terminal_default::notice_file())
        .is_ok_and(|text| text.trim() == "pending")
}

#[cfg(ghostex_web)]
fn read_pending() -> bool {
    false
}

fn finish() {
    *PENDING
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(false);
    #[cfg(not(ghostex_web))]
    if let Err(error) = std::fs::write(
        crate::shared_settings::agents_in_terminal_default::notice_file(),
        "answered\n",
    ) {
        log::warn!("Could not save the agents in the terminal notice's answer: {error}");
    }
}

impl GhostexGpuiApp {
    pub(super) fn render_native_sidebar_agents_in_terminal_card(
        &self,
        appearance: &SidebarAppearance,
        cx: &mut gpui::Context<Self>,
    ) -> Option<AnyElement> {
        if !pending() {
            return None;
        }
        // Answered in Settings meanwhile: nothing is hidden any more, and the notice does not
        // come back when they are hidden again on purpose.
        if agents_in_terminal::shown(
            crate::shared_settings::shared_sidebar_settings_snapshot().object(),
        ) {
            finish();
            return None;
        }
        Some(self.native_sidebar_card(
            "native-sidebar-agents-in-terminal-card",
            "titlebar/terminal-2.svg",
            "Agents in the terminal are hidden",
            "You don't run any, so Ghostex keeps them out of the way. Terminals work as before. Change it in Settings > General.",
            [
                super::github_star::card_button(
                    "native-sidebar-agents-in-terminal-keep",
                    "Keep hidden",
                    None,
                    true,
                    appearance,
                )
                .on_click(cx.listener(|_, _, _, cx| {
                    cx.stop_propagation();
                    finish();
                    cx.refresh_windows();
                })),
                super::github_star::card_button(
                    "native-sidebar-agents-in-terminal-show",
                    "Show them",
                    None,
                    false,
                    appearance,
                )
                .on_click(cx.listener(|app, _, _, cx| {
                    cx.stop_propagation();
                    finish();
                    app.handle_gpui_app_modal_update_settings_patch_message(
                        &serde_json::json!({
                            "patch": { agents_in_terminal::KEY: Answer::Daily.id() },
                            "source": "sidebar:agentsInTerminal",
                        }),
                        cx,
                    );
                    cx.refresh_windows();
                })),
            ],
            appearance,
        ))
    }
}
