//! `POST /api/machineExtensions`: the built-in extension switches of the computer this gxserver
//! runs on that gxserver itself obeys (GBots, CLIProxyAPI:
//! `built_in_extensions::COMPUTER_SWITCHES`), as Settings > Extensions shows them with this
//! computer picked on another computer's app.
//!
//! - `{action: "status"}`: `{computer, platform, switches: [{id, title, on, requires?}]}`.
//! - `{action: "set", id, on}`: saves that switch through the app's own settings save (or
//!   gxserver's, on a computer without the app: headless_settings.rs), waits until the settings
//!   file holds it, then answers the status.
//!
//! CDXC:Extensions 2026-11-21 WHY:
//! Main Hub's and CLIProxyAPI's switches are user-only: `ghostex settings set` and `updateSettingsPatch` refuse them for every API caller (settings_agent_writable.rs), so a headless server's Main Hub could never be turned on (GitHub #695). GBots' switch is not: agents may turn it on through those routes, as decided on 10 Nov, and it only matters once Main Hub is on; it is here so the picked computer's GBots card works. This route changes only these three, and only for the owner's own apps on this computer's token: the owner session (`gxo_`) or the token file, which is what a desktop connected through Settings > Devices holds here. An agent's session token and a paired phone (it has no Extensions page) reach this handler and are refused here, with a security-log entry. A Collab guest and an extension are stopped earlier by their own allow-lists (collab_shim/registry.rs, the extension registry), with no entry here; this handler would refuse them too. The token file is the same door the user's own terminal uses, so an agent that bypasses its session token to read it is outside what this check can tell apart, as for every other owner-device route. Since 2026-12-03 (the DECISION below) the `ghostex` CLI uses this route too, the token file from a Ghostex pane is refused, and another computer reaches it through its relay.
//! SEE-ALSO: packages/settings-catalog/src/built_in_extensions.rs (CDXC:Extensions 2026-11-21), apps/desktop/src/app/remote_conn/settings_rpc.rs, apps/desktop/src/app/window/settings_modal/tabs/extensions/remote_machine.rs.
//!
//! CDXC:Extensions 2026-12-03 DECISION:
//! User: a new headless Linux computer had no way to turn CLIProxyAPI on ("`gx accounts hub add` fails with CLIProxyAPI is turned off on that computer … there is no way to flip the switch from a terminal or over SSH"), so "create a PR that lets the CLI turn the CLIProxyAPI built-in extension on and off … also a `--computer <name>` variant … if agent sessions must be refused, still allow it from the user's own terminal or SSH". `ghostex extensions builtin <id> on|off` (ghostex_cli/extensions_builtin.rs) sends `set` here. Who may: the owner's own app as before, and the `ghostex` CLI in your own terminal or over SSH (the token file, naming no session). Refused, with a security-log entry: an agent's session token, the token file from a Ghostex terminal pane (`Principal::is_users_own_caller`, the same rule as `ghostex accounts hub add`), a paired phone, and another computer unless its relay vouches the call came from the user there. With `--computer` the call goes through that computer's relay (connected_computers/relay.rs), which sets [`RELAYED_FROM_USER_HEADER`] only for one of the user's own callers on it; this computer takes a connected computer's `set` only with that header ([`mark_relayed_from_user`]), and since 2026-12-04 (user decision Q453, "Keep --computer, add the owner check") only when the owner's app connected that computer here (`app_connected`), not for a server link from `ghostex computers add`, whose card only asked to link the two computers' agents. An older relay forwards none of this route, so it can never pass the mark on. The switch stays out of `ghostex settings set` and `updateSettingsPatch` (`user_only` in the settings catalog), which can't tell your terminal from an agent's.

use std::time::{Duration, Instant};

use ghostex_settings_catalog::{built_in_extensions, Platform};
use serde_json::{json, Map, Value};

use crate::domain::DomainStateError;
use crate::security::Principal;
use crate::server::AppState;

pub(crate) const MACHINE_EXTENSIONS_ENDPOINT: &str = "/api/machineExtensions";

