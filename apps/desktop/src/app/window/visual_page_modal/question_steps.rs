//! The question keys in a Live page's window: Next, Back, Answer Above and Below, Pick and Note
//! step the page's questions (`step` in server/src/visual_pages/kit.rs). They arrive as the
//! configured hotkey while the window's own band has the keyboard, and from the page's key handler
//! (`QuestionStepRequested`, cef/shell/lifecycle.rs) while the page has it, since a page gets its
//! keys before the app's bindings.
//!
//! The user's picks are on the hotkeys (CDXC:Hotkeys 2026-12-03 DECISION in
//! packages/settings-catalog/src/hotkey_definitions.rs).

use super::GpuiVisualPageModalWindow;
use gpui::Context;

impl GpuiVisualPageModalWindow {
    /// Steps the page's questions for the question key `action_id`; false for any other hotkey.
    pub(crate) fn run_question_step(&mut self, action_id: &str, cx: &mut Context<Self>) -> bool {
        let Some(step) = crate::app::hotkeys::gpui_question_step_for_action(action_id) else {
            return false;
        };
        let Some(surface) = self.surface.clone() else {
            return true;
        };
        surface.update(cx, |surface, _| {
            // Pick types in a text question and Note in a note box: the page needs the keyboard.
            if matches!(step, "pick" | "note") {
                surface.focus();
            }
            surface.execute_app_owned_script(&format!(
                "window.__ghostexKit&&__ghostexKit.step&&__ghostexKit.step({});",
                serde_json::Value::from(step)
            ));
        });
        true
    }

    /// Tells the loaded page the keys of Next and Back, the tooltips of the arrows beside its
    /// question marks (kit/question_list.js), and the Pick key.
    pub(super) fn send_question_step_keys(&mut self, cx: &mut Context<Self>) {
        let Some(surface) = self.surface.clone() else {
            return;
        };
        let key = |action: &str| {
            crate::app::hotkeys::gpui_configured_hotkey_label(action)
                .map(|label| page_tip_keys(&label))
                .unwrap_or_default()
        };
        let keys = serde_json::json!({
            "pick": key("questionPick"),
            "next": key("nextWaitingQuestion"),
            "back": key("previousWaitingQuestion"),
        });
        surface.update(cx, |surface, _| {
            surface.execute_app_owned_script(&format!(
                "window.__ghostexKit&&__ghostexKit.stepKeys&&__ghostexKit.stepKeys({keys});"
            ));
        });
    }
}

/// A hotkey label in words with a space between the keys ("Ctrl Alt Shift Enter"): the page has no
/// key font to draw its icons with.
fn page_tip_keys(label: &str) -> String {
    ghostex_settings_catalog::key_icons::key_words(label).replace('+', " ")
}
