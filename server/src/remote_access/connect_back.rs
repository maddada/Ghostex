//! Connect both ways: a computer that just connected to this one asks it to connect back.
//!
//! CDXC:RemotePairing 2026-11-14 DECISION:
//! User, on the Easy Connect page (Q2 "Connect back after", named "Connect both ways"): the Done
//! screen of the computer that entered the code offers Connect both ways, and one click makes the
//! other computer connect back to it, with no second code to carry. It runs as two calls:
//! 1. On the computer that entered the code (A), its desktop asks its own gxserver to sign the
//!    ask (`/api/signComputerConnectBack`): A's pairing device key signs A's own fresh code's
//!    secret and the time, so the ask can only come from a computer B already paired.
//! 2. A's desktop, which is connected to B, sends the ask to B's gxserver
//!    (`/api/connectBackToComputer`). B checks the signature against the computers paired with it,
//!    then pairs with A exactly as if B's owner had pasted A's code (`computer_pairing.rs`), with
//!    B's own SSH key. A's desktop approves the request on A (the click was the owner's; the
//!    approvals rule still applies there), and once A approves, B's gxserver has B's desktop add
//!    A to its sidebar (renderer command `addRemoteMachine`).
//! An older B answers the second call as unknown, and A says to update Ghostex there.
//!
//! CDXC:RemotePairing 2026-11-14 DECISION:
//! User, on the Easy Connect page (Q5: "let a phone paired with both computers link them to each
//! other", and "make this require an are you sure?"): after the phone's own confirmation, it runs
//! the same steps for each direction. It asks one computer for its code (`/api/remotePairingCode`
//! with `openTunnel`, which already answers a paired phone: CDXC:Security 2026-11-10 in
//! security/policy.rs), hands it to the other here, approves that computer's request on the first
//! with its usual Approve (Face ID when that computer asks for it), and waits until the second has
//! added the first. A paired phone proves who asks with its own device token
//! (`Principal::Device`), so it sends no signature; the token file and agents still can't start
//! one. An older computer answers this route as unknown, and the phone says to update it there.
//! SEE-ALSO: apps/mobile/app/src/machines/linkComputers.ts (the phone's side).
//! SEE-ALSO: server/src/remote_access/computer_pairing.rs, apps/desktop/src/app/connect_computer_lifecycle.rs,
//! packages/gx-core/src/renderer_commands/verbs.rs (`addRemoteMachine`).

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use anyhow::{anyhow, bail, Result};
use base64::{engine::general_purpose::STANDARD, Engine as _};
use rusqlite::Connection;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use ghostex_gx_protocol::pairing::DEVICE_KEY_ALGORITHM;

use crate::paths::GxserverPaths;
use crate::security::Principal;

use super::computer_pairing::{
    device_public_key, device_sign, load_or_create_device_key, start_computer_pairing, AddMachine,
    ComputerPairingCode,
};
use super::pair_device::verify_device_signature;
use super::repository::{PairedDeviceStatus, RemotePairingRepository};

pub const SIGN_CONNECT_BACK_ENDPOINT: &str = "/api/signComputerConnectBack";
pub const CONNECT_BACK_ENDPOINT: &str = "/api/connectBackToComputer";
/// [`owner_connect_back`]: the same ask, from the owner through an app that manages this computer.
pub const OWNER_CONNECT_BACK_ENDPOINT: &str = "/api/ownerConnectBackToComputer";

/// How old a signed ask may be when it arrives.
const ASK_MAX_AGE_MS: u64 = 5 * 60 * 1000;

/// What the device key signs: the code's secret (hashed, so the signature never carries it) and
/// the time.
fn connect_back_payload(secret: &str, timestamp_ms: u64) -> Vec<u8> {
    let secret_hash = hex::encode(Sha256::digest(secret.as_bytes()));
    format!("ghostex-connect-back-v1\n{secret_hash}\n{timestamp_ms}").into_bytes()
}

/*
CDXC:Security 2026-11-16 FIX:
Review of the owner-only door: any caller here, an agent's session token included, got this computer's device key to sign any secret, and the signature covered only the secret and the time, while the computer asked takes the address, port, user and name from the call. An agent could have the other computer pair with an address it controls. Now only the door's keepers ask (the app's owner session, a paired phone; route `/api/signComputerConnectBack` in remote_access/http.rs), only for the code this computer shows now (`RemotePairingRuntime::is_live_secret`), and `signatureV2` also covers the address, port, user, name and SSH port. A computer with this code checks `signatureV2` when it comes; one from before checks `signature`, which is still sent, and a computer asked by an older one (without `signatureV2`) still takes its `signature`, as before.
*/
/// What `signatureV2` covers: the code's secret (hashed) and the time, plus where to connect back.
fn connect_back_payload_v2(
    code: &ComputerPairingCode,
    user: &str,
    ssh_port: u16,
    timestamp_ms: u64,
) -> Vec<u8> {
    let secret_hash = hex::encode(Sha256::digest(code.secret.as_bytes()));
    format!(
        "ghostex-connect-back-v2\n{secret_hash}\n{timestamp_ms}\n{}\n{}\n{user}\n{}\n{ssh_port}",
        code.address, code.port, code.name
    )
    .into_bytes()
}

