//! What the onboarding reads and writes: the four agents it offers, the More agents list, what the
//! agent scan found, and the few settings it shows.
use ghostex_settings_catalog::default_agent::DEFAULT_AGENT_SETTING_KEY;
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

/// One agent of the More agents list.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct MoreAgent {
    pub(crate) agent_id: String,
    pub(crate) name: String,
    pub(crate) icon: String,
    /// gxserver's `canInstall`: `Some(false)` when Ghostex has no way to install the CLI here.
    pub(crate) can_install: Option<bool>,
    /// gxserver's `terminalOnly`: the agent has no chat of its own.
    pub(crate) terminal_only: bool,
}

/// Claude Code run on Anthropic's cloud: a way to run the first card's agent, with no CLI of its
/// own for Next to install.
pub(super) const CLAUDE_CLOUD_AGENT_ID: &str = "claude-cloud";

/// The More agents list: every built-in agent of gxserver's `agentRoster` (a `readSidebarHud {
/// includeAgentRoster }` answer) that is not one of the four cards, in the roster's order. `None`
/// when the answer has no roster.
///
/// CDXC:Onboarding 2026-12-09 DECISION:
/// User, on the first onboarding page: "we need to show 'more agents' and show the user the full list of agents we support". The four cards stay up front; a More agents card under them opens every other agent Ghostex supports. The list is gxserver's own roster, the one Settings > Agents shows (it already leaves out retired Cursor CLI), so an agent added to Ghostex shows here without touching onboarding. Picking one works like a card: Next installs it when it is missing and turns it on (several can be picked, CDXC:Onboarding 2026-12-09 in pick.rs). Custom agents and Claude (cloud), which has nothing to install, are left out, and so is an agent Ghostex has no way to install here (`canInstall: false`, fx today) unless the agent check finds it installed (`GpuiOnboardingWindow::more_agents_shown`).
pub(crate) fn more_agents_from_hud_answer(answer: &Value) -> Option<Vec<MoreAgent>> {
    let roster = answer.get("agentRoster")?.as_array()?;
    Some(
        roster
            .iter()
            .filter(|entry| {
                entry.get("isDefault").and_then(Value::as_bool) == Some(true)
                    && entry.get("retiredFor").is_none()
            })
            .filter_map(|entry| {
                let agent_id = entry.get("agentId")?.as_str()?.trim();
                if agent_id.is_empty()
                    || agent_id == CLAUDE_CLOUD_AGENT_ID
                    || offered_agent(agent_id).is_some()
                {
                    return None;
                }
                let name = entry
                    .get("defaultName")
                    .or_else(|| entry.get("name"))
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|name| !name.is_empty())?;
                Some(MoreAgent {
                    agent_id: agent_id.to_string(),
                    name: name.to_string(),
                    icon: entry
                        .get("icon")
                        .and_then(Value::as_str)
                        .filter(|icon| ghostex_gx_core::agent_logo_svg(icon).is_some())
                        .unwrap_or("acp")
                        .to_string(),
                    can_install: entry.get("canInstall").and_then(Value::as_bool),
                    terminal_only: entry.get("terminalOnly").and_then(Value::as_bool) == Some(true),
                })
            })
            .collect(),
    )
}

/// The name and logo a screen draws for an agent: one of the four cards or a More agent.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct AgentFace {
    pub(crate) name: String,
    /// `agent-icons/<icon>.svg`.
    pub(crate) icon: String,
    /// The logo's own colour, or `None` for the text colour.
    pub(crate) brand: Option<u32>,
}

impl AgentFace {
    pub(crate) fn offered(agent: &OfferedAgent) -> Self {
        Self {
            name: agent.name.to_string(),
            icon: agent.icon.to_string(),
            brand: agent.brand,
        }
    }

    /// A white logo takes the text colour, as Codex's and Grok Build's cards do, so it shows on a
    /// light theme.
    pub(crate) fn more(agent: &MoreAgent) -> Self {
        let brand = ghostex_gx_core::agent_logo_color(&agent.icon)
            .and_then(|hex| u32::from_str_radix(hex.trim_start_matches('#'), 16).ok())
            .filter(|color| *color != 0xffffff);
        Self {
            name: agent.name.clone(),
            icon: agent.icon.clone(),
            brand,
        }
    }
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
    pub(crate) quick_tasks_explicit: bool,
    /// The saved answer to "How often do you use agents in the terminal?", once there is one.
    pub(crate) agents_in_terminal: Option<ghostex_settings_catalog::agents_in_terminal::Answer>,
    /// The star: Settings > Agents > Default agent, or before one is picked the agent of
    /// Ghostex's own prompts, which an earlier setup saved the star as.
    pub(crate) default_agent_id: String,
    /// `default_agent_id` is a saved Default agent.
    pub(crate) default_agent_saved: bool,
    /// The computer's permission level (`agentPermissionLevel`, read the way gxserver counts it).
    pub(crate) permission_level: ghostex_settings_catalog::permission_level::PermissionLevel,
    /// Anonymous usage analytics (`analyticsEnabled`): default true.
    pub(crate) analytics_enabled: bool,
    /// The look screen's picks: `sidebarTheme` (system, plain-light, dark-2) and `windowGlass`
    /// (opaque, frosted).
    pub(crate) sidebar_theme: String,
    pub(crate) window_glass: String,
    /// The built-in theme the saved colours are (`applied_theme`, as Settings > Themes marks it),
    /// so the Look screen highlights it when it opens.
    pub(crate) applied_theme: Option<String>,
    /// The artwork behind the window in Dark and in Light (`windowArt`, `windowArtLight`; `none`
    /// shows none), for the look screen's Artwork switch.
    pub(crate) window_art: String,
    pub(crate) window_art_light: String,
}

