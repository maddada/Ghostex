use serde_json::{json, Map, Value};

use super::{enabled, follow_in, hub_model_id, Followed, SETTING_KEY};

/// Claude Code's lineup as 2.1.354 lists it here: Opus 5.6 behind the `opus[1m]` alias.
fn claude_354() -> Value {
    json!({
        "efforts": ["low", "medium", "high", "xhigh", "max"],
        "models": [
            { "value": "opus[1m]", "label": "Opus 5.6" },
            { "value": "claude-fable-5-2", "label": "Fable 5.2" },
            { "value": "sonnet", "label": "Sonnet 5.6" },
            { "value": "haiku", "label": "Haiku 5.5" },
            { "value": "claude-opus-5-5", "label": "Opus 5.5", "group": "legacy" },
            { "value": "claude-sonnet-5-5", "label": "Sonnet 5.5", "group": "legacy" },
            { "value": "claude-haiku-4-5", "label": "Haiku 4.5", "group": "legacy", "efforts": [] },
        ],
    })
}

/// The same lineup on Claude Code 2.1.353, too old for 5.6: its aliases still run 5.5.
fn claude_353() -> Value {
    json!({
        "efforts": ["low", "medium", "high", "xhigh", "max"],
        "models": [
            { "value": "opus[1m]", "label": "Opus 5.5" },
            { "value": "claude-fable-5-2", "label": "Fable 5.2" },
            { "value": "sonnet", "label": "Sonnet 5.5" },
            { "value": "haiku", "label": "Haiku 5.5" },
        ],
    })
}

fn followed(model: &str, label: &str, effort: Option<&str>) -> Option<Followed> {
    Some(Followed {
        model: model.to_string(),
        label: label.to_string(),
        effort: effort.map(str::to_string),
    })
}

#[test]
fn a_saved_opus_or_sonnet_5_5_starts_on_5_6() {
    let lineup = claude_354();
    assert_eq!(
        follow_in("claude", &lineup, "claude-opus-5-5[1m]", Some("high")),
        followed("opus[1m]", "Opus 5.6", Some("high"))
    );
    assert_eq!(
        follow_in("claude", &lineup, "claude-sonnet-5-5", Some("medium")),
        followed("sonnet", "Sonnet 5.6", Some("medium"))
    );
}

#[test]
fn a_1m_pick_stays_1m_and_a_standard_one_stays_standard() {
    let lineup = claude_354();
    assert_eq!(
        follow_in("claude", &lineup, "claude-opus-5-5[1M]", None),
        followed("opus[1m]", "Opus 5.6", None)
    );
    assert_eq!(
        follow_in("claude", &lineup, "claude-opus-5-5", None),
        followed("opus", "Opus 5.6", None)
    );
    // Sonnet 5.6 is listed without a 1M row, so a 1M Sonnet 5.5 pick stays.
    assert_eq!(
        follow_in("claude", &lineup, "claude-sonnet-5-5[1m]", None),
        None
    );
}

#[test]
fn the_effort_stays_or_moves_to_the_nearest_level() {
    let lineup = json!({
        "models": [
            { "value": "gpt-6.1-sol", "label": "GPT 6.1 Sol", "efforts": ["low", "medium", "high", "xhigh"] },
            { "value": "gpt-6.2-sol", "label": "GPT 6.2 Sol", "efforts": ["low", "medium", "high"] },
        ],
    });
    assert_eq!(
        follow_in("codex", &lineup, "gpt-6.1-sol", Some("medium")),
        followed("gpt-6.2-sol", "GPT 6.2 Sol", Some("medium"))
    );
    assert_eq!(
        follow_in("codex", &lineup, "gpt-6.1-sol", Some("xhigh")),
        followed("gpt-6.2-sol", "GPT 6.2 Sol", Some("high"))
    );
    let to_max = json!({
        "models": [
            { "value": "gpt-6.1-sol", "label": "GPT 6.1 Sol", "efforts": ["high", "max", "ultra"] },
            { "value": "gpt-6.2-sol", "label": "GPT 6.2 Sol", "efforts": ["low", "high", "max"] },
        ],
    });
    assert_eq!(
        follow_in("codex", &to_max, "gpt-6.1-sol", Some("ultra")),
        followed("gpt-6.2-sol", "GPT 6.2 Sol", Some("max"))
    );
}