/// The header a computer's relay sends with a call to a route [`takes_relayed_user`] names, made by
/// one of the user's own callers there (connected_computers/relay.rs). The receiving computer trusts a connected
/// computer's `set` only with it.
pub(crate) const RELAYED_FROM_USER_HEADER: &str = "x-ghostex-relayed-from-user";

/// The parameter [`mark_relayed_from_user`] sets from that header; one a caller sends itself is
/// always dropped.
const RELAYED_FROM_USER: &str = "relayedFromUser";

/// What the app's settings save records as the writer.
const SETTINGS_SOURCE: &str = "settings:machineExtensions";
const SAVE_TIMEOUT_MS: u64 = 15_000;
const CONFIRM_TIMEOUT: Duration = Duration::from_secs(3);
const CONFIRM_POLL: Duration = Duration::from_millis(100);

/// Whether `caller` may flip a switch here: the owner's own apps on this computer's token.
pub(crate) fn may_set(caller: &Principal) -> bool {
    matches!(caller, Principal::Owner { .. } | Principal::LocalAgent)
}

/// Whether `caller` is the user on this computer: [`may_set`], but not the token file from a
/// Ghostex terminal pane (the `ghostex` CLI there names its session). The relay asks this before it
/// vouches for a call to another computer.
pub(crate) fn may_switch(caller: &Principal) -> bool {
    may_set(caller) && caller.is_users_own_caller()
}

/// Whether `set` from `caller` with `params` (after [`mark_relayed_from_user`]) is the user's. A
/// connected computer's call counts only when the owner's app connected it here
/// (`app_connected`), not only vouched for by its relay: a server link (`ghostex computers add`)
/// was approved only to link the two computers' agents.
pub(crate) fn may_switch_with(caller: &Principal, params: &Map<String, Value>) -> bool {
    match caller {
        Principal::Peer { server_id, .. } => {
            params.get(RELAYED_FROM_USER) == Some(&Value::Bool(true))
                && crate::connected_computers::app_connected(server_id)
        }
        _ => may_switch(caller),
    }
}

/// The routes a computer's relay vouches for when one of the user's own callers there sent the
/// call: these switches, setting up a CLIProxyAPI hub (accounts/hub/setup/), and Remote screen's
/// switch (remote_screen/switch.rs).
pub(crate) fn takes_relayed_user(path: &str) -> bool {
    path == MACHINE_EXTENSIONS_ENDPOINT
        || path == crate::accounts::hub::setup::ENDPOINT
        || path == crate::remote_screen::REMOTE_SCREEN_SWITCH_ENDPOINT
}

/// Drops any `relayedFromUser` a caller put in the body of a route [`takes_relayed_user`] names,
/// then sets it for a connected computer's call that carries [`RELAYED_FROM_USER_HEADER`]
/// (route_http/dispatch.rs).
pub(crate) fn mark_relayed_from_user(
    caller: &Principal,
    path: &str,
    headers: &axum::http::HeaderMap,
    body: &mut Value,
) {
    if !takes_relayed_user(path) {
        return;
    }
    let Some(params) = body.get_mut("params").and_then(Value::as_object_mut) else {
        return;
    };
    params.remove(RELAYED_FROM_USER);
    let relayed = matches!(caller, Principal::Peer { .. })
        && headers
            .get(RELAYED_FROM_USER_HEADER)
            .is_some_and(|value| value.as_bytes() == b"1");
    if relayed {
        params.insert(RELAYED_FROM_USER.into(), Value::Bool(true));
    }
}

/// The name `ghostex extensions builtin` takes for switch `id` (`cliproxyapi`, `gbots`).
pub(crate) fn cli_name(id: &str) -> String {
    id.to_ascii_lowercase()
}

/// " From a terminal: …": the command that turns switch `id` on for `computer`, from a terminal
/// there or (with `--computer`) from a computer connected to it.
pub(crate) fn terminal_hint(id: &str, computer: &str) -> String {
    let computer = if computer.contains(char::is_whitespace) {
        format!("\"{computer}\"")
    } else {
        computer.to_string()
    };
    format!(
        " From a terminal there: `ghostex extensions builtin {name} on` (from another computer, add `--computer {computer}`).",
        name = cli_name(id)
    )
}

