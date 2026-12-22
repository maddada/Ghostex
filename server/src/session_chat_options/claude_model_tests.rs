//! Claude's model names after Opus 5.6 and Sonnet 5.6 (Claude Code 2.1.354): what a chat's pill
//! shows for each id Claude reports, against the bundled catalog.

use super::*;
use crate::agent_model_catalog::{preserve_claude_1m_context, resolve_acp_model};

fn transcript(id: &str) -> (String, String) {
    let choice = claude_transcript_model_choice(id).expect("a Claude model id");
    (choice.value, choice.label)
}

#[test]
fn a_transcript_id_names_its_own_model() {
    for (id, value, label) in [
        ("claude-opus-5-6", "opus[1m]", "Opus 5.6"),
        ("claude-opus-5-6[1m]", "opus[1m]", "Opus 5.6"),
        ("claude-opus-5-5", "claude-opus-5-5", "Opus 5.5"),
        ("claude-sonnet-5-6", "sonnet", "Sonnet 5.6"),
        ("claude-sonnet-5-5", "claude-sonnet-5-5", "Sonnet 5.5"),
        // A model newer than the catalog keeps its own name, never an older model's.
        ("claude-opus-5-7", "claude-opus-5-7", "Opus 5.7"),
        ("claude-opus-6", "claude-opus-6", "Opus 6"),
    ] {
        assert_eq!(
            transcript(id),
            (value.to_string(), label.to_string()),
            "{id}"
        );
    }
}

/// The chat box pill of a Claude Native chat: `/model claude-opus-5-6` in a chat started on the
/// alias, and back to Opus 5.5.
#[test]
fn a_typed_model_switch_moves_the_pill_both_ways() {
    let on_56 = preserve_claude_1m_context(Some("opus[1m]"), "claude-opus-5-6", Some(1_000_000));
    assert_eq!(on_56, "opus[1m]");
    let (_, label, _) = resolve_acp_model("claude", Some(&on_56), None, None).unwrap();
    assert_eq!(label, "Opus 5.6");

    let on_55 = preserve_claude_1m_context(Some(&on_56), "claude-opus-5-5", Some(1_000_000));
    assert_eq!(on_55, "claude-opus-5-5");
    let (_, label, _) = resolve_acp_model("claude", Some(&on_55), None, None).unwrap();
    assert_eq!(label, "Opus 5.5");

    let on_sonnet = preserve_claude_1m_context(Some(&on_55), "claude-sonnet-5-6", Some(1_000_000));
    let (_, label, _) = resolve_acp_model("claude", Some(&on_sonnet), None, None).unwrap();
    assert_eq!(label, "Sonnet 5.6");

    let unknown = preserve_claude_1m_context(Some("opus[1m]"), "claude-opus-5-7", Some(1_000_000));
    let (value, label, _) = resolve_acp_model("claude", Some(&unknown), None, None).unwrap();
    assert_eq!(
        (value.as_str(), label.as_str()),
        ("claude-opus-5-7", "Opus 5.7")
    );
}

/// A bare alias (`opus`, as a hub's picker or a typed `/model opus` sets it) names the model of
/// its row, never the family alone ("Opus" was what a hub chat's pill read).
#[test]
fn a_bare_alias_names_its_model() {
    for (alias, label) in [("opus", "Opus 5.6"), ("sonnet", "Sonnet 5.6")] {
        let (value, shown, _) = resolve_acp_model("claude", Some(alias), None, None).unwrap();
        assert_eq!((value.as_str(), shown.as_str()), (alias, label), "{alias}");
    }
}
