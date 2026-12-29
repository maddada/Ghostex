//! What Ghostex itself saves at the first start of an install, so a settings file with nothing else
//! in it is known to hold no choice of the user.

use serde_json::{Map, Value};

use crate::{flow, new_rail, new_views, spaces, unsend, Platform};

/// The settings the first start saves (server/src/native_mode_default.rs and the desktop app's
/// shared_settings/native_mode_intro.rs, whichever runs first).
fn saved_at_first_start(platform: Platform) -> Map<String, Value> {
    let mut start = Map::new();
    crate::apply_fresh_install_native_defaults(&mut start);
    start.insert(
        spaces::SWITCH_KEY.into(),
        Value::Bool(spaces::NEW_PROFILE_ENABLED),
    );
    flow::seed_new_install(&mut start, platform, false);
    new_rail::seed_new_install(&mut start, false);
    new_views::seed_new_install(&mut start, false);
    unsend::seed_new_install(&mut start, false);
    start
}

/// Whether `settings` holds only what the first start of this version or an older one saved. An
/// older one saved less: fewer keys, agents and rail buttons.
pub fn holds_only_first_start(settings: &Map<String, Value>, platform: Platform) -> bool {
    within(
        &Value::Object(settings.clone()),
        &Value::Object(saved_at_first_start(platform)),
    )
}

fn within(part: &Value, whole: &Value) -> bool {
    match (part, whole) {
        (Value::Object(part), Value::Object(whole)) => part
            .iter()
            .all(|(key, value)| whole.get(key).is_some_and(|whole| within(value, whole))),
        (Value::Array(part), Value::Array(whole)) => part.iter().all(|item| whole.contains(item)),
        _ => part == whole,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_choice_of_the_user_is_told_apart() {
        let platform = Platform::Linux;
        let start = saved_at_first_start(platform);
        assert!(holds_only_first_start(&Map::new(), platform));
        assert!(holds_only_first_start(&start, platform));
        // Started by 14.3.0, before All panes was on the rail and the three views were off.
        let mut older = start.clone();
        older.remove("jiraViewTabHidden");
        older.insert(
            "sidebarRailKept".into(),
            json!(["search", "remote", "settings"]),
        );
        assert!(holds_only_first_start(&older, platform));
        for (key, value) in [
            ("themePreset", json!("nord")),
            (flow::SWITCH_KEY, json!(false)),
            ("agentSessionMode", json!({ "claude": "cli" })),
        ] {
            let mut chosen = start.clone();
            chosen.insert(key.into(), value);
            assert!(!holds_only_first_start(&chosen, platform), "{key}");
        }
    }
}
