use axum::http::StatusCode;
use serde_json::{json, Value};

use ghostex_gx_protocol::pairing::PairingStatus;

use crate::{
    domain::read_domain_rpc_params,
    protocol::{rpc_error, rpc_success},
    security::Principal,
    server::{routed_json, AppState, RoutedResponse},
    storage::open_gxserver_database,
    tailcat::{
        hold_tailcat_pairing_window_open, read_tailcat_status_payload_for_paths,
        tailcat_gxserver_api_port,
    },
};

use super::easy_connect_addresses::*;
use super::pair_device::*;
use super::paired_devices::*;
use super::pairing_code::*;
use super::probe_cache::*;
use super::ssh_enable::*;
use super::ssh_status::*;

/*
CDXC:RemotePairing 2026-09-03:
Every handler does its OS probing on the blocking pool: the SSH probe, the
(cached, see `probe_cache.rs`) `tailscale status` and `scutil` calls, and the
privileged enable all block, and the enable can sit in an admin prompt for as
long as the user takes.
*/
#[crate::one_copy]
pub(crate) async fn handle_remote_access_http(
    state: &AppState,
    caller: &Principal,
    endpoint_path: String,
    request_id: String,
    body: &Value,
) -> RoutedResponse {
    /*
    CDXC:RemotePairing 2026-09-03:
    Every client (mobile pairing, web, desktop, the `ghostex` CLI) posts the
    JSON-RPC envelope `{ requestId, protocolVersion, params }`, so handler
    input is always the `params` object, never the top-level body.
    */
    let params = match read_domain_rpc_params(body) {
        Ok(params) => Value::Object(params),
        Err(error) => {
            return RemoteAccessHttpError::bad_request(error.message)
                .into_response(endpoint_path, request_id);
        }
    };
    let paths = state.paths.clone();
    let tailcat_runtime = state.tailcat_runtime.clone();
    let pairing_runtime = state.remote_pairing_runtime.clone();
    let device_tokens = state.device_api_tokens.clone();
    let logger = state.logger.clone();
    let security = state.security.clone();
    let caller = caller.clone();
    // Read here: the security log is written from the blocking pool, where the request's caller
    // is not visible.
    let actor = crate::audit::Actor::current();

    let outcome = match endpoint_path.as_str() {
        "/api/remoteAccessStatus" => {
            tokio::task::spawn_blocking(move || {
                let served_ports =
                    read_tailcat_status_payload_for_paths(&paths, &tailcat_runtime).ports;
                let identity = cached_remote_access_identity()?;
                Ok(json!({
                    "computerName": identity.computer_name,
                    "username": identity.username,
                    "platform": identity.platform,
                    "ssh": read_ssh_access_status(ssh_port_for_pairing(&served_ports)),
                    "tailscale": cached_tailscale_status(),
                }))
            })
            .await
        }
        "/api/enableSshAccess" => {
            // Linux: `install: true` (the Connect window's Install click) installs a missing
            // OpenSSH server first (CDXC:RemotePairing 2026-11-18 DECISION in ssh_install.rs).
            let install = params.get("install").and_then(Value::as_bool) == Some(true);
            tokio::task::spawn_blocking(move || {
                let served_ports =
                    read_tailcat_status_payload_for_paths(&paths, &tailcat_runtime).ports;
                let port = ssh_port_for_pairing(&served_ports);
                let result = enable_ssh_access(port, install);
                crate::audit::record(
                    crate::audit::Action::new(
                        "pairing.enableSsh",
                        "Asked to turn on SSH access (Remote Login) for phones",
                    ),
                    actor,
                    crate::audit::Outcome::Done,
                    None,
                );
                Ok(json!({
                    "outcome": result.outcome,
                    "message": result.message,
                    "runInTerminal": result.run_in_terminal,
                    "ssh": read_ssh_access_status_now(port),
                }))
            })
            .await
        }
        /*
        CDXC:RemotePairing 2026-11-08 DECISION:
        User (GitHub #495, Q1721): "No API returns a pairing secret; only the desktop Show QR sheet
        makes one." The review found this route handing the one-time secret (and so a pairing) to
        any caller with the main token, every agent included. Now only the desktop app's owner
        session gets a code, and only while its Show QR sheet (or the 11.0.1 notice's QR) is open
        (`openTunnel`, which both send); the code lives five minutes and pairs nothing by itself (the phone waits as
        Pending for a signed approval). Every other caller, and the desktop with the sheet closed,
        gets the Easy Connect details without a code (empty `payload`, a `text` code with no `secret`, which a computer connects with and a phone can't pair with),
        and the live code lapses by itself. The Tailscale half carries no secret and is unchanged.
        */
        "/api/remotePairingCode" => {
            let open_tunnel = params
                .get("openTunnel")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let show_code = if open_tunnel {
                match pairing_code_gate(state, &caller, &params, body, &endpoint_path, &request_id)
                {
                    Ok(show) => show,
                    Err(response) => return response,
                }
            } else {
                false
            };
            // A paired phone connecting two computers answers the request this code makes.
            let phone_links = matches!(caller, Principal::Device { .. })
                && params.get("linking").and_then(Value::as_bool) == Some(true);
            tokio::task::spawn_blocking(move || {
                // The Show QR dialog is open: a new phone must get past the allow-list to pair. It
                // comes in through the door, whose address the QR then carries; the helpers paired
                // devices are on are not touched (CDXC:RemotePairing 2026-11-10 in tailcat/door.rs).
                let door = if show_code {
                    let deadline = std::time::Instant::now() + DOOR_READY_TIMEOUT;
                    hold_tailcat_pairing_window_open(&paths, &tailcat_runtime);
                    let door = tailcat_runtime.wait_for_open_door(
                        deadline.saturating_duration_since(std::time::Instant::now()),
                    );
                    // When Easy Connect woke from unpaired standby, Public started alongside the
                    // door: wait for its address (not Relay's, which may be unreachable) so Copy
                    // as text and `ghostex computer-code` get it on the first ask.
                    tailcat_runtime.wait_for_public_address(
                        deadline.saturating_duration_since(std::time::Instant::now()),
                    );
                    door
                } else {
                    None
                };
                let status = read_tailcat_status_payload_for_paths(&paths, &tailcat_runtime);
                let identity = cached_remote_access_identity()?;
                let ssh_port = ssh_port_for_pairing(&status.ports);
                let mut result = serde_json::Map::new();
                // Without a door (its helper could not start) the QR names a main helper as
                // before, where the new phone's knock lets it in.
                let qr_address = door
                    .map(|door| door.address)
                    .or_else(|| pairing_qr_address(&status));
                if let (Some(qr_address), Some(text_address)) =
                    (qr_address, public_pairing_address(&status))
                {
                    let db = open_gxserver_database(&paths)?;
                    // A closed sheet doesn't drop the live code: the 11.0.1 notice shows the same
                    // code while Settings > Devices polls without `openTunnel`, and the code lapses by
                    // itself within five minutes.
                    let secret = if show_code {
                        let secret = pairing_runtime.ensure_secret(&db)?;
                        log_new_pairing_code(&secret.secret_hash, actor);
                        if phone_links {
                            pairing_runtime
                                .note_phone_linking(&secret.secret_hash, crate::security::now_ms());
                        }
                        Some(secret.secret)
                    } else {
                        None
                    };
                    let code = EasyConnectCode {
                        v: 1,
                        address: text_address,
                        name: identity.computer_name.clone(),
                        user: identity.username.clone(),
                        port: tailcat_gxserver_api_port(),
                        ssh_port,
                        secret,
                        // The phone learns a code expired from `/api/pairDevice`; leaving the
                        // time out of the QR keeps it smaller.
                        expires_at: None,
                    };
                    result.insert(
                        "easyConnect".to_string(),
                        easy_connect_pairing_entry(code, qr_address),
                    );
                }
                if let Some((host, ip)) = cached_tailscale_status().reachable_address() {
                    let code = TailscaleCode {
                        v: 1,
                        name: identity.computer_name,
                        host,
                        ip,
                        port: ssh_port,
                        user: identity.username,
                    };
                    let text = encode_tailscale_code(&code);
                    result.insert(
                        "tailscale".to_string(),
                        json!({ "payload": pairing_link(&text), "text": text, "code": code }),
                    );
                }
                Ok(Value::Object(result))
            })
            .await
        }
        // `pending`: phones waiting for approval, with the words to compare (pairing v2).
        // `phoneApps`: the phone app versions heard since gxserver started (phone_apps.rs).
        "/api/pairedDevices" => {
            tokio::task::spawn_blocking(move || {
                let db = open_gxserver_database(&paths)?;
                let devices = with_server_ids(&paths, list_paired_devices_json(&db)?);
                let phone_apps = super::phone_apps::phone_apps_json(&devices);
                // `stillOpen`: the computers a phone removed here can still use, and why.
                Ok(json!({
                    "devices": devices,
                    "pending": waiting_devices(&pairing_runtime, &security),
                    "phoneApps": phone_apps,
                    "stillOpen": crate::connected_computers::mesh::phones_still_open(),
                }))
            })
            .await
        }
        /*
        CDXC:RemotePairing 2026-11-08 DECISION:
        User (GitHub #495, Q1721): "One-tap revoke." Removing is always allowed (it only closes a
        door), from the desktop or any paired phone: the device's SSH key line, its token, its push
        registration, its tailcat allow-list entry and its approver key go at once. A Pending
        device's id denies its approval request and drops it.
        */
        "/api/removePairedDevice" => {
            let device_id = match read_device_id(&params) {
                Ok(device_id) => device_id,
                Err(error) => return error.into_response(endpoint_path, request_id),
            };
            /*
            CDXC:Security 2026-12-11 FIX:
            GitHub #1571: a phone paired before this computer's app enrolled its owner key, and its app was then uninstalled. The app's key waited for an Approve on that phone, so the app had no owner session, removing the phone answered 403, and the computer stayed locked. The app proves it is this computer's own app with the one-time value it handed gxserver as it started it (`firstKeySecret`, the same proof as its first owner key, review round 2, R2-3 in security/policy.rs), sent only on this call; it never comes from the token file or a session token alone, so agents still can't remove a phone. Once no phone and no owner key are left, that app's key goes in as the first one (`take_first_key`).
            */
            let from_this_app = matches!(caller, Principal::LocalAgent)
                && security
                    .is_first_key_secret(params.get("firstKeySecret").and_then(Value::as_str));
            let removed = tokio::task::spawn_blocking(move || {
                let db = open_gxserver_database(&paths)?;
                let now = crate::security::now_ms();
                if let Some(pending) = pairing_runtime.pending(&device_id, now) {
                    /*
                    CDXC:RemotePairing 2026-11-08 FIX:
                    User (GitHub #495, 11.1.1): "a denied phone hears 'denied', not 'expired' (in
                    the notice and in Settings' Deny)". Deny used to drop the pending entry, so the
                    phone's next signed ask found nothing and heard "expired". Now only its approval
                    request is denied: the lists stop showing it (they show pending requests only),
                    and the phone's next ask finds the denial, hears "denied", and the entry goes
                    then (or when it lapses).
                    */
                    crate::audit::record(
                        crate::audit::Action::new("pairing.deny", "Denied a phone waiting to pair")
                            .target(pending.name.clone()),
                        actor,
                        crate::audit::Outcome::Done,
                        None,
                    );
                    if let Ok(request) = security.approvals.deny(&pending.approval_id, &caller, now)
                    {
                        record_pair_device_failure_or_denial();
                        security.publish(crate::security::SecurityEvent::ApprovalDenied {
                            request,
                            by: caller.clone(),
                        });
                    }
                    return Ok(json!({
                        "devices": with_server_ids(&paths, list_paired_devices_json(&db)?),
                        "pending": waiting_devices(&pairing_runtime, &security),
                    }));
                }
                /*
                CDXC:Security 2026-11-16 FIX:
                Review M3 of the owner-only door: removing a paired phone needed nothing, so any agent's session token could remove every phone, and on a computer without the app's key nobody would be left to approve anything. Once this computer has an owner device, a paired phone (a row with its own token) is removed only by the door's keepers: the app's owner session or a paired phone. Denying a phone still waiting and removing a computer stay open to anyone here: they only close doors. Recovery when no owner device is left is in ai/security-tokens-and-approvals.md and Help.
                */
                if security.has_owner_device() && !security.keeps_door(&caller) && !from_this_app {
                    let is_phone = super::repository::RemotePairingRepository::new(&db)
                        .find_device(&device_id)?
                        .is_some_and(|device| device.api_token_hash.is_some());
                    if is_phone {
                        return Err(RemoteAccessHttpError {
                            status: StatusCode::FORBIDDEN,
                            code: "forbidden",
                            message: "Remove a phone in the Ghostex app on this computer or on one of your paired phones.".to_string(),
                        });
                    }
                }
                // A server link's pin, read before its row goes (server_links.rs).
                let link_pin = super::server_links::pin_of(&paths, &device_id);
                let Some(device) = remove_paired_device(
                    &paths,
                    &db,
                    &tailcat_runtime,
                    &device_tokens,
                    &device_id,
                )?
                else {
                    return Err(RemoteAccessHttpError::unknown_device(&device_id));
                };
                forget_approver_key(&security, &device, &caller);
                // Out on this computer is out on all of them (CDXC:RemotePairing 2026-12-26 in
                // connected_computers/mesh/phone_removal.rs).
                let phone_key = device
                    .device_key
                    .as_ref()
                    .filter(|_| device.api_token_hash.is_some())
                    .map(|key| key.public_key.as_str());
                let told = phone_key.map_or(Ok(()), |key| {
                    crate::connected_computers::mesh::phone_removed(&paths, key, &device.name)
                });
                let retired_owner_devices =
                    security.retire_trusted_manager_keys_for_device_ids(&device.id);
                // A server link to it ends both ways (CDXC:ServerLinks 2026-12-05 in server_links.rs).
                super::server_links::on_device_removed(&paths, &device.id, link_pin, true);
                if device.api_token_hash.is_none() {
                    crate::connected_computers::pairs::on_paired_computer_removed(
                        &paths,
                        &device.id,
                        &device.name,
                        &retired_owner_devices,
                    );
                }
                // A revoke never needs approval, so it has no SensitiveAction; the log still says it.
                let what = match device.platform.trim().to_lowercase().as_str() {
                    "ios" | "iphone" | "ipad" | "ipados" | "android" | "mobile" | "phone" => {
                        "Removed a paired phone"
                    }
                    _ => "Removed a paired computer",
                };
                crate::audit::record(
                    crate::audit::Action::new("pairing.remove", what)
                        .target(device.name.clone()),
                    actor,
                    crate::audit::Outcome::Done,
                    None,
                );
                told.map_err(|error| RemoteAccessHttpError {
                    status: StatusCode::INTERNAL_SERVER_ERROR,
                    code: "notSaved",
                    message: error.to_string(),
                })?;
                if let Some(key) = phone_key {
                    crate::connected_computers::mesh::wait_for_the_others(key);
                }
                Ok(json!({
                    "devices": with_server_ids(&paths, list_paired_devices_json(&db)?),
                    "pending": waiting_devices(&pairing_runtime, &security),
                    "stillOpen": crate::connected_computers::mesh::phones_still_open(),
                }))
            })
            .await;
            // A bell row's Remove for this device goes with it (notification_feed/security_actions.rs).
            crate::notification_feed::broadcast_notification_feed_changed(state);
            removed
        }
        "/api/pairedDeviceSeen" => {
            let device_id = match read_device_id(&params) {
                Ok(device_id) => device_id,
                Err(error) => return error.into_response(endpoint_path, request_id),
            };
            tokio::task::spawn_blocking(move || {
                let db = open_gxserver_database(&paths)?;
                let device = touch_paired_device_seen(&db, &device_id)?
                    .ok_or_else(|| RemoteAccessHttpError::unknown_device(&device_id))?;
                Ok(json!({ "device": paired_device_json(&device) }))
            })
            .await
        }
        "/api/easyConnectAddresses" => {
            if let Some((details, error)) = failed_dial_report(&params) {
                log_failed_dial(&logger, details, error);
            }
            tokio::task::spawn_blocking(move || {
                let status = read_tailcat_status_payload_for_paths(&paths, &tailcat_runtime);
                let doors =
                    crate::tailcat::known_door_addresses(&paths, status.relay.host.as_deref());
                // `enabled`: the user's Easy Connect switch, so a phone tells Off from a helper that
                // is restarting (CDXC:RemotePairing 2026-11-13 in tailcat/status.rs); older phones
                // read only `addresses`.
                Ok(json!({
                    "addresses": easy_connect_addresses_with_doors(&status, doors),
                    "enabled": status.enabled,
                }))
            })
            .await
        }
        // The desktop app's key for a computer it reaches over Easy Connect (computer_link_keys.rs).
        super::computer_link_keys::EASY_CONNECT_LINK_KEY_ENDPOINT => {
            tokio::task::spawn_blocking(move || {
                Ok(super::computer_link_keys::easy_connect_link_key_answer(
                    &paths, &params,
                )?)
            })
            .await
        }
        // A paired computer registers keys of its own, signed with its pairing device key
        // (CDXC:RemotePairing 2026-11-10 in pair_device.rs). No token: the signature names it.
        COMPUTER_EASY_CONNECT_KEYS_ENDPOINT => {
            let ask: SignedComputerKeysParams = match serde_json::from_value(params.clone()) {
                Ok(ask) => ask,
                Err(error) => {
                    return RemoteAccessHttpError::bad_request(format!("Bad request: {error}"))
                        .into_response(endpoint_path, request_id);
                }
            };
            tokio::task::spawn_blocking(move || {
                let db = open_gxserver_database(&paths)?;
                let answer = register_computer_keys_signed(
                    &paths,
                    &db,
                    &tailcat_runtime,
                    &pairing_runtime,
                    ask,
                )?;
                if answer.get("changed") == Some(&Value::Bool(true)) {
                    crate::audit::record(
                        crate::audit::Action::new(
                            "pairing.linkKey",
                            "A paired computer gave Easy Connect keys of its own for this computer",
                        ),
                        actor,
                        crate::audit::Outcome::Done,
                        None,
                    );
                }
                Ok(answer)
            })
            .await
        }
        // A paired phone or computer names a key of its own for this computer (CDXC:RemotePairing
        // 2026-11-10 in paired_devices.rs). Only for its own row: the device token says which.
        EASY_CONNECT_CLIENT_KEY_ENDPOINT => {
            let Principal::Device { device_id } = caller.clone() else {
                return RemoteAccessHttpError {
                    status: StatusCode::FORBIDDEN,
                    code: "notPairedDevice",
                    message:
                        "Only a paired phone or computer can register its own Easy Connect key."
                            .to_string(),
                }
                .into_response(endpoint_path, request_id);
            };
            let Some(client_key) = params
                .get("clientKey")
                .and_then(Value::as_str)
                .map(str::to_string)
            else {
                return RemoteAccessHttpError::bad_request("clientKey is required.")
                    .into_response(endpoint_path, request_id);
            };
            tokio::task::spawn_blocking(move || {
                let db = open_gxserver_database(&paths)?;
                // The asking device is connected through the helpers this restarts: answer first.
                let registered = tailcat_runtime.answer_before_restart(&paths, || {
                    register_device_link_key(&paths, &db, &tailcat_runtime, &device_id, &client_key)
                })?;
                match registered {
                    Ok(changed) => {
                        if changed {
                            crate::audit::record(
                                crate::audit::Action::new(
                                    "pairing.linkKey",
                                    "A paired device gave its own Easy Connect key for this computer",
                                )
                                .target(device_id.clone()),
                                actor,
                                crate::audit::Outcome::Done,
                                None,
                            );
                        }
                        Ok(json!({ "clientKey": client_key.trim(), "changed": changed }))
                    }
                    Err(LinkKeyError::BadKey) => Err(RemoteAccessHttpError::bad_request(
                        "clientKey must be a nodekey: public key.",
                    )),
                    Err(LinkKeyError::NotPaired) => Err(RemoteAccessHttpError::unknown_device(&device_id)),
                    Err(LinkKeyError::EasyConnectOff) => Err(RemoteAccessHttpError::bad_request(
                        crate::tailcat::EASY_CONNECT_OFF_REFUSAL,
                    )),
                    Err(LinkKeyError::HeldByAnotherDevice { name, paired }) => {
                        Err(PairDeviceError::KeyHeldByAnotherDevice { name, paired }.into())
                    }
                }
            })
            .await
        }
        "/api/pairDevice" => {
            let params = match parse_pair_device_params(&params) {
                Ok(params) => params,
                Err(error) => {
                    return RemoteAccessHttpError::from(error)
                        .into_response(endpoint_path, request_id);
                }
            };
            let own_server_id = state.metadata.server_id.clone();
            tokio::task::spawn_blocking(move || {
                let db = open_gxserver_database(&paths)?;
                let device_name = params.device_name.clone();
                // What asks, in the log and in the push a waiting ask sends (CDXC:Security
                // 2026-12-05 in audit/notify.rs): a computer used to read as "A new phone".
                // The fixed summaries the push recognises (CDXC:Security 2026-12-06 in
                // audit/notify.rs), never anything the asker sent.
                let [phone_summary, computer_summary] = crate::audit::DEVICE_PAIRING_SUMMARIES;
                let summary = match (params.kind, params.server_link.is_some()) {
                    (_, true) => crate::audit::SERVER_LINK_SUMMARY,
                    (super::pair_device::PairingDeviceKind::Computer, false) => computer_summary,
                    (super::pair_device::PairingDeviceKind::Phone, false) => phone_summary,
                };
                let started = begin_pairing(
                    &db,
                    &pairing_runtime,
                    &security,
                    params,
                    &paths,
                    &own_server_id,
                );
                // The phone asks with the code alone; the log names it. A server link's way back
                // that this computer's owner already approved with the same click is no waiting ask:
                // its approval is logged as it was made (`approve_if_owner_approved` in
                // server_link_back.rs), and it is paired when it asks for its status.
                if !matches!(&started, Ok(started) if started.approved_now) {
                    crate::audit::record(
                        crate::audit::Action::new("pairing.request", summary)
                            .target(device_name.clone()),
                        crate::audit::Actor::PairedDevice {
                            id: None,
                            name: device_name,
                        },
                        match &started {
                            Ok(_) => crate::audit::Outcome::Pending,
                            Err(error) => pair_device_error_outcome(error),
                        },
                        // The request's id, so how it ended reads against it (`approval.*` lines).
                        started.as_ref().ok().and_then(|started| {
                            pairing_request_ref(&pairing_runtime, &started.pending_id)
                        }),
                    );
                }
                let started = started?;
                // The phone waits through the tunnel; keep a locked Easy Connect open to it.
                hold_tailcat_pairing_window_open(&paths, &tailcat_runtime);
                let mut answer = json!({
                    "status": PairingStatus::Pending,
                    "pendingId": started.pending_id,
                    "pin": started.pin,
                    "words": started.words,
                    "expiresAtMs": started.expires_at_ms,
                    "user": started.user,
                    "computerName": started.computer_name,
                });
                // Only a computer that asked for a server link gets these (server_links.rs).
                if let (Some(object), Some(Value::Object(link))) =
                    (answer.as_object_mut(), started.server_link)
                {
                    object.extend(link);
                }
                Ok(answer)
            })
            .await
        }
        // A phone signing in over SSH asks to pair through that login (CDXC:RemotePairing
        // 2026-11-08 at `begin_ssh_pairing`). Only the token file asks: its SSH login is how a
        // phone reads it; an agent session's own token or a peer has no business here. A paired
        // phone (its own token) asks only to add Easy Connect to its pairing (CDXC:RemotePairing
        // 2026-11-12 in tailnet_owner.rs), traced like any other ask.
        "/api/pairOverSsh" => {
            let adds_easy_connect =
                params.get("easyConnect").and_then(Value::as_bool) == Some(true);
            let may_ask = match caller {
                Principal::LocalAgent => true,
                Principal::Device { .. } => adds_easy_connect,
                _ => false,
            };
            if !may_ask {
                return RemoteAccessHttpError {
                    status: StatusCode::FORBIDDEN,
                    code: "forbidden",
                    message: "Only a phone signing in over SSH asks to pair this way.".to_string(),
                }
                .into_response(endpoint_path, request_id);
            }
            let params = match parse_ssh_pairing_params(&params) {
                Ok(params) => params,
                Err(error) => {
                    return RemoteAccessHttpError::from(error)
                        .into_response(endpoint_path, request_id);
                }
            };
            // Read here: the address lives in this task, not on the blocking pool.
            let client = crate::server::request_client_address();
            let server_port = state.config.listeners.local.port;
            tokio::task::spawn_blocking(move || {
                let device_name = params.device_name.clone();
                // Easy Connect off here: no ask, no card, no key (CDXC:RemotePairing 2026-11-13 in
                // tailcat/status.rs).
                let db = open_gxserver_database(&paths)?;
                if params.tailcat_client_key.is_some()
                    && !crate::tailcat::easy_connect_turned_on(&db)?
                {
                    return Err(RemoteAccessHttpError::bad_request(
                        crate::tailcat::EASY_CONNECT_OFF_REFUSAL,
                    ));
                }
                // Traced only for a pairing that includes Easy Connect, the one it can approve.
                let owner = if params.tailcat_client_key.is_some() {
                    super::tailnet_owner::check(client, server_port)
                } else {
                    super::tailnet_owner::TailnetOwnerCheck::Ask {
                        reason: "no Easy Connect keys".to_string(),
                    }
                };
                // Why it needs the click, said in the security log's entry for the ask.
                let summary = match (&owner, params.tailcat_client_key.is_some()) {
                    (super::tailnet_owner::TailnetOwnerCheck::Ask { reason }, true) => format!(
                        "A phone that signs in over SSH asked to pair with this computer, Easy Connect included. It needs your approval: {reason}."
                    ),
                    _ => "A phone that signs in over SSH asked to pair with this computer".to_string(),
                };
                let started = begin_ssh_pairing(&db, &pairing_runtime, &security, params, &owner);
                // The same request handed back again is no new ask: the log keeps the first one. One
                // approved without a click is logged once, when it pairs (`finish_pairing`).
                if !matches!(&started, Ok(started) if started.reused || started.auto_approved) {
                    crate::audit::record(
                        crate::audit::Action::new("pairing.request", summary)
                            .target(device_name.clone()),
                        crate::audit::Actor::PairedDevice {
                            id: None,
                            name: device_name,
                        },
                        match &started {
                            Ok(_) => crate::audit::Outcome::Pending,
                            Err(error) => pair_device_error_outcome(error),
                        },
                        started.as_ref().ok().and_then(|started| {
                            pairing_request_ref(&pairing_runtime, &started.started.pending_id)
                        }),
                    );
                }
                let SshPairingStarted {
                    started,
                    nonce,
                    auto_approved,
                    ..
                } = started?;
                Ok(json!({
                    "status": PairingStatus::Pending,
                    "autoApproved": auto_approved,
                    "pendingId": started.pending_id,
                    "nonce": nonce,
                    "pin": started.pin,
                    "words": started.words,
                    "expiresAtMs": started.expires_at_ms,
                    "user": started.user,
                    "computerName": started.computer_name,
                }))
            })
            .await
        }
        "/api/pairingStatus" => {
            let ask = match parse_signed_ask(&params) {
                Ok(ask) => ask,
                Err(error) => {
                    return RemoteAccessHttpError::from(error)
                        .into_response(endpoint_path, request_id);
                }
            };
            tokio::task::spawn_blocking(move || {
                let db = open_gxserver_database(&paths)?;
                // A pairing whose finish can outlast the phone's ask (a Windows SSH setup) finishes
                // on its own thread, with its own database connection (`pairing_status`).
                let finish_in_background = |pending: PendingPairing| {
                    let paths = paths.clone();
                    let tailcat_runtime = tailcat_runtime.clone();
                    let pairing_runtime = pairing_runtime.clone();
                    let device_tokens = device_tokens.clone();
                    let security = security.clone();
                    let logger = logger.clone();
                    let id = pending.id.clone();
                    let failed_runtime = pairing_runtime.clone();
                    let started = std::thread::Builder::new()
                        .name("ghostex-pairing-finish".to_string())
                        .spawn(move || {
                            let db = match open_gxserver_database(&paths) {
                                Ok(db) => db,
                                Err(error) => {
                                    pairing_runtime.fail_pending(
                                        &pending.id,
                                        FinishFailure::Internal(format!("{error:#}")),
                                        crate::security::now_ms(),
                                    );
                                    return;
                                }
                            };
                            let context = PairingContext {
                                paths: &paths,
                                db: &db,
                                tailcat_runtime: &tailcat_runtime,
                                pairing_runtime: &pairing_runtime,
                                device_tokens: &device_tokens,
                                security: &security,
                                logger: &logger,
                                append_key: &append_authorized_key,
                                remove_key: &remove_authorized_key,
                                finish_in_background: None,
                            };
                            finish_pairing_in_background(&context, &pending);
                        });
                    if let Err(error) = started {
                        failed_runtime.fail_pending(
                            &id,
                            FinishFailure::Internal(format!(
                                "Could not start finishing the pairing: {error}"
                            )),
                            crate::security::now_ms(),
                        );
                    }
                };
                let context = PairingContext {
                    paths: &paths,
                    db: &db,
                    tailcat_runtime: &tailcat_runtime,
                    pairing_runtime: &pairing_runtime,
                    device_tokens: &device_tokens,
                    security: &security,
                    logger: &logger,
                    append_key: &append_authorized_key,
                    remove_key: &remove_authorized_key,
                    finish_in_background: Some(&finish_in_background),
                };
                /*
                CDXC:RemotePairing 2026-11-09 WHY:
                A phone pairing over its own SSH login (Tailscale, the local network) never comes
                through Easy Connect, yet each of its asks held the allow-list lifted, so every
                launch of an unpaired Tailscale phone opened Easy Connect to any key for as long as
                it waited and restarted the helpers, dropping paired phones' links twice. Only a
                phone or computer pairing through Easy Connect lifts it now.
                */
                let pending = pairing_runtime.pending(&ask.id, crate::security::now_ms());
                let over_ssh = pending.as_ref().is_some_and(|pending| pending.over_ssh);
                /*
                CDXC:RemotePairing 2026-12-06 WHY:
                GitHub #1271: a computer's approved answer carried the Easy Connect address list
                (up to four full addresses, about a kilobyte, after waiting up to 15 s for the
                helpers that just started again), which only phones read; no Ghostex computer did
                (computer_pairing.rs). It was the one large answer of a computer's pairing, and
                a link that drops full-size packets (a WSL2 network, CDXC:RemotePairing 2026-12-06
                in packages/paths/src/tailcat_forward.rs) delivered every small "pending" answer
                and never this one. A computer's approved answer is now as small as those.
                */
                let computer = pending
                    .as_ref()
                    .is_some_and(|pending| pending.kind == PairingDeviceKind::Computer);
                let answer = pairing_status(&context, ask)?;
                if answer.status == PairingStatus::Pending && !over_ssh {
                    hold_tailcat_pairing_window_open(&paths, &tailcat_runtime);
                }
                let mut result = json!({ "status": answer.status });
                if let (Some(object), Some(Value::Object(approved))) =
                    (result.as_object_mut(), answer.approved)
                {
                    object.extend(approved);
                    if computer {
                        return Ok(result);
                    }
                    // The approval may just have started the helpers again with the new key.
                    tailcat_runtime.wait_for_main_addresses(MAIN_ADDRESSES_TIMEOUT);
                    let status = read_tailcat_status_payload_for_paths(&paths, &tailcat_runtime);
                    object.insert(
                        "easyConnectAddresses".to_string(),
                        json!(easy_connect_addresses_with_doors(
                            &status,
                            crate::tailcat::known_door_addresses(
                                &paths,
                                status.relay.host.as_deref()
                            ),
                        )),
                    );
                }
                Ok(result)
            })
            .await
        }
        "/api/cancelPairing" => {
            let ask = match parse_signed_ask(&params) {
                Ok(ask) => ask,
                Err(error) => {
                    return RemoteAccessHttpError::from(error)
                        .into_response(endpoint_path, request_id);
                }
            };
            tokio::task::spawn_blocking(move || {
                let cancelled = cancel_pairing(&pairing_runtime, &security, &ask)?;
                Ok(json!({ "cancelled": cancelled }))
            })
            .await
        }
        // The connecting computer's side of pairing through Easy Connect (computer_pairing.rs).
        "/api/pairComputer" => {
            let code = match super::computer_pairing::parse_computer_pairing_code(&params) {
                Ok(code) => code,
                Err(error) => {
                    return RemoteAccessHttpError::bad_request(format!("{error:#}"))
                        .into_response(endpoint_path, request_id);
                }
            };
            if pairing_runtime.is_live_secret(&code.secret) {
                return RemoteAccessHttpError::same_computer()
                    .into_response(endpoint_path, request_id);
            }
            tokio::task::spawn_blocking(move || {
                let name = code.name.clone();
                let started = super::computer_pairing::start_computer_pairing(&paths, code, None);
                crate::audit::record(
                    crate::audit::Action::new(
                        "pairing.computerRequest",
                        "Asked another computer to let this one connect through Easy Connect",
                    )
                    .target(name),
                    actor,
                    match &started {
                        Ok(_) => crate::audit::Outcome::Pending,
                        Err(error) => crate::audit::Outcome::Failed(format!("{error:#}")),
                    },
                    None,
                );
                started.map_err(|error| RemoteAccessHttpError::bad_request(format!("{error:#}")))
            })
            .await
        }
        "/api/computerPairingStatus" | "/api/cancelComputerPairing" => {
            let Some(pending_id) = params
                .get("pendingId")
                .and_then(Value::as_str)
                .map(str::to_string)
            else {
                return RemoteAccessHttpError::bad_request("pendingId is required.")
                    .into_response(endpoint_path, request_id);
            };
            let cancel = endpoint_path == "/api/cancelComputerPairing";
            let answer = tokio::task::spawn_blocking(move || {
                if cancel {
                    super::computer_pairing::cancel_computer_pairing(&pending_id);
                    return Ok(json!({ "status": "cancelled" }));
                }
                super::computer_pairing::computer_pairing_status(&paths, &pending_id)
                    .map_err(|error| RemoteAccessHttpError::bad_request(format!("{error:#}")))
            })
            .await;
            // Connect both ways: this computer's desktop adds the computer that asked, or when no
            // desktop window is attached (headless server / app closed), gxserver writes the
            // remoteMachines entry directly (CDXC:RemotePairing 2026-12-17, W593 Q1836).
            match answer {
                Ok(Ok(mut answer)) => {
                    if let Some(machine) =
                        answer.get("addMachine").and_then(Value::as_object).cloned()
                    {
                        match state
                            .event_hub
                            .dispatch_renderer_command(
                                "addRemoteMachine".to_string(),
                                machine.clone(),
                                8_000,
                            )
                            .await
                        {
                            Ok(_) => {
                                answer["machineAdded"] = json!(true);
                            }
                            Err(err) if err.is_no_renderer() => {
                                // Only take over settings persistence when no desktop window is
                                // attached; never overwrite behind an attached renderer whose
                                // reply timed out.
                                let save_paths = state.paths.clone();
                                let saved = tokio::task::spawn_blocking(move || {
                                    crate::headless_settings::save_remote_machine_headlessly(
                                        &save_paths,
                                        &machine,
                                    )
                                })
                                .await
                                .ok()
                                .and_then(Result::ok);
                                if let Some(machine_id) = saved {
                                    answer["machineAdded"] = json!(true);
                                    answer["addedHeadlessly"] = json!(true);
                                    answer["machineId"] = json!(machine_id);
                                } else {
                                    answer["machineAdded"] = json!(false);
                                }
                            }
                            Err(_) => {
                                answer["machineAdded"] = json!(false);
                            }
                        }
                    }
                    Ok(Ok(answer))
                }
                other => other,
            }
        }
        "/api/signManagerEnroll" => {
            if !security.keeps_door(&caller) {
                return RemoteAccessHttpError {
                    status: StatusCode::FORBIDDEN,
                    code: "forbidden",
                    message: "Only the Ghostex app on this computer or your phone can sign manager enrollment."
                        .to_string(),
                }
                .into_response(endpoint_path, request_id);
            }
            let target_server_id = params
                .get("targetServerId")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string);
            let new_key_id = params
                .get("newKeyId")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string);
            let (Some(target_server_id), Some(new_key_id)) = (target_server_id, new_key_id) else {
                return RemoteAccessHttpError::bad_request(
                    "targetServerId and newKeyId are required.",
                )
                .into_response(endpoint_path, request_id);
            };
            tokio::task::spawn_blocking(move || {
                super::computer_pairing::sign_manager_enroll(&paths, &target_server_id, &new_key_id)
                    .map_err(|error| RemoteAccessHttpError::bad_request(format!("{error:#}")))
            })
            .await
        }
        crate::remote_access::connect_back::SIGN_CONNECT_BACK_ENDPOINT => {
            // Only the door's keepers, and only for the code this computer shows now
            // (CDXC:Security 2026-11-16 in remote_access/connect_back.rs).
            if !security.keeps_door(&caller) {
                return RemoteAccessHttpError {
                    status: StatusCode::FORBIDDEN,
                    code: "forbidden",
                    message: "Only the Ghostex app on this computer or your phone can ask another computer to connect back.".to_string(),
                }
                .into_response(endpoint_path, request_id);
            }
            let live = params
                .get("secret")
                .and_then(Value::as_str)
                .is_some_and(|secret| pairing_runtime.is_live_secret(secret.trim()));
            if !live {
                return RemoteAccessHttpError {
                    status: StatusCode::BAD_REQUEST,
                    code: "badRequest",
                    message: "That isn't the code this computer shows now. Open Connect a Computer again and try again.".to_string(),
                }
                .into_response(endpoint_path, request_id);
            }
            tokio::task::spawn_blocking(move || {
                super::connect_back::sign_connect_back(&paths, &params)
                    .map_err(|error| RemoteAccessHttpError::bad_request(format!("{error:#}")))
            })
            .await
        }
        crate::remote_access::connect_back::CONNECT_BACK_ENDPOINT => {
            // Its own code came back to it: the phone holds this computer twice.
            if params
                .get("secret")
                .and_then(Value::as_str)
                .is_some_and(|secret| pairing_runtime.is_live_secret(secret.trim()))
            {
                return RemoteAccessHttpError::same_computer()
                    .into_response(endpoint_path, request_id);
            }
            let caller = caller.clone();
            tokio::task::spawn_blocking(move || {
                let db = open_gxserver_database(&paths)?;
                let started =
                    super::connect_back::connect_back(&db, &paths, &params, &caller, &security);
                crate::audit::record(
                    crate::audit::Action::new(
                        "pairing.computerRequest",
                        "A connected computer asked this one to connect back to it through Easy Connect",
                    )
                    .target(
                        params
                            .get("name")
                            .and_then(Value::as_str)
                            .unwrap_or_default()
                            .to_string(),
                    ),
                    actor,
                    match &started {
                        Ok(_) => crate::audit::Outcome::Pending,
                        Err(error) => crate::audit::Outcome::Failed(format!("{error:#}")),
                    },
                    None,
                );
                started.map_err(|error| RemoteAccessHttpError::bad_request(format!("{error:#}")))
            })
            .await
        }
        // The same ask from the owner (CDXC:RemotePairing 2026-12-17 in remote_access/connect_back.rs).
        crate::remote_access::connect_back::OWNER_CONNECT_BACK_ENDPOINT => {
            if !matches!(caller, Principal::Owner { .. } | Principal::Device { .. }) {
                return RemoteAccessHttpError {
                    status: StatusCode::FORBIDDEN,
                    code: "forbidden",
                    message: "Only Ghostex on a computer that manages this one, or a phone paired with it, can ask it to connect to another computer.".to_string(),
                }
                .into_response(endpoint_path, request_id);
            }
            if params
                .get("secret")
                .and_then(Value::as_str)
                .is_some_and(|secret| pairing_runtime.is_live_secret(secret.trim()))
            {
                return RemoteAccessHttpError::same_computer()
                    .into_response(endpoint_path, request_id);
            }
            let caller = caller.clone();
            tokio::task::spawn_blocking(move || {
                let started = super::connect_back::owner_connect_back(&paths, &params, &caller);
                crate::audit::record(
                    crate::audit::Action::new(
                        "pairing.computerRequest",
                        "You asked this computer to connect to another computer through Easy Connect",
                    )
                    .target(
                        params
                            .get("name")
                            .and_then(Value::as_str)
                            .unwrap_or_default()
                            .to_string(),
                    ),
                    actor,
                    match &started {
                        Ok(_) => crate::audit::Outcome::Pending,
                        Err(error) => crate::audit::Outcome::Failed(format!("{error:#}")),
                    },
                    None,
                );
                started.map_err(|error| RemoteAccessHttpError::bad_request(format!("{error:#}")))
            })
            .await
        }
        super::server_links::SERVER_LINK_ENDPOINT => {
            let ask: super::server_links::ServerLinkAsk =
                match serde_json::from_value(params.clone()) {
                    Ok(ask) => ask,
                    Err(error) => {
                        return RemoteAccessHttpError::bad_request(format!("Bad request: {error}"))
                            .into_response(endpoint_path, request_id);
                    }
                };
            let own_server_id = state.metadata.server_id.clone();
            tokio::task::spawn_blocking(move || {
                let db = open_gxserver_database(&paths)?;
                let context = super::server_links::DoorContext {
                    paths: &paths,
                    db: &db,
                    tailcat_runtime: &tailcat_runtime,
                    device_tokens: &device_tokens,
                    own_server_id: &own_server_id,
                };
                super::server_links::answer_ask(&context, ask).map_err(|refusal| {
                    RemoteAccessHttpError {
                        status: StatusCode::from_u16(refusal.status)
                            .unwrap_or(StatusCode::BAD_REQUEST),
                        code: refusal.code,
                        message: refusal.message,
                    }
                })
            })
            .await
        }
        super::server_link_back::APPROVE_SERVER_LINK_BACK_ENDPOINT => {
            let state = state.clone();
            let caller = caller.clone();
            tokio::task::spawn_blocking(move || {
                super::server_link_back::answer(&state, &caller, &params).map_err(
                    |(status, message)| RemoteAccessHttpError {
                        status: StatusCode::from_u16(status).unwrap_or(StatusCode::BAD_REQUEST),
                        code: match status {
                            403 => "forbidden",
                            404 => "notFound",
                            _ => "badRequest",
                        },
                        message,
                    },
                )
            })
            .await
        }
        "/api/readDevicesShape" => {
            let state = state.clone();
            tokio::task::spawn_blocking(move || Ok(super::devices_shape::devices_shape(&state)?))
                .await
        }
        super::server_links::SERVER_LINKS_ENDPOINT => {
            let state = state.clone();
            let caller = caller.clone();
            tokio::task::spawn_blocking(move || {
                super::server_link_dialer::answer_local(&state, &caller, &params).map_err(
                    |(status, message)| RemoteAccessHttpError {
                        status: StatusCode::from_u16(status).unwrap_or(StatusCode::BAD_REQUEST),
                        code: match status {
                            403 => "forbidden",
                            404 => "notFound",
                            _ => "badRequest",
                        },
                        message,
                    },
                )
            })
            .await
        }
        "/api/renewDeviceToken" => {
            let ask = match parse_signed_ask(&params) {
                Ok(ask) => ask,
                Err(error) => {
                    return RemoteAccessHttpError::from(error)
                        .into_response(endpoint_path, request_id);
                }
            };
            tokio::task::spawn_blocking(move || {
                let db = open_gxserver_database(&paths)?;
                Ok(renew_device_token(
                    &db,
                    &pairing_runtime,
                    &device_tokens,
                    ask,
                )?)
            })
            .await
        }
        _ => {
            return RemoteAccessHttpError::bad_request("Unknown remote access endpoint.")
                .into_response(endpoint_path, request_id);
        }
    };

    let outcome: Result<Value, RemoteAccessHttpError> = match outcome {
        Ok(outcome) => outcome,
        Err(error) => Err(anyhow::anyhow!("remote access task failed: {error}").into()),
    };
    match outcome {
        Ok(result) => routed_json(
            Some(endpoint_path),
            StatusCode::OK,
            rpc_success(request_id, result),
        ),
        Err(error) => error.into_response(endpoint_path, request_id),
    }
}

