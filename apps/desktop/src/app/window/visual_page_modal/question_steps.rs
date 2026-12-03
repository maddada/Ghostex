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

    /// Tells the loaded page the Pick key, which its Send button's tooltip shows.
    pub(super) fn send_question_step_keys(&mut self, cx: &mut Context<Self>) {
        let Some(surface) = self.surface.clone() else {
            return;
        };
        let keys = serde_json::json!({
            "pick": crate::app::hotkeys::gpui_configured_hotkey_label("questionPick")
                .map(|label| page_tip_keys(&label))
                .unwrap_or_default(),
        });
        surface.update(cx, |surface, _| {
            surface.execute_app_owned_script(&format!(
                "window.__ghostexKit&&__ghostexKit.stepKeys&&__ghostexKit.stepKeys({keys});"
            ));
        });
    }
}

/// A hotkey label ("⌃⌥Enter", "Ctrl+Alt+Shift+Enter") as the page tooltip's key caps, one per
/// space-separated part ("⌃ ⌥ Enter", "Ctrl Alt Shift Enter").
fn page_tip_keys(label: &str) -> String {
    if label.contains('+') && label.len() > 1 {
        return label
            .split('+')
            .filter(|part| !part.is_empty())
            .collect::<Vec<_>>()
            .join(" ");
    }
    let mut caps: Vec<String> = Vec::new();
    let mut rest = String::new();
    for character in label.chars() {
        if matches!(character, '⌃' | '⌥' | '⇧' | '⌘') && rest.is_empty() {
            caps.push(character.to_string());
        } else {
            rest.push(character);
        }
    }
    if !rest.is_empty() {
        caps.push(rest);
    }
    caps.join(" ")
}
