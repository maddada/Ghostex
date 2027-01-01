//! The agents Chat View can open: gxserver reads their transcripts, and every client offers the
//! chat toggle, Export Transcript and Switch Agent only for these.

/// One agent family Chat View reads, with the labels (agent ids, icon ids and spoken names, all
/// trimmed and lower-cased) that resolve to it and the names it is called by in messages.
pub struct SessionChatAgent {
    pub family: &'static str,
    pub labels: &'static [&'static str],
    pub names: &'static [&'static str],
}

/// Every agent family Chat View reads, in the order messages name them.
///
/// CDXC:SessionChat 2026-10-21 WHY:
/// gxserver, gx-core, gx-chat-core and the desktop each kept their own copy of this list, and OpenCode 2's chat (10.25.0) reached only gxserver's, so its Chat View toggle stayed dimmed (#267). Every Rust layer reads this table now; add a chat agent here and nowhere else in Rust.
/// SEE-ALSO: packages/shared/session-chat-agents.ts and its generated phone copy (apps/mobile/app/src/chat/session-chat-agents.generated.ts), apps/mobile/app/src/screens/sessions-screen/sidebar-menus.ts `transcriptAgent` (the phone cannot link this crate).
pub const SESSION_CHAT_AGENTS: [SessionChatAgent; 16] = [
    SessionChatAgent {
        family: "claude",
        labels: &["claude", "openclaude"],
        names: &["Claude"],
    },
    SessionChatAgent {
        family: "codex",
        labels: &["codex"],
        names: &["Codex"],
    },
    SessionChatAgent {
        family: "opencode",
        labels: &["opencode", "neon-hub", "neon hub"],
        names: &["OpenCode"],
    },
    SessionChatAgent {
        family: "cursor",
        labels: &["cursor", "cursor-agent", "cursor-cli", "cursor cli"],
        names: &["Cursor"],
    },
    SessionChatAgent {
        family: "grok",
        labels: &["grok", "grok-build"],
        names: &["Grok"],
    },
    SessionChatAgent {
        family: "copilot",
        labels: &["copilot", "github copilot", "github-copilot"],
        names: &["Copilot"],
    },
    SessionChatAgent {
        family: "antigravity",
        labels: &["antigravity", "antigravity-cli", "antigravity cli", "agy"],
        names: &["Antigravity"],
    },
    SessionChatAgent {
        family: "pi",
        labels: &["pi", "omp"],
        names: &["Pi", "OMP"],
    },
    SessionChatAgent {
        family: "hermes",
        labels: &["hermes", "hermes-agent", "hermes agent"],
        names: &["Hermes"],
    },
    SessionChatAgent {
        family: "zcode",
        labels: &["zcode", "zcode-cli"],
        names: &["ZCode"],
    },
    SessionChatAgent {
        family: "empryo",
        labels: &["empryo"],
        names: &["Empryo"],
    },
    SessionChatAgent {
        family: "freebuff",
        labels: &["freebuff"],
        names: &["Freebuff"],
    },
    /*
    CDXC:AgentProviders 2026-11-29 WHY:
    Native Kiro, fx and saved local ACP commands (`acp-<id>`) have no transcript Ghostex can read, so their Native host writes Ghostex's own mirror (server/src/acp/acp_mirror.rs) and Chat View reads it as this family. Saved local commands match by their `acp-` prefix in `session_chat_transcript_family`.
    */
    SessionChatAgent {
        family: "acp",
        labels: &["kiro", "kiro-cli", "kiro cli", "fx", "acp"],
        names: &["Kiro", "fx"],
    },
    SessionChatAgent {
        family: "muse",
        labels: &["muse", "muse-code", "muse code"],
        names: &["Muse Code"],
    },
    SessionChatAgent {
        family: "dsh",
        labels: &["dsh", "dsh-tui", "deepseek", "deepseek harness"],
        names: &["DeepSeek Harness"],
    },
    SessionChatAgent {
        family: "command-code",
        labels: &["command-code", "commandcode", "command code"],
        names: &["Command Code"],
    },
];

/// The transcript family a trimmed, lower-cased agent label belongs to, or `None` when Chat View
/// cannot read that agent. OMP resolves to `pi` because it writes Pi's transcript format.
pub fn session_chat_transcript_family(label: &str) -> Option<&'static str> {
    SESSION_CHAT_AGENTS
        .iter()
        .find(|agent| agent.labels.contains(&label))
        .map(|agent| agent.family)
        .or_else(|| is_local_acp_agent_label(label).then_some("acp"))
}

/// The transcript family of the agent whose icon id is `icon` (trimmed and lower-cased). Neon Hub's
/// icon, `neon`, is an agent only as an icon: as a name or an id the word is also Google's model
/// that Antigravity runs, so [`session_chat_transcript_family`] does not know it.
pub fn session_chat_icon_family(icon: &str) -> Option<&'static str> {
    if icon == crate::agent_presets::NEON_HUB_ICON {
        return Some(crate::agent_presets::NEON_HUB_FAMILY);
    }
    session_chat_transcript_family(icon)
}

/// A saved local ACP command's agent id (`acp-<id>`), which Chat View reads through the `acp`
/// family's mirror.
pub fn is_local_acp_agent_label(label: &str) -> bool {
    label.strip_prefix("acp-").is_some_and(|id| {
        !id.is_empty()
            && id.len() <= 63
            && id.starts_with(|c: char| c.is_ascii_alphanumeric())
            && id
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
    })
}

/// "Claude, Codex, … and Command Code": the agents Chat View supports, for messages that say so.
pub fn session_chat_agent_names_text() -> String {
    let names: Vec<&str> = SESSION_CHAT_AGENTS
        .iter()
        .flat_map(|agent| agent.names.iter().copied())
        .collect();
    match names.split_last() {
        Some((last, [])) => (*last).to_string(),
        Some((last, rest)) => format!("{} and {last}", rest.join(", ")),
        None => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The desktop and the phone know a session's agent by its icon id; without `neon` here a Neon
    /// Hub chat opened as a terminal.
    #[test]
    fn neon_is_a_chat_agent_as_an_icon_only() {
        assert_eq!(session_chat_icon_family("neon"), Some("opencode"));
        assert_eq!(session_chat_icon_family("opencode"), Some("opencode"));
        assert_eq!(
            session_chat_icon_family("antigravity-cli"),
            Some("antigravity")
        );
        assert_eq!(session_chat_icon_family("terminal"), None);
        assert_eq!(session_chat_transcript_family("neon-hub"), Some("opencode"));
        assert_eq!(session_chat_transcript_family("neon hub"), Some("opencode"));
        assert_eq!(session_chat_transcript_family("neon"), None);
    }
}
