//! The connecting computer's side of pairing a computer through Easy Connect (GitHub #495).
//!
//! CDXC:RemotePairing 2026-11-08 DECISION:
//! User (GitHub #495): "Computers connecting through Easy Connect must not need their key added by
//! hand under Advanced: give them the same flow as phones." Since an empty Easy Connect allow-list
//! is closed, a computer's tunnel only gets through once its tailcat client key is listed. This
//! gxserver pairs it the way a phone pairs:
//!
//! 1. Make sure tailcat's `client-default` key exists (every tailcat client here dials with it;
//!    without it tailcat dials with a new random key each time, which no list could hold) and read
//!    its public key.
//! 2. Use this computer's pairing device key: P-256, made once, kept in gxserver's state folder
//!    (0600). It only signs pairing asks, so a software key is enough on macOS, Windows and Linux.
//! 3. Open a tailcat tunnel to the other computer's gxserver (its Show QR sheet holds Easy Connect
//!    open to new devices) and send `/api/pairDevice` with `kind: "computer"`, the code's one-time
//!    secret, the device key and the tailcat key.
//! 4. Work the three words out here and refuse a pairing whose words differ, then ask
//!    `/api/pairingStatus`, signed, until the owner approves on that computer (or denies).
//!
//! The desktop's Remote machines dialog drives it with `/api/pairComputer`,
//! `/api/computerPairingStatus` and `/api/cancelComputerPairing`.
//! SEE-ALSO: server/src/remote_access/pair_device.rs (`PairingDeviceKind::Computer`).

use std::collections::HashMap;
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use anyhow::{anyhow, bail, Context, Result};
use base64::{engine::general_purpose::STANDARD, Engine};
use ghostex_gx_protocol::pairing::{is_same_pin, pairing_status_payload, DEVICE_KEY_ALGORITHM};
use ring::rand::SystemRandom;
use ring::signature::{EcdsaKeyPair, KeyPair, ECDSA_P256_SHA256_ASN1_SIGNING};
use serde_json::{json, Value};

use crate::ghostex_cli::tailcat_tunnel::{start_tailcat_tunnel, TailcatForwardPlan, TailcatTunnel};
use crate::paths::GxserverPaths;

use super::pair_device::{match_pin, match_words};

const DEVICE_KEY_FILE: &str = "computer-device-key.pkcs8";
/// tailcat's own name for the client key every client mode loads.
const TAILCAT_CLIENT_KEY_NAME: &str = "client-default";
const ASK_TIMEOUT: Duration = Duration::from_secs(30);
/*
CDXC:RemotePairing 2026-12-06 WHY:
GitHub #1271: a Mac and an iPad pairing with a PC whose gxserver runs in WSL2 stayed on "Waiting for you to approve" after the PC printed Approved, six times in a row. The PC finishes the pairing inside the first status ask after the approval, and only that ask's answer says so; when that one answer was lost on the way back (there, a WSL2 network that drops Easy Connect's full-size packets: CDXC:RemotePairing 2026-12-06 in packages/paths/src/tailcat_forward.rs), this computer held the ask open for 180 s (an administrator prompt there can hold it) and then gave up without asking again, though the other computer keeps a finished pairing's answer for two minutes for exactly that (`FINISHED_PAIRING_RETENTION_MS`). Each ask now waits 20 s; an ask that goes unanswered is asked again (a Windows administrator prompt there answers "pending" meanwhile, `PendingState::Finalizing`), and after 60 s with no answer the pairing ends as `unreachable`, which the window words as approved-but-unreachable with SSH details as the way in.
SEE-ALSO: server/src/remote_access/http.rs (`/api/pairingStatus` leaves the address list out for a computer), apps/desktop/src/app/window/connect_device_modal/computer_way.rs (`join_status`), server/src/remote_access/server_link_dialer.rs.
*/
/// One status ask; one that times out is asked again.
const STATUS_ASK_TIMEOUT: Duration = Duration::from_secs(20);
/// How long asks may go unanswered before the pairing ends as `unreachable`: well inside the two
/// minutes the other computer keeps a finished pairing's answer.
const UNANSWERED_LIMIT: Duration = Duration::from_secs(60);

