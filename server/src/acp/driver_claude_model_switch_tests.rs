use super::*;
use serde_json::json;

/// Claude's synthetic reply to a typed `/model`, as `claude -p --output-format stream-json` sends it.
fn reply(text: &str) -> Value {
    json!({
        "type": "assistant",
        "message": {
            "model": "<synthetic>",
            "role": "assistant",
            "content": [{ "type": "text", "text": text }],
        },
    })
}

/// The label the chat box shows for the driver's model.
fn label(model: &str) -> String {
    crate::agent_model_catalog::resolve_acp_model("claude", Some(model), None, None)
        .map(|(_, label, _)| label)
        .unwrap_or_default()
}

/// What `system/init` does to the driver's model (driver_claude.rs, the `init` branch).
fn after_init(current: Option<&str>, reported: &str) -> String {
    crate::agent_model_catalog::preserve_claude_1m_context(current, reported, Some(200_000))
}

#[test]
fn two_typed_switches_in_a_row_show_each_model_at_once() {
    // A chat on Opus 5.6.
    let mut model = after_init(None, "claude-opus-5-6");
    assert_eq!(label(&model), "Opus 5.6");

    // `/model claude-opus-5-5`: the turn's init still names 5.6, then Claude confirms 5.5.
    model = after_init(Some(&model), "claude-opus-5-6");
    let switch = switched(
        Some(&model),
        Some(200_000),
        &reply("Set model to `Opus 5.5` for this session only"),
    )
    .expect("Claude confirmed a switch");
    model = switch.model;
    assert_eq!(label(&model), "Opus 5.5");

    // `/model claude-opus-5-6`: the turn's init names 5.5, then Claude confirms 5.6.
    model = after_init(Some(&model), "claude-opus-5-5");
    let switch = switched(
        Some(&model),
        Some(200_000),
        &reply(
            "Set model to `claude-opus-5-6` for this session only\nClaude Code doesn't recognize the model \"claude-opus-5-6\", so it assumes a context window of 1m tokens.",
        ),
    )
    .expect("Claude confirmed a switch");
    model = switch.model;
    assert_eq!(label(&model), "Opus 5.6");
}

#[test]
fn claude_names_the_model_by_label_or_by_id() {
    let model = |text: &str| switch_in(text).map(|switch| switch.model);
    assert_eq!(
        model("Set model to `Opus 5.5` for this session only").as_deref(),
        Some("claude-opus-5-5")
    );
    assert_eq!(
        model("Set model to `claude-sonnet-5-6` for this session only").as_deref(),
        Some("claude-sonnet-5-6")
    );
    assert_eq!(
        model("Set model to `Opus 5.6 (1M context)`").as_deref(),
        Some("claude-opus-5-6[1m]")
    );
    assert_eq!(
        model("Set model to `opus[1m]`").as_deref(),
        Some("opus[1m]")
    );
    assert_eq!(model("Set model to `Sonnet`").as_deref(), Some("sonnet"));
}

#[test]
fn an_effort_named_with_the_switch_comes_along() {
    assert_eq!(
        switch_in("Set model to Sonnet 5.5 with low effort"),
        Some(TypedSwitch {
            model: "claude-sonnet-5-5".to_string(),
            effort: Some("low".to_string()),
        })
    );
    assert_eq!(
        switch_in("Set model to `Opus 5.5` for this session only").and_then(|switch| switch.effort),
        None
    );
}

#[test]
fn only_claudes_own_switch_reply_counts() {
    // A real reply that happens to say the words is not a switch.
    let real = json!({
        "type": "assistant",
        "message": {
            "model": "claude-opus-5-6",
            "content": [{ "type": "text", "text": "Set model to `Opus 5.5` for this session only" }],
        },
    });
    assert_eq!(typed_switch(&real), None);
    assert_eq!(typed_switch(&reply("Kept model as `Opus 5.6`")), None);
    assert_eq!(
        typed_switch(&reply(
            "Network error. Please check your internet connection · model not changed"
        )),
        None
    );
    assert_eq!(typed_switch(&reply("Set model to `gpt-6.2-sol`")), None);
}

#[test]
fn a_picked_alias_row_reads_as_the_model_claude_chose() {
    // Claude Code's answers to `set_model`, recorded on 2.1.353 and 2.1.354.
    let older = |model: &str| json!({ "model": model });
    assert_eq!(
        picked_model("sonnet", &older("claude-sonnet-5-5")),
        "claude-sonnet-5-5"
    );
    assert_eq!(
        label(&picked_model("sonnet", &older("claude-sonnet-5-5"))),
        "Sonnet 5.5"
    );
    assert_eq!(
        picked_model("sonnet", &older("claude-sonnet-5-6")),
        "claude-sonnet-5-6"
    );
    // The answer drops `[1m]`; the 1M row keeps it, as the next `init` would.
    let long = picked_model("opus[1m]", &older("claude-opus-5-5"));
    assert_eq!(long, "claude-opus-5-5[1m]");
    assert_eq!(after_init(Some(&long), "claude-opus-5-5"), long);
    assert_eq!(
        picked_model("claude-opus-5-5", &older("claude-opus-5-5")),
        "claude-opus-5-5"
    );
    // An answer without a model keeps what was asked.
    assert_eq!(picked_model("sonnet", &Value::Null), "sonnet");
    assert_eq!(picked_model("sonnet", &json!({ "model": "" })), "sonnet");
}
