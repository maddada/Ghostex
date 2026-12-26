//! The model providers, the selection a pick carries, and the scope rules.
//!
//! Port of the surviving half of `packages/shared/session-chat-presentation/model-picker.ts`.

use serde::{Deserialize, Serialize};

/// The agents whose model lineup the model menu can draw.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ModelPickerProvider {
    Codex,
    Claude,
    Cursor,
    Grok,
    Antigravity,
    #[serde(rename = "opencode")]
    OpenCode,
    Hermes,
    Pi,
    Omp,
    Empryo,
    Dsh,
    Kiro,
    Fx,
    /// An Any ACP agent: a Settings agent that works like Any ACP agent, or one added with
    /// `ghostex acp-agents add`, which runs as `acp-<id>`. Its tab lists that agent's own models,
    /// in its own chat only.
    Acp,
    Muse,
    #[serde(rename = "command-code")]
    CommandCode,
    /// ZCode's tab exists only in the pickers with no chat behind them that start threads
    /// (Settings > Coordinators > Thread models): its terminal app has no model flag and a chat
    /// has no way to switch it, so [`model_picker_provider`] maps no agent to it and a chat's own
    /// catalogs leave it out (`inputs::model_menu_catalogs`). A thread's pick reaches the agent as
    /// a `/model` line ahead of its brief (server/src/ghostex_cli/coordinator/threads.rs).
    Zcode,
}

impl ModelPickerProvider {
    /// The wire spelling, which is also the catalog's agent id and the favorites key's prefix.
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Codex => "codex",
            Self::Claude => "claude",
            Self::Cursor => "cursor",
            Self::Grok => "grok",
            Self::Antigravity => "antigravity",
            Self::OpenCode => "opencode",
            Self::Hermes => "hermes",
            Self::Pi => "pi",
            Self::Omp => "omp",
            Self::Empryo => "empryo",
            Self::Dsh => "dsh",
            Self::Kiro => "kiro",
            Self::Fx => "fx",
            Self::Acp => "acp",
            Self::Muse => "muse",
            Self::CommandCode => "command-code",
            Self::Zcode => "zcode",
        }
    }

    /// The provider with this id, or `None`.
    pub fn from_wire(value: &str) -> Option<Self> {
        match value {
            "codex" => Some(Self::Codex),
            "claude" => Some(Self::Claude),
            "cursor" => Some(Self::Cursor),
            "grok" => Some(Self::Grok),
            "antigravity" => Some(Self::Antigravity),
            "opencode" => Some(Self::OpenCode),
            "hermes" => Some(Self::Hermes),
            "pi" => Some(Self::Pi),
            "omp" => Some(Self::Omp),
            "empryo" => Some(Self::Empryo),
            "dsh" => Some(Self::Dsh),
            "kiro" => Some(Self::Kiro),
            "fx" => Some(Self::Fx),
            "acp" => Some(Self::Acp),
            "muse" => Some(Self::Muse),
            "command-code" => Some(Self::CommandCode),
            "zcode" => Some(Self::Zcode),
            _ => None,
        }
    }
}

/// A model and effort choice.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelPickerSelection {
    pub model: String,
    pub effort: String,
}

/// Whether a pick changes the agent's saved default or only this session.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ModelSelectionScope {
    Session,
    /// Omitted on the wire means this, which is what every pick did before the scope existed.
    #[default]
    Default,
}

impl ModelSelectionScope {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Session => "session",
            Self::Default => "default",
        }
    }

    pub fn from_wire(value: &str) -> Option<Self> {
        match value {
            "session" => Some(Self::Session),
            "default" => Some(Self::Default),
            _ => None,
        }
    }
}

/// Whether this agent's own picker can apply a choice without changing its saved default.
///
/// Claude Code's `/model` list answers `s` with "for this session only", and Codex 0.157 added the
/// same key to its reasoning lists ("for this conversation"); gxserver refuses the session pick on
/// an older Codex rather than saving the default. SEE-ALSO: server/src/session_chat_model_selection.rs
/// read_scope (the 2026-09-27 decision).
pub fn model_picker_supports_session_scope(provider: ModelPickerProvider) -> bool {
    matches!(
        provider,
        ModelPickerProvider::Claude | ModelPickerProvider::Codex | ModelPickerProvider::OpenCode
    )
}