/// One computer pairing in flight: the tunnel stays open until it ends.
struct OutgoingPairing {
    tunnel: TailcatTunnel,
    local_port: u16,
    key_pkcs8: Vec<u8>,
    last_timestamp_ms: u64,
    computer_name: String,
    /// The other computer's Easy Connect address, recorded once it approves.
    address: String,
    /// The other computer's gxserver port, recorded with it.
    gxserver_port: u16,
    /// Connect both ways: once approved, this computer's desktop adds the other computer to its
    /// sidebar (`connect_back.rs`); `None` when the desktop that asked saves it itself.
    add_machine: Option<AddMachine>,
    /// Since when the status asks have gone unanswered (`None` while they are answered).
    unanswered_since: Option<Instant>,
    /// When its status was last asked for here (or it began).
    last_asked: Instant,
}

/// A pairing nobody has asked about for this long is over: the phone or window that started it
/// went away, and the other computer's request lapsed long ago.
const ABANDONED_AFTER: Duration = Duration::from_secs(15 * 60);

/// Closes the tunnels of pairings whose asker went away without cancelling.
fn close_abandoned_pairings(now: Instant) {
    let abandoned: Vec<OutgoingPairing> = outgoing()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .extract_if(|_, pairing| now.duration_since(pairing.last_asked) >= ABANDONED_AFTER)
        .map(|(_, pairing)| pairing)
        .collect();
    for pairing in abandoned {
        pairing.tunnel.stop();
    }
}

/// What this computer's desktop needs to add the other computer once the pairing is approved: the
/// sign-in user and SSH port its code named.
#[derive(Clone, Debug)]
pub struct AddMachine {
    pub user: String,
    pub ssh_port: u16,
    /// The id of the pairing key the other computer signed its ask to connect back with; none
    /// when a phone or the owner's app asked. Its app matches it with the Approve it gave.
    pub asking_key: Option<String>,
}

fn outgoing() -> &'static Mutex<HashMap<String, OutgoingPairing>> {
    static OUTGOING: OnceLock<Mutex<HashMap<String, OutgoingPairing>>> = OnceLock::new();
    OUTGOING.get_or_init(|| Mutex::new(HashMap::new()))
}

/// The Easy Connect code fields the dialog read (`address`, `port`, `secret`, `name`).
#[derive(Clone, Debug)]
pub struct ComputerPairingCode {
    pub address: String,
    pub port: u16,
    pub secret: String,
    pub name: String,
}

pub fn parse_computer_pairing_code(params: &Value) -> Result<ComputerPairingCode> {
    let text = |key: &str| {
        params
            .get(key)
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or_default()
            .to_string()
    };
    let code = ComputerPairingCode {
        address: text("address"),
        port: params
            .get("port")
            .and_then(Value::as_u64)
            .and_then(|port| u16::try_from(port).ok())
            .unwrap_or(0),
        secret: text("secret"),
        name: text("name"),
    };
    if code.address.is_empty() || code.port == 0 {
        bail!("The Easy Connect code has no address or port.");
    }
    if code.secret.is_empty() {
        bail!("This code can't pair a computer by itself. On the other computer, open Settings > Devices, click Connect a Computer, then Copy the code, and paste that code here. If it has no screen, run ghostex computer-code on it and paste the code it prints.");
    }
    Ok(code)
}

/// Reads tailcat's `client-default` public key, making the key first when it doesn't exist.
pub fn ensure_tailcat_client_key(binary: &Path) -> Result<String> {
    let output = Command::new(binary)
        .args([
            "genkey",
            "--client",
            &format!("--key={TAILCAT_CLIENT_KEY_NAME}"),
        ])
        .output()
        .with_context(|| format!("run {} genkey", binary.display()))?;
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    read_tailcat_client_key(&stdout, &stderr, |path| std::fs::read_to_string(path).ok())
}