/// The devices waiting for approval whose request still waits: one denied on an approval card (or
/// lapsed) leaves the list at once, before the device itself hears it.
pub(crate) fn waiting_devices(
    pairing_runtime: &RemotePairingRuntime,
    security: &crate::security::SecurityState,
) -> Vec<ghostex_gx_protocol::pairing::PendingDevice> {
    let now = crate::security::now_ms();
    pairing_runtime
        .list_waiting(now)
        .into_iter()
        .filter(|device| {
            security
                .approvals
                .read(&device.approval_id, &Principal::Anonymous, now)
                .is_some_and(|request| {
                    request.status == ghostex_gx_protocol::approval::ApprovalStatus::Pending
                })
        })
        .collect()
}

/// How a refused or failed pairing step reads in the security log.
fn pair_device_error_outcome(error: &PairDeviceError) -> crate::audit::Outcome {
    use crate::audit::Outcome;
    match error {
        PairDeviceError::RateLimited => Outcome::Refused("Too many pairing attempts.".to_string()),
        PairDeviceError::CodeExpired => {
            Outcome::Refused("The pairing code was wrong, used or expired.".to_string())
        }
        PairDeviceError::BadRequest(message) | PairDeviceError::BadSignature(message) => {
            Outcome::Refused(message.clone())
        }
        PairDeviceError::NeedsAppUpdate => {
            Outcome::Refused("The phone's Ghostex is too old to pair.".to_string())
        }
        PairDeviceError::ApprovalDeclined => Outcome::Denied,
        PairDeviceError::KeyHeldByAnotherDevice { name, paired } => Outcome::Refused(format!(
            "It named the Easy Connect key of the paired entry \"{name}\" (paired {paired})."
        )),
        PairDeviceError::Internal(error) => Outcome::Failed(format!("{error:#}")),
    }
}

