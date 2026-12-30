//! What every client and gxserver know alike about Settings > Background model.

/// Model names that mark a big, slow or costly model (a flagship), matched as whole words of the
/// model's id or label.
const HEAVY_MODEL_WORDS: [&str; 6] = ["opus", "fable", "pro", "ultra", "sol", "astra"];
/// Efforts too high for a background job.
const HEAVY_EFFORTS: [&str; 4] = ["high", "xhigh", "max", "ultra"];

/// The hint under the row when the pick is a big model or a high effort.
///
/// CDXC:SessionTitles 2026-12-09 DECISION:
/// User (Q974, "Warn when a heavy model or high effort is picked"): the Background model row says so when its pick is a flagship model or a high effort, since Catch me up can read about 10,000 tokens a click and GBot reflection runs in the background. The rule lives here so every client shows the same hint; the word list needs a look when a new model family ships.
///
/// gxserver sends it with the pick's label (server/src/server/title_agent_menu.rs); the desktop's
/// page asks here, so the row has its height from the first frame.
pub fn heavy_pick_warning(model: &str, effort: &str) -> Option<&'static str> {
    let heavy_model = model
        .to_ascii_lowercase()
        .split(|c: char| !c.is_ascii_alphanumeric())
        .any(|word| HEAVY_MODEL_WORDS.contains(&word));
    let heavy_effort = HEAVY_EFFORTS.contains(&effort.to_ascii_lowercase().as_str());
    (heavy_model || heavy_effort).then_some(
        "Big models and high effort make background jobs slower and costlier: Catch Me Up reads up to ~10,000 tokens a click and GBot memory runs automatically. A small model at low effort is enough.",
    )
}

#[cfg(test)]
mod tests {
    use super::heavy_pick_warning;

    #[test]
    fn small_models_at_low_effort_get_no_warning() {
        for (model, effort) in [
            // Nothing picked: the agent's own small model.
            ("", ""),
            ("haiku", "low"),
            ("sonnet", "medium"),
            ("gpt-6-luna", "low"),
            ("grok-4.5", "low"),
            ("", "low"),
            ("cursor-grok-4.5-low", ""),
        ] {
            assert!(heavy_pick_warning(model, effort).is_none(), "{model}");
        }
    }

    #[test]
    fn flagship_models_or_high_effort_warn() {
        for (model, effort) in [
            ("opus[1m]", "low"),
            ("claude-fable-5-2", ""),
            ("gpt-6.2-sol", "low"),
            ("gemini-3.1-pro", ""),
            ("haiku", "high"),
            ("gpt-6-luna", "xhigh"),
        ] {
            assert!(
                heavy_pick_warning(model, effort).is_some(),
                "{model} {effort}"
            );
        }
    }
}
