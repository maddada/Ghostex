//! Neon Hub's model picker: OpenCode's lineup narrowed to the gateway's models, under Neon Hub's
//! own name and logo, with plain OpenCode's tab and Antigravity's Gemini 4 Neon left as they are.

use ghostex_gx_chat_core::extras::welcome::chat_agent_name;
use ghostex_gx_chat_core::menus::catalog::parse_agent_model_catalog;
use ghostex_gx_chat_core::menus::options::compute_native_chat_options;
use ghostex_gx_chat_core::menus::picker::handle;
use ghostex_gx_chat_core::{ChatContext, ChatState, Effect, Event, Tri, UserAction};
use serde_json::{json, Value};

fn catalog() -> Value {
    let model = |value: &str, label: &str| json!({ "value": value, "label": label, "efforts": ["low", "high"] });
    let mut catalog: Value =
        serde_json::from_str(include_str!("../../../agent-model-catalog.json")).unwrap();
    catalog["updatedAt"] = json!("2099-01-01T00:00:00Z");
    catalog["agents"]["opencode"] = json!({
        "name": "OpenCode",
        "efforts": ["low", "high"],
        "models": [
            model("openai/gpt-6-luna", "GPT-6 Luna"),
            model("neon/amazon-ergo-1-0", "Amazon Ergo 1.0"),
            model("neon/deepseek-v4-1-flash-1017", "DeepSeek V4.1 Flash"),
            model("neon/kimi-k3", "Kimi K3"),
            model("opencode/big-pickle", "Big Pickle"),
        ]
    });
    catalog
}

const OPENCODE: &str = "opencode";
const NEON: &str = "neon-hub";
const ANTIGRAVITY: &str = "antigravity";

/// A chat on `agent_id`: a new one with the three agents' tabs, or a started one.
fn chat(agent_id: &str, draft: bool) -> ChatState {
    let mut state = ChatState::default();
    state.identity.session_key = "project:session".into();
    *state.menus.model_catalog = parse_agent_model_catalog(&catalog()).unwrap();
    let family = if agent_id == ANTIGRAVITY {
        ANTIGRAVITY
    } else {
        OPENCODE
    };
    state.session.agent = Some(family.into());
    state.session.session_agent_id = Some(agent_id.into());
    state.session.enabled_agent_icons = Some(vec![
        "opencode".into(),
        "neon".into(),
        "antigravity-cli".into(),
    ]);
    if draft {
        state.session.available_agents = Some(json!([
            { "agentId": OPENCODE, "baseAgentId": "opencode", "name": "OpenCode", "icon": "opencode" },
            { "agentId": NEON, "baseAgentId": "opencode", "name": "Neon Hub", "icon": "neon" },
            { "agentId": ANTIGRAVITY, "baseAgentId": "antigravity", "name": "Antigravity", "icon": "antigravity-cli" }
        ]));
    }
    state.session.pending_model_selection = Tri::Null;
    settle(&mut state);
    state
}

fn context() -> ChatContext {
    ChatContext {
        now_ms: 1_000_000.0,
        ..Default::default()
    }
}

fn settle(state: &mut ChatState) {
    ghostex_gx_chat_core::menus::settle(state, &Event::Tick, &context());
}

fn act(state: &mut ChatState, action: Value) -> Vec<Effect> {
    let action: UserAction = serde_json::from_value(action).unwrap();
    handle(state, &action, &context())
}

fn menu(state: &ChatState) -> Value {
    let context = state
        .pickers
        .model_menu_context
        .clone()
        .expect("a model menu");
    state
        .pickers
        .model_menu_projection(&context, &state.menus.model_catalog)
}