/// Logs a pairing code once per code: the Show QR sheet polls `/api/remotePairingCode` while it
/// is open, and the same code comes back until it is used or expires.
fn log_new_pairing_code(secret_hash: &str, actor: crate::audit::Actor) {
    static LAST: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);
    let mut last = LAST
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if last.as_deref() == Some(secret_hash) {
        return;
    }
    *last = Some(secret_hash.to_string());
    crate::audit::record(
        crate::audit::Action::new("pairing.code", "A pairing code for Easy Connect was shown"),
        actor,
        crate::audit::Outcome::Done,
        None,
    );
}

/// How long the first ask of a pairing window waits for the door's helper to publish its address
/// (a second or two; every later ask finds it running).
const DOOR_READY_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(5);

/// How long an approved device's answer waits for helpers that are just starting to publish
/// their addresses (a second or two). Long, because a phone that got no list would keep only the
/// address it scanned, the door's, which stops answering when the pairing window closes.
const MAIN_ADDRESSES_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(15);

/// The Easy Connect half of `/api/remotePairingCode`: `payload` (the QR link) only when `code`
/// carries a secret (the Show QR sheet), empty otherwise; `text` (Copy as text, and the code another
/// computer connects with, which needs no secret) carries the secret only in that same case.
pub(crate) fn easy_connect_pairing_entry(code: EasyConnectCode, qr_address: String) -> Value {
    let payload = if code.secret.is_some() {
        // The QR names our relay when it answers; Copy as text keeps the public address.
        let qr_code = EasyConnectCode {
            address: qr_address,
            ..code.clone()
        };
        easy_connect_pairing_link(&qr_code)
    } else {
        String::new()
    };
    let text = encode_easy_connect_code(&code);
    json!({ "payload": payload, "text": text, "code": code })
}

