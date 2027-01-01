//! Built-in agent entries that run another built-in agent's CLI under their own name, logo and
//! default model. Today there is one: Neon Hub, OpenCode on Neon's AI Gateway (neon.com).
//!
//! CDXC:AgentProviders 2026-12-22 WHY:
//! A `custom-…` agent already runs a built-in CLI under its own name: its id names a configuration and its icon the CLI family. Neon Hub is that same shape with a fixed id, so every check that lets a `custom-…` id stand for its family asks `is_agent_configuration_id` instead, and OpenCode's hooks, chat, resume and pickers need no second family.
//! "Neon" here is the Postgres company, never Google's Gemini 4 Neon model that Antigravity runs, so the bare word `neon` names only the logo and OpenCode's provider: it is no alias of this agent in any id, title or model lookup.
//! SEE-ALSO: server/src/agents/identity/agent_ids.rs, server/src/agent_model_pins.rs, packages/gx-chat-core/src/menus/picker/agent_tabs.rs.

pub const NEON_HUB_AGENT_ID: &str = "neon-hub";
pub const NEON_HUB_NAME: &str = "Neon Hub";
/// The logo's icon key (`packages/core-ui/assets/neon.svg`).
pub const NEON_HUB_ICON: &str = "neon";
/// The CLI family Neon Hub runs as.
pub const NEON_HUB_FAMILY: &str = "opencode";
/// OpenCode's built-in provider for the gateway, with the `/` its model values carry.
const NEON_MODEL_PREFIX: &str = "neon/";
/// What a Neon Hub session starts on until the user picks a model.
///
/// WHY: OpenCode's own default can be another provider's model, and the first model it lists for
/// `neon` (its newest) is one an account may not be served. Kimi K3 is an open-weight model
/// OpenCode lists for the gateway.
pub const NEON_HUB_DEFAULT_MODEL: &str = "neon/kimi-k3";
pub const NEON_HUB_DEFAULT_MODEL_LABEL: &str = "Kimi K3";

/// Whether `agent_id` is the Neon Hub entry. Only the whole id (or name) counts, never `neon`.
pub fn is_neon_hub(agent_id: &str) -> bool {
    let agent_id = agent_id.trim();
    agent_id.eq_ignore_ascii_case(NEON_HUB_AGENT_ID) || agent_id.eq_ignore_ascii_case(NEON_HUB_NAME)
}

/// The CLI family a preset entry runs (`neon-hub` is `opencode`); `None` for every other id.
pub fn preset_agent_family(agent_id: &str) -> Option<&'static str> {
    is_neon_hub(agent_id).then_some(NEON_HUB_FAMILY)
}

/// The CLI family agent `agent_id` runs: a preset entry's own, else the id itself. Every check of
/// a raw agent id against a family's name (`== "opencode"`) asks this first.
pub fn agent_cli_family(agent_id: &str) -> &str {
    preset_agent_family(agent_id).unwrap_or(agent_id)
}

/// `name` where an agent's name or id stands in for its icon. The bare word `neon` is no name of
/// Neon Hub's, only its icon key, so it stands for no icon.
pub fn name_as_agent_icon(name: &str) -> Option<&str> {
    (!name.trim().eq_ignore_ascii_case(NEON_HUB_ICON)).then_some(name)
}

/// Whether `agent_id` names a configuration of a CLI family rather than the family itself: a
/// `custom-…` agent from Settings or a preset entry.
pub fn is_agent_configuration_id(agent_id: &str) -> bool {
    let agent_id = agent_id.trim();
    agent_id
        .get(..7)
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case("custom-"))
        || is_neon_hub(agent_id)
}

/// Whether agent `agent_id` offers `model`: Neon Hub offers the gateway's models only, every other
/// agent all of its family's.
pub fn agent_offers_model(agent_id: &str, model: &str) -> bool {
    !is_neon_hub(agent_id) || model.trim().starts_with(NEON_MODEL_PREFIX)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn neon_hub_is_an_opencode_configuration() {
        for id in ["neon-hub", " Neon-Hub ", "Neon Hub"] {
            assert_eq!(preset_agent_family(id), Some("opencode"), "{id}");
            assert!(is_agent_configuration_id(id), "{id}");
        }
        assert!(is_agent_configuration_id("custom-claude-70-abc"));
        for id in ["opencode", "claude", "custom", ""] {
            assert!(!is_agent_configuration_id(id), "{id}");
        }
    }

    #[test]
    fn the_word_neon_alone_is_never_neon_hub() {
        for id in [
            "neon",
            "Neon",
            "gemini-4-neon",
            "Gemini 4 Neon",
            "antigravity",
            "neon hub fix",
        ] {
            assert!(!is_neon_hub(id), "{id}");
            assert_eq!(preset_agent_family(id), None, "{id}");
            assert_eq!(agent_cli_family(id), id);
        }
    }

    #[test]
    fn the_word_neon_as_a_name_stands_for_no_icon() {
        for name in ["neon", "Neon", " NEON "] {
            assert_eq!(name_as_agent_icon(name), None, "{name}");
        }
        for name in ["neon-hub", "Neon Hub", "Gemini 4 Neon"] {
            assert_eq!(name_as_agent_icon(name), Some(name));
        }
    }

    #[test]
    fn neon_hub_offers_only_the_gateways_models() {
        assert!(agent_offers_model(
            NEON_HUB_AGENT_ID,
            NEON_HUB_DEFAULT_MODEL
        ));
        assert!(!agent_offers_model(NEON_HUB_AGENT_ID, "openai/gpt-6-luna"));
        assert!(!agent_offers_model(NEON_HUB_AGENT_ID, "gemini-4-neon"));
        assert!(agent_offers_model("opencode", "openai/gpt-6-luna"));
        assert!(agent_offers_model("opencode", "neon/kimi-k3"));
    }
}
