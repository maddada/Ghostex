//! `POST /api/remoteScreenSwitch`: turns Remote screen (`remoteScreenEnabled`) on or off on the
//! computer this gxserver runs on, for you on another of your computers.
//!
//! - `{action: "status"}`: `/api/remoteScreenStatus`'s answer plus `computer` (this computer's name).
//! - `{action: "set", on}`: saves the switch through the app's own settings save (or gxserver's, on
//!   a computer without the app), waits until the settings file holds it, then answers the status.
//! - `{action: "quality", quality}`: saves `remoteScreenQuality` (`sharp`, `balanced` or `smooth`)
//!   the same way, for the viewer's top bar on another of your computers (CDXC:RemoteScreen
//!   2026-12-18 in gate.rs); a running stream takes it at once.
//!
//! CDXC:RemoteScreen 2026-12-14 DECISION:
//! User: "i literally can't enable remote control on a remote machine if i'm not physically accessing it … add a way to enable remote connect on my arch remote headless machine from my main machine that's paired to my arch machine". They picked a Turn on button on the computer's card in Remote, with `ghostex screen enable|disable --computer <name>` from their own terminal (Q1513, option A "Button on the computer's card"). Who may: the same callers as a built-in extension switch (`machine_extensions::may_switch_with`): this computer's owner app, the desktop connected here through Settings > Devices (the token file, naming no session), the `ghostex` CLI in your own terminal or over SSH, and a connected computer's relay only when it vouches the call came from you there and the owner's app connected that computer here. Refused, with a security-log entry: agent sessions, Ghostex terminal panes, paired phones and server links. The switch stays user-only for `ghostex settings set` and `updateSettingsPatch`. Turning it on writes `remoteScreen.enable`, which notifies (audit/notify.rs). Phones still ask before they open the screen; this only flips the switch.
//! SEE-ALSO: server/src/machine_extensions.rs (the shared rule and save), server/src/connected_computers/relay.rs (`relayed_user_header`), apps/desktop/src/app/remote_screen_state.rs (the Turn on button), server/src/ghostex_cli/screen.rs (`enable`/`disable`).

use serde_json::{Map, Value};

use super::gate;
use crate::domain::DomainStateError;
use crate::security::Principal;
use crate::server::AppState;

pub(crate) const REMOTE_SCREEN_SWITCH_ENDPOINT: &str = "/api/remoteScreenSwitch";

/// The refusal for any caller that isn't you.
const REFUSAL: &str = "Only you can turn Remote screen on or off: in Settings > Devices on that computer, with Turn on on its card in Remote on another of your computers, or with `ghostex screen enable` from a terminal outside Ghostex (or over SSH). Agent sessions, Ghostex terminal panes and phones can't.";

fn status(state: &AppState) -> Value {
    let mut status = super::endpoint::status_json(state, gate::remote_screen_enabled(&state.paths));
    if let Some(object) = status.as_object_mut() {
        object.insert(
            "computer".into(),
            Value::from(crate::connected_computers::this_computer_name()),
        );
    }
    status
}

fn audit(caller: &Principal, on: bool, outcome: crate::audit::Outcome) {
    let from = match caller {
        Principal::Peer { name, .. } => format!(" from {name}"),
        _ => String::new(),
    };
    crate::audit::record(
        crate::audit::Action::new(
            if on {
                "remoteScreen.enable"
            } else {
                "remoteScreen.disable"
            },
            format!(
                "Turn {} Remote screen on {}{from}",
                if on { "on" } else { "off" },
                crate::connected_computers::this_computer_name()
            ),
        )
        .target("Remote screen"),
        crate::audit::Actor::current(),
        outcome,
        None,
    );
}

async fn set(
    state: &AppState,
    caller: &Principal,
    params: &Map<String, Value>,
) -> Result<Value, DomainStateError> {
    let on = params
        .get("on")
        .and_then(Value::as_bool)
        .ok_or_else(|| DomainStateError::bad_request("Say whether to turn it on or off."))?;
    if !crate::machine_extensions::may_switch_with(caller, params) {
        audit(
            caller,
            on,
            crate::audit::Outcome::Refused(REFUSAL.to_string()),
        );
        return Err(DomainStateError {
            code: "forbidden",
            message: REFUSAL.to_string(),
        });
    }
    let mut patch = Map::new();
    patch.insert(gate::REMOTE_SCREEN_SETTING.to_string(), Value::Bool(on));
    if let Err(error) = crate::machine_extensions::save_user_switch(state, &patch).await {
        audit(
            caller,
            on,
            crate::audit::Outcome::Failed(error.message.clone()),
        );
        return Err(error);
    }
    // The settings watch tells every client too; this makes the answer and the frame agree now.
    super::watch::note_settings_changed(state);
    audit(caller, on, crate::audit::Outcome::Done);
    Ok(status(state))
}

async fn set_quality(
    state: &AppState,
    caller: &Principal,
    params: &Map<String, Value>,
) -> Result<Value, DomainStateError> {
    let quality = params
        .get("quality")
        .and_then(Value::as_str)
        .and_then(gate::Quality::parse)
        .ok_or_else(|| DomainStateError::bad_request("Say sharp, balanced or smooth."))?;
    if !crate::machine_extensions::may_switch_with(caller, params) {
        return Err(DomainStateError {
            code: "forbidden",
            message: "Only you can change how this screen looks to viewers: in Settings > Devices on that computer, or from the top bar of its screen on another of your computers.".to_string(),
        });
    }
    let mut patch = Map::new();
    patch.insert(
        gate::REMOTE_SCREEN_QUALITY_SETTING.to_string(),
        Value::from(quality.as_str()),
    );
    crate::machine_extensions::save_user_switch(state, &patch).await?;
    super::watch::note_settings_changed(state);
    Ok(status(state))
}

pub(crate) async fn dispatch(
    state: &AppState,
    caller: &Principal,
    params: &Map<String, Value>,
) -> Result<Value, DomainStateError> {
    match params
        .get("action")
        .and_then(Value::as_str)
        .unwrap_or("status")
    {
        "status" => {
            let _ = tokio::task::spawn_blocking(super::permissions::current).await;
            Ok(status(state))
        }
        "set" => set(state, caller, params).await,
        "quality" => set_quality(state, caller, params).await,
        _ => Err(DomainStateError::bad_request(
            "Unknown Remote screen action.",
        )),
    }
}