/// Who gets a pairing code: the desktop app's owner session and paired phones; the token file
/// while it keeps the door, or for a while after you approved a terminal's pairing code; never an
/// agent's session token (CDXC:Security 2026-11-16 in security/policy.rs).
pub(crate) fn may_show_pairing_code(
    security: &crate::security::SecurityState,
    caller: &Principal,
    now_ms: u64,
) -> bool {
    // The token file: the user's own terminal (CDXC:Security 2026-11-17 DECISION at
    // `pairing_code_gate`). Session tokens (agents in Ghostex sessions) and other computers'
    // agents never get one.
    let _ = now_ms;
    match caller {
        Principal::LocalAgent => true,
        other => security.keeps_door(other),
    }
}

/*
CDXC:Security 2026-11-17 DECISION:
User, on the approval cards page (Q3723, "A. One ask: only the joining computer"): `ghostex computer-code` on a computer that has an owner printed its code only after a "Show this computer's pairing code" card was approved on the owner's app or phone, then the computer that used the code needed a second Approve. Now the token file (the user's own terminal) gets the code at once, with no card: a code by itself lets nothing in, since every phone or computer that uses it still waits for "Let <it> connect to <this computer>?", which only the owner's apps and phones approve (the token file approves it only on a computer whose own app is its only owner, CDXC:Security 2026-11-17 DECISION at `terminal_may_approve` in security/policy.rs). Agents still get no code: inside a Ghostex session the CLI speaks with that session's token, which gets the Easy Connect details without a code (`may_show_pairing_code`), as does another computer's agent through the relay. Each code shown is in the security log ("A pairing code for Easy Connect was shown") and opens, for ten minutes, the window `terminal_may_approve` reads. What this gives up (for the reviewer): a program running as the user that reads the token file itself, rather than through a Ghostex session, now gets a code without a card; it still can't let anything in with it on a computer whose owners are elsewhere. Supersedes the 2026-11-16 card for the token file's code below.
*/
/*
CDXC:Security 2026-11-16 DECISION (superseded for the token file's code on 2026-11-17, above):
User (W524, "Owner only"): pairing codes come from the app or a phone, not from whatever holds the token file. Once this computer has an owner device, the token file asking for the code with the window open (`ghostex computer-code`, or a script) makes one `pairingShowCode` card for the app and your phones; the CLI waits for it and repeats the call with the approval, and from then on it gets the code for ten minutes (`TOKEN_FILE_CODE_WINDOW_MS`, its own idle limit) without asking again. Every phone or computer that then uses the code still waits for an Approve that only the app's owner session or a phone can give. An agent's session token still gets the details without a code and asks nothing.
*/
/// Whether `caller` gets the code with the pairing window open: the token file and this
/// computer's door keepers do; nobody else.
fn pairing_code_gate(
    state: &AppState,
    caller: &Principal,
    _params: &Value,
    _body: &Value,
    _endpoint_path: &str,
    _request_id: &str,
) -> Result<bool, RoutedResponse> {
    let now = crate::security::now_ms();
    let show = may_show_pairing_code(&state.security, caller, now);
    if show && matches!(caller, Principal::LocalAgent) {
        state.security.open_token_file_code_window(now);
    }
    Ok(show)
}

