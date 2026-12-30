//! The sidebar's one question about Unsend, for whoever has it on: it comes with the third message
//! that waited in a chat here, stays until it is answered, and never comes back, also not on their
//! other computers (packages/settings-catalog/src/unsend.rs has the user's words and who is asked).
//!
//! A sidebar out of view at that moment leaves the question for the next message. One that was up
//! when Ghostex closed comes again with the next message too: nobody answered it.

use super::appearance::SidebarAppearance;
use crate::GhostexGpuiApp;
use ghostex_i18n::{tr, tr_args};
use ghostex_settings_catalog::unsend;
use gpui::{AnyElement, StatefulInteractiveElement};
use serde_json::{Value, json};
use std::sync::atomic::{AtomicBool, Ordering};

/// Shared by every window, like the sidebar's other cards.
static ASKING: AtomicBool = AtomicBool::new(false);

/// Whether the question is up, so the other cards of the sidebar wait.
pub(super) fn asking() -> bool {
    ASKING.load(Ordering::Relaxed)
        && unsend::question_open(
            crate::shared_settings::shared_sidebar_settings_snapshot().object(),
        )
}

impl GhostexGpuiApp {
    /// A message just left a chat box and waits for Unsend.
    pub(crate) fn note_message_waits_for_unsend(&mut self, cx: &mut gpui::Context<Self>) {
        // The browser saves no settings, so nobody could answer there.
        if cfg!(ghostex_web) {
            return;
        }
        let settings = crate::shared_settings::shared_sidebar_settings_snapshot();
        let waited = unsend::count_wait(settings.object());
        let due = waited.map_or_else(
            || unsend::question_due(settings.object()),
            |waited| waited >= unsend::ASK_AFTER,
        );
        if let Some(waited) = waited {
            self.handle_gpui_app_modal_update_settings_patch_message(
                &json!({ "patch": { unsend::WAITS_KEY: waited }, "source": "sidebar:unsend" }),
                cx,
            );
        }
        let in_view = !self.sidebar_layout_collapsed() || self.floating_sidebar_shown();
        if !in_view || !due || ASKING.load(Ordering::Relaxed) {
            return;
        }
        ASKING.store(true, Ordering::Relaxed);
        cx.refresh_windows();
    }

    pub(super) fn render_native_sidebar_unsend_card(
        &self,
        appearance: &SidebarAppearance,
        cx: &mut gpui::Context<Self>,
    ) -> Option<AnyElement> {
        if !ASKING.load(Ordering::Relaxed) {
            return None;
        }
        let settings = crate::shared_settings::shared_sidebar_settings_snapshot();
        if !unsend::question_open(settings.object()) {
            ASKING.store(false, Ordering::Relaxed);
            if !unsend::is_on(settings.object()) {
                // Turned off beside the message or in Settings: that is an answer too.
                let app = cx.entity();
                cx.defer(move |cx| {
                    app.update(cx, |app, cx| app.answer_unsend_question(None, cx));
                });
            }
            return None;
        }
        let seconds =
            ghostex_gx_chat_core::composer::unsend::wait_from_settings(settings.object()) / 1_000;
        let detail: gpui::SharedString = if seconds == 1 {
            tr("Your messages wait 1 second before the agent gets them, so you can unsend them.")
                .into()
        } else {
            tr_args(
                "Your messages wait {seconds} seconds before the agent gets them, so you can unsend them.",
                &[("seconds", &seconds.to_string())],
            )
            .into()
        };
        Some(
            self.native_sidebar_card(
                "native-sidebar-unsend-card",
                "titlebar/arrow-back-up.svg",
                "Keep Unsend?",
                detail,
                [
                    super::github_star::card_button(
                        "native-sidebar-unsend-keep",
                        "Keep",
                        None,
                        true,
                        appearance,
                    )
                    .on_click(cx.listener(|app, _, _, cx| {
                        cx.stop_propagation();
                        app.answer_unsend_question(Some(true), cx);
                    })),
                    super::github_star::card_button(
                        "native-sidebar-unsend-off",
                        "Turn off",
                        None,
                        false,
                        appearance,
                    )
                    .on_click(cx.listener(|app, _, _, cx| {
                        cx.stop_propagation();
                        app.answer_unsend_question(Some(false), cx);
                    })),
                ],
                appearance,
            ),
        )
    }

    /// Ends the question for good. `keep` is the button pressed, `None` when Unsend was turned off
    /// elsewhere meanwhile.
    fn answer_unsend_question(&mut self, keep: Option<bool>, cx: &mut gpui::Context<Self>) {
        ASKING.store(false, Ordering::Relaxed);
        let mut patch = json!({ unsend::ASKED_KEY: true });
        if keep == Some(false) {
            patch[unsend::SWITCH_KEY] = Value::Bool(false);
        }
        self.handle_gpui_app_modal_update_settings_patch_message(
            &json!({ "patch": patch, "source": "sidebar:unsend" }),
            cx,
        );
        cx.refresh_windows();
    }
}