/// CDXC:SessionChat 2026-12-12 DECISION:
/// User (W406): "add somewhere in settings a choice to change just for the session or make it defult for all sessions (that model and effort when creating a new session basically)". Settings > Chat > Picking a model (`chatModelPickScope`) decides what a plain pick does (click, Enter, a tap): make it the default for new chats (the default) or apply to this chat only. The other gesture (right-click, Option+Enter, a long press) does the opposite; callers pass `secondary` already flipped by [`pick_is_secondary`]. Agents that cannot tell the two apart keep their one scope. Supersedes the 2026-09-21 decision that left-click always saved the default and no setting chose it.
pub fn model_pick_scope(
    provider: Option<ModelPickerProvider>,
    secondary: bool,
) -> ModelSelectionScope {
    match provider {
        Some(provider) if secondary && model_picker_supports_session_scope(provider) => {
            ModelSelectionScope::Session
        }
        _ => ModelSelectionScope::Default,
    }
}

/// Whether a pick sent with the renderer's `secondary` flag (right-click, Option+Enter, a long
/// press, or the phone's "Use in this session" button) takes the session scope, given the Picking
/// a model setting (`model_picks_session_only`): with the setting on, the plain gesture is the
/// session one and the other gesture saves the default.
pub fn pick_is_secondary(state: &crate::state::ChatState, secondary: bool) -> bool {
    secondary != state.core.model_picks_session_only
}

/// Shown for every agent whose picker cannot apply a choice to one session: Cursor, Grok,
/// Antigravity, and Empryo, whose `/models` saves the model as its default (its effort is per tab).
pub const MODEL_PICKER_DEFAULT_SCOPE_ONLY_REASON: &str =
    "This agent's model picker always saves the choice as its default.";

/// Hermes is the other way round: `/model` without `--global` never saves a default, and the
/// picker never sends `--global`, so every pick applies to this session alone. Pi's `/model` and
/// `/thinking`, OMP's `/switch` and Muse Code's `session/setModel` are session-only the same way.
pub const MODEL_PICKER_SESSION_SCOPE_ONLY_REASON: &str = "Every pick applies to this session only.";

/// Why an agent's picker has one scope, for every agent without the session-only choice.
pub fn model_picker_scope_reason(provider: ModelPickerProvider) -> &'static str {
    match provider {
        ModelPickerProvider::Hermes
        | ModelPickerProvider::Pi
        | ModelPickerProvider::Omp
        | ModelPickerProvider::Kiro
        | ModelPickerProvider::Fx
        | ModelPickerProvider::Acp
        | ModelPickerProvider::Muse => MODEL_PICKER_SESSION_SCOPE_ONLY_REASON,
        _ => MODEL_PICKER_DEFAULT_SCOPE_ONLY_REASON,
    }
}

/// `modelPickerProvider`: the model family an agent icon belongs to, if any.
pub fn model_picker_provider(icon: Option<&str>) -> Option<ModelPickerProvider> {
    match icon? {
        "claude" => Some(ModelPickerProvider::Claude),
        "codex" => Some(ModelPickerProvider::Codex),
        "cursor-cli" | "cursor" => Some(ModelPickerProvider::Cursor),
        "grok-build" | "grok" => Some(ModelPickerProvider::Grok),
        "antigravity-cli" | "antigravity" => Some(ModelPickerProvider::Antigravity),
        // Neon Hub: it runs OpenCode, and `agent_tabs::offered_entries` narrows its rows.
        "opencode" | "neon" | "neon-hub" => Some(ModelPickerProvider::OpenCode),
        "hermes-agent" => Some(ModelPickerProvider::Hermes),
        "pi" => Some(ModelPickerProvider::Pi),
        "omp" => Some(ModelPickerProvider::Omp),
        "empryo" => Some(ModelPickerProvider::Empryo),
        "dsh" => Some(ModelPickerProvider::Dsh),
        "kiro" => Some(ModelPickerProvider::Kiro),
        "fx" => Some(ModelPickerProvider::Fx),
        "muse" => Some(ModelPickerProvider::Muse),
        "command-code" => Some(ModelPickerProvider::CommandCode),
        "acp" => Some(ModelPickerProvider::Acp),
        icon if ghostex_gx_protocol::session_chat_agents::is_local_acp_agent_label(icon) => {
            Some(ModelPickerProvider::Acp)
        }
        _ => None,
    }
}
