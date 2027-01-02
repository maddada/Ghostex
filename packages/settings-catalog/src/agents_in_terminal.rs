//! "How often do you use agents in the terminal?" (`agentsInTerminal`): the one answer that decides
//! whether Ghostex shows agents that run in a terminal. Daily shows everything about them; Rarely
//! and Sometimes hide it. Terminals themselves (New Terminal, the Commands panel, the Terminal
//! view, Actions, Run in terminal) stay for everyone.
//!
//! CDXC:Experience 2026-12-27 DECISION:
//! User: "i wanna do the thing where we remove chill regular advanced please and just focus on optimizing advanced", then on the page: "we are actually keeping the terminal and ability to start terminal in ghostex and all that only thing is the big support we have for customizing the terminal can be a bit more hidden and also the terminal based agetn stuff isn't shown", and "this switch basically should be like: How often do you use Agens in CLI? [Rarely, Sometimes, Daily] and for daily we enable it rarely and sometimes we don't but for sometimes we tell him ghostex supports launching agents in terminalw/e but we highly recommend they use chat". They picked the words "in the terminal", one small row with three small buttons, and a setup step of its own before the agents. People who already have Ghostex and have no agent in a terminal are set to Rarely, with a notice at the bottom of the sidebar after the update; everyone else to Daily. This replaces the levels Chill, Regular and Advanced (CDXC:Experience 2026-11-15 and 2026-12-03), whose switches keep their own rows.
//! SEE-ALSO: availability.rs (`row_hidden` hides [`ROW_KEYS`]), server/src/acp/mod.rs (`agent_acp_setting`), apps/desktop/src/shared_settings/agents_in_terminal_default.rs (people who already have Ghostex), apps/desktop/src/app/window/onboarding/ (the setup step), apps/mobile/app/src/settings/ (the phone follows each computer's answer).

use serde_json::{Map, Value};

/// The settings key. Empty or missing (an older version's file) reads as [`Answer::Daily`], so
/// nothing disappears before someone answered.
pub const KEY: &str = "agentsInTerminal";

/// The question, as the setup and Settings › General ask it.
pub const QUESTION: &str = "How often do you use agents in the terminal?";

/// What the setup and Settings say under the row once Sometimes is picked.
pub const SOMETIMES_NOTE: &str = "Ghostex can run agents in the terminal, but we highly recommend chat. Coordinators, the Inbox and Live pages work much better there.";

/// What the computer and the web say when a hotkey asks a Native chat to become Terminal-based.
pub const SWITCH_NOT_OFFERED_TITLE: &str = "Agents in the terminal are hidden";
pub const SWITCH_NOT_OFFERED_DETAIL: &str = "To use them, pick Daily in Settings > General.";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Answer {
    Rarely,
    Sometimes,
    Daily,
}

impl Answer {
    pub const ALL: [Answer; 3] = [Answer::Rarely, Answer::Sometimes, Answer::Daily];

    pub fn id(self) -> &'static str {
        match self {
            Answer::Rarely => "rarely",
            Answer::Sometimes => "sometimes",
            Answer::Daily => "daily",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Answer::Rarely => "Rarely",
            Answer::Sometimes => "Sometimes",
            Answer::Daily => "Daily",
        }
    }

    pub fn from_id(id: &str) -> Option<Answer> {
        Answer::ALL.into_iter().find(|answer| answer.id() == id)
    }

    /// Whether this answer shows agents that run in a terminal.
    pub fn shows_agents_in_terminal(self) -> bool {
        self == Answer::Daily
    }
}

/// The Settings rows that are only about agents running in a terminal.
pub const ROW_KEYS: &[&str] = &[
    "agentSessionMode",
    "preferredAgentInterface",
    "preferredAgentInterfaceOverrides",
    "agentResumeHooks",
    "readAgentLiveStatus",
    "useAgentHooks",
    "agentHooksAutoInstall",
    "chatComposerTerminalButton",
    "showQuickModelPickerInTerminal",
    "showSessionIdInTerminalPanes",
    "autoSleepAgentIdleMinutes",
    "autoSleepRequireAgentResumeCommand",
    "autoSleepFavoriteAgentSessions",
    "chatStatusLineCommandEnabled",
    "chatStatusLineCommand",
];