/// The public key from `tailcat genkey --client`: printed when it made the key; read from the key
/// file named in its "already exists" refusal otherwise.
pub(crate) fn read_tailcat_client_key(
    stdout: &str,
    stderr: &str,
    read_file: impl Fn(&Path) -> Option<String>,
) -> Result<String> {
    if let Some(key) = stdout
        .lines()
        .chain(stderr.lines())
        .map(str::trim)
        .find(|line| line.starts_with("nodekey:"))
    {
        return Ok(key.to_string());
    }
    let path = stderr
        .lines()
        .chain(stdout.lines())
        .find_map(|line| {
            let (before, _) = line.split_once(" already exists")?;
            Some(PathBuf::from(strip_go_log_time(before.trim())))
        })
        .ok_or_else(|| anyhow!("tailcat didn't print this computer's client key: {stderr}"))?;
    let text = read_file(&path).ok_or_else(|| anyhow!("can't read {}", path.display()))?;
    let json: Value = serde_json::from_str(&text).context("read the tailcat client key file")?;
    json.pointer("/Public/ServerPublic")
        .and_then(Value::as_str)
        .filter(|key| key.starts_with("nodekey:"))
        .map(str::to_string)
        .ok_or_else(|| anyhow!("{} holds no public key", path.display()))
}

/// Go's `log` prefix, `2026/11/08 05:59:05 `, before the path tailcat names (which can hold spaces,
/// "Application Support" on macOS).
fn strip_go_log_time(line: &str) -> &str {
    let bytes = line.as_bytes();
    let stamped = bytes.len() > 20
        && bytes[4] == b'/'
        && bytes[7] == b'/'
        && bytes[10] == b' '
        && bytes[13] == b':'
        && bytes[16] == b':'
        && bytes[19] == b' ';
    if stamped {
        &line[20..]
    } else {
        line
    }
}

/// This computer's pairing device key (PKCS#8), made once and kept 0600 in gxserver's state.
pub fn load_or_create_device_key(paths: &GxserverPaths) -> Result<Vec<u8>> {
    let path = paths.root_dir.join("pairing").join(DEVICE_KEY_FILE);
    if let Ok(bytes) = std::fs::read(&path) {
        if EcdsaKeyPair::from_pkcs8(
            &ECDSA_P256_SHA256_ASN1_SIGNING,
            &bytes,
            &SystemRandom::new(),
        )
        .is_ok()
        {
            return Ok(bytes);
        }
    }
    let rng = SystemRandom::new();
    let pkcs8 = EcdsaKeyPair::generate_pkcs8(&ECDSA_P256_SHA256_ASN1_SIGNING, &rng)
        .map_err(|_| anyhow!("could not make a device key"))?;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).with_context(|| format!("create {}", parent.display()))?;
        crate::platform::owner_only::restrict_dir(parent);
    }
    write_private_file(&path, pkcs8.as_ref())?;
    Ok(pkcs8.as_ref().to_vec())
}

fn write_private_file(path: &Path, bytes: &[u8]) -> Result<()> {
    #[cfg(unix)]
    {
        use std::io::Write;
        use std::os::unix::fs::OpenOptionsExt;
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(path)
            .with_context(|| format!("write {}", path.display()))?;
        file.write_all(bytes)?;
        Ok(())
    }
    #[cfg(not(unix))]
    {
        use std::io::Write;
        let mut file =
            std::fs::File::create(path).with_context(|| format!("write {}", path.display()))?;
        crate::platform::owner_only::restrict_file(path);
        file.write_all(bytes)?;
        Ok(())
    }
}

fn key_pair(pkcs8: &[u8]) -> Result<EcdsaKeyPair> {
    EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_ASN1_SIGNING, pkcs8, &SystemRandom::new())
        .map_err(|_| anyhow!("this computer's device key can't be read"))
}

pub fn device_public_key(pkcs8: &[u8]) -> Result<String> {
    Ok(STANDARD.encode(key_pair(pkcs8)?.public_key().as_ref()))
}

pub fn device_sign(pkcs8: &[u8], payload: &[u8]) -> Result<String> {
    let signature = key_pair(pkcs8)?
        .sign(&SystemRandom::new(), payload)
        .map_err(|_| anyhow!("this computer's device key could not sign"))?;
    Ok(STANDARD.encode(signature.as_ref()))
}

