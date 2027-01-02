//! The built-in agent catalog, as far as the new-session welcome needs it.
//!
//! Family f needs two answers from it: the display name of an agent id, and whether a wire-supplied
//! icon is one the app ships artwork for. `packages/gx-core/src/sidebar_view/agents.rs` holds the
//! same table for the sidebar but keeps it crate-private, so this is a private copy until the two
//! crates share one (noted in `docs/2026-09-21/rust-chat/PROGRESS.md`).
//!
//! SEE-ALSO: packages/shared/sidebar-agents.ts (deleted 2026-10-01) (`DEFAULT_SIDEBAR_AGENT_DEFINITIONS`) and
//! packages/gx-core/src/sidebar_view/agents.rs; the three tables must list the same agents.

/// `(agentId, icon, name)` in catalog order.
const AGENTS: &[(&str, &str, &str)] = &[
    ("codex", "codex", "Codex"),
    ("claude", "claude", "Claude"),
    ("claude-cloud", "claude-cloud", "Claude (cloud)"),
    ("cursor", "cursor-cli", "Cursor CLI"),
    ("pi", "pi", "Pi Agent"),
    ("opencode", "opencode", "OpenCode"),
    ("copilot", "copilot", "Copilot"),
    ("droid", "factory-droid", "Factory Droid"),
    ("grok", "grok-build", "Grok Build"),
    ("antigravity", "antigravity-cli", "Antigravity"),
    ("amp", "amp-cli", "Amp CLI"),
    ("hermes-agent", "hermes-agent", "Hermes Agent"),
    ("rovodev", "rovo-dev", "Rovo Dev"),
    ("codebuddy", "codebuddy", "CodeBuddy"),
    ("qoder", "qoder", "Qoder"),
    ("kiro", "kiro", "Kiro CLI"),
    ("fx", "fx", "fx"),
    ("omp", "omp", "OMP"),
    ("muse", "muse", "Muse Code"),
    ("kimi", "kimi", "Kimi Code"),
    ("openclaude", "openclaude", "OpenClaude"),
    ("command-code", "command-code", "Command Code"),
    ("devin", "devin", "Devin"),
    ("mastra", "mastra", "Mastra Code"),
    ("zcode", "zcode", "ZCode"),
    ("freebuff", "freebuff", "Freebuff"),
    ("empryo", "empryo", "Empryo"),
    ("dsh", "dsh", "DeepSeek Harness"),
    ("neon-hub", "neon", "Neon Hub"),
];

/// The icon of the browser rows; not an agent, but part of the same icon vocabulary.
const BROWSER_ICON: &str = "browser";

/// `getDefaultSidebarAgentById`: the catalog row for a trimmed, lower-cased agent id.
pub fn default_agent_by_id(agent_id: Option<&str>) -> Option<(&'static str, &'static str)> {
    let normalized = crate::extras::agent_tasks::js_trim(agent_id?).to_lowercase();
    AGENTS
        .iter()
        .find(|(id, _, _)| *id == normalized)
        .map(|(_, icon, name)| (*icon, *name))
}

/// The artwork of `id` when it is an icon's own id, or a guess for an agent of the user's own: its
/// id is made from the name the user gave it (`custom-<name>-<random>`), which mostly starts with
/// the agent it is made of. Only for when its icon isn't known.
pub(crate) fn base_agent_icon(id: &str) -> Option<&'static str> {
    let id = crate::extras::agent_tasks::js_trim(id).to_lowercase();
    if let Some((_, icon, _)) = AGENTS.iter().find(|(_, icon, _)| *icon == id) {
        return Some(icon);
    }
    let base = id.strip_prefix("custom-")?;
    AGENTS
        .iter()
        .flat_map(|(agent, icon, _)| [(*agent, *icon), (*icon, *icon)])
        .filter(|(name, _)| {
            base.strip_prefix(name)
                .is_some_and(|rest| rest.is_empty() || rest.starts_with('-'))
        })
        .max_by_key(|(name, _)| name.len())
        .map(|(_, icon)| icon)
}

/// `isSidebarAgentIcon`: narrows a wire-supplied icon string to the union the app ships artwork
/// for.
pub fn is_sidebar_agent_icon(candidate: Option<&str>) -> bool {
    match candidate {
        Some(BROWSER_ICON) => true,
        Some(candidate) => AGENTS.iter().any(|(_, icon, _)| *icon == candidate),
        None => false,
    }
}

/// `resolveSessionChatTranscriptAgent`: the transcript family an agent label, or else its icon,
/// belongs to, from the one chat agent table (`SESSION_CHAT_AGENTS` in gx-protocol).
pub fn transcript_agent([label, icon]: [Option<&str>; 2]) -> Option<&'static str> {
    let normalized = |value: &str| crate::extras::agent_tasks::js_trim(value).to_lowercase();
    label
        .and_then(|label| ghostex_gx_protocol::session_chat_transcript_family(&normalized(label)))
        .or_else(|| {
            icon.and_then(|icon| ghostex_gx_protocol::session_chat_icon_family(&normalized(icon)))
        })
}

/// `resolveSessionChatDisplayAgent`: OMP transcripts use Pi's format, but OMP stays its own product
/// name and logo everywhere the session is presented.
fn display_agent(agent_label: Option<&str>) -> Option<&'static str> {
    if let Some(label) = agent_label {
        if crate::extras::agent_tasks::js_trim(label).to_lowercase() == "omp" {
            return Some("omp");
        }
    }
    transcript_agent([agent_label, None])
}

/// `sessionChatAgentIconId`: the sidebar artwork id for a chat agent label.
///
/// Read-state labels are transcript family ids, and two of those differ from the sidebar agent id
/// that owns the brand artwork (`hermes` to `hermes-agent`, `grok` to `grok-build`); the rest match
/// their sidebar id as is.
pub fn agent_icon_id(agent_label: Option<&str>) -> Option<&'static str> {
    Some(match display_agent(agent_label)? {
        "antigravity" => "antigravity-cli",
        "hermes" => "hermes-agent",
        "grok" => "grok-build",
        other => other,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_agent_of_the_users_own_shows_the_one_it_is_made_of() {
        assert_eq!(base_agent_icon("custom-claude-70-dl0r"), Some("claude"));
        assert_eq!(
            base_agent_icon("custom-claude-cloud-7-x"),
            Some("claude-cloud")
        );
        assert_eq!(base_agent_icon("custom-cursor-1-x"), Some("cursor-cli"));
        assert_eq!(base_agent_icon("factory-droid"), Some("factory-droid"));
        assert_eq!(base_agent_icon("custom-mine-1-x"), None);
    }
}