#[test]
fn versions_compare_as_numbers() {
    let lineup = json!({
        "models": [
            { "value": "claude-opus-5-9", "label": "Opus 5.9" },
            { "value": "claude-opus-5-10", "label": "Opus 5.10" },
        ],
    });
    assert_eq!(
        follow_in("claude", &lineup, "claude-opus-5-9", None),
        followed("claude-opus-5-10", "Opus 5.10", None)
    );
    assert_eq!(follow_in("claude", &lineup, "claude-opus-5-10", None), None);
}

#[test]
fn a_model_this_computer_does_not_list_is_never_picked() {
    // Nothing newer is listed: the pick stays.
    let lineup = json!({ "models": [{ "value": "claude-opus-5-5", "label": "Opus 5.5" }] });
    assert_eq!(follow_in("claude", &lineup, "claude-opus-5-5", None), None);
}

#[test]
fn a_claude_code_too_old_for_the_new_model_keeps_the_pick() {
    assert_eq!(
        follow_in("claude", &claude_353(), "claude-opus-5-5", Some("high")),
        None
    );
}

#[test]
fn it_never_moves_to_another_family_or_a_preview() {
    let lineup = json!({
        "models": [
            { "value": "gpt-6.1-sol", "label": "GPT 6.1 Sol" },
            { "value": "gpt-6.2-astra", "label": "GPT 6.2 Astra" },
            { "value": "gpt-6.3-sol-preview", "label": "GPT 6.3 Sol Preview" },
            { "value": "gpt-6.4-sol", "label": "GPT 6.4 Sol (beta)" },
            { "value": "claude-fable-5-2", "label": "Fable 5.2" },
        ],
    });
    assert_eq!(follow_in("codex", &lineup, "gpt-6.1-sol", None), None);
    assert_eq!(
        follow_in("claude", &claude_354(), "claude-sonnet-5-5", None),
        followed("sonnet", "Sonnet 5.6", None)
    );
}

#[test]
fn an_unknown_newer_model_in_the_live_list_is_followed() {
    let mut lineup = claude_354();
    lineup["models"]
        .as_array_mut()
        .unwrap()
        .push(json!({ "value": "claude-opus-5-7[1m]", "label": "Opus 5.7" }));
    assert_eq!(
        follow_in("claude", &lineup, "claude-opus-5-5[1m]", Some("xhigh")),
        followed("claude-opus-5-7[1m]", "Opus 5.7", Some("xhigh"))
    );
}

#[test]
fn an_alias_already_on_the_newest_stays() {
    assert_eq!(follow_in("claude", &claude_354(), "opus[1m]", None), None);
    assert_eq!(follow_in("claude", &claude_354(), "haiku", None), None);
}

#[test]
fn the_switch_is_on_unless_turned_off() {
    assert!(enabled(None));
    let mut settings = Map::new();
    assert!(enabled(Some(&settings)));
    settings.insert(SETTING_KEY.to_string(), json!(false));
    assert!(!enabled(Some(&settings)));
    assert_eq!(
        super::follow("claude", "claude-opus-5-5", None, Some(&settings)),
        None
    );
}

#[test]
fn a_hub_is_asked_for_the_full_model_id() {
    assert_eq!(
        hub_model_id("claude", "opus[1m]", "Opus 5.6"),
        "claude-opus-5-6"
    );
    assert_eq!(
        hub_model_id("claude", "sonnet", "Sonnet 5.6"),
        "claude-sonnet-5-6"
    );
    assert_eq!(
        hub_model_id("claude", "claude-opus-5-7[1m]", "Opus 5.7"),
        "claude-opus-5-7"
    );
    assert_eq!(
        hub_model_id("codex", "gpt-6.2-sol", "GPT 6.2 Sol"),
        "gpt-6.2-sol"
    );
}

#[test]
fn a_settings_default_model_follows_unless_the_switch_is_off() {
    use crate::agent_model_pins::resolve_launch_default;
    let mut settings = json!({
        "agentDefaultModels": { "claude": "claude-sonnet-5-5" },
        "agentDefaultEfforts": { "claude": "medium" },
    })
    .as_object()
    .cloned()
    .unwrap();
    let pin = resolve_launch_default("claude", Some(&settings)).unwrap();
    assert_eq!(pin.model, "sonnet");
    assert_eq!(pin.effort.as_deref(), Some("medium"));
    assert_eq!(pin.model_label.as_deref(), Some("Sonnet 5.6"));

    settings.insert(SETTING_KEY.to_string(), json!(false));
    let pin = resolve_launch_default("claude", Some(&settings)).unwrap();
    assert_eq!(pin.model, "claude-sonnet-5-5");
}
