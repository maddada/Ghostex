//! What the onboarding reads and writes: the four agents it offers, what the agent scan found,
//! and the few settings it shows.
use serde_json::{Map, Value};

/// One agent card on the first screen: its id, the name on the card, its logo and what the info
/// icon says.
#[derive(Clone, Copy, Debug)]
pub(crate) struct OfferedAgent {
    pub(crate) agent_id: &'static str,
    pub(crate) name: &'static str,
    /// `agent-icons/<icon>.svg`.
    pub(crate) icon: &'static str,
    /// The logo's own colour, or `None` for the text colour.
    pub(crate) brand: Option<u32>,
    pub(crate) about: &'static str,
    /// The small line beside the name for an agent that took another's place.
    pub(crate) formerly: Option<&'static str>,
}

/// CDXC:Onboarding 2026-12-09 DECISION:
/// User (onboarding v2 brief): "Screen 1, pick your agent: only Claude, Codex, Antigravity and Cursor, as big nice cards." Cursor CLI is retired for new chats and Grok Build took its place (CDXC:AgentLauncher 2026-12-03 in server/src/agents/retired.rs), so on Q1003 the user picked "Grok Build card (formerly Cursor)": the fourth card is Grok Build with a small "Formerly Cursor CLI" line beside its name. Supersedes the 2026-11-24 list (Claude Code, Codex, Antigravity, OpenCode, Grok Build).
pub(crate) const OFFERED_AGENTS: [OfferedAgent; 4] = [
    OfferedAgent {
        agent_id: "claude",
        name: "Claude Code",
        icon: "claude",
        brand: Some(0xd97757),
        about: "Anthropic's coding agent. Signs in with your Claude account.",
        formerly: None,
    },
    OfferedAgent {
        agent_id: "codex",
        name: "Codex",
        icon: "codex",
        brand: None,
        about: "OpenAI's coding agent. Signs in with your ChatGPT account.",
        formerly: None,
    },
    OfferedAgent {
        agent_id: "antigravity",
        name: "Antigravity",
        icon: "antigravity-cli",
        brand: Some(0x749bff),
        about: "Google's coding agent. Signs in with your Google account.",
        formerly: None,
    },
    OfferedAgent {
        agent_id: "grok",
        name: "Grok Build",
        icon: "grok-build",
        brand: None,
        about: "xAI's coding agent. Signs in with your xAI account.",
        formerly: Some("Formerly Cursor CLI"),
    },
];

pub(crate) fn offered_agent(agent_id: &str) -> Option<&'static OfferedAgent> {
    OFFERED_AGENTS
        .iter()
        .find(|agent| agent.agent_id == agent_id)
}

/// The workspace views a first run turns on or off, each `<view>ViewTabHidden` in settings.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum ViewKey {
    Browser,
    Docs,
    Code,
    Kanban,
    Automate,
}

impl ViewKey {
    pub(crate) fn hidden_key(self) -> &'static str {
        match self {
            ViewKey::Browser => "browserViewTabHidden",
            ViewKey::Docs => "docsViewTabHidden",
            ViewKey::Code => "codeViewTabHidden",
            ViewKey::Kanban => "kanbanViewTabHidden",
            ViewKey::Automate => "automateViewTabHidden",
        }
    }
}

pub(crate) fn views_patch(changes: &[(ViewKey, bool)]) -> Map<String, Value> {
    let mut patch = Map::new();
    for (key, on) in changes {
        patch.insert(key.hidden_key().to_string(), Value::Bool(!on));
    }
    patch
}

/// One agent the agent scan reported (gxserver's `agentHookStatus` row).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct DetectedAgent {
    pub(crate) agent_id: String,
    pub(crate) installed: bool,
    pub(crate) hooks_installed: bool,
    /// The hook status row said `updateRequired`.
    pub(crate) update_required: bool,
}

/// The scan's rows in the onboarding's shape.
///
/// CDXC:Onboarding 2026-10-28 WHY: an install-on-first-run launcher (Omarchy's `mise use -g …`
/// wrappers, gxserver's `cliInstallsOnDemand`) is not an install: the agent reads as not
/// installed, so Next installs it for real instead of leaving the first chat to a launcher that
/// downloads it then.
pub(crate) fn detected_agents_from_hook_status(payload: &Value) -> Vec<DetectedAgent> {
    let Some(rows) = payload.get("agents").and_then(Value::as_array) else {
        return Vec::new();
    };
    rows.iter()
        .filter_map(|row| {
            let agent_id = row.get("agentId").and_then(Value::as_str)?.to_string();
            let status = row.get("status").and_then(Value::as_str);
            let flag = |key: &str| row.get(key).and_then(Value::as_bool) == Some(true);
            Some(DetectedAgent {
                installed: flag("cliInstalled") && !flag("cliInstallsOnDemand"),
                // An agent Ghostex follows without its hook (`notRequired`) needs nothing more.
                hooks_installed: flag("hookInstalled") || status == Some("notRequired"),
                update_required: status == Some("updateRequired"),
                agent_id,
            })
        })
        .collect()
}

/// The settings the onboarding shows.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct OnboardingSettings {
    pub(crate) agent_session_mode: Map<String, Value>,
    /// True when `preferredAgentInterface` was explicitly saved in the user's settings file.
    pub(crate) preferred_interface_explicit: bool,
    pub(crate) default_prompt_agent_id: String,
    /// The computer's permission level (`agentPermissionLevel`, read the way gxserver counts it).
    pub(crate) permission_level: ghostex_settings_catalog::permission_level::PermissionLevel,
    /// Anonymous usage analytics (`analyticsEnabled`): default true.
    pub(crate) analytics_enabled: bool,
}

impl OnboardingSettings {
    pub(crate) fn from_object(object: &Map<String, Value>) -> Self {
        let text = |key: &str| object.get(key).and_then(Value::as_str).map(str::trim);
        Self {
            agent_session_mode: object
                .get("agentSessionMode")
                .and_then(Value::as_object)
                .cloned()
                .unwrap_or_default(),
            preferred_interface_explicit: matches!(
                text("preferredAgentInterface"),
                Some("chat" | "terminal")
            ),
            default_prompt_agent_id: text("defaultPromptAgentId")
                .filter(|value| !value.is_empty())
                .unwrap_or("claude")
                .chars()
                .take(120)
                .collect(),
            permission_level: ghostex_settings_catalog::permission_level::computer_level(object),
            analytics_enabled: object
                .get("analyticsEnabled")
                .and_then(Value::as_bool)
                .unwrap_or(true),
        }
    }

    /// Shows a patch at once, before the host echoes the saved settings back.
    pub(crate) fn apply_patch(&mut self, patch: &Map<String, Value>) {
        if patch.contains_key("preferredAgentInterface") {
            self.preferred_interface_explicit = true;
        }
        if let Some(modes) = patch.get("agentSessionMode").and_then(Value::as_object) {
            self.agent_session_mode = modes.clone();
        }
        if let Some(value) = patch.get("defaultPromptAgentId").and_then(Value::as_str) {
            self.default_prompt_agent_id = value.to_string();
        }
        if let Some(level) = patch
            .get(ghostex_settings_catalog::permission_level::PERMISSION_LEVEL_SETTING)
            .and_then(Value::as_str)
            .and_then(ghostex_settings_catalog::permission_level::PermissionLevel::parse)
        {
            self.permission_level = level;
        }
        if let Some(value) = patch.get("analyticsEnabled").and_then(Value::as_bool) {
            self.analytics_enabled = value;
        }
    }
}