/// The refusal for any other caller.
const REFUSAL: &str = "Only you can turn these on or off: in Settings > Extensions with this computer picked, or with `ghostex extensions builtin <id> on|off` from a terminal outside Ghostex (or over SSH). Agent sessions and Ghostex terminal panes can't.";

fn settings(state: &AppState) -> Option<Value> {
    crate::shared_settings_file::read_shared_settings(&state.paths)
}

/// The switches this computer has, each with whether it is on as the settings file says.
pub(crate) fn status_from(settings: Option<&Value>, computer: &str, platform: Platform) -> Value {
    let read = |key: &str| {
        settings
            .and_then(|settings| settings.get(key))
            .and_then(Value::as_bool)
    };
    let switches: Vec<Value> = built_in_extensions::COMPUTER_SWITCHES
        .iter()
        .filter(|id| built_in_extensions::available_on(id, platform))
        .map(|id| {
            json!({
                "id": id,
                "title": built_in_extensions::title(id),
                "on": built_in_extensions::enabled_with(id, read),
            })
        })
        .collect();
    json!({
        "computer": computer,
        "platform": ghostex_settings_catalog::help::platform_id(platform),
        "switches": switches,
    })
}

fn status(state: &AppState) -> Value {
    status_from(
        settings(state).as_ref(),
        &crate::connected_computers::this_computer_name(),
        Platform::current(),
    )
}

/// The settings patch that turns switch `id` on or off, or why it can't be changed here.
pub(crate) fn switch_patch(id: &str, on: bool) -> Result<Map<String, Value>, DomainStateError> {
    if id == "chief" {
        return Err(DomainStateError::bad_request(
            "Ghostex AI is always on and cannot be turned off.",
        ));
    }
    let id = built_in_extensions::COMPUTER_SWITCHES
        .iter()
        .copied()
        .find(|known| *known == id)
        .ok_or_else(|| DomainStateError::bad_request("Unknown built-in extension."))?;
    if !built_in_extensions::available_on(id, Platform::current()) {
        return Err(DomainStateError::bad_request(format!(
            "{} isn't available on this computer.",
            built_in_extensions::title(id)
        )));
    }
    let (key, enables) = built_in_extensions::switch_key(id)
        .ok_or_else(|| DomainStateError::bad_request("Unknown built-in extension."))?;
    let mut patch = Map::new();
    patch.insert(key.to_string(), Value::Bool(on == enables));
    Ok(patch)
}

/// The security log's id for turning GBots on through this route (keeps its historic name for
/// audit/notify.rs `OPENING_ACTIONS`).
pub(crate) const AGENT_POWERS_ON_ACTION: &str = "machineExtensions.mainHubOrGBotsOn";

fn audit(id: &str, on: bool, outcome: crate::audit::Outcome) {
    let title = built_in_extensions::title(id);
    let kind = if on && id == built_in_extensions::GBOTS {
        AGENT_POWERS_ON_ACTION
    } else {
        "settings.machineExtension"
    };
    crate::audit::record(
        crate::audit::Action::new(
            kind,
            format!(
                "Turn {} {title} on {}",
                if on { "on" } else { "off" },
                crate::connected_computers::this_computer_name()
            ),
        )
        .target(title),
        crate::audit::Actor::current(),
        outcome,
        None,
    );
}