/// Signs a trusted-manager enrollment proof (`ghostex-manager-enroll-v1`) with this computer's
/// pairing device key so another computer that already paired with this one can enroll this app's
/// door-only owner key headlessly (CDXC:Security 2026-12-17, W593 Q1836).
pub fn sign_manager_enroll(
    paths: &GxserverPaths,
    target_server_id: &str,
    new_key_id: &str,
) -> Result<Value> {
    let key = load_or_create_device_key(paths)?;
    let public_key = device_public_key(&key)?;
    let timestamp_ms = crate::security::now_ms();
    let payload = ghostex_gx_protocol::approval::manager_enroll_signing_payload(
        target_server_id,
        new_key_id,
        timestamp_ms,
    )
    .map_err(|error| anyhow!("{error}"))?;
    let signature = device_sign(&key, &payload)?;
    Ok(json!({
        "devicePublicKey": public_key,
        "timestampMs": timestamp_ms,
        "signature": signature,
    }))
}

fn platform_name() -> &'static str {
    match std::env::consts::OS {
        "macos" => "macos",
        "windows" => "windows",
        _ => "linux",
    }
}

/// Why an RPC through the tunnel has no result.
enum PostError {
    /// No answer came back (it timed out, the connection failed, or the answer was cut off).
    Unanswered(anyhow::Error),
    /// The other computer answered with a refusal.
    Refused(anyhow::Error),
}

impl From<PostError> for anyhow::Error {
    fn from(error: PostError) -> Self {
        match error {
            PostError::Unanswered(error) | PostError::Refused(error) => error,
        }
    }
}

/// Posts a gxserver RPC through the tunnel; the result, or the error's message.
fn post(local_port: u16, path: &str, params: Value, timeout: Duration) -> Result<Value> {
    Ok(post_answer(local_port, path, params, timeout)?)
}

/// [`post`], telling an answer that never came from a refusal.
fn post_answer(
    local_port: u16,
    path: &str,
    params: Value,
    timeout: Duration,
) -> std::result::Result<Value, PostError> {
    let body = json!({
        "requestId": format!("pair-computer-{}", uuid::Uuid::new_v4().simple()),
        "protocolVersion": crate::constants::GXSERVER_PROTOCOL_VERSION,
        "params": params,
    });
    let response = crate::http_agent::answering_agent()
        .post(format!("http://127.0.0.1:{local_port}{path}"))
        .header("content-type", "application/json")
        .config()
        .timeout_global(Some(timeout))
        .build()
        .send(body.to_string().as_str())
        .map_err(|error| {
            PostError::Unanswered(anyhow!("Reached the other computer, but its Ghostex did not answer ({error}). Keep its Connect a computer window open and try again."))
        })?;
    let answer: Value = crate::http_agent::read_json(response)
        .context("the other computer answered with no JSON")
        .map_err(PostError::Unanswered)?;
    if answer.get("ok") == Some(&Value::Bool(false)) {
        let message = answer
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or("The other computer refused the pairing.");
        return Err(PostError::Refused(anyhow!("{message}")));
    }
    Ok(answer.get("result").cloned().unwrap_or(answer))
}

fn free_local_port() -> Result<u16> {
    let listener = TcpListener::bind(("127.0.0.1", 0)).context("find a free local port")?;
    Ok(listener.local_addr()?.port())
}

/// `/api/pairComputer`: starts pairing this computer with the one behind `code`; answers
/// `{ pendingId, words, computerName }` once that computer shows it as Pending.
pub fn start_computer_pairing(
    paths: &GxserverPaths,
    code: ComputerPairingCode,
    add_machine: Option<AddMachine>,
) -> Result<Value> {
    start_computer_pairing_with(paths, code, add_machine, None)
}

/// A pairing that asks for a server link (GitHub #674, server_links.rs): it pairs and dials with
/// `key_file` (gxserver's own Easy Connect key for that computer, never tailcat's shared
/// `client-default`), sends no SSH key, and names this computer's server id.
#[derive(Clone, Debug)]
pub struct LinkPairing {
    pub own_server_id: String,
    pub key_file: PathBuf,
}