fn values(menu: &Value) -> Vec<String> {
    menu["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row["value"].as_str().unwrap().to_string())
        .collect()
}

const GATEWAY: [&str; 3] = [
    "neon/amazon-ergo-1-0",
    "neon/deepseek-v4-1-flash-1017",
    "neon/kimi-k3",
];

fn open_tab(state: &mut ChatState, agent_id: &str) -> Value {
    state.pickers.model_menu_view.tab =
        Some(ghostex_gx_chat_core::menus::picker::model_menu::ModelMenuTabId::agent(agent_id));
    menu(state)
}

#[test]
fn a_new_neon_hub_chat_lists_the_gateways_models_only() {
    let mut state = chat(NEON, true);
    let opened = menu(&state);
    assert_eq!(values(&opened), GATEWAY);
    assert!(opened["rows"]
        .as_array()
        .unwrap()
        .iter()
        .all(|row| row["agentName"] == "Neon Hub" && row["icon"] == "neon"));
    // Plain OpenCode keeps every model it lists, the gateway's included.
    assert_eq!(values(&open_tab(&mut state, OPENCODE)).len(), 5);
    // Antigravity's tab still has its own Gemini 4 Neon and nothing of the gateway's.
    let antigravity = values(&open_tab(&mut state, ANTIGRAVITY));
    assert!(antigravity.iter().any(|value| value == "gemini-4-neon"));
    assert!(!antigravity.iter().any(|value| value.starts_with("neon/")));
}

#[test]
fn a_started_neon_hub_chat_names_its_tab_and_keeps_to_the_gateway() {
    let state = chat(NEON, false);
    let menu = menu(&state);
    assert_eq!(values(&menu), GATEWAY);
    let tab = menu["tabs"]
        .as_array()
        .unwrap()
        .iter()
        .find(|tab| tab["id"] == "opencode")
        .expect("its tab")
        .clone();
    assert_eq!(
        (&tab["name"], &tab["icon"]),
        (&json!("Neon Hub"), &json!("neon"))
    );
}

#[test]
fn a_started_opencode_chat_is_unchanged() {
    let state = chat(OPENCODE, false);
    let menu = menu(&state);
    assert_eq!(values(&menu).len(), 5);
    assert!(menu["tabs"]
        .as_array()
        .unwrap()
        .iter()
        .any(|tab| tab["id"] == "opencode" && tab["name"] == "OpenCode"));
}

#[test]
fn without_a_gateway_the_tab_offers_no_other_providers_model() {
    let mut state = chat(NEON, true);
    let opencode = state
        .menus
        .model_catalog
        .agents
        .get_mut("opencode")
        .unwrap();
    opencode
        .models
        .retain(|model| !model.value.starts_with("neon/"));
    state.menus.model_catalog_generation += 1;
    settle(&mut state);
    let menu = menu(&state);
    assert_eq!(menu["rows"][0]["label"], "Start with Neon Hub");
    assert_eq!(menu["rows"].as_array().unwrap().len(), 1);
}

#[test]
fn a_starred_model_starts_an_agent_that_offers_it() {
    let started = |key: &str| {
        let mut state = chat(ANTIGRAVITY, true);
        // Neon Hub stands before OpenCode in the agent list.
        state.session.available_agents = Some(json!([
            { "agentId": NEON, "baseAgentId": "opencode", "name": "Neon Hub", "icon": "neon" },
            { "agentId": OPENCODE, "baseAgentId": "opencode", "name": "OpenCode", "icon": "opencode" },
            { "agentId": ANTIGRAVITY, "baseAgentId": "antigravity", "name": "Antigravity", "icon": "antigravity-cli" }
        ]));
        state.pickers.model_favorites = vec![key.to_string()];
        settle(&mut state);
        state.pickers.model_menu_view.tab =
            Some(ghostex_gx_chat_core::menus::picker::model_menu::ModelMenuTabId::Favorites);
        act(&mut state, json!({ "type": "modelMenuPick", "key": key }));
        state.pickers.draft_handoff_model.map(|pick| pick.agent_id)
    };
    assert_eq!(
        started("opencode:openai/gpt-6-luna").as_deref(),
        Some(OPENCODE)
    );
    assert_eq!(started("opencode:neon/kimi-k3").as_deref(), Some(NEON));
}

#[test]
fn a_started_chat_moves_to_neon_hub_and_to_opencode_by_the_tab_the_model_is_on() {
    let moved = |from: &str, tab: &str, key: &str| {
        let mut state = chat(from, true);
        state.session.chat_agents = state.session.available_agents.take();
        settle(&mut state);
        open_tab(&mut state, tab);
        act(&mut state, json!({ "type": "modelMenuPick", "key": key }));
        state
            .menus
            .draft_agent_switch
            .map(|switch| switch.agent_id)
            .unwrap_or_default()
    };
    let kimi = "opencode:neon/kimi-k3";
    assert_eq!(moved(ANTIGRAVITY, NEON, kimi), NEON);
    assert_eq!(moved(ANTIGRAVITY, OPENCODE, kimi), OPENCODE);
    assert_eq!(moved(OPENCODE, NEON, kimi), NEON);
    // The chat's own agent takes the model without a switch.
    assert_eq!(moved(NEON, NEON, kimi), "");
}

#[test]
fn a_started_neon_hub_chat_opens_on_its_own_tab_and_models() {
    let mut state = chat(NEON, true);
    state.session.chat_agents = state.session.available_agents.take();
    settle(&mut state);
    assert_eq!(values(&menu(&state)), GATEWAY);
}

#[test]
fn the_chat_goes_by_neon_hubs_name_and_logo() {
    let shown = |agent_id: &str| {
        let state = chat(agent_id, true);
        let options = compute_native_chat_options(&state, &context());
        let name = chat_agent_name(&state, state.session.agent.as_deref()).unwrap_or_default();
        (options.option_labels.agent_icon, name)
    };
    assert_eq!(shown(NEON), (Some("neon".into()), "Neon Hub".into()));
    assert_eq!(
        shown(OPENCODE),
        (Some("opencode".into()), "OpenCode".into())
    );
}

fn favorites(agent_id: &str) -> ChatState {
    let mut state = chat(agent_id, true);
    state.pickers.model_favorites = vec![
        "opencode:openai/gpt-6-luna".to_string(),
        "opencode:neon/kimi-k3".to_string(),
    ];
    settle(&mut state);
    state.pickers.model_menu_view.tab =
        Some(ghostex_gx_chat_core::menus::picker::model_menu::ModelMenuTabId::Favorites);
    state
}

#[test]
fn a_neon_hub_chats_favorites_keep_opencodes_starred_models() {
    let mut state = favorites(NEON);
    let menu = menu(&state);
    let mut starred = values(&menu);
    starred.sort();
    assert_eq!(starred, ["neon/kimi-k3", "openai/gpt-6-luna"]);
    let named = |value: &str| {
        let row = menu["rows"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["value"] == value)
            .unwrap();
        row["agentName"].as_str().unwrap().to_string()
    };
    assert_eq!(named("neon/kimi-k3"), "Neon Hub");
    assert_eq!(named("openai/gpt-6-luna"), "OpenCode");
    // OpenCode's own model starts OpenCode; it never lands on this Neon Hub chat.
    act(
        &mut state,
        json!({ "type": "modelMenuPick", "key": "opencode:openai/gpt-6-luna" }),
    );
    let switch = state.menus.draft_agent_switch.expect("a switch");
    assert_eq!(switch.agent_id, OPENCODE);
    // The gateway's model stays on it.
    let mut state = favorites(NEON);
    act(
        &mut state,
        json!({ "type": "modelMenuPick", "key": "opencode:neon/kimi-k3" }),
    );
    assert!(state.menus.draft_agent_switch.is_none());
}

#[test]
fn a_custom_opencode_agent_with_the_neon_logo_keeps_every_model() {
    let mut state = chat(ANTIGRAVITY, true);
    state.session.enabled_agent_icons = Some(vec!["neon".into(), "antigravity-cli".into()]);
    state.session.available_agents = Some(json!([
        { "agentId": "custom-gateway-1", "baseAgentId": "opencode", "name": "Gateway", "icon": "neon" },
        { "agentId": ANTIGRAVITY, "baseAgentId": "antigravity", "name": "Antigravity", "icon": "antigravity-cli" }
    ]));
    settle(&mut state);
    let opened = open_tab(&mut state, "custom-gateway-1");
    assert_eq!(values(&opened).len(), 5);
    state.pickers.model_favorites = vec!["opencode:openai/gpt-6-luna".to_string()];
    state.pickers.model_menu_view.tab =
        Some(ghostex_gx_chat_core::menus::picker::model_menu::ModelMenuTabId::Favorites);
    assert_eq!(values(&menu(&state)), ["openai/gpt-6-luna"]);
}

#[test]
fn at_mentions_list_the_gateways_models_under_neon_hub() {
    use ghostex_gx_chat_core::composer::model_mentions::{
        icon_of_href, model_link, model_mentions, sent_text,
    };
    let headed = |state: &ChatState, heading: &str| -> Vec<String> {
        model_mentions(state)
            .into_iter()
            .filter(|model| model.agent_name == heading)
            .map(|model| model.value)
            .collect()
    };
    let both = chat(ANTIGRAVITY, false);
    assert_eq!(headed(&both, "OpenCode").len(), 5);
    assert_eq!(headed(&both, "Neon Hub"), GATEWAY);
    let mut alone = chat(NEON, false);
    alone.session.enabled_agent_icons = Some(vec!["neon".into()]);
    settle(&mut alone);
    assert!(headed(&alone, "OpenCode").is_empty());
    assert_eq!(headed(&alone, "Neon Hub"), GATEWAY);
    // The pill says the agent its heading did.
    let kimi = model_mentions(&alone)
        .into_iter()
        .find(|model| model.value == "neon/kimi-k3")
        .unwrap();
    assert_eq!(model_link(&kimi), "[Kimi K3](model:neon-hub/neon/kimi-k3)");
    assert_eq!(
        sent_text("Kimi K3", "model:neon-hub/neon/kimi-k3"),
        "Kimi K3 (Neon Hub)"
    );
    assert_eq!(icon_of_href("model:neon-hub/neon/kimi-k3"), Some("neon"));
}

#[test]
fn switching_to_native_names_neon_hub() {
    use ghostex_gx_chat_core::extras::native_switch::canonical_native_agent;
    assert_eq!(
        canonical_native_agent("neon-hub"),
        Some(("opencode", "Neon Hub"))
    );
    assert_eq!(canonical_native_agent("neon"), None);
}

#[test]
fn its_default_model_and_effort_come_from_its_own_lineup() {
    use ghostex_gx_chat_core::menus::catalog::resolved_default_model;
    let catalog = parse_agent_model_catalog(&catalog()).unwrap();
    let default = |agent: &str| resolved_default_model(&catalog, agent);
    let (model, label, effort) = default(NEON).expect("a default");
    assert_eq!(
        (model.as_str(), label.as_str()),
        ("neon/kimi-k3", "Kimi K3")
    );
    assert_eq!(effort.as_deref(), Some("low"));
    assert_eq!(default(OPENCODE).unwrap().0, "openai/gpt-6-luna");
}
