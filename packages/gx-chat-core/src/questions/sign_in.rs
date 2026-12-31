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
//! and connected computers' agents. Q215 ("Build it"): the desktop's card has the same box under the link. The code
//! goes only to `agentSignInCode`, for the sign-in whose page the card shows (`signInId`); it is
//! never kept in a draft, in storage or in the document.
//!
//! CDXC:AgentProviders 2026-12-12 DECISION:
//! Q1436 ("That, plus a code sign-in for Codex"), after Sign in on the user's MacBook for a chat on their Arch PC dead-ended on "Sign in in the browser on m7-arch" with no link and no box: the owner's other desktop (`remote`) gets the link and the code box like the phone, which supersedes Q216's rule that hid them there. Sign in pressed on another device says so (`fromAnotherDevice`), and Codex then runs its code sign-in, whose one-time code the card's words carry with the page's link on every device, plus "Sign in another way" for a workspace that turned code sign-in off (Q1438: the box takes the last page's address).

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
    // What the person does on the page (server/src/agent_sign_in.rs `Kind`): "deviceCode" (Codex's
    // one-time code, shown in the card's words), "address" (paste the last page's address),
    // "code" or "browser". A gxserver before 2026-12-12 sends none.
    let kind = text("kind");
    let device_code = kind.as_deref() == Some("deviceCode");
    let address = kind.as_deref() == Some("address");
    // Whether a device other than the computer can finish this agent's sign-in; an older gxserver
    // says it only through `takesCode`.
    let anywhere = sign_in
        .get("anywhere")
        .and_then(Value::as_bool)
        .unwrap_or(takes_code);
    let elsewhere = touch || remote;
    let goes_out = if held {
        "your message goes out"
    } else {
        "the chat continues"
    };
    // The box: on every device of the owner's that gxserver sends the page to (Q216, and Q1436 for
    // the owner's other desktop), once the page is out; its code goes to that sign-in only
    // (`signInId`).
    let code_box = waiting && takes_code && url.is_some() && sign_in_id.is_some();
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
        let detail = if address {
            format!("Sign in on the {agent} sign-in page. Its last page won't load: copy that page's address from the address bar and paste it here, and {goes_out}.")
        } else if touch {
            format!("Open the {agent} sign-in page on this phone and sign in. Paste the code its last page shows, and {goes_out}.")
        } else if always_code {
            let browser = if remote {
                "your browser"
            } else {
                "the browser on this computer"
            };
            format!("Sign in to {agent} in {browser}, then copy the code its last page shows. Paste it here, and {goes_out} as soon as you're done.")
        } else {
            let browser = if remote {
                "your browser"
            } else {
                "the browser on this computer"
            };
            format!("Finish signing in to {agent} in {browser}. If its last page shows a code, paste it here, and {goes_out}.")
        };
        // The computer's own login keeps whichever account is picked, as gxserver's own words say
        // (server/src/session_chat_agent_sign_in.rs `word_card`).
        let detail = match computer.as_deref() {
            Some(computer) => {
                format!("{detail} The account you pick is the one {agent} uses on {computer}.")
            }
            None => detail,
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
                "placeholder": if address { "Paste the address" } else { "Paste the code" },
                "button": if touch { "Finish" } else { "Finish sign-in" },
                // `agy acp --login` opens no browser, so the computer's own app opens the page
                // when its Sign in started this sign-in; Claude Code opens its browser itself.
                "autoOpen": always_code && !touch,
            }),
        );
    }
    // CDXC:AgentProviders 2026-12-12 DECISION: Q1437 ("Open it by itself"): on a computer, the page a sign-in pressed there brings opens in its browser by itself, the owner's other desktop included; the renderer opens it once, only after this view's own Sign in. A page that finishes on the computer's localhost opens only on that computer.
    let finishable_here = !remote
        || device_code
        || address
        || matches!(kind.as_deref(), Some("code"))
        || (kind.is_none() && takes_code);
    // Claude Code, Codex and Cursor open their own browser for a sign-in started on the computer.
    let opens_its_own = !remote && !always_code && !device_code && !address;
    if waiting && !touch && url.is_some() && finishable_here && !opens_its_own {
        object.insert("signInAutoOpen".to_string(), Value::Bool(true));
    }
    // A Codex code sign-in: its page goes to every device, whose card's words carry the code.
    if waiting && device_code {
        if let Some(url) = url.as_deref() {
            object.insert("signInLink".to_string(), Value::from(url));
        }
    }
    // Sign in pressed here runs the sign-in for this device's browser (server/src/agent_sign_in.rs
    // `login_for`): Codex's code sign-in, no browser opened on the computer.
    if elsewhere && anywhere {
        mark_from_another_device(object);
    }
    if touch {
        if let Some(computer) = computer.as_deref() {
            if waiting && !code_box && !device_code {
                object.insert(
                    "title".to_string(),
                    Value::from(format!("Finish signing in on {computer}")),
                );
            }
            // An agent whose page the phone can finish itself keeps plain Sign in.
            if !anywhere {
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

/// Sign in on the card of an agent Ghostex can't sign in itself
/// (server/src/session_chat_agent_sign_in.rs `ACTION_OPEN_TERMINAL`).
const ACTION_OPEN_TERMINAL: &str = "agentSignInOpenTerminal";

/// The command `answer` asks to run in a terminal when it is that Sign in: the host opens the
/// terminal in front of the person, as it does for Run in terminal on a code block, instead of
/// gxserver making one they would have to find.
pub fn terminal_command(state: &ChatState, answer: &Value) -> Option<String> {
    if answer["kind"] != "restartAgent" || answer["actionId"] != ACTION_OPEN_TERMINAL {
        return None;
    }
    state.session.terminal_notice.as_ref()?["signIn"]["command"]
        .as_str()
        .map(str::trim)
        .filter(|command| !command.is_empty())
        .map(str::to_string)
}

/// Says on Sign in's (and Try again's) answer that it was pressed on another device than the
/// computer, so gxserver runs a sign-in this device's browser can finish.
fn mark_from_another_device(object: &mut Map<String, Value>) {
    let Some(actions) = object.get_mut("actions").and_then(Value::as_array_mut) else {
        return;
    };
    for action in actions {
        if action["id"] == ACTION_SIGN_IN {
            if let Some(answer) = action.get_mut("answer").and_then(Value::as_object_mut) {
                answer.insert("fromAnotherDevice".to_string(), Value::Bool(true));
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
