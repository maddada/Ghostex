//! Fetch latest models on a tab too short for the search row: Claude's tab (hub or not) lists four
//! models, so it has no search row, yet its refresh button is still there and can read the list
//! again. The desktop pop-up, Settings' pickers and the phone's sheet draw that button at the right
//! end of the tab row when the search row is hidden (CDXC:AgentProviders 2026-12-22 in
//! apps/desktop/src/app/native_chat/option_menu/model_menu/render.rs `refresh_in_tab_row`).

use ghostex_gx_chat_core::menus::picker::model_menu::{
    model_menu_entries, model_menu_search_enabled, ModelChoice, ModelMenuCatalog,
    ModelMenuCatalogs, ModelMenuTabId,
};
use ghostex_gx_chat_core::menus::picker::refresh::{
    projection, REFRESH_BUSY_TOOLTIP, REFRESH_TOOLTIP,
};
use ghostex_gx_chat_core::menus::picker::ModelPickerProvider;

const CLAUDE: ModelMenuTabId = ModelMenuTabId::Provider(ModelPickerProvider::Claude);

/// Claude's tab as Claude Code 2.1.354 lists it through a CLIProxyAPI hub (the Settings picker
/// read on a private test server on 2026-12-22): four models and two under Legacy models.
fn hub_claude_tab() -> ModelMenuCatalogs {
    let row = |value: &str, label: &str, legacy: bool| ModelChoice {
        value: value.into(),
        label: label.into(),
        legacy,
        ..ModelChoice::default()
    };
    let mut catalogs = ModelMenuCatalogs::new();
    catalogs.insert(
        "claude".into(),
        ModelMenuCatalog {
            model_icon: "claude.svg".into(),
            choices: vec![
                row("claude-fable-5-2", "Fable 5.2", false),
                row("opus[1m]", "Opus 5.6", false),
                row("sonnet", "Sonnet 5.6", false),
                row("haiku", "Haiku 5.5", false),
                row("claude-opus-5-5", "Opus 5.5", true),
                row("claude-sonnet-5-5", "Sonnet 5.5", true),
            ],
            agent_name: None,
        },
    );
    catalogs
}

#[test]
fn a_tab_too_short_for_search_still_offers_fetch_latest_models() {
    let entries = model_menu_entries(&hub_claude_tab());
    assert!(
        !model_menu_search_enabled(&entries, CLAUDE, &[]),
        "Claude's short tab keeps the plain list, with no search row"
    );
    let refresh = projection(CLAUDE, None);
    assert_eq!(
        refresh["available"], true,
        "Claude's list can be read again"
    );
    assert_eq!(refresh["busy"], false);
    assert_eq!(refresh["tooltip"], REFRESH_TOOLTIP);
}

#[test]
fn the_button_spins_while_the_list_is_read_again() {
    let refresh = projection(CLAUDE, Some(ModelPickerProvider::Claude));
    assert_eq!(refresh["busy"], true);
    assert_eq!(refresh["tooltip"], REFRESH_BUSY_TOOLTIP);
}

#[test]
fn the_favorites_tab_has_no_button() {
    assert!(projection(ModelMenuTabId::Favorites, None).is_null());
}
