//! Fast mode and Plan mode for a Native Codex chat: both ride on every `turn/start`.

use serde_json::{json, Map, Value};

/// CDXC:AgentProviders 2026-11-29 DECISION:
/// User (agent GUI picks, item 1): "Fast and Plan work: send serviceTier and collaborationMode with each turn ... Plan off must no longer become Ask."
/// A Native Codex chat's Fast mode and Plan mode rows did nothing: gxserver dropped Fast, refused Plan on, and read Plan off (`default`) as the Ask approval level. Codex's app-server takes both with a turn: `serviceTier` (`"fast"`, or an explicit `null` for standard speed) and `collaborationMode` (`plan` or `default`, with the turn's model and effort, which Codex requires there). The collaboration mode is sent with every turn, default included, so the chat's Plan row and Codex never disagree; without it a thread last left in Plan mode elsewhere would stay there while the row read off. Codex adds its own instructions for the mode (the `developer_instructions` left out here), beside the thread's own.
/// Fast is sent only once it was picked in this chat, so a chat that never touches it keeps the tier from the user's Codex config; until then the row shows the tier Codex reported for the thread.
/// Plan mode lasts for the Native host's life and starts off, as a new Codex terminal does.
/// SEE-ALSO: `set_codex_turn_options` in channel.rs (the `turn_options` command), `read_options` in session_chat_model_selection.rs (which `mode` values are collaboration modes), `plan_mode_id` in packages/gx-chat-core/src/menus/option_menu.rs (the chat's row).
#[derive(Default)]
pub(super) struct CodexTurnOptions {
    pub(super) plan_mode: bool,
    /// `None` until Fast mode is picked in this chat.
    pub(super) fast_mode: Option<bool>,
    /// The tier Codex reported when the thread opened (`serviceTier` of `thread/start` and
    /// `thread/resume`).
    pub(super) thread_service_tier: Option<String>,
}

impl CodexTurnOptions {
    /// Whether the next turn runs on the fast tier, as far as this host knows.
    pub(super) fn fast_on(&self) -> bool {
        self.fast_mode.unwrap_or_else(|| {
            self.thread_service_tier
                .as_deref()
                .is_some_and(|tier| matches!(tier.trim(), "fast" | "priority"))
        })
    }

    /// Takes a `turn_options` command's `planMode` and `fastMode`; a field left out keeps its value.
    pub(super) fn apply(&mut self, params: &Value) {
        if let Some(plan) = params.get("planMode").and_then(Value::as_bool) {
            self.plan_mode = plan;
        }
        if let Some(fast) = params.get("fastMode").and_then(Value::as_bool) {
            self.fast_mode = Some(fast);
        }
    }

    /// Adds `serviceTier` and `collaborationMode` to a `turn/start`.
    pub(super) fn add_to_turn(
        &self,
        turn_params: &mut Map<String, Value>,
        model: Option<&str>,
        effort: Option<&str>,
    ) {
        match self.fast_mode {
            Some(true) => {
                turn_params.insert("serviceTier".to_string(), json!("fast"));
            }
            Some(false) => {
                turn_params.insert("serviceTier".to_string(), Value::Null);
            }
            None => {}
        }
        // Codex requires the model inside a collaboration mode; a chat whose model is not known
        // yet sends none and Codex keeps the thread's mode.
        let Some(model) = model.map(str::trim).filter(|m| !m.is_empty()) else {
            return;
        };
        let mut settings = Map::new();
        settings.insert("model".to_string(), json!(model));
        if let Some(effort) = effort.map(str::trim).filter(|e| !e.is_empty()) {
            settings.insert("reasoning_effort".to_string(), json!(effort));
        }
        turn_params.insert(
            "collaborationMode".to_string(),
            json!({
                "mode": if self.plan_mode { "plan" } else { "default" },
                "settings": settings,
            }),
        );
    }
}
