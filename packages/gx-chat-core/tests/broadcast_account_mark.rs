//! CDXC:ScreenshotMode 2026-12-23 (apps/desktop/src/app/screenshot_mode.rs): Broadcast mode keeps
//! an account's short mark on the agent logo and hides everything else that names the account.

use ghostex_gx_chat_core::menus::options::{compute_native_chat_options, NativeChatOptions};
use ghostex_gx_chat_core::state::ChatState;
use ghostex_gx_chat_core::ChatContext;
use serde_json::{json, Value};

/// The chat's options while the session is bound to an account with this mark and slot, signed out
/// so the model pill also has its tooltip line.
fn options(broadcast: bool, indicator: Value, selector: &str) -> NativeChatOptions {
    let mut state = ChatState::default();
    state.core.controller_started = true;
    state.core.screenshot_mode = broadcast;
    state.core.hide_account_emails = broadcast;
    state.session.agent = Some("claude".into());
    state.menus.accounts = Some(json!({
        "accounts": [
            {"id": "a", "provider": "claude", "selector": "1", "name": "Other", "registered": true, "status": "ready"},
            {"id": "b", "provider": "claude", "selector": selector, "indicator": indicator, "name": "Jane Private",
             "email": "jane@private.example", "registered": true, "status": "loginRequired"},
        ],
        "session": {"provider": "claude", "accountId": "b"},
    }));
    compute_native_chat_options(&state, &ChatContext::default())
}

fn mark(broadcast: bool, indicator: Value, selector: &str) -> Option<String> {
    options(broadcast, indicator, selector)
        .option_labels
        .account_indicator
}

#[test]
fn the_mark_is_the_same_with_broadcast_mode_on() {
    for (indicator, selector, shown) in [
        (json!("JP"), "2", Some("JP")),
        (json!(""), "2", Some("2")),
        (Value::Null, "12", Some("12")),
        (json!(""), "H3", Some("H3")),
        (json!("-"), "2", None),
        (json!(""), "", None),
    ] {
        for broadcast in [false, true] {
            assert_eq!(
                mark(broadcast, indicator.clone(), selector).as_deref(),
                shown,
                "{indicator} in slot {selector:?}, broadcast {broadcast}"
            );
        }
    }
}

#[test]
fn a_name_or_email_never_passes_as_a_mark() {
    for long in ["Jane", "jane@private.example", "J P", "j@"] {
        assert_eq!(mark(true, json!(long), "2").as_deref(), Some("2"), "{long}");
        assert_eq!(mark(true, json!(""), long), None, "{long}");
    }
}

#[test]
fn the_tooltip_names_no_account_beyond_its_mark() {
    for (indicator, start) in [
        (json!("JP"), "JP is signed out"),
        (json!("-"), "Account 2 is"),
    ] {
        let note = options(true, indicator, "2")
            .option_labels
            .account_sign_in_note
            .unwrap();
        assert!(note.starts_with(start), "{note}");
        assert!(!note.to_lowercase().contains("jane"), "{note}");
    }
}
