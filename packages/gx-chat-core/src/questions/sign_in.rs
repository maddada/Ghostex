//! The sign-in card of a chat whose agent isn't signed in on its computer, worded for the device
//! that shows it: `signIn` from gxserver (server/src/session_chat_agent_sign_in.rs) becomes
//! `signInNote` (the waiting line with its spinner), `signInLink` (the sign-in page) and
//! `signInCode` (the box for the code the page shows), and the card's words and buttons fit where
//! the person is.
//!
//! CDXC:AgentProviders 2026-11-30 DECISION in server/src/session_chat_agent_sign_in.rs (Q212,
//! "Build it", on the desktop and the phone): the computer's own app says "this computer"; the
//! phone, and an app showing another computer's chat, name the computer.
//!
//! CDXC:AgentProviders 2026-12-01 DECISION:
//! Q216 ("On the phone"), which replaces Q212's "the phone gets no link": Antigravity's and Claude
//! Code's sign-in pages end on a code to paste back, on whatever device opened them, so the owner's
//! paired phones get Open sign-in page and their own code box and sign in by themselves. gxserver
//! sends the page's address and its sign-in id only to callers it counts as the user's own
//! (server/src/session_chat_agent_sign_in.rs `drop_link`): it refuses Collab guests, agent sessions
//! and connected computers' agents. The owner's other desktop over an SSH tunnel counts as the
//! user's own there, and only this card hides the link and the box from it (`remote`). Codex keeps
//! the old phone card ("Sign in on <computer>", no link): its page returns to the computer
//! (`localhost`). Q215 ("Build it"): the desktop's card has the same box under the link. The code
//! goes only to `agentSignInCode`, for the sign-in whose page the card shows (`signInId`); it is
//! never kept in a draft, in storage or in the document.

use serde_json::{json, Map, Value};

use crate::action::UserAction;
use crate::effect::Effect;
use crate::state::ChatState;
use crate::wire::{ChatRpcMethod, RpcOutcome};

/// The id of Sign in (and Try again) on the card.
const ACTION_SIGN_IN: &str = "agentSignIn";

/// Words the card's waiting line shows beside its spinner.
const WAITING_NOTE: &str = "Waiting for the browser…";
const WAITING_NOTE_TOUCH: &str = "Waiting…";
const WAITING_FOR_CODE_NOTE: &str = "Waiting for the code…";
const CHECKING_NOTE: &str = "Checking…";

/// What the card's code box shows while its code is on its way, and when it was refused.
pub struct CodeBox<'a> {
    pub sending: bool,
    /// The refusal of the last code sent, with the sign-in it was for (`signInId`).
    pub error: Option<&'a (String, String)>,
}