/// [`start_computer_pairing`], or a server link's pairing when `link` is set.
pub fn start_computer_pairing_with(
    paths: &GxserverPaths,
    code: ComputerPairingCode,
    add_machine: Option<AddMachine>,
    link: Option<LinkPairing>,
) -> Result<Value> {
    close_abandoned_pairings(Instant::now());
    let binary = crate::tailcat::resolve_client_tailcat_binary().ok_or_else(|| {
        anyhow!("Install the Easy Connect helper first (Settings > Devices > Pairing & access).")
    })?;
    let tailcat_client_key = match &link {
        Some(link) => super::computer_link_keys::make_client_key(&binary, &link.key_file)?,
        None => ensure_tailcat_client_key(&binary)?,
    };
    let key_pkcs8 = load_or_create_device_key(paths)?;
    let public_key = device_public_key(&key_pkcs8)?;
    let local_port = free_local_port()?;
    let plan = TailcatForwardPlan {
        address_blob: code.address.clone(),
        base_url: format!("http://127.0.0.1:{local_port}"),
        local_port,
        remote_port: code.port,
        // Pairing registers `client-default`, so it dials with that key; a server link pairs with
        // its own key.
        client_key: link.as_ref().map(|link| link.key_file.clone()),
    };
    let tunnel = start_tailcat_tunnel(&binary, &plan).map_err(|error| anyhow!("{error}"))?;
    let identity = super::probe_cache::cached_remote_access_identity()?;
    let mut ask = json!({
        "kind": "computer",
        "secret": code.secret,
        "deviceName": identity.computer_name,
        "platform": platform_name(),
        "tailcatClientKey": tailcat_client_key,
        "deviceKey": { "algorithm": DEVICE_KEY_ALGORITHM, "publicKey": public_key },
        "supportsPin": true,
        "supportsFullPin": true,
    });
    // This computer's own sign-in key (CDXC:RemotePairing 2026-11-14 in computer_ssh_key.rs). Without
    // one the pairing still works and this computer signs in with the saved password there.
    // A server link sends none: it never signs in there (the user's 1A, CDXC:ServerLinks
    // 2026-11-19 in server_links.rs).
    if let Some(link) = &link {
        ask["serverLink"] = json!({ "serverId": link.own_server_id });
    } else {
        match super::computer_ssh_key::load_or_create_computer_ssh_public_key(paths) {
            Ok(line) => ask["sshPublicKey"] = json!(line),
            Err(error) => {
                eprintln!("[gxserver] computer pairing: no SSH key to send ({error:#})")
            }
        }
    }
    let started = post(local_port, "/api/pairDevice", ask, ASK_TIMEOUT);
    let started = match started {
        Ok(started) => started,
        Err(error) => {
            tunnel.stop();
            return Err(error);
        }
    };
    let (Some(pending_id), Some(words)) = (
        started.get("pendingId").and_then(Value::as_str),
        started.get("words").and_then(Value::as_array),
    ) else {
        tunnel.stop();
        bail!("Update Ghostex on the other computer to 11.1.0 or later, then try again.");
    };
    let words: Vec<String> = words
        .iter()
        .filter_map(|word| word.as_str().map(str::to_string))
        .collect();
    let expected_pin = match_pin(&code.secret, &public_key);
    let remote_pin = started
        .get("pin")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|pin| !pin.is_empty())
        .map(str::to_string);
    // Verify the PIN when the remote computer supports PINs (Q1837), and always verify the
    // matching digest against what we derived locally from the code's secret and our key.
    if let Some(pin) = &remote_pin {
        if !is_same_pin(&expected_pin, pin) {
            tunnel.stop();
            bail!("The other computer showed a different PIN from this one, so pairing stopped. Show a new code there and try again.");
        }
    }
    if words != match_words(&code.secret, &public_key) {
        tunnel.stop();
        bail!("The other computer showed a different verification code from this one, so pairing stopped. Show a new code there and try again.");
    }
    let computer_name = started
        .get("computerName")
        .and_then(Value::as_str)
        .filter(|name| !name.is_empty())
        .unwrap_or(&code.name)
        .to_string();
    outgoing()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(
            pending_id.to_string(),
            OutgoingPairing {
                tunnel,
                local_port,
                key_pkcs8,
                last_timestamp_ms: 0,
                computer_name: computer_name.clone(),
                address: code.address.clone(),
                gxserver_port: code.port,
                add_machine,
                unanswered_since: None,
                last_asked: Instant::now(),
            },
        );
    let mut answer = json!({
        "pendingId": pending_id,
        "pin": remote_pin,
        "words": words,
        "computerName": computer_name,
    });
    if link.is_some() {
        // What the other computer pinned and tells back (server_links.rs `door_link_offer`); an
        // older computer says nothing, and the caller stops.
        for key in ["serverLink", "serverId", "deviceKey"] {
            if let Some(value) = started.get(key) {
                answer[key] = value.clone();
            }
        }
    }
    Ok(answer)
}

