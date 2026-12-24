//! What a chat says when OpenCode has no Neon AI Gateway to run a Neon Hub model on.

const SETUP_GUIDE: &str = "https://neon.com/guides/opencode-neon-ai-gateway";

/// OpenCode's error for a turn, with what to do about it when Neon's gateway is not set up: a
/// computer without it fails every Neon Hub turn, and OpenCode's own words name only the symptom
/// (checked on OpenCode 2.6.7).
pub(crate) fn with_neon_setup_help(message: String) -> String {
    let help = if message.contains("NEON_AI_GATEWAY_BASE_URL is required") {
        format!("OpenCode does not have your Neon AI Gateway's address yet. Run `opencode service set env NEON_AI_GATEWAY_BASE_URL <address>`, then start a new chat. Setup guide: {SETUP_GUIDE}")
    } else if message.contains("Model unavailable: neon/") {
        format!("OpenCode does not list this model. Set up Neon's AI Gateway in OpenCode, or add the model to its Neon models. Setup guide: {SETUP_GUIDE}")
    } else {
        return message;
    };
    format!("{message}\n\n{help}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_missing_gateway_says_what_to_do() {
        let no_address = with_neon_setup_help("Cannot initialize neon/kimi-k3: NEON_AI_GATEWAY_BASE_URL is required to resolve the provider endpoint".into());
        assert!(no_address.contains("opencode service set env NEON_AI_GATEWAY_BASE_URL"));
        assert!(no_address.contains(SETUP_GUIDE));
        let no_model = with_neon_setup_help("Model unavailable: neon/kimi-k3".into());
        assert!(no_model.starts_with("Model unavailable: neon/kimi-k3\n\n"));
        assert!(no_model.contains(SETUP_GUIDE));
    }

    #[test]
    fn other_errors_stay_as_opencode_wrote_them() {
        for text in ["Model unavailable: openai/gpt-6-luna", "Rate limit reached"] {
            assert_eq!(with_neon_setup_help(text.into()), text);
        }
    }
}