/// What a Settings search says in place of a row in [`ROW_KEYS`] while it is hidden.
///
/// CDXC:Settings 2026-12-28 DECISION:
/// The user's brief for the Agents page: "A setting that is hidden must not keep working against
/// the user unseen", with what a search for it shows. The page they picked from said: "A search
/// for one of them finds nothing today. I'd show one line that says why", drawn as the row's name,
/// "Agents in the terminal are hidden. To use them, pick Daily in Settings > General." and Open
/// General. The same page settled the values: saved choices are kept and not used, Read live
/// status takes its helper out of Claude's settings until Daily
/// (server/src/agent_hooks/statusline_setting.rs), and a terminal-only Default agent reads "Last
/// one you picked" (apps/desktop settings_modal/tabs/agents/default_agent.rs).
pub const SEARCH_LINE: &str =
    "Agents in the terminal are hidden. To use them, pick Daily in Settings > General.";

/// The hotkeys that only act on an agent's terminal.
pub const HOTKEY_IDS: &[&str] = &["toggleAgentActions", "toggleChatView"];

/// The answer a saved value stands for.
pub fn answer(saved: Option<&str>) -> Answer {
    saved.and_then(Answer::from_id).unwrap_or(Answer::Daily)
}

/// Whether a settings file (`settings`, its saved keys) shows agents that run in a terminal.
pub fn shown(settings: &Map<String, Value>) -> bool {
    answer(settings.get(KEY).and_then(Value::as_str)).shows_agents_in_terminal()
}

/// Whether new sessions of `family` run native, or `None` when nothing is saved for it: every agent
/// with a native chat while agents in the terminal are hidden, else its saved Session mode
/// (`agentSessionMode`, then the older `agentAcpMode`). The hidden rows keep their saved values, so
/// Daily brings them back as they were.
pub fn runs_native(settings: &Map<String, Value>, family: &str) -> Option<bool> {
    let family = crate::native_agent(family).map_or(family, |agent| agent.family);
    if !shown(settings) && crate::NATIVE_MODE_FAMILIES.contains(&family) {
        return Some(true);
    }
    let saved = |key: &str| settings.get(key).and_then(|modes| modes.get(family));
    if let Some(mode) = saved("agentSessionMode").and_then(Value::as_str) {
        return Some(mode.eq_ignore_ascii_case("non-cli"));
    }
    saved("agentAcpMode").and_then(Value::as_bool)
}

/// The Session modes in force (`{ family: "non-cli" | "agent-cli" }`), for a reader of the whole
/// map: the saved ones, with every agent of [`runs_native`] on Native while hidden.
pub fn session_modes(settings: &Map<String, Value>) -> Map<String, Value> {
    let mut modes = settings
        .get("agentSessionMode")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    if !shown(settings) {
        for family in crate::NATIVE_MODE_FAMILIES {
            modes.insert(family.to_string(), Value::from("non-cli"));
        }
    }
    modes
}

/// The saved default view (`preferredAgentInterface`) in force: Chat while agents in the terminal
/// are hidden.
pub fn default_view(settings: &Map<String, Value>) -> Option<&str> {
    if !shown(settings) {
        return Some("chat");
    }
    settings.get("preferredAgentInterface")?.as_str()
}

/// The saved default view per agent (`preferredAgentInterfaceOverrides`) in force: none while
/// agents in the terminal are hidden.
pub fn view_overrides(settings: &Map<String, Value>) -> Option<&Map<String, Value>> {
    if !shown(settings) {
        return None;
    }
    settings
        .get("preferredAgentInterfaceOverrides")?
        .as_object()
}

/// Whether the Settings row or hotkey `key` is hidden by the answer `saved` reads.
pub fn row_hidden(key: &str, saved: impl FnOnce() -> Option<String>) -> bool {
    (ROW_KEYS.contains(&key) || HOTKEY_IDS.contains(&key))
        && !answer(saved().as_deref()).shows_agents_in_terminal()
}