/// Words and extras for the sign-in card. `touch` is the phone; `remote` says the chat runs on
/// another computer than this app's own.
pub fn decorate(object: &mut Map<String, Value>, touch: bool, remote: bool, code: CodeBox<'_>) {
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
    let agent = text("agent").unwrap_or_default();
    let agent_id = text("agentId");
    // Only a web page: the card's link and auto-open never take another kind of address.
    let url = text("url").filter(|url| url.starts_with("https://"));
    let sign_in_id = text("signInId");
    let waiting = state == "waiting";
    // Only a gxserver that knows the code box says `takesCode`; an older one keeps today's card.
    let takes_code = sign_in.get("takesCode") == Some(&Value::Bool(true)) && agent_id.is_some();
    let held = sign_in.get("held") == Some(&Value::Bool(true));
    let goes_out = if held {
        "your message goes out"
    } else {
        "the chat continues"
    };
    // The box: on the computer's own app, and on the owner's phone, which gxserver sends the page
    // to (Q216), once the page is out; its code goes to that sign-in only (`signInId`). The owner's
    // other desktop (`remote`) gets neither from this card.
    let code_box =
        waiting && takes_code && (touch || !remote) && url.is_some() && sign_in_id.is_some();
    if waiting {
        let note = if code_box {
            WAITING_FOR_CODE_NOTE
        } else if touch {
            WAITING_NOTE_TOUCH
        } else {
            WAITING_NOTE
        };
        object.insert("signInNote".to_string(), Value::from(note));
    }
    if state == "checking" {
        object.insert("signInNote".to_string(), Value::from(CHECKING_NOTE));
    }
    // Antigravity's page always ends on a code; Claude Code's only when its printed link was used
    // (the browser it opens itself finishes alone).
    let always_code = agent_id
        .as_deref()
        .is_some_and(|id| id.starts_with("antigravity"));
    if code_box {
        let detail = if touch {
            format!("Open the sign-in page on this phone and sign in. Paste the code its last page shows, and {goes_out}.")
        } else if always_code {
            format!("Sign in to {agent} in the browser on this computer, then copy the code its last page shows. Paste it here, and {goes_out} as soon as you're done.")
        } else {
            format!("Finish signing in to {agent} in the browser on this computer. If its last page shows a code, paste it here, and {goes_out}.")
        };
        object.insert("detail".to_string(), Value::from(detail));
        object.insert("title".to_string(), Value::from("Finish signing in"));
        if let Some(url) = url.as_deref() {
            object.insert("signInLink".to_string(), Value::from(url));
        }
        let page = url.clone().unwrap_or_default();
        let for_sign_in = sign_in_id.clone().unwrap_or_default();
        let error = code
            .error
            .filter(|(for_id, _)| *for_id == for_sign_in)
            .map(|(_, message)| message.clone());
        object.insert(
            "signInCode".to_string(),
            json!({
                "agentId": agent_id,
                "signInId": for_sign_in,
                "page": page,
                "sending": code.sending,
                "error": error,
                "placeholder": "Paste the code",
                "button": if touch { "Finish" } else { "Finish sign-in" },
                // `agy acp --login` opens no browser, so the computer's own app opens the page
                // when its Sign in started this sign-in; Claude Code opens its browser itself.
                "autoOpen": always_code && !touch,
            }),
        );
    }
    if touch {
        if let Some(computer) = computer.as_deref() {
            if waiting && !code_box {
                object.insert(
                    "title".to_string(),
                    Value::from(format!("Finish signing in on {computer}")),
                );
            }
            // An agent whose page the phone can finish itself keeps plain Sign in.
            if !takes_code {
                relabel_sign_in(object, &format!("Sign in on {computer}"));
            }
        }
        // Terminal view would open the agent's terminal on the phone, where nothing can be typed
        // into the sign-in.
        if let Some(actions) = object.get_mut("actions").and_then(Value::as_array_mut) {
            actions.retain(|action| action["kind"] != "switchToTerminal");
        }
        return;
    }
    // A page that returns to the computer that opened it: only that computer's own app shows its
    // link.
    if waiting && !remote && !code_box {
        if let Some(url) = url {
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

/// `signInCode`: Finish sign-in under the code box. The code goes out in this one call and is
/// kept nowhere else; `signInId` is the sign-in it was for, which gxserver must still be running,
/// so a refusal shows only on that sign-in's card.
pub fn send_code(state: &mut ChatState, action: &UserAction) -> Vec<Effect> {
    let text = |key: &str| {
        action
            .param(key)
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or_default()
            .to_string()
    };
    let (agent_id, code, sign_in_id) = (text("agentId"), text("code"), text("signInId"));
    if agent_id.is_empty()
        || sign_in_id.is_empty()
        || state.questions.sign_in_code_request.is_some()
    {
        return Vec::new();
    }
    if code.is_empty() {
        state.questions.sign_in_code_error = Some((
            sign_in_id,
            "Paste the code from the sign-in page.".to_string(),
        ));
        state.core.request_render();
        return Vec::new();
    }
    let request_id = state.core.allocate_request_id();
    state.questions.sign_in_code_request = Some(request_id);
    state.questions.sign_in_code_error = None;
    state.core.request_render();
    let params = json!({ "agentId": agent_id, "signInId": sign_in_id, "code": code });
    state.questions.sign_in_code_for = sign_in_id;
    vec![Effect::SendRpc {
        request_id,
        method: ChatRpcMethod::AgentSignInCode,
        params: Box::new(params),
    }]
}

/// The answer to [`send_code`]'s call: a refusal shows under the box; on success the card moves
/// on when gxserver's next frame says the code is being checked.
pub fn rpc_settled(
    state: &mut ChatState,
    request_id: u64,
    outcome: &RpcOutcome,
) -> Option<Vec<Effect>> {
    if state.questions.sign_in_code_request != Some(request_id) {
        return None;
    }
    state.questions.sign_in_code_request = None;
    let sign_in_id = std::mem::take(&mut state.questions.sign_in_code_for);
    if let RpcOutcome::Err { message, .. } = outcome {
        state.questions.sign_in_code_error = Some((sign_in_id, message.clone()));
        state.core.claim_refusal();
    }
    state.core.request_render();
    Some(Vec::new())
}
