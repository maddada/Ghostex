//! Claude's reasoning levels in the model picker: every level Claude Code offers a model, Max and
//! Ultracode included, in a coordinator's chat as in any other, with Claude Code's guidance.

use ghostex_gx_chat_core::menus::catalog::parse_agent_model_catalog;
use ghostex_gx_chat_core::menus::picker::model_menu::{ModelMenuTabId, ModelMenuView};
use ghostex_gx_chat_core::menus::picker::standalone::{standalone_model_menu, StandalonePick};
use ghostex_gx_chat_core::menus::picker::ModelPickerProvider;
use serde_json::{json, Value};

const CATALOG: &str = include_str!("../../../agent-model-catalog.json");

fn menu(provider: ModelPickerProvider, model: &str) -> Value {
    let catalog = parse_agent_model_catalog(&serde_json::from_str(CATALOG).unwrap()).unwrap();
    standalone_model_menu(
        &catalog,
        &[provider],
        Some(&StandalonePick {
            agent: provider.as_str().to_string(),
            model: model.to_string(),
            effort: "high".to_string(),
        }),
        &ModelMenuView {
            tab: Some(ModelMenuTabId::Provider(provider)),
            legacy_open: true,
            ..Default::default()
        },
        &[],
    )
}

fn values(levels: &Value) -> Vec<&str> {
    levels
        .as_array()
        .unwrap()
        .iter()
        .map(|level| level["value"].as_str().unwrap())
        .collect()
}

#[test]
fn each_claude_model_lists_the_levels_claude_code_offers_it() {
    let menu = menu(ModelPickerProvider::Claude, "opus[1m]");
    for row in menu["rows"].as_array().unwrap() {
        let offered = values(&row["efforts"]);
        let label = row["label"].as_str().unwrap();
        match label {
            "Haiku 4.5" => assert!(offered.is_empty(), "{label}: {offered:?}"),
            "Opus 4.6" | "Sonnet 4.6" => assert_eq!(
                offered,
                ["low", "medium", "high", "xhigh", "max"],
                "{label}"
            ),
            _ => assert_eq!(
                offered,
                ["low", "medium", "high", "xhigh", "max", "ultracode"],
                "{label}"
            ),
        }
    }
}

#[test]
fn claude_levels_carry_claude_codes_guidance() {
    let menu = menu(ModelPickerProvider::Claude, "opus[1m]");
    let reasoning = &menu["traits"][0];
    assert!(reasoning["intro"].is_string());
    let row = menu["rows"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["selected"] == true)
        .unwrap();
    assert_eq!(row["effortIntro"], reasoning["intro"]);
    for levels in [&reasoning["choices"], &row["efforts"]] {
        let level = |value: &str| {
            let found = levels
                .as_array()
                .unwrap()
                .iter()
                .find(|level| level["value"] == value);
            found.cloned().unwrap()
        };
        assert_eq!(level("high")["badge"], "Recommended");
        assert!(level("max")["info"].is_string());
        assert!(level("ultracode")["description"].is_string());
        assert_eq!(level("ultracode")["setApart"], true);
        assert_eq!(level("low").get("badge"), None);
        assert_eq!(level("max").get("setApart"), None);
    }
}

#[test]
fn other_agents_levels_say_nothing_extra() {
    let menu = menu(ModelPickerProvider::Codex, "gpt-6.2-sol");
    let reasoning = &menu["traits"][0];
    assert_eq!(reasoning.get("intro"), None);
    assert!(values(&reasoning["choices"]).contains(&"ultra"));
    for level in reasoning["choices"].as_array().unwrap() {
        for key in ["badge", "info", "description", "setApart"] {
            assert_eq!(level.get(key), None, "{level}");
        }
    }
    assert_eq!(json!(null), menu["degradedNote"]);
}
