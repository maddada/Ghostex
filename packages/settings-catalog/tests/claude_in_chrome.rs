//! Claude in Chrome: on by default, a Power User Flag of Settings > Agents, and turned back on
//! only in the Settings window (CDXC:Security 2026-12-22 in help/mod.rs).

use ghostex_settings_catalog::help::{
    api_write_turns_on_claude_in_chrome, CLAUDE_IN_CHROME_SETTING,
};
use ghostex_settings_catalog::{default_value, has_search_row, Platform, J};
use serde_json::{json, Map, Value};

fn saved(value: Value) -> Map<String, Value> {
    value.as_object().cloned().unwrap()
}

#[test]
fn it_is_on_by_default_and_a_power_user_flag_of_agents() {
    assert_eq!(
        default_value(CLAUDE_IN_CHROME_SETTING),
        Some(&J::Bool(true))
    );
    assert!(has_search_row(Platform::Linux, CLAUDE_IN_CHROME_SETTING));
    let agents = ghostex_settings_catalog::power_user_flags::PAGES
        .iter()
        .find(|page| page.page == "agents")
        .unwrap();
    assert!(agents.keys.contains(&CLAUDE_IN_CHROME_SETTING));
}

#[test]
fn the_api_turns_it_off_but_never_back_on() {
    let off = saved(json!({ CLAUDE_IN_CHROME_SETTING: false }));
    let unset = saved(json!({}));
    let on = saved(json!({ CLAUDE_IN_CHROME_SETTING: true }));
    // Turning it back on after the user turned it off is refused.
    assert!(api_write_turns_on_claude_in_chrome(
        CLAUDE_IN_CHROME_SETTING,
        &json!(true),
        &off
    ));
    // Turning it off passes; writing the default while it is on passes.
    assert!(!api_write_turns_on_claude_in_chrome(
        CLAUDE_IN_CHROME_SETTING,
        &json!(false),
        &off
    ));
    assert!(!api_write_turns_on_claude_in_chrome(
        CLAUDE_IN_CHROME_SETTING,
        &json!(false),
        &on
    ));
    assert!(!api_write_turns_on_claude_in_chrome(
        CLAUDE_IN_CHROME_SETTING,
        &json!(true),
        &unset
    ));
    assert!(!api_write_turns_on_claude_in_chrome(
        CLAUDE_IN_CHROME_SETTING,
        &json!(true),
        &on
    ));
    assert!(!api_write_turns_on_claude_in_chrome(
        "other",
        &json!(true),
        &off
    ));
}