fn read_device_id(body: &Value) -> Result<String, RemoteAccessHttpError> {
    body.get("deviceId")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|device_id| !device_id.is_empty())
        .map(str::to_string)
        .ok_or_else(|| RemoteAccessHttpError::bad_request("deviceId is required."))
}

/*
CDXC:RemotePairing 2026-09-03:
One error type for every handler so the HTTP status, the RPC error code, and
the message always travel together. `/api/pairDevice` is the reason the
statuses vary: the phone tells "code expired" (410 `pairingCodeExpired`)
apart from "too many attempts" (429 `pairingRateLimited`) by the code alone.
*/
struct RemoteAccessHttpError {
    status: StatusCode,
    code: &'static str,
    message: String,
}

impl RemoteAccessHttpError {
    fn bad_request(message: impl Into<String>) -> Self {
        Self {
            status: StatusCode::BAD_REQUEST,
            code: "badRequest",
            message: message.into(),
        }
    }

    /// This computer was given its own code: the same computer saved twice, or a pasted mix-up.
    fn same_computer() -> Self {
        Self {
            status: StatusCode::CONFLICT,
            code: "sameComputer",
            message: "That is this same computer. Pick another one to connect.".to_string(),
        }
    }

    fn unknown_device(device_id: &str) -> Self {
        Self {
            status: StatusCode::NOT_FOUND,
            code: "notFound",
            message: format!("No paired device with id {device_id}."),
        }
    }