/// `/api/computerPairingStatus`: asks the other computer, signed, where the pairing stands;
/// `{ status: "pending" | "approved" | "denied" | "expired" | "unreachable", computerName }`
/// (`unreachable`: no answer for [`UNANSWERED_LIMIT`]). The tunnel closes once it is over.
pub fn computer_pairing_status(paths: &GxserverPaths, pending_id: &str) -> Result<Value> {
    let (local_port, key_pkcs8, timestamp_ms, computer_name, address, gxserver_port, add_machine) = {
        let mut map = outgoing()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let Some(pairing) = map.get_mut(pending_id) else {
            return Ok(json!({ "status": "expired" }));
        };
        let timestamp_ms = crate::security::now_ms().max(pairing.last_timestamp_ms + 1);
        pairing.last_timestamp_ms = timestamp_ms;
        pairing.last_asked = Instant::now();
        (
            pairing.local_port,
            pairing.key_pkcs8.clone(),
            timestamp_ms,
            pairing.computer_name.clone(),
            pairing.address.clone(),
            pairing.gxserver_port,
            pairing.add_machine.clone(),
        )
    };
    let signature = device_sign(
        &key_pkcs8,
        &pairing_status_payload(pending_id, timestamp_ms),
    )?;
    let answer = match post_answer(
        local_port,
        "/api/pairingStatus",
        json!({ "pendingId": pending_id, "timestampMs": timestamp_ms, "signature": signature }),
        STATUS_ASK_TIMEOUT,
    ) {
        Err(PostError::Unanswered(error)) => {
            return Ok(unanswered_status(pending_id, &computer_name, &error))
        }
        answered => {
            if let Some(pairing) = outgoing()
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .get_mut(pending_id)
            {
                pairing.unanswered_since = None;
            }
            answered.map_err(anyhow::Error::from)
        }
    };
    let status = match &answer {
        Ok(answer) => answer
            .get("status")
            .and_then(Value::as_str)
            .unwrap_or("expired")
            .to_string(),
        Err(_) => "failed".to_string(),
    };
    if status == "approved" {
        record_paired_computer(paths, &address, &computer_name, gxserver_port);
        super::computer_link_keys::forget_computer_link_keys(paths, &address);
    }
    if status != "pending" {
        cancel_computer_pairing(pending_id);
    }
    let answer = answer?;
    let ssh_key_installed = answer.get("sshKeyInstalled").and_then(Value::as_bool) == Some(true);
    // The other computer for this computer's desktop to add (the HTTP route hands it over).
    let add_machine = add_machine.filter(|_| status == "approved").map(|machine| {
        json!({
            "name": computer_name,
            "easyConnectAddress": address,
            "sshUser": answer.get("user").and_then(Value::as_str).unwrap_or(&machine.user),
            "sshPort": machine.ssh_port,
            "sshKeyInstalled": ssh_key_installed,
            "askingKey": machine.asking_key,
        })
    });
    let mut result = json!({
        "status": status,
        "computerName": computer_name,
        "deviceId": answer.get("deviceId"),
        // The other computer wrote this computer's key (Ghostex from 2026-11-14): it signs in with
        // it, and needs no password there. Absent, it signs in with that computer's SSH login.
        "sshKeyInstalled": ssh_key_installed,
        "user": answer.get("user"),
        "addMachine": add_machine,
        // That computer's terminal let this one in while only its own app owned it: this
        // computer may now ask to manage it (CDXC:Security 2026-11-17 DECISION at
        // `terminal_may_approve` in security/policy.rs). Older computers don't say.
        "looksAfter": answer.get("looksAfter").and_then(Value::as_bool) == Some(true),
        // Its one-time secret for that ask, handed to the app once (this answer is the last:
        // the pairing is forgotten above) and proven through the app's SSH login there.
        "handover": answer.get("handover").and_then(Value::as_str),
        // Let in by that computer's terminal: only the tunnel, so the app signs in with the
        // user's own SSH login there.
        "tunnelOnly": answer.get("tunnelOnly").and_then(Value::as_bool) == Some(true),
    });
    // A server link's outcome there: `linked`, or `notLinked` with why (server_links.rs); other
    // pairings' answers stay exactly as before.
    for key in ["serverLink", "serverLinkReason"] {
        if let Some(value) = answer.get(key) {
            result[key] = value.clone();
        }
    }
    Ok(result)
}