/// Why gxserver left the save to an app that isn't running, in words for whoever picked this
/// computer: its settings file was changed outside Ghostex since gxserver saved it (a headless
/// computer someone edited by hand), or it is the desktop app's file.
fn not_saved_here(state: &AppState, patch: &Map<String, Value>) -> (&'static str, String) {
    let computer = crate::connected_computers::this_computer_name();
    let file = crate::headless_settings::settings_file_path(&state.paths);
    let by_hand = patch
        .iter()
        .map(|(key, value)| format!("\"{key}\": {value}"))
        .collect::<Vec<_>>()
        .join(", ");
    match crate::headless_settings::left_to_the_app(&state.paths) {
        crate::headless_settings::LeftToTheApp::ChangedSince => (
            "conflict",
            format!(
                "{computer}'s settings file was changed outside Ghostex, so Ghostex there no longer saves it. On {computer}, set {by_hand} in {} by hand, or open the Ghostex app there if it has one.",
                file.display()
            ),
        ),
        crate::headless_settings::LeftToTheApp::AppsFile => (
            "dependencyUnavailable",
            format!(
                "Ghostex on {computer} saves its settings through its desktop app, which isn't running. Open Ghostex on {computer}, or if it has no app, set {by_hand} in {} by hand.",
                file.display()
            ),
        ),
    }
}

/// Saves a user-only switch's `patch` through the app's own settings save (or gxserver's, on a
/// computer without the app) and waits until the settings file holds it, so the answer is the new
/// state. Shared with Remote screen's switch (remote_screen/switch.rs).
pub(crate) async fn save_user_switch(
    state: &AppState,
    patch: &Map<String, Value>,
) -> Result<(), DomainStateError> {
    let mut payload = Map::new();
    payload.insert("patch".into(), Value::Object(patch.clone()));
    payload.insert("source".into(), json!(SETTINGS_SOURCE));
    if let Err(failure) = crate::server::save_settings_patch(state, payload, SAVE_TIMEOUT_MS).await
    {
        let (code, message) = if failure.code == "dependencyUnavailable" {
            not_saved_here(state, patch)
        } else {
            ("internalError", failure.message)
        };
        return Err(DomainStateError { code, message });
    }
    // The app saves on its own thread: wait until the file says so, so the answer is the new state.
    let started = Instant::now();
    let confirmed = loop {
        let saved = settings(state);
        let done = patch.iter().all(|(key, value)| {
            saved
                .as_ref()
                .and_then(|settings| settings.get(key))
                .is_some_and(|saved| saved == value)
        });
        if done || started.elapsed() >= CONFIRM_TIMEOUT {
            break done;
        }
        tokio::time::sleep(CONFIRM_POLL).await;
    };
    if !confirmed {
        return Err(DomainStateError {
            code: "internalError",
            message: format!(
                "Ghostex on {} took the change but its settings don't show it yet. Check again in a moment.",
                crate::connected_computers::this_computer_name()
            ),
        });
    }
    Ok(())
}

async fn set(
    state: &AppState,
    caller: &Principal,
    params: &Map<String, Value>,
) -> Result<Value, DomainStateError> {
    let id = params
        .get("id")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or_default()
        .to_string();
    let on = params
        .get("on")
        .and_then(Value::as_bool)
        .ok_or_else(|| DomainStateError::bad_request("Say whether to turn it on or off."))?;
    if !may_switch_with(caller, params) {
        audit(&id, on, crate::audit::Outcome::Refused(REFUSAL.to_string()));
        return Err(DomainStateError {
            code: "forbidden",
            message: REFUSAL.to_string(),
        });
    }
    apply(state, &id, on).await?;
    Ok(status(state))
}

/// Saves switch `id` as `on` and waits until the settings file says so, with a security-log
/// entry. The caller has already checked who asked.
pub(crate) async fn apply(state: &AppState, id: &str, on: bool) -> Result<(), DomainStateError> {
    let id = id.to_string();
    let patch = switch_patch(&id, on)?;
    if let Err(error) = save_user_switch(state, &patch).await {
        audit(
            &id,
            on,
            crate::audit::Outcome::Failed(error.message.clone()),
        );
        return Err(error);
    }
    audit(&id, on, crate::audit::Outcome::Done);
    Ok(())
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
        "status" => Ok(status(state)),
        "set" => set(state, caller, params).await,
        _ => Err(DomainStateError::bad_request(
            "Unknown built-in extensions action.",
        )),
    }
}
