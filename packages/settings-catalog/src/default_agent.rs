//! Settings > Agents > Default agent (`defaultAgentId`): the agent new chats start with in every
//! project without its own pick, and how the agent of Ghostex's own prompts
//! (`defaultPromptAgentId`) goes along with it.
//!
//! CDXC:AgentLauncher 2026-12-20 DECISION:
//! User approved "Add the picker" (Q2039): one Default agent at the top of Settings > Agents, on every Experience level, that first-run setup's star also sets. Choosing it also sets the agent for the prompts Ghostex sends, unless that was set to something else on purpose. Empty means none was picked yet: new chats start with the agent picked last, as before, so existing users keep what they have.
//!
//! WHY: `defaultPromptAgentId` stays a plain agent id that moves with the default, not an "inherit"
//! value, because older Ghostex apps, phones and gxservers read it directly. Every settings save
//! goes through [`carry_prompt_agent`] (the app's save and gxserver's own when there is no app).
//! SEE-ALSO: packages/gx-core/src/sidebar_menu/agent_choice.rs (which agent a project starts),
//! apps/desktop/src/app/window/settings_modal/tabs/agents/default_agent.rs (the row).

use serde_json::{Map, Value};

/// The Default agent; empty until the user picks one.
pub const DEFAULT_AGENT_SETTING_KEY: &str = "defaultAgentId";
/// The agent that runs the prompts Ghostex sends.
pub const PROMPT_AGENT_SETTING_KEY: &str = "defaultPromptAgentId";

fn agent_id<'a>(settings: &'a Map<String, Value>, key: &str) -> Option<&'a str> {
    settings
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|id| !id.is_empty())
}

/// The Default agent the settings name, if the user picked one.
pub fn default_agent_id(settings: &Map<String, Value>) -> Option<&str> {
    agent_id(settings, DEFAULT_AGENT_SETTING_KEY)
}

fn untouched_prompt_agent_id() -> String {
    crate::default_value(PROMPT_AGENT_SETTING_KEY)
        .and_then(|value| value.as_str())
        .unwrap_or("claude")
        .to_string()
}

fn prompt_agent_id(settings: &Map<String, Value>) -> String {
    agent_id(settings, PROMPT_AGENT_SETTING_KEY)
        .map(str::to_string)
        .unwrap_or_else(untouched_prompt_agent_id)
}

/// On a save from `previous` to `next` that changes the Default agent, moves the prompts' agent
/// along with it, and says whether it did. It stays put when the same save sets it, or when it was
/// set to something else: an agent other than the old default, or, with no default picked yet,
/// other than the untouched value and the agent new chats started with (`last_picked`).
pub fn carry_prompt_agent(
    previous: &Map<String, Value>,
    next: &mut Map<String, Value>,
    last_picked: Option<&str>,
) -> bool {
    let before = default_agent_id(previous);
    let Some(after) = default_agent_id(next).map(str::to_string) else {
        return false;
    };
    if before == Some(after.as_str()) {
        return false;
    }
    let prompt = prompt_agent_id(previous);
    if prompt_agent_id(next) != prompt || prompt == after {
        return false;
    }
    let followed = match before {
        Some(before) => prompt == before,
        None => prompt == untouched_prompt_agent_id() || last_picked == Some(prompt.as_str()),
    };
    if followed {
        next.insert(PROMPT_AGENT_SETTING_KEY.to_string(), Value::String(after));
    }
    followed
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settings(default: &str, prompt: &str) -> Map<String, Value> {
        [
            (DEFAULT_AGENT_SETTING_KEY, default),
            (PROMPT_AGENT_SETTING_KEY, prompt),
        ]
        .into_iter()
        .filter(|(_, id)| !id.is_empty())
        .map(|(key, id)| (key.to_string(), Value::String(id.to_string())))
        .collect()
    }

    /// The prompts' agent after the default goes from `from` to `to`.
    fn carried(from: &str, to: &str, prompt: &str, last: Option<&str>) -> String {
        let previous = settings(from, prompt);
        let mut next = previous.clone();
        next.insert(DEFAULT_AGENT_SETTING_KEY.into(), Value::String(to.into()));
        carry_prompt_agent(&previous, &mut next, last);
        prompt_agent_id(&next)
    }

    #[test]
    fn prompts_go_along_with_the_default() {
        assert_eq!(carried("", "codex", "", None), "codex");
        assert_eq!(carried("codex", "pi", "codex", None), "pi");
        // First-run setup's star set the prompts' agent before there was a default.
        assert_eq!(carried("", "claude", "codex", Some("codex")), "claude");
    }

    #[test]
    fn prompts_stay_where_they_were_set_on_purpose() {
        assert_eq!(carried("codex", "pi", "claude", Some("codex")), "claude");
        assert_eq!(carried("", "claude", "codex", Some("claude")), "codex");
        assert_eq!(carried("codex", "", "codex", None), "codex");
    }

    #[test]
    fn a_save_that_names_the_prompts_agent_keeps_it() {
        let previous = settings("codex", "codex");
        let mut next = settings("pi", "claude");
        assert!(!carry_prompt_agent(&previous, &mut next, None));
        assert_eq!(prompt_agent_id(&next), "claude");
    }
}
