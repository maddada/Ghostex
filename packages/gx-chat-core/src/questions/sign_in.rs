//! The sign-in card of a chat whose agent isn't signed in on its computer, worded for the device
//! that shows it: `signIn` from gxserver (server/src/session_chat_agent_sign_in.rs) becomes
//! `signInNote` (the waiting line with its spinner) and `signInLink` (the sign-in page, on the
//! computer only), and the card's words and buttons fit where the person is.
//!
//! CDXC:AgentProviders 2026-11-30 DECISION in server/src/session_chat_agent_sign_in.rs (Q212,
//! "Build it", on the desktop and the phone): the computer's own app says "this computer"; the
//! phone, and an app showing another computer's chat, name the computer, and the phone's button
//! says "Sign in on <computer>". The phone gets no link and no Terminal view: the sign-in page
//! returns to the computer that opened it, so it must be finished there. gxserver's own words
//! already name the computer, for clients older than this core.

use serde_json::{Map, Value};

/// The id of Sign in (and Try again) on the card.
const ACTION_SIGN_IN: &str = "agentSignIn";

/// Words the card's waiting line shows beside its spinner.
const WAITING_NOTE: &str = "Waiting for the browser…";
const WAITING_NOTE_TOUCH: &str = "Waiting…";

/// Words and extras for the sign-in card. `touch` is the phone; `remote` says the chat runs on
/// another computer than this app's own.
pub fn decorate(object: &mut Map<String, Value>, touch: bool, remote: bool) {
    let Some(sign_in) = object.get("signIn").and_then(Value::as_object).cloned() else {
        return;
    };
    let text = |key: &str| {
        sign_in
            .get(key)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|text| !text.is_empty())
            .map(str::to_string)
    };
    let state = text("state").unwrap_or_default();
    let computer = text("computerName");
    let waiting = state == "waiting";
    if waiting {
        let note = if touch {
            WAITING_NOTE_TOUCH
        } else {
            WAITING_NOTE
        };
        object.insert("signInNote".to_string(), Value::from(note));
    }
    if touch {
        if let Some(computer) = computer.as_deref() {
            if waiting {
                object.insert(
                    "title".to_string(),
                    Value::from(format!("Finish signing in on {computer}")),
                );
            }
            relabel_sign_in(object, &format!("Sign in on {computer}"));
        }
        // Terminal view would open the agent's terminal on the phone, where the sign-in page
        // can't come back to.
        if let Some(actions) = object.get_mut("actions").and_then(Value::as_array_mut) {
            actions.retain(|action| action["kind"] != "switchToTerminal");
        }
        return;
    }
    // The sign-in page returns to the computer that opened it: only that computer's own app shows
    // its link.
    if waiting && !remote {
        if let Some(url) = text("url") {
            object.insert("signInLink".to_string(), Value::from(url));
        }
    }
    if !remote {
        if let Some(computer) = computer.as_deref() {
            let named = format!(" on {computer}");
            for key in ["title", "detail"] {
                if let Some(words) = object.get(key).and_then(Value::as_str) {
                    let words = words.replace(&named, " on this computer");
                    object.insert(key.to_string(), Value::from(words));
                }
            }
        }
    }
}

/// Puts `label` on Sign in (not on Try again, whose words already say what it does).
fn relabel_sign_in(object: &mut Map<String, Value>, label: &str) {
    let Some(actions) = object.get_mut("actions").and_then(Value::as_array_mut) else {
        return;
    };
    for action in actions {
        if action["id"] == ACTION_SIGN_IN && action["label"] == "Sign in" {
            action["label"] = Value::from(label);
        }
    }
}
