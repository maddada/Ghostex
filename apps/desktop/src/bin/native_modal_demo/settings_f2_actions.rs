//! Actions page preview: the Storybook sidebar store's default actions
//! (`createDefaultSidebarCommandButtons`) and no Global Actions.
//!
//! States: `actions` (Settings > Actions, the story's unconfigured defaults), `actions-empty` (no
//! actions: the note and both empty states), `actions-configured` (a Global Action and a
//! configured Dev action with links), `actions-editor-new-terminal`, `actions-editor-new-browser`,
//! `actions-editor-edit` (Dev), `actions-editor-links` (the configured Dev with its links),
//! `actions-duplicate` (Build renamed to Dev), `actions-icon-picker`, `actions-icon-search`.
use serde_json::{Value, json};
use std::cell::RefCell;

thread_local! {
    static STATE: RefCell<String> = const { RefCell::new(String::new()) };
}

fn state() -> String {
    STATE.with(|state| state.borrow().clone())
}

pub(super) fn story_settings(state: &str) {
    STATE.with(|current| *current.borrow_mut() = state.to_string());
}

fn default_commands() -> Value {
    json!([
        { "actionType": "terminal", "closeTerminalOnExit": false, "commandId": "dev", "isDefault": true, "name": "Dev", "playCompletionSound": true, "showOnProjectRow": false },
        { "actionType": "terminal", "closeTerminalOnExit": false, "commandId": "build", "isDefault": true, "name": "Build", "playCompletionSound": true, "showOnProjectRow": false },
        { "actionType": "terminal", "closeTerminalOnExit": false, "commandId": "test", "isDefault": true, "name": "Test", "playCompletionSound": true, "showOnProjectRow": false },
        { "actionType": "terminal", "closeTerminalOnExit": false, "commandId": "setup", "isDefault": true, "name": "Setup", "playCompletionSound": true, "showOnProjectRow": false }
    ])
}

fn configured_commands() -> Value {
    json!([
        {
            "actionType": "terminal", "closeTerminalOnExit": false, "command": "bun run dev", "commandId": "dev", "icon": "rocket", "isDefault": true,
            "links": [
                { "target": "integrated", "url": "http://localhost:5173" },
                { "target": "external", "url": "http://localhost:6006" }
            ],
            "name": "Dev", "playCompletionSound": true, "showOnProjectRow": true
        },
        { "actionType": "terminal", "closeTerminalOnExit": true, "command": "bun run build\nbun run check", "commandId": "build", "icon": "package", "isDefault": true, "name": "Build", "playCompletionSound": true, "showOnProjectRow": false },
        { "actionType": "browser", "closeTerminalOnExit": false, "commandId": "custom-docs", "icon": "fileText", "isDefault": false, "name": "Docs", "playCompletionSound": false, "showOnProjectRow": false, "url": "http://localhost:3000/docs" }
    ])
}

pub(super) fn extend_sidebar_state(message: &mut Value) {
    let state = state();
    let configured = matches!(
        state.as_str(),
        "actions-configured" | "actions-editor-links"
    );
    message["hud"]["commands"] = if state == "actions-empty" {
        json!([])
    } else if configured {
        configured_commands()
    } else {
        default_commands()
    };
    message["hud"]["globalCommands"] = if configured {
        json!([
            { "actionType": "browser", "closeTerminalOnExit": false, "commandId": "global-status", "icon": "world", "isDefault": false, "name": "Status page", "playCompletionSound": false, "showOnProjectRow": false, "url": "https://status.example.com" }
        ])
    } else {
        json!([])
    };
    message["hud"]["projectSettingsProjects"] = super::super::settings_projects::projects(&state);
}

pub(super) fn open_message(state: &str) -> Option<Value> {
    if state == "actions" || state.starts_with("actions-") {
        return Some(json!({ "initialTab": "actions" }));
    }
    None
}
