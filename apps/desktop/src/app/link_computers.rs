//! Adding one computer to another's computers from this app, with this app's owner power on
//! both: what the phone's Link computers does (apps/mobile/app/src/machines/linkComputers.ts), for
//! Settings › Devices' Link these computers and for Connect both ways with a computer this app
//! reaches over SSH. The computer that is added gives its code, the other connects to it through
//! the owner-only route (`/api/ownerConnectBackToComputer`, CDXC:RemotePairing 2026-12-17 in
//! server/src/remote_access/connect_back.rs), this app approves that request on the first with
//! its usual Approve, and waits until the second has added it.
//! SEE-ALSO: apps/desktop/src/app/connect_computer_lifecycle.rs (Connect both ways),
//! apps/desktop/src/app/native_sidebar/device_checks/link_pair.rs (Link these computers).

use std::time::{Duration, Instant};

use gpui::BackgroundExecutor;
use serde_json::{Value, json};

use crate::app::gx_store::{GxRpcError, gx_rpc_with_timeout};
use crate::app::model::GpuiRemoteGxserverRequestTarget;
use crate::app::owner_security::{self, Transport};
use crate::app::window::settings_modal::tabs::remote::connect_back_code_params;

/// The owner-only ask to connect to another computer (server/src/remote_access/connect_back.rs).
pub(crate) const OWNER_CONNECT_BACK: &str = "/api/ownerConnectBackToComputer";

const ASK_TIMEOUT: Duration = Duration::from_secs(30);
/// The asked computer opens a tunnel to the other and waits up to 30 s for it.
const START_TIMEOUT: Duration = Duration::from_secs(60);
/// One status ask may wait on the other computer's administrator prompt.
const STATUS_TIMEOUT: Duration = Duration::from_secs(200);
const POLL: Duration = Duration::from_secs(1);
/// How long the request may take to show on the computer that is added.
const REQUEST_WAIT: Duration = Duration::from_secs(45);
/// How long the asked computer may take to finish once approved.
const FINISH_WAIT: Duration = Duration::from_secs(200);

/// One computer of a link: its name, and how this app reaches it (`None`: this computer).
#[derive(Clone)]
pub(crate) struct LinkEnd {
    pub(crate) name: String,
    pub(crate) target: Option<GpuiRemoteGxserverRequestTarget>,
}

impl LinkEnd {
    fn transport(&self) -> Transport {
        match &self.target {
            None => Transport::Local,
            Some(target) => Transport::Remote(target.clone()),
        }
    }
}

/// A route the computer's gxserver doesn't have: it runs a Ghostex from before it.
pub(crate) fn is_unknown_route(message: &str) -> bool {
    let lower = message.to_ascii_lowercase();
    // 11.6.1 answers "No gxserver endpoint for POST /api/connectBackToComputer." (`notFound`).
    lower.contains("no gxserver endpoint")
        || lower.contains("notfound")
        || lower.contains("not found")
        || lower.contains("404")
}

/// `host`'s one-time code, as the connect routes take it. When Easy Connect is off on a computer
/// this app manages, turns it on automatically and polls briefly for startup so headless linking
/// needs no trip there (W593, Q1836).
pub(crate) async fn code_of(
    host: &LinkEnd,
    background: &BackgroundExecutor,
) -> Result<Value, String> {
    if host.target.is_none() {
        owner_security::ask_again_after_lapse(&Transport::Local);
    }
    let mut answer = gx_rpc_with_timeout(
        host.target.clone(),
        "/api/remotePairingCode",
        json!({ "openTunnel": true }),
        ASK_TIMEOUT,
    )
    .await
    .map_err(|error| error.message)?;
    if answer
        .get("easyConnect")
        .filter(|entry| !entry.is_null())
        .is_none()
    {
        let enable_result = gx_rpc_with_timeout(
            host.target.clone(),
            "/api/updateTailcatState",
            json!({ "kind": "setEnabled", "enabled": true }),
            ASK_TIMEOUT,
        )
        .await;
        if enable_result.is_ok() {
            let started = Instant::now();
            let startup_wait = Duration::from_secs(8);
            loop {
                let last_rpc_error = match gx_rpc_with_timeout(
                    host.target.clone(),
                    "/api/remotePairingCode",
                    json!({ "openTunnel": true }),
                    ASK_TIMEOUT,
                )
                .await
                {
                    Ok(retried) => {
                        if retried
                            .get("easyConnect")
                            .filter(|entry| !entry.is_null())
                            .is_some()
                        {
                            answer = retried;
                            break;
                        }
                        None
                    }
                    Err(error) => Some(error.message),
                };
                if started.elapsed() >= startup_wait {
                    if let Some(error) = last_rpc_error {
                        return Err(error);
                    }
                    return Err(format!(
                        "Easy Connect was turned on on {} but is still starting. Wait a moment and try again.",
                        host.name
                    ));
                }
                background.timer(Duration::from_millis(500)).await;
            }
        }
    }
    let Some(entry) = answer.get("easyConnect").filter(|entry| !entry.is_null()) else {
        return Err(format!(
            "Easy Connect is off on {}. Turn it on there in Settings › Devices, then try again.",
            host.name
        ));
    };
    entry
        .get("text")
        .and_then(Value::as_str)
        .and_then(connect_back_code_params)
        .ok_or_else(|| {
            format!(
                "{} didn't give a code. Update Ghostex there, then try again.",
                host.name
            )
        })
}