/// `/api/signComputerConnectBack` on the computer that wants the other to connect back: signs its
/// own code (`secret`, and with `address`, `port`, `user`, `name` and `sshPort` also
/// `signatureV2`) with this computer's pairing device key.
pub fn sign_connect_back(paths: &GxserverPaths, params: &Value) -> Result<Value> {
    let secret = params
        .get("secret")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|secret| !secret.is_empty())
        .ok_or_else(|| anyhow!("secret is required."))?;
    let key = load_or_create_device_key(paths)?;
    let timestamp_ms = crate::security::now_ms();
    let mut answer = json!({
        "deviceKey": { "algorithm": DEVICE_KEY_ALGORITHM, "publicKey": device_public_key(&key)? },
        "timestampMs": timestamp_ms,
        "signature": device_sign(&key, &connect_back_payload(secret, timestamp_ms))?,
    });
    let code = ComputerPairingCode {
        address: text(params, "address"),
        port: port(params, "port").unwrap_or(0),
        secret: secret.to_string(),
        name: text(params, "name"),
    };
    let user = text(params, "user");
    if !code.address.is_empty() && code.port != 0 && !user.is_empty() && !code.name.is_empty() {
        let ssh_port = port(params, "sshPort").unwrap_or(22);
        answer["signatureV2"] = json!(device_sign(
            &key,
            &connect_back_payload_v2(&code, &user, ssh_port, timestamp_ms)
        )?);
    }
    Ok(answer)
}

fn last_timestamps() -> &'static Mutex<HashMap<String, u64>> {
    static LAST: OnceLock<Mutex<HashMap<String, u64>>> = OnceLock::new();
    LAST.get_or_init(|| Mutex::new(HashMap::new()))
}

fn text(params: &Value, key: &str) -> String {
    params
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or_default()
        .to_string()
}

fn port(params: &Value, key: &str) -> Option<u16> {
    params
        .get(key)
        .and_then(Value::as_u64)
        .and_then(|port| u16::try_from(port).ok())
        .filter(|port| *port > 0)
}

/// The other computer's code in an ask to connect back: where to connect, the user to sign in
/// as and its SSH port.
fn asked_code(params: &Value) -> Result<(ComputerPairingCode, String, u16)> {
    let code = ComputerPairingCode {
        address: text(params, "address"),
        port: port(params, "port").unwrap_or(0),
        secret: text(params, "secret"),
        name: text(params, "name"),
    };
    let user = text(params, "user");
    let ssh_port = port(params, "sshPort").unwrap_or(22);
    if code.address.is_empty() || code.port == 0 || code.secret.is_empty() || user.is_empty() {
        bail!("The other computer's code is missing its address, user or secret.");
    }
    if code.name.is_empty()
        || code.name.chars().count() > 80
        || code.name.chars().any(char::is_control)
    {
        bail!("The other computer's name is not valid.");
    }
    if user.starts_with('-') || user.chars().any(char::is_control) {
        bail!("The other computer's user is not valid.");
    }
    Ok((code, user, ssh_port))
}

/// Pairs this computer with the computer behind `code` and has this computer's app add it once
/// that computer approves.
fn pair_and_add(
    paths: &GxserverPaths,
    code: ComputerPairingCode,
    user: String,
    ssh_port: u16,
    asking_key: Option<String>,
) -> Result<Value> {
    let add = AddMachine {
        user,
        ssh_port,
        asking_key,
    };
    let mut answer = start_computer_pairing(paths, code, Some(add))?;
    answer["addsMachine"] = json!(true);
    Ok(answer)
}

/*
CDXC:RemotePairing 2026-12-17 DECISION:
User (W578, after Settings › Devices' Connect both ways on Macbook 16 failed for macbook 14 with "Only a computer connected to this one through Easy Connect can ask it to connect back", and Link these computers from a third computer changed no arrow): "i'm still not able to connect computers to each other from a 3rd computer ... i should be able to do this!!!!". The signed ask proves only a computer this one paired with through Easy Connect, and a computer reached over SSH never paired here, so nothing could prove its ask. This route takes the ask from the owner instead, the way `/api/connectBackToComputer` takes it from a paired phone: the owner session of a Ghostex app that manages this computer (its own app, or another computer's app this computer let act as you with one Approve, CDXC:Security 2026-11-16 at `is_door_call` in apps/desktop/src/app/owner_security/mod.rs), or a paired phone. The token file and agents still can't start one (CDXC:RemotePairing 2026-11-14 above), on a computer with no owner either. Nothing is let in by this alone: the computer named in the code still approves this one's pairing with its three words (the app that asked approves it there with its own owner power, as the phone does). It is a route of its own, not the owner session on `/api/connectBackToComputer`, because a computer from before this refuses a door session on any route it doesn't list (401), which would also make the app drop its owner session there; this route answers that computer as unknown, and the app says to update it.
SEE-ALSO: apps/desktop/src/app/connect_computer_lifecycle.rs (Connect both ways), apps/desktop/src/app/native_sidebar/device_checks/link_pair.rs (Link these computers), server/src/security/policy.rs (`DOOR_SESSION_ENDPOINTS`).
*/
/// `/api/ownerConnectBackToComputer`: the owner has this computer pair with the computer behind
/// the code and add it to this computer's sidebar once that computer approves.
pub fn owner_connect_back(
    paths: &GxserverPaths,
    params: &Value,
    caller: &Principal,
) -> Result<Value> {
    if !matches!(caller, Principal::Owner { .. } | Principal::Device { .. }) {
        bail!("Only Ghostex on a computer that manages this one, or a phone paired with it, can ask it to connect to another computer.");
    }
    let (code, user, ssh_port) = asked_code(params)?;
    pair_and_add(paths, code, user, ssh_port, None)
}

