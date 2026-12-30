//! A Grok Build chat has accounts to switch only on a computer that keeps several.

use ghostex_gx_chat_core::menus::controls::{account_providers, accounts_poll_key};
use ghostex_gx_chat_core::ChatState;
use serde_json::json;

fn chat(accounts: Option<serde_json::Value>) -> ChatState {
    let mut state = ChatState::default();
    state.session.agent = Some("grok".into());
    state.menus.accounts = accounts.map(|accounts| json!({ "accounts": accounts }));
    state
}

#[test]
fn a_grok_chat_offers_its_accounts_once_there_are_several() {
    let account = |id: &str, provider: &str| json!({ "id": id, "name": id, "provider": provider, "status": "ready", "usage": [] });
    for none in [
        None,
        Some(json!([])),
        Some(json!([account("Home", "claude")])),
    ] {
        let state = chat(none);
        assert_eq!(account_providers(&state), Default::default());
        // Read all the same, or a second account would never show.
        assert!(accounts_poll_key(&state).is_some());
    }
    let state = chat(Some(json!([
        account("grok_1", "grok"),
        account("grok_2", "grok")
    ])));
    let providers = account_providers(&state);
    assert_eq!(providers.switch.as_deref(), Some("grok"));
    assert_eq!(providers.panel.as_deref(), Some("grok"));
}