impl OnboardingSettings {
    pub(crate) fn from_object(object: &Map<String, Value>) -> Self {
        let text = |key: &str| object.get(key).and_then(Value::as_str).map(str::trim);
        // A setting the file does not name is its catalog default.
        let art = |key: &str| {
            text(key)
                .or_else(|| ghostex_settings_catalog::default_value(key).and_then(|v| v.as_str()))
                .unwrap_or("none")
                .to_string()
        };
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
            agents_in_terminal: text(ghostex_settings_catalog::agents_in_terminal::KEY)
                .and_then(ghostex_settings_catalog::agents_in_terminal::Answer::from_id),
            quick_tasks_explicit: [
                "sessionTitleGenerationAgent",
                "sessionTitleGenerationModel",
                "sessionTitleGenerationEffort",
            ]
            .iter()
            .any(|key| object.contains_key(*key)),
            default_agent_saved: text(DEFAULT_AGENT_SETTING_KEY)
                .is_some_and(|value| !value.is_empty()),
            default_agent_id: text(DEFAULT_AGENT_SETTING_KEY)
                .filter(|value| !value.is_empty())
                .or_else(|| text("defaultPromptAgentId"))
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
            sidebar_theme: text("sidebarTheme").unwrap_or("dark-2").to_string(),
            window_glass: text("windowGlass").unwrap_or("frosted").to_string(),
            applied_theme: applied_theme_id(object),
            window_art: art("windowArt"),
            window_art_light: art("windowArtLight"),
        }
    }

    /// Shows a patch at once, before the host echoes the saved settings back.
    pub(crate) fn apply_patch(&mut self, patch: &Map<String, Value>) {
        if patch.contains_key("sessionTitleGenerationAgent") {
            self.quick_tasks_explicit = true;
        }
        if let Some(answer) = patch
            .get(ghostex_settings_catalog::agents_in_terminal::KEY)
            .and_then(Value::as_str)
            .and_then(ghostex_settings_catalog::agents_in_terminal::Answer::from_id)
        {
            self.agents_in_terminal = Some(answer);
        }
        if patch.contains_key("preferredAgentInterface") {
            self.preferred_interface_explicit = true;
        }
        if let Some(modes) = patch.get("agentSessionMode").and_then(Value::as_object) {
            self.agent_session_mode = modes.clone();
        }
        if let Some(value) = patch.get(DEFAULT_AGENT_SETTING_KEY).and_then(Value::as_str) {
            self.default_agent_saved = true;
            self.default_agent_id = value.to_string();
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
        for (key, field) in [
            ("sidebarTheme", &mut self.sidebar_theme),
            ("windowGlass", &mut self.window_glass),
            ("windowArt", &mut self.window_art),
            ("windowArtLight", &mut self.window_art_light),
        ] {
            if let Some(value) = patch.get(key).and_then(Value::as_str) {
                *field = value.to_string();
            }
        }
    }
}

/// The gallery theme whose colours are saved now; with no theme colours saved at all, Default.
fn applied_theme_id(object: &Map<String, Value>) -> Option<String> {
    use super::super::settings_modal::store::SettingsValues;
    use super::super::settings_modal::tabs::theme::prompt_gallery::{
        applied_theme, gallery_themes,
    };
    let themes = gallery_themes();
    let values = SettingsValues::from_map(object.clone());
    if let Some((theme, _, _)) = applied_theme(&themes, &values) {
        return Some(theme.id.clone());
    }
    let saved_colours = object
        .get(ghostex_settings_catalog::theme_roles::THEME_ROLES_SETTING)
        .and_then(Value::as_object)
        .is_some_and(|roles| {
            roles.values().any(|appearance| {
                appearance
                    .as_object()
                    .is_some_and(|roles| !roles.is_empty())
            })
        });
    (!saved_colours)
        .then(|| {
            themes
                .iter()
                .find(|theme| theme.id == super::look_step::DEFAULT_THEME)
        })
        .flatten()
        .map(|theme| theme.id.clone())
}
