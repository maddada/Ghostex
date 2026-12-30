//! Claude's reasoning levels in the model picker: every level Claude Code offers a model, Max and
//! Ultracode included, with Claude Code's guidance. A coordinator's chat dims the ones it can't use.

use ghostex_gx_chat_core::menus::catalog::parse_agent_model_catalog;
use ghostex_gx_chat_core::menus::picker::model_menu::{
    ModelChoice, ModelMenuCatalog, ModelMenuCatalogs, ModelMenuTabId, ModelMenuView,
};
use ghostex_gx_chat_core::menus::picker::projection::{model_menu_projection, ModelMenuContext};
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

/// The rows of a Claude chat on Opus at `effort`.
fn chat_rows(coordinator: bool, effort: &str) -> Vec<Value> {
    let menu = chat_menu(coordinator, effort, &Default::default(), false);
    menu["rows"].as_array().unwrap().clone()
}

/// That chat's menu; Opus is a Legacy model with `legacy`.
fn chat_menu(coordinator: bool, effort: &str, view: &ModelMenuView, legacy: bool) -> Value {
    let catalog = parse_agent_model_catalog(&serde_json::from_str(CATALOG).unwrap()).unwrap();
    let choice = |value: &str| ModelChoice {
        value: value.to_string(),
        label: value.to_string(),
        description: None,
        context_window: None,
        legacy: false,
        side_list: None,
    };
    let catalogs: ModelMenuCatalogs = [(
        "claude".to_string(),
        ModelMenuCatalog {
            model_icon: String::new(),
            choices: vec![
                ModelChoice {
                    legacy,
                    ..choice("opus[1m]")
                },
                choice("sonnet"),
            ],
            agent_name: None,
        },
    )]
    .into_iter()
    .collect();
    let context = ModelMenuContext {
        provider: Some(ModelPickerProvider::Claude),
        model_value: Some("opus[1m]".to_string()),
        effort_value: Some(effort.to_string()),
        coordinator,
        ..ModelMenuContext::default()
    };
    model_menu_projection(&context, view, &catalogs, &[], &catalog)
}

/// The slider set the first row's level, not the chat's, while its model was under Legacy models.
#[test]
fn the_menu_says_when_the_chats_own_model_is_not_drawn() {
    let hidden =
        |view: ModelMenuView, legacy| chat_menu(false, "high", &view, legacy)["ownHidden"].clone();
    assert_eq!(hidden(ModelMenuView::default(), true), true);
    assert_eq!(hidden(ModelMenuView::default(), false), false);
    let open = ModelMenuView {
        legacy_open: true,
        ..Default::default()
    };
    assert_eq!(hidden(open, true), false);
    let unstarred = ModelMenuView {
        tab: Some(ModelMenuTabId::Favorites),
        ..Default::default()
    };
    assert_eq!(hidden(unstarred, false), true);
    let codex = ModelMenuView {
        tab: Some(ModelMenuTabId::Provider(ModelPickerProvider::Codex)),
        ..Default::default()
    };
    assert_eq!(hidden(codex, false), false);
}

fn unavailable(row: &Value) -> Vec<&str> {
    row["efforts"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|level| level["unavailable"].is_string())
        .map(|level| level["value"].as_str().unwrap())
        .collect()
}

#[test]
fn a_coordinator_sees_max_and_ultracode_dimmed() {
    for row in chat_rows(true, "high") {
        assert!(values(&row["efforts"]).contains(&"ultracode"));
        assert_eq!(unavailable(&row), ["max", "ultracode"]);
    }
    for row in chat_rows(false, "high") {
        assert!(unavailable(&row).is_empty());
    }
}

#[test]
fn a_coordinator_already_on_max_shows_it_but_carries_it_to_no_other_model() {
    for row in chat_rows(true, "max") {
        let start = if row["selected"] == true {
            "max"
        } else {
            "high"
        };
        assert_eq!(row["effort"], start, "{row}");
    }
}