/// The ask stopped here because that computer hasn't let this app manage it yet
/// (`owner_security::owner_refusal`): only its sentence that says where to approve, since the
/// next one speaks of showing pairing codes.
pub(crate) fn approval_first(message: &str) -> Option<String> {
    let (ask, _) = message.split_once(" Then you can show ")?;
    message
        .contains("approve \"")
        .then(|| format!("{ask} Then try again."))
}

/// Why `joiner` didn't take the owner's ask, in words that say what to do.
fn ask_refusal(joiner: &str, error: &GxRpcError) -> String {
    if let Some(approve) = approval_first(&error.message) {
        return approve;
    }
    if error.code.as_deref() == Some("notFound") || is_unknown_route(&error.message) {
        return format!("Update Ghostex on {joiner} first, then try again.");
    }
    // Sent with that computer's token file: it has no owner yet (`door_token` opens no session
    // there), and the token file can't start one (server/src/remote_access/connect_back.rs).
    if error.code.as_deref() == Some("forbidden") {
        return format!(
            "{joiner} has no owner yet, so it can't take this from here. Open Ghostex on {joiner} once, then try again."
        );
    }
    error.message.clone()
}

/// The pairing id in an answer to an ask to connect.
pub(crate) fn pending_id_of(asked: &Value) -> Option<String> {
    asked
        .get("pendingId")
        .and_then(Value::as_str)
        .filter(|id| !id.is_empty())
        .map(str::to_string)
}

/// Asks `joiner` to connect to the computer behind `code` (the owner-only route): what it
/// answers (`pendingId`, `words`). Sent with this app's owner session there; until that computer
/// lets this app manage it, the call stops here with where to approve that
/// (`owner_security::door_token`).
pub(crate) async fn ask_to_connect(joiner: &LinkEnd, code: Value) -> Result<Value, String> {
    let asked = gx_rpc_with_timeout(
        joiner.target.clone(),
        OWNER_CONNECT_BACK,
        code,
        START_TIMEOUT,
    )
    .await
    .map_err(|error| ask_refusal(&joiner.name, &error))?;
    if pending_id_of(&asked).is_none() {
        return Err(format!(
            "{} sent an unreadable answer. Try again.",
            joiner.name
        ));
    }
    Ok(asked)
}

/// Approves on `host` the request pairing `pending_id` (the joiner's ask there), with this app's
/// usual Approve.
pub(crate) async fn approve_on(
    host: &LinkEnd,
    joiner: &str,
    pending_id: &str,
    background: &BackgroundExecutor,
) -> Result<(), String> {
    let started = Instant::now();
    loop {
        let transport = host.transport();
        let pending = pending_id.to_string();
        let found = background
            .spawn(async move {
                owner_security::pending_requests(&transport)
                    .unwrap_or_default()
                    .into_iter()
                    .find(|request| request.target.as_deref() == Some(pending.as_str()))
                    .map(|request| (transport, request))
            })
            .await;
        if let Some((transport, request)) = found {
            return background
                .spawn(
                    async move { owner_security::approve_request(&transport, &request, started) },
                )
                .await;
        }
        if started.elapsed() > REQUEST_WAIT {
            return Err(format!(
                "{joiner}'s request didn't reach {}. Check both are online, then try again.",
                host.name
            ));
        }
        background.timer(POLL).await;
    }
}

/// Waits until `joiner` has added `host` after its approval.
pub(crate) async fn wait_added(
    joiner: &LinkEnd,
    host: &str,
    pending_id: &str,
    background: &BackgroundExecutor,
) -> Result<(), String> {
    let name = &joiner.name;
    let started = Instant::now();
    loop {
        let answer = gx_rpc_with_timeout(
            joiner.target.clone(),
            "/api/computerPairingStatus",
            json!({ "pendingId": pending_id }),
            STATUS_TIMEOUT,
        )
        .await
        .map_err(|error| error.message)?;
        match answer.get("status").and_then(Value::as_str) {
            Some("approved") => {
                if answer.get("machineAdded").and_then(Value::as_bool) != Some(true) {
                    return Err(format!("Open Ghostex on {name}, then try again."));
                }
                // An older host didn't keep the joiner's key: it can only sign in with a password.
                if answer.get("sshKeyInstalled").and_then(Value::as_bool) != Some(true) {
                    return Err(format!(
                        "{name} added {host}, but {host} runs an older Ghostex. Update Ghostex there, or enter its password on {name}."
                    ));
                }
                return Ok(());
            }
            Some("pending") => {}
            Some("denied") => return Err(format!("{host} turned {name} away. Try again.")),
            _ => return Err(format!("{name} didn't finish in time. Try again.")),
        }
        if started.elapsed() > FINISH_WAIT {
            return Err(format!("{name} didn't finish in time. Try again."));
        }
        background.timer(POLL).await;
    }
}