/// `/api/connectBackToComputer`: a computer paired with this one asks it to pair back with that
/// computer's code and add it to this computer's sidebar once approved there. Answers what
/// `/api/pairComputer` answers, plus `addsMachine`.
pub fn connect_back(
    db: &Connection,
    paths: &GxserverPaths,
    params: &Value,
    caller: &Principal,
    security: &crate::security::SecurityState,
) -> Result<Value> {
    let public_key = params
        .pointer("/deviceKey/publicKey")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or_default()
        .to_string();
    let timestamp_ms = params
        .get("timestampMs")
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let signature = text(params, "signature");
    let (code, user, ssh_port) = asked_code(params)?;
    // A paired phone has proven itself with its device token (CDXC:RemotePairing 2026-11-14 above).
    if matches!(caller, Principal::Device { .. }) {
        return pair_and_add(paths, code, user, ssh_port, None);
    }
    // Otherwise only a computer paired with this one may ask, proven by its pairing device key.
    let asker = RemotePairingRepository::new(db)
        .list_devices()?
        .into_iter()
        .find(|device| {
            device.status == PairedDeviceStatus::Paired
                && device.api_token_hash.is_none()
                && device.tailcat_client_key.is_some()
                && device
                    .device_key
                    .as_ref()
                    .is_some_and(|key| !public_key.is_empty() && key.public_key == public_key)
        })
        .ok_or_else(|| {
            // An app from before `owner_connect_back` asks this way for a computer it reaches over
            // SSH too; a newer one asks that route instead.
            anyhow!(
                "{} isn't connected to this computer through Easy Connect, so it can't ask it to connect back. Update Ghostex on {}, then try again.",
                code.name,
                code.name
            )
        })?;
    let now = crate::security::now_ms();
    let fresh = timestamp_ms + ASK_MAX_AGE_MS >= now && timestamp_ms <= now + ASK_MAX_AGE_MS;
    {
        let mut last = last_timestamps()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let seen = last.get(&public_key).copied().unwrap_or(0);
        // `signatureV2` covers where to connect back too; an older computer sends only
        // `signature` (CDXC:Security 2026-11-16 at `connect_back_payload_v2`).
        let signature_v2 = text(params, "signatureV2");
        /*
        CDXC:Security 2026-11-16 FIX:
        Review round 2 (R2-4): every ask still carries the older `signature`, so an ask caught on its way could be sent again within its five minutes without `signatureV2` and with another address. Once this computer has taken a `signatureV2` from a computer's key, it is remembered (`rememberedApprovals`, `connectBackV2:<key hash>`) and asks from that key without one are refused; a computer that never sent one keeps working as before.
        */
        let v2_key = format!(
            "connectBackV2:{}",
            hex::encode(&Sha256::digest(public_key.as_bytes())[..16])
        );
        if signature_v2.is_empty() && security.is_remembered(&v2_key) {
            bail!(
                "{} signs its asks to connect back with where to connect too, and this one doesn't. Try again from {}.",
                asker.name,
                asker.name
            );
        }
        let signed = if signature_v2.is_empty() {
            verify_device_signature(
                &public_key,
                &connect_back_payload(&code.secret, timestamp_ms),
                &signature,
            )
        } else {
            verify_device_signature(
                &public_key,
                &connect_back_payload_v2(&code, &user, ssh_port, timestamp_ms),
                &signature_v2,
            )
        };
        if signed && !signature_v2.is_empty() {
            security.remember(&v2_key, now);
        }
        if !fresh || timestamp_ms <= seen || !signed {
            bail!(
                "This ask isn't signed by {}, or its clock is more than five minutes off.",
                asker.name
            );
        }
        last.insert(public_key.clone(), timestamp_ms);
    }
    let asking_key = STANDARD
        .decode(&public_key)
        .ok()
        .map(|bytes| crate::security::approver_key_id(&bytes));
    pair_and_add(paths, code, user, ssh_port, asking_key)
}