    fn into_response(self, endpoint_path: String, request_id: String) -> RoutedResponse {
        routed_json(
            Some(endpoint_path),
            self.status,
            rpc_error(self.code, self.message, Some(request_id)),
        )
    }
}

impl From<anyhow::Error> for RemoteAccessHttpError {
    fn from(error: anyhow::Error) -> Self {
        Self {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            code: "internalError",
            message: format!("Remote access request failed: {error:#}"),
        }
    }
}

impl From<PairDeviceError> for RemoteAccessHttpError {
    fn from(error: PairDeviceError) -> Self {
        match error {
            PairDeviceError::NeedsAppUpdate => Self {
                status: StatusCode::UPGRADE_REQUIRED,
                code: PAIR_DEVICE_NEEDS_UPDATE_ERROR,
                message: "Update Ghostex on this phone to pair it: this computer now pairs phones with their own device key, which this version of the app can't make.".to_string(),
            },
            PairDeviceError::BadSignature(message) => Self {
                status: StatusCode::UNAUTHORIZED,
                code: PAIRING_SIGNATURE_ERROR,
                message,
            },
            PairDeviceError::RateLimited => Self {
                status: StatusCode::TOO_MANY_REQUESTS,
                code: PAIR_DEVICE_RATE_LIMITED_ERROR,
                message: "Too many pairing attempts. Wait 15 minutes and try again.".to_string(),
            },
            PairDeviceError::CodeExpired => Self {
                status: StatusCode::GONE,
                code: PAIR_DEVICE_CODE_EXPIRED_ERROR,
                message: "This code has expired. Show a fresh code on the computer and scan again."
                    .to_string(),
            },
            PairDeviceError::ApprovalDeclined => Self {
                status: StatusCode::FORBIDDEN,
                code: PAIR_DEVICE_APPROVAL_DECLINED_ERROR,
                message: "The computer asked for administrator approval to add this phone's key, and the Windows prompt was declined. Scan the new code on the computer and choose Yes when Windows asks.".to_string(),
            },
            PairDeviceError::KeyHeldByAnotherDevice { name, paired } => Self {
                status: StatusCode::CONFLICT,
                code: PAIR_DEVICE_KEY_HELD_ERROR,
                message: format!("The entry \"{name}\" (paired {paired}) under Paired devices on the computer already uses this device's Easy Connect key. If that entry is this device's earlier pairing, remove it on the computer, then show a new code and scan again."),
            },
            PairDeviceError::BadRequest(message) => Self::bad_request(message),
            PairDeviceError::Internal(error) => error.into(),
        }
    }
}

/// The phone's own account of an Easy Connect dial it gave up on (`failed_dial_report`).
fn log_failed_dial(logger: &crate::logging::GxserverLogger, details: Value, error: String) {
    let _ = logger.log(crate::logging::GxserverLogInput {
        level: crate::logging::LogLevel::Warn,
        event: "easyConnect.dialFailed".to_string(),
        server_id: None,
        request_id: None,
        client: None,
        duration_ms: None,
        error: (!error.is_empty()).then_some(error),
        details: Some(details),
    });
}

/// The approval request a waiting pairing waits on, for its `pairing.request` log line.
fn pairing_request_ref(
    runtime: &super::RemotePairingRuntime,
    pending_id: &str,
) -> Option<crate::audit::ApprovalRef> {
    runtime
        .pending(pending_id, crate::security::now_ms())
        .map(|pending| crate::audit::ApprovalRef {
            id: pending.approval_id,
            signer: None,
        })
}