/// A status ask went unanswered: `pending` while the next ask may still get the answer, then
/// `unreachable` (the pairing ends here; it may have been approved there).
fn unanswered_status(pending_id: &str, computer_name: &str, error: &anyhow::Error) -> Value {
    let gave_up = outgoing()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_mut(pending_id)
        .is_none_or(|pairing| {
            pairing
                .unanswered_since
                .get_or_insert_with(Instant::now)
                .elapsed()
                >= UNANSWERED_LIMIT
        });
    if !gave_up {
        return json!({ "status": "pending", "computerName": computer_name });
    }
    eprintln!(
        "[gxserver] computer pairing: {computer_name} stopped answering for {} s ({error:#})",
        UNANSWERED_LIMIT.as_secs()
    );
    cancel_computer_pairing(pending_id);
    json!({ "status": "unreachable", "computerName": computer_name })
}

/// The computers this one paired with through Easy Connect (pairing v2), kept in
/// `<gxserver state>/security/computer-pairings.json`.
const PAIRED_COMPUTERS_FILE: &str = "computer-pairings.json";

/// One computer this one paired with: its Easy Connect address, its name, and when (ms).
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PairedComputer {
    pub address: String,
    pub computer_name: String,
    pub paired_at_ms: i64,
    /// Its gxserver port behind Easy Connect; absent on pairings recorded before 2026-11-10.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gxserver_port: Option<u16>,
}

/*
CDXC:Security 2026-11-08 FIX:
User (GitHub #495, 11.1.1): "a re-paired computer must count as paired: decide 'paired again' from
the pairing itself ..., not from an address change". Pairing again with a computer keeps its Easy
Connect address (the address follows that computer's own key), so the pair-again notice, which
looked for a new address, showed it as Needs pairing again. This computer now records each pairing
the other computer approved, by that address, and the notice counts the entry as paired again
when a pairing with its address was recorded after the update.
*/
fn paired_computers_path(paths: &GxserverPaths) -> std::path::PathBuf {
    paths.root_dir.join("security").join(PAIRED_COMPUTERS_FILE)
}

/// The pairings recorded so far (an unreadable file reads as none).
pub fn read_paired_computers(paths: &GxserverPaths) -> Vec<PairedComputer> {
    std::fs::read_to_string(paired_computers_path(paths))
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default()
}

/// Records that the computer at `address` approved this one, replacing an older record for it.
fn record_paired_computer(
    paths: &GxserverPaths,
    address: &str,
    computer_name: &str,
    gxserver_port: u16,
) {
    let mut paired: Vec<PairedComputer> = read_paired_computers(paths)
        .into_iter()
        .filter(|entry| entry.address != address)
        .collect();
    paired.push(PairedComputer {
        address: address.to_string(),
        computer_name: computer_name.to_string(),
        paired_at_ms: chrono::Utc::now().timestamp_millis(),
        gxserver_port: Some(gxserver_port),
    });
    let path = paired_computers_path(paths);
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let _ = std::fs::write(
        &path,
        serde_json::to_vec_pretty(&paired).unwrap_or_default(),
    );
}

/// `/api/cancelComputerPairing`: stops waiting and closes the tunnel (the other computer's request
/// lapses by itself).
pub fn cancel_computer_pairing(pending_id: &str) {
    if let Some(pairing) = outgoing()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .remove(pending_id)
    {
        pairing.tunnel.stop();
    }
}

/// Stops every open outgoing pairing tunnel on `gxserver` shutdown.
pub(crate) fn stop_all() {
    let active: Vec<OutgoingPairing> = outgoing()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .drain()
        .map(|(_, pairing)| pairing)
        .collect();
    for pairing in active {
        pairing.tunnel.stop();
    }
}
