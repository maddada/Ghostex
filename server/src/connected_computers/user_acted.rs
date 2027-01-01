//! Whether the user acted on the other computer, for a call that came from there.
//!
//! The gxserver a call leaves from says it with each call ([`HEADER`]; over an approved link in the
//! call itself, pairs.rs `Call`), from the caller it checked itself (`Principal::is_users_own_caller`).
//! Nothing in the request's body says it, and no caller of this computer can: only a connected
//! computer's call is read for it ([`told_by`]).

use axum::http::{HeaderMap, HeaderValue};

use crate::security::Principal;

/// `1` when the user acted there, `0` when not. A Ghostex older than 15.1 sends none.
pub(crate) const HEADER: &str = "x-ghostex-user-acted";

pub(crate) fn header_value(user_acted: bool) -> HeaderValue {
    HeaderValue::from_static(if user_acted { "1" } else { "0" })
}

/// `caller` with what its computer said about this call; any other caller as it is.
pub(crate) fn told_by(caller: Principal, headers: &HeaderMap) -> Principal {
    let Principal::Peer {
        server_id, name, ..
    } = caller
    else {
        return caller;
    };
    let said = headers.get(HEADER).map(|value| value.as_bytes() == b"1");
    // A computer connected by the owner, or an approved link, which only the owner makes.
    let trusted = || {
        super::owner_issued(&server_id)
            || crate::auth::bearer_token(headers).is_some_and(super::pairs::is_link_token)
    };
    let user_acted = said.map(|acted| acted && trusted());
    Principal::Peer {
        server_id,
        name,
        user_acted,
    }
}

/// Why `caller` may not raise what a chat here may do without asking, or `None` when it may.
pub(crate) fn raise_refusal(caller: &Principal) -> Option<String> {
    if caller.may_raise_level() {
        return None;
    }
    let here = super::this_computer_name();
    let refusal = refusal(caller, || {
        only_the_user(&format!("let a chat on {here} do more without asking"))
    });
    refusal.or_else(|| Some(crate::acp::channel::RAISE_REFUSED.to_string()))
}

/// Why a connected computer may not start a chat or terminal here with a level or command of its
/// own; `None` when it may, and for every other caller, whose refusals have their own words.
pub(crate) fn start_refusal(caller: &Principal) -> Option<String> {
    refusal(
        caller,
        || agents_start_refusal(&super::this_computer_name()),
    )
}

/// What an agent hears when it asks for that on `computer`, also before the call leaves its own
/// (relay.rs, ghostex_cli/actions/create.rs).
pub(crate) fn agents_start_refusal(computer: &str) -> String {
    let what = format!(
        "start a chat or terminal on {computer} with a permission level or command of its own"
    );
    let only = only_the_user(&what);
    format!("{only} Without them it starts as {computer} is set.")
}

fn refusal(caller: &Principal, by_an_agent: impl FnOnce() -> String) -> Option<String> {
    match caller {
        Principal::Peer {
            name,
            user_acted: None,
            ..
        } => Some(format!("Update Ghostex on {name} to do this from there.")),
        Principal::Peer {
            user_acted: Some(false),
            ..
        } => Some(by_an_agent()),
        _ => None,
    }
}

fn only_the_user(what: &str) -> String {
    format!("Only you can {what}, not an agent. Do it in the Ghostex app, on your phone or in a terminal outside Ghostex.")
}
