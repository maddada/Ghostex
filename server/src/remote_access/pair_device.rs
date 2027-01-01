use std::sync::Mutex;
use std::time::{Duration, Instant};

use anyhow::Result;
use base64::{engine::general_purpose::STANDARD, Engine};
use ghostex_gx_protocol::approval::{
    ApprovalRequester, ApprovalStatus, ApproverKey, ApproverKeyAlgorithm, ApproverPresence,
    SensitiveAction,
};
use ghostex_gx_protocol::pairing::{
    device_token_renew_payload, pairing_cancel_payload, pairing_match_pin, pairing_match_words,
    pairing_pin_input, pairing_status_payload, pairing_words_input, pin_for_asker, DeviceKey,
    PairingStatus, DEVICE_KEY_ALGORITHM,
};
use rusqlite::Connection;
use serde::Deserialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use crate::auth::{
    hash_device_api_token, mint_device_api_token, DeviceApiTokens, DEVICE_API_TOKEN_TTL,
};
use crate::logging::{GxserverLogInput, GxserverLogger, LogLevel};
use crate::paths::GxserverPaths;
use crate::security::{
    approver_key_id, now_ms, ActionRequest, ApproverKeys, Principal, SecurityEvent, SecurityState,
};
use crate::tailcat::TailcatRuntime;

pub use super::authorized_keys::{append_authorized_key, remove_authorized_key};
use super::authorized_keys::{
    parse_ssh_public_key, AdministratorApprovalDeclined, ParsedSshPublicKey,
};
use super::identity::read_remote_access_identity;
use super::pairing_code::{
    hash_remote_pairing_secret, FinishFailure, PendingPairing, PendingState, RemotePairingRuntime,
};
use super::repository::{
    now_iso, PairedDeviceStatus, RemotePairedDeviceRecord, RemotePairingRepository, StoredDeviceKey,
};

/*
CDXC:RemotePairing 2026-09-03:
`/api/pairDevice` is the one unauthenticated endpoint on the local listener:
the phone reaches it through the Easy Connect tunnel before it has any
credential, and the one-time secret in the QR is the whole gate. That is why
every attempt, valid or not, counts against a small per-process window,
why the secret is compared only by hash, and why it is consumed the moment a
key is written so the same QR cannot register a second device.

CDXC:RemotePairing 2026-11-08 DECISION:
User (GitHub #495, Q1721 "device keys + pending + match"): the secret alone no longer pairs
anything. `/api/pairDevice` takes the phone's own device key with the secret, consumes the secret
and makes the phone Pending: no SSH key is written and no token issued. gxserver works out three
words from the secret and the device key and shows them on the computer and on the phones
already paired, where an approval request (`pairingApproveDevice`) waits for the owner's signed
approval; the phone works out the same words itself. The phone asks `/api/pairingStatus`, signing
each ask with its device key, and the ask that finds the request approved spends the approval and
finishes the pairing: the SSH key line (restricted, see authorized_keys.rs), the device row with its
key, and a device token bound to that key. A leaked QR or an agent that read the code gets a
Pending entry with words that match no phone in the owner's hand, and nothing else.
SEE-ALSO: packages/gx-protocol/src/pairing.rs (words and signed payloads),
apps/mobile/app/src/machines/pairing.ts (the phone's side).
*/
/*
CDXC:Security 2026-12-17 DECISION:
User (W593, Q1837 "4 letters + numbers (K7M4, no 0/O/1/I/L)"): replace word codes with 4-char
unambiguous alphanumeric PINs paired with tighter server protections: 3-minute expiry, max 3
attempts per 15 minutes, and 15-minute lockout after 3 denials/failures.
*/
pub const PAIR_DEVICE_ATTEMPT_LIMIT: usize = 3;
pub const PAIR_DEVICE_ATTEMPT_WINDOW: Duration = Duration::from_secs(15 * 60);
pub const PAIR_DEVICE_LOCKOUT_THRESHOLD: usize = 3;
pub const PAIR_DEVICE_LOCKOUT_DURATION: Duration = Duration::from_secs(15 * 60);

/// Error code the client detects as "this code has expired" (it matches on
/// the substring `expired`), returned for an unknown, used, or expired secret.
pub const PAIR_DEVICE_CODE_EXPIRED_ERROR: &str = "pairingCodeExpired";
pub const PAIR_DEVICE_RATE_LIMITED_ERROR: &str = "pairingRateLimited";
/// The computer's administrator prompt was declined (Windows administrator
/// accounts). The phone shows the message; it must never contain "expired".
pub const PAIR_DEVICE_APPROVAL_DECLINED_ERROR: &str = "pairingApprovalDeclined";
/// The tailcat key a pairing names is another paired device's (`PairDeviceError::KeyHeldByAnotherDevice`).
pub const PAIR_DEVICE_KEY_HELD_ERROR: &str = "pairingKeyHeldByAnotherDevice";
/// The phone's app is older than pairing v2 (it sent no device key). Must never contain "expired".
pub const PAIR_DEVICE_NEEDS_UPDATE_ERROR: &str = "pairingNeedsAppUpdate";
/// A signed pairing or renewal ask whose signature or time didn't check out.
pub const PAIRING_SIGNATURE_ERROR: &str = "pairingSignatureRejected";

/// How long a pairing approved without a click waits for the phone's first ask.
pub const PRE_APPROVED_PAIRING_TTL_MS: u64 = 2 * 60 * 1000;

/// How far a signed ask's timestamp may be from this computer's clock.
pub const SIGNED_ASK_CLOCK_SKEW_MS: u64 = 5 * 60 * 1000;
/// At most this many phones wait for approval at once.
pub const PENDING_PAIRING_LIMIT: usize = 4;
/// A finished pairing's answer is kept this long, so a phone whose first reply was lost gets the
/// same answer when it asks again (with a fresh signature).
pub const FINISHED_PAIRING_RETENTION_MS: u64 = 2 * 60 * 1000;

const DEVICE_NAME_MAX_CHARS: usize = 80;
const PLATFORM_MAX_CHARS: usize = 32;

static PAIR_DEVICE_ATTEMPTS: Mutex<Vec<Instant>> = Mutex::new(Vec::new());
static PAIR_DEVICE_FAILURES: Mutex<Vec<Instant>> = Mutex::new(Vec::new());
static PAIR_DEVICE_LOCKED_UNTIL: Mutex<Option<Instant>> = Mutex::new(None);

/// Records a failed pairing attempt (bad/expired secret) or a denied pairing approval.
/// Three failures/denials within 15 minutes trigger a 15-minute pairing lockout (Q1837).
pub fn record_pair_device_failure_or_denial() {
    let now = Instant::now();
    let mut failures = PAIR_DEVICE_FAILURES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    failures.retain(|at| now.duration_since(*at) < PAIR_DEVICE_ATTEMPT_WINDOW);
    failures.push(now);
    if failures.len() >= PAIR_DEVICE_LOCKOUT_THRESHOLD {
        *PAIR_DEVICE_LOCKED_UNTIL
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) =
            Some(now + PAIR_DEVICE_LOCKOUT_DURATION);
        failures.clear();
    }
}

/// Forgets the attempts and lockouts so far: tests that pair several phones run past the limit.
#[cfg(test)]
pub(crate) fn forget_pair_device_attempts() {
    PAIR_DEVICE_ATTEMPTS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .clear();
    PAIR_DEVICE_FAILURES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .clear();
    *PAIR_DEVICE_LOCKED_UNTIL
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner()) = None;
}

/// A phone's approver key (its Face ID / fingerprint-locked key, GitHub #495 Phase 2), sent with
/// its pairing so approving the device also lets it approve requests.
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PairingApproverKey {
    pub algorithm: ApproverKeyAlgorithm,
    pub public_key: String,
    pub presence: ApproverPresence,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PairDeviceParams {
    pub secret: String,
    pub device_name: String,
    pub platform: String,
    /// The phone's SSH key, or a computer's own key from `computer_ssh_key.rs` (a computer on
    /// Ghostex before 2026-11-14 sends none and signs in with its saved SSH login).
    #[serde(default)]
    pub ssh_public_key: String,
    /// `phone` (the default) or `computer`.
    #[serde(default)]
    pub kind: PairingDeviceKind,
    #[serde(default)]
    pub tailcat_client_key: Option<String>,
    /// The key of its own the phone will dial this computer with, beside the one above
    /// (CDXC:RemotePairing 2027-01-01 in `finish_pairing`). Older phones send none.
    #[serde(default)]
    pub tailcat_link_key: Option<String>,
    /// Pairing v2: the phone's device key. A phone without one is too old to pair.
    #[serde(default)]
    pub device_key: Option<DeviceKey>,
    #[serde(default)]
    pub approver_key: Option<PairingApproverKey>,
    /// A computer asking for a server link (`ghostex computers add`, GitHub #674): its own gxserver
    /// server id. Phones never send it, and a phone's is dropped.
    #[serde(default)]
    pub server_link: Option<ServerLinkAsk>,
    /// True when the calling phone or computer displays match PINs, of four characters at least.
    /// Legacy 11.2.1+ phones omit this and continue using match words.
    #[serde(default)]
    pub supports_pin: bool,
    /// It displays all six (CDXC:Security 2026-12-26 DECISION in packages/gx-protocol/src/pairing.rs).
    #[serde(default)]
    pub supports_full_pin: bool,
}

/// What a computer asking for a server link says about itself.
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerLinkAsk {
    pub server_id: String,
}

/// The end of a server link's approval summary (`approval_action`), which
/// `ghostex_gx_protocol::plain_ask` reads to say what Approve lets the computer's agents do.
pub const SERVER_LINK_SUMMARY_TAIL: &str = ghostex_gx_protocol::plain_ask::SERVER_LINK_SUMMARY_TAIL;

/*
CDXC:RemotePairing 2026-11-14 DECISION:
User (GitHub #495): "Computers connecting through Easy Connect must not need their key added by hand under Advanced: give them the same flow as phones." A computer pairs like a phone (the Connect a computer window's code, its own device key, Pending with three matching words, the owner's approval). The approval puts its tailcat client key on the Easy Connect allow-list and, since the user's Q3 on the Easy Connect page ("Key first, password fallback": "computers connected with Easy Connect sign in with a key from pairing, like the phone does"), writes the SSH key it sent as a `ghostex-paired:` line with the phone's restrictions, so it signs in without a password; the answer says `sshKeyInstalled`. A computer that sends no key (Ghostex before 2026-11-14) keeps signing in with its saved SSH login. It reaches gxserver through the connected-computer grants, so no device token is issued (a device token is a phone's). Revoking it takes the key off the allow-list and its line out of authorized_keys. Supersedes the 2026-11-08 rule that a computer gets no SSH key line.
SEE-ALSO: server/src/remote_access/computer_pairing.rs (the connecting computer's side), server/src/remote_access/computer_ssh_key.rs (its key).
*/
#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum PairingDeviceKind {
    #[default]
    Phone,
    Computer,
}

/// What `/api/pairDevice` answers: the phone is Pending.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PairingStarted {
    pub pending_id: String,
    pub pin: String,
    pub words: Vec<String>,
    pub expires_at_ms: u64,
    pub user: String,
    pub computer_name: String,
    /// For a computer that asked for a server link: what this computer pins it to and tells it
    /// back (`serverLink`, `serverId`, `deviceKey`), so the asking computer pins this one too.
    pub server_link: Option<Value>,
    /// The link back of a server link this computer's owner already approved with the same click
    /// as the link's first card (`/api/approveServerLinkBack`): approved as it was made, so its ask
    /// is no waiting request (no `pairing.request` entry, no "waiting for your approval" push).
    pub approved_now: bool,
}

#[derive(Debug)]
pub enum PairDeviceError {
    /// Too many attempts in the current window.
    RateLimited,
    /// Unknown, already used, or expired secret.
    CodeExpired,
    /// Malformed request body.
    BadRequest(String),
    /// The phone sent no device key: its app predates pairing v2.
    NeedsAppUpdate,
    /// A signed ask whose signature or timestamp didn't check out.
    BadSignature(String),
    /// The Windows administrator prompt for the keys file was declined.
    ApprovalDeclined,
    /// The tailcat key the request names belongs to another paired device (another device key):
    /// the request cannot be that device (`paired_devices::tailcat_key_held_by_another_device`).
    /// `name` and `paired` (the day, as Settings > Devices words it) say which entry holds it, so
    /// the user removes the right one. Only a caller that spent a valid code gets this far.
    KeyHeldByAnotherDevice {
        name: String,
        paired: String,
    },
    Internal(anyhow::Error),
}

impl From<anyhow::Error> for PairDeviceError {
    fn from(error: anyhow::Error) -> Self {
        Self::Internal(error)
    }
}

pub fn parse_pair_device_params(body: &Value) -> Result<PairDeviceParams, PairDeviceError> {
    let params: PairDeviceParams = serde_json::from_value(body.clone()).map_err(|error| {
        PairDeviceError::BadRequest(format!("Invalid pairDevice params: {error}"))
    })?;
    let device_name = params.device_name.trim().to_string();
    if device_name.is_empty() {
        return Err(PairDeviceError::BadRequest(
            "deviceName is empty.".to_string(),
        ));
    }
    if device_name.chars().count() > DEVICE_NAME_MAX_CHARS {
        return Err(PairDeviceError::BadRequest(format!(
            "deviceName must be at most {DEVICE_NAME_MAX_CHARS} characters."
        )));
    }
    if device_name.chars().any(char::is_control) {
        return Err(PairDeviceError::BadRequest(
            "deviceName must be one line of text.".to_string(),
        ));
    }
    let platform = params.platform.trim().to_string();
    if platform.is_empty() || platform.chars().count() > PLATFORM_MAX_CHARS {
        return Err(PairDeviceError::BadRequest(
            "platform is invalid.".to_string(),
        ));
    }
    if params.secret.trim().is_empty() {
        return Err(PairDeviceError::BadRequest("secret is empty.".to_string()));
    }
    let tailcat_client_key = params
        .tailcat_client_key
        .map(|key| key.trim().to_string())
        .filter(|key| !key.is_empty());
    // It goes onto tailcat's `--allow` list, where a malformed key stops the helper for everyone.
    if tailcat_client_key
        .as_deref()
        .is_some_and(|key| !is_tailcat_client_public_key(key))
    {
        return Err(PairDeviceError::BadRequest(
            "tailcatClientKey must be a nodekey: public key.".to_string(),
        ));
    }
    // Only a phone's, and only beside the key it pairs with.
    let tailcat_link_key = params
        .tailcat_link_key
        .map(|key| key.trim().to_string())
        .filter(|key| !key.is_empty())
        .filter(|key| {
            params.kind == PairingDeviceKind::Phone
                && tailcat_client_key
                    .as_deref()
                    .is_some_and(|client_key| client_key != key)
        });
    if tailcat_link_key
        .as_deref()
        .is_some_and(|key| !is_tailcat_client_public_key(key))
    {
        return Err(PairDeviceError::BadRequest(
            "tailcatLinkKey must be a nodekey: public key.".to_string(),
        ));
    }
    if params.kind == PairingDeviceKind::Computer && tailcat_client_key.is_none() {
        return Err(PairDeviceError::BadRequest(
            "A computer must send its tailcatClientKey: that key is what pairing lets in."
                .to_string(),
        ));
    }
    let Some(device_key) = params.device_key else {
        return Err(PairDeviceError::NeedsAppUpdate);
    };
    let device_key = DeviceKey {
        algorithm: device_key.algorithm.trim().to_string(),
        public_key: device_key.public_key.trim().to_string(),
    };
    validate_device_key(&device_key)?;
    let server_link = match params.kind {
        PairingDeviceKind::Phone => None,
        PairingDeviceKind::Computer => params
            .server_link
            .map(|link| ServerLinkAsk {
                server_id: link.server_id.trim().to_string(),
            })
            .map(|link| {
                if crate::connected_computers::is_server_id(&link.server_id) {
                    Ok(link)
                } else {
                    Err(PairDeviceError::BadRequest(
                        "serverLink.serverId is not a gxserver server id.".to_string(),
                    ))
                }
            })
            .transpose()?,
    };
    Ok(PairDeviceParams {
        secret: params.secret.trim().to_string(),
        device_name,
        platform,
        // A computer's key is optional: one from before 2026-11-14 signs in with its own login. A
        // server link never gets one (the user's 1A on Fable 5.2's review, CDXC:ServerLinks
        // 2026-11-19 in server_links.rs): only the Easy Connect tunnel and its agents' grant.
        ssh_public_key: if server_link.is_some() {
            String::new()
        } else {
            params.ssh_public_key
        },
        server_link,
        kind: params.kind,
        tailcat_client_key,
        tailcat_link_key,
        device_key: Some(device_key),
        // Approver keys are phones' (Face ID / fingerprint); a computer's desktop enrolls its own.
        approver_key: match params.kind {
            PairingDeviceKind::Phone => params.approver_key,
            PairingDeviceKind::Computer => None,
        },
        supports_pin: params.supports_pin,
        supports_full_pin: params.supports_full_pin,
    })
}

/// A device key must be a P-256 public key: the 65-byte uncompressed point, base64 standard.
fn validate_device_key(key: &DeviceKey) -> Result<Vec<u8>, PairDeviceError> {
    if key.algorithm != DEVICE_KEY_ALGORITHM {
        return Err(PairDeviceError::BadRequest(format!(
            "deviceKey.algorithm must be {DEVICE_KEY_ALGORITHM}."
        )));
    }
    let bytes = STANDARD.decode(&key.public_key).map_err(|_| {
        PairDeviceError::BadRequest("deviceKey.publicKey is not base64.".to_string())
    })?;
    if bytes.len() != 65 || bytes[0] != 0x04 {
        return Err(PairDeviceError::BadRequest(
            "deviceKey.publicKey must be an uncompressed P-256 point.".to_string(),
        ));
    }
    Ok(bytes)
}

/// `nodekey:` and 64 lowercase hex digits, the form tailcat prints and reads.
pub(crate) fn is_tailcat_client_public_key(key: &str) -> bool {
    key.strip_prefix("nodekey:").is_some_and(|hex| {
        hex.len() == 64
            && hex
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
    })
}

/// Devices whose pairing still waits for the owner: a denied one stays until its device asks
/// (so it hears "denied") but no longer counts.
fn waiting_for_approval(pairing_runtime: &RemotePairingRuntime, security: &SecurityState) -> usize {
    let now = now_ms();
    pairing_runtime
        .list_waiting(now)
        .iter()
        .filter(|device| {
            security
                .approvals
                .read(&device.approval_id, &Principal::Anonymous, now)
                .is_some_and(|request| request.status == ApprovalStatus::Pending)
        })
        .count()
}

/// The three legacy match words for a QR's nonce and a phone's device key (11.2.1+ phones).
pub fn match_words(nonce: &str, device_public_key: &str) -> Vec<String> {
    let digest = Sha256::digest(pairing_words_input(nonce, device_public_key));
    pairing_match_words(&digest)
        .into_iter()
        .map(str::to_string)
        .collect()
}

/// The match PIN for a nonce and a device public key.
pub fn match_pin(nonce: &str, device_public_key: &str) -> String {
    let digest = Sha256::digest(pairing_pin_input(nonce, device_public_key));
    pairing_match_pin(&digest)
}

/// [`match_pin`], as long as the device that asks shows it (four where it shows only words, which
/// is then never shown).
fn asker_pin(params: &PairDeviceParams, nonce: &str, device_public_key: &str) -> String {
    let pin = match_pin(nonce, device_public_key);
    pin_for_asker(&pin, true, params.supports_full_pin)
        .unwrap_or_default()
        .to_string()
}

/// Checks a device key's ASN.1 DER P-256 signature (base64) over `payload`.
pub fn verify_device_signature(public_key_b64: &str, payload: &[u8], signature_b64: &str) -> bool {
    use ring::signature::{UnparsedPublicKey, ECDSA_P256_SHA256_ASN1};
    let (Ok(public_key), Ok(signature)) = (
        STANDARD.decode(public_key_b64),
        STANDARD.decode(signature_b64.trim()),
    ) else {
        return false;
    };
    UnparsedPublicKey::new(&ECDSA_P256_SHA256_ASN1, &public_key)
        .verify(payload, &signature)
        .is_ok()
}

fn timestamp_is_fresh(timestamp_ms: u64, now_ms: u64) -> bool {
    timestamp_ms.abs_diff(now_ms) <= SIGNED_ASK_CLOCK_SKEW_MS
}

/// What the owner approves: the action, the pending entry, and every fact about the phone, so
/// the signature can't be spent on another phone.
fn approval_action(
    pending_id: &str,
    params: &PairDeviceParams,
    key_id: &str,
    fingerprint: &str,
    pin: &str,
    words: &[String],
    approver_key_id: Option<&str>,
    over_ssh: bool,
) -> ActionRequest {
    let use_pin = params.supports_pin || params.supports_full_pin;
    let check_phrase = if use_pin {
        format!("PIN: {pin}")
    } else {
        format!("the same three words: {}", words.join(" · "))
    };
    // The name is the device's own; say so, since gxserver didn't write it.
    let (summary, detail) = match params.kind {
        PairingDeviceKind::Phone if over_ssh => (
            format!(
                "Pair {} that calls itself \"{}\" and signs in over SSH",
                match params.platform.to_ascii_lowercase().as_str() {
                    "ios" => "an iPhone",
                    "android" => "an Android phone",
                    _ => "a phone",
                },
                params.device_name
            ),
            if params.tailcat_client_key.is_some() {
                format!(
                    "Approve only if the phone shows {check_phrase}. It already works here through its own SSH login; approving also lets it connect through Easy Connect from any network when Tailscale is off, until you remove it in Settings › Devices."
                )
            } else {
                format!(
                    "Approve only if the phone shows {check_phrase}. It already works here through its own SSH login (reading, replying, Stop and typing); approving also lets it approve requests with Face ID and answer secret requests, until you remove it in Settings › Devices."
                )
            },
        ),
        PairingDeviceKind::Phone => (
            format!(
                "Pair a new {} device that calls itself \"{}\" with this computer",
                params.platform, params.device_name
            ),
            format!(
                "Approve only if the phone shows {check_phrase}. Approving lets it use this computer's Ghostex and sign in over SSH until you remove it."
            ),
        ),
        PairingDeviceKind::Computer if params.server_link.is_some() => (
            format!(
                "Let a {} computer that calls itself \"{}{SERVER_LINK_SUMMARY_TAIL}",
                params.platform, params.device_name
            ),
            format!(
                "Approve only if that computer shows {check_phrase}. Approving lets it reach this computer through Easy Connect and lets the agents on it start, message and read agents here (a server link), and the two computers keep your synced settings the same (Settings › Sync); it gets no sign-in to this computer. {}{}. It stays until you remove it in Settings › Devices.",
                ghostex_gx_protocol::plain_ask::SERVER_LINK_SERVER_ID,
                params.server_link.as_ref().map(|link| link.server_id.as_str()).unwrap_or_default()
            ),
        ),
        PairingDeviceKind::Computer => (
            format!(
                "Let a {} computer that calls itself \"{}\" connect through Easy Connect",
                params.platform, params.device_name
            ),
            if params.ssh_public_key.trim().is_empty() {
                format!(
                    "Approve only if that computer shows {check_phrase}. Approving lets its Easy Connect tunnel reach this computer; it still needs this computer's SSH login to sign in."
                )
            } else {
                format!(
                    "Approve only if that computer shows {check_phrase}. Approving lets it open your chats and terminals here through Easy Connect, signing in with its own key, until you remove it in Settings › Devices."
                )
            },
        ),
    };
    // The same device asking again (a new QR scan, or Ask again) replaces its waiting request.
    let mut req = ActionRequest::new(SensitiveAction::PairingApproveDevice, summary)
        .target(pending_id)
        .replaces(format!("device:{key_id}"))
        .detail(detail)
        .pending_ttl(crate::security::PAIRING_PENDING_TTL_MS)
        .params(json!({
            "pendingId": pending_id,
            "kind": match params.kind {
                PairingDeviceKind::Phone => "phone",
                PairingDeviceKind::Computer => "computer",
            },
            "deviceName": params.device_name,
            "platform": params.platform,
            "deviceKeyId": key_id,
            "sshKeyFingerprint": fingerprint,
            "tailcatClientKey": params.tailcat_client_key,
            "approverKeyId": approver_key_id,
            "pin": pin,
            "words": words,
            "overSsh": over_ssh,
            // What the owner approves includes the link and the server id it is pinned to
            // (CDXC:ServerLinks 2026-12-05 in server_links.rs), so a plain pairing can't become one.
            "serverLink": params.server_link.as_ref().map(|link| link.server_id.clone()),
        }));
    // What the owner approves names this key too; an older phone's request stays as it was.
    if let (Some(link_key), Some(params)) = (&params.tailcat_link_key, req.params.as_object_mut()) {
        params.insert("tailcatLinkKey".to_string(), json!(link_key));
    }
    if use_pin {
        req = req.pin(pin);
    }
    // A server link's computer never signs in here, so it doesn't connect back that way.
    if params.server_link.is_none() {
        req.asking_key = Some(key_id.to_owned());
    }
    req
}

/// `/api/pairDevice`: consumes the QR's secret and makes the phone Pending.
pub fn begin_pairing(
    db: &Connection,
    pairing_runtime: &RemotePairingRuntime,
    security: &SecurityState,
    mut params: PairDeviceParams,
    paths: &GxserverPaths,
    own_server_id: &str,
) -> Result<PairingStarted, PairDeviceError> {
    record_pair_device_attempt()?;
    let fingerprint = match params.kind {
        PairingDeviceKind::Phone => parse_ssh_public_key(&params.ssh_public_key)
            .map_err(|error| PairDeviceError::BadRequest(format!("{error:#}")))?
            .fingerprint(),
        PairingDeviceKind::Computer if params.ssh_public_key.trim().is_empty() => String::new(),
        PairingDeviceKind::Computer => parse_ssh_public_key(&params.ssh_public_key)
            .map_err(|error| PairDeviceError::BadRequest(format!("sshPublicKey: {error:#}")))?
            .fingerprint(),
    };
    let device_key = params
        .device_key
        .clone()
        .ok_or(PairDeviceError::NeedsAppUpdate)?;
    let device_key_bytes = validate_device_key(&device_key)?;
    let approver_key = params
        .approver_key
        .as_ref()
        .map(|key| {
            // Checked the way enrollment checks it, so approval can't fail on a bad key later.
            ApproverKeys::default()
                .insert(ApproverKey {
                    key_id: String::new(),
                    device_id: String::new(),
                    label: params.device_name.clone(),
                    platform: params.platform.clone(),
                    algorithm: key.algorithm.clone(),
                    public_key: key.public_key.trim().to_string(),
                    presence: key.presence.clone(),
                    added_at_ms: 0,
                })
                .map_err(|error| PairDeviceError::BadRequest(format!("approverKey: {error}")))
        })
        .transpose()?;
    if waiting_for_approval(pairing_runtime, security) >= PENDING_PAIRING_LIMIT {
        return Err(PairDeviceError::RateLimited);
    }

    /*
    CDXC:RemotePairing 2026-09-03:
    The secret is taken (validated and deleted in one statement) BEFORE anything
    else happens: if two registrations race on the same code, exactly one
    deletes the row and the other sees "expired".
    */
    let repository = RemotePairingRepository::new(db);
    let secret_hash = hash_remote_pairing_secret(&params.secret);
    /*
    CDXC:ServerLinks 2026-12-03 DECISION:
    User (after pairing a fresh headless Linux server took 30 minutes): "`ghostex computers add` preflight: check whether the target has an owner before asking for an approval that can't succeed, and suggest the app route straight away." A server link is let in only by an Approve on one of this computer's owner devices (`link_approval` in server_links.rs), and a computer with no owner device has none, so its card could only be refused after the click. It is refused here instead, before any card, with the words that say what to do (`no_owner_refusal`). Only a caller holding a live code hears it, and the code is not spent, so the same code still works in Connect a Computer.
    */
    if params.server_link.is_some() && !security.has_owner_device() {
        let holds_code =
            pairing_runtime.holds_bound_secret(&secret_hash, &device_key.public_key, now_ms())
                || repository
                    .find_valid_secret(&secret_hash, &now_iso())?
                    .is_some();
        if !holds_code {
            return Err(PairDeviceError::CodeExpired);
        }
        let here = read_remote_access_identity()?.computer_name;
        return Err(PairDeviceError::BadRequest(
            super::server_links::no_owner_refusal(&here, &params.device_name),
        ));
    }
    // A code made for one server's device key only (CDXC:ServerLinks 2026-11-19 DECISION in
    // pairing_code.rs): spent here by that key; any other key hears what an unknown code hears.
    let spent_bound_code =
        match pairing_runtime.take_bound_secret(&secret_hash, &device_key.public_key, now_ms()) {
            super::pairing_code::BoundSecret::Spent => true,
            super::pairing_code::BoundSecret::OtherKey => {
                record_pair_device_failure_or_denial();
                return Err(PairDeviceError::CodeExpired);
            }
            super::pairing_code::BoundSecret::NotBound => {
                if !repository.consume_valid_secret(&secret_hash, &now_iso())? {
                    record_pair_device_failure_or_denial();
                    return Err(PairDeviceError::CodeExpired);
                }
                pairing_runtime.forget_secret();
                false
            }
        };
    // A phone can't sign in to an Entra ID account with its key, so it hears why before anyone is
    // asked to approve it (CDXC:RemotePairing 2026-11-23 in windows_account.rs). Checked once the
    // code is spent, so it tells nobody without a code what kind of account this is.
    if params.kind == PairingDeviceKind::Phone && super::windows_account::this_account_is_entra_id()
    {
        return Err(PairDeviceError::BadRequest(
            super::windows_account::ENTRA_ID_PHONE_REFUSAL.to_string(),
        ));
    }
    // Checked once the code is spent, so it tells nobody without a code which servers are linked.
    let server_link = match &params.server_link {
        None => None,
        Some(link) => Some(
            super::server_links::door_link_offer(
                paths,
                db,
                own_server_id,
                &link.server_id,
                &device_key.public_key,
            )
            .map_err(PairDeviceError::BadRequest)?,
        ),
    };

    // Checked once the code is spent, so it tells nobody without a code which keys are paired
    // (CDXC:RemotePairing 2026-11-11 SECURITY in paired_devices.rs).
    let held_by_another = |key: &str| {
        super::paired_devices::tailcat_key_held_by_another_device(db, key, &device_key.public_key)
    };
    if let Some(client_key) = params.tailcat_client_key.as_deref() {
        if let Some(holder) = held_by_another(client_key)? {
            return Err(key_held_by(&holder));
        }
    }
    // The pairing goes on without such an own key, as if the phone had sent none: registering it
    // later is refused with the reason, and the phone keeps to the key it pairs with.
    if let Some(link_key) = params.tailcat_link_key.as_deref() {
        if held_by_another(link_key)?.is_some() {
            params.tailcat_link_key = None;
        }
    }

    let pending_id = format!("pd_{}", uuid::Uuid::new_v4().simple());
    let pin = asker_pin(&params, &params.secret, &device_key.public_key);
    let words = match_words(&params.secret, &device_key.public_key);
    let key_id = approver_key_id(&device_key_bytes);
    let mut action = approval_action(
        &pending_id,
        &params,
        &key_id,
        &fingerprint,
        &pin,
        &words,
        approver_key.as_ref().map(|key| key.key_id.as_str()),
        false,
    );
    // The card says what this computer already calls that server id (Fable 5.2's review): a
    // computer claiming another one's id shows here under that other name.
    if let Some(known) = server_link
        .as_ref()
        .and_then(|offer: &super::server_links::DoorLinkOffer| offer.known_as.clone())
    {
        let detail = action.detail.clone().unwrap_or_default();
        action = action.detail(format!(
            "{detail} Ghostex here {}{known}\".",
            ghostex_gx_protocol::plain_ask::SERVER_LINK_KNOWN_AS
        ));
    }
    // The link back of a server link this computer started: it spent the code this computer made
    // for the device key it pinned for that link, and names that link's server id. Marked in what
    // the owner approves, so this computer's owner may approve it with the same click as the
    // link's first card (CDXC:ServerLinks 2026-12-05 DECISION in server_links.rs).
    let link_back_of = params
        .server_link
        .as_ref()
        .filter(|_| spent_bound_code)
        .map(|link| link.server_id.clone())
        .filter(|server_id| {
            super::server_links::read(paths)
                .outgoing_for_server(server_id)
                .is_some_and(|link| {
                    link.connect_back
                        && link.peer_device_key.as_deref() == Some(device_key.public_key.as_str())
                })
        });
    if let Some(server_id) = &link_back_of {
        let mut marked = action.params.clone();
        marked[super::server_link_back::LINK_BACK_OF] = json!(server_id);
        action = action.params(marked);
    }
    // A phone on a Windows computer whose SSH is off: Approve also sets SSH up, in one
    // administrator prompt (CDXC:RemotePairing 2026-12-06 DECISION in windows_phone_ssh.rs). Kept
    // in the approval's params, so what Approve does is what this card said.
    if params.kind == PairingDeviceKind::Phone
        && super::windows_phone_ssh::phone_approval_should_set_up_ssh()
    {
        let detail = action.detail.clone().unwrap_or_default();
        action = action.detail(format!(
            "{detail} {}",
            super::windows_phone_ssh::APPROVAL_DETAIL
        ));
        if let Some(params) = action.params.as_object_mut() {
            params.insert(
                super::windows_phone_ssh::SETS_UP_SSH_PARAM.to_string(),
                json!(true),
            );
        }
    }
    let now = now_ms();
    // Only a computer's plain pairing: a phone or a server link always shows its card at once.
    let phone_answers = pairing_runtime.take_phone_linking(&secret_hash, now);
    if params.kind == PairingDeviceKind::Computer && params.server_link.is_none() {
        action = action.phone_answers_until(phone_answers);
    }
    let requester = ApprovalRequester {
        kind: "newDevice".to_string(),
        label: format!(
            "A new {} device, \"{}\"",
            params.platform, params.device_name
        ),
        device_id: Some(pending_id.clone()),
        ..Default::default()
    };
    let created = security.open_request(&Principal::Anonymous, requester, &action, now);
    pairing_runtime.drop_replaced(&created.replaced);
    let request = created.request;
    // The security log records the ask (`pairing.request`) in the route, with its outcome.

    pairing_runtime.insert_waiting(
        security,
        PendingPairing {
            id: pending_id.clone(),
            name: params.device_name.clone(),
            platform: params.platform.clone(),
            ssh_public_key: params.ssh_public_key.trim().to_string(),
            kind: params.kind,
            over_ssh: false,
            auto_approved: None,
            nonce: String::new(),
            tailcat_client_key: params.tailcat_client_key.clone(),
            tailcat_link_key: params.tailcat_link_key.clone(),
            device_key: StoredDeviceKey {
                algorithm: device_key.algorithm.clone(),
                public_key: device_key.public_key.clone(),
                key_id,
            },
            approver_key,
            pin: action.pin.clone(),
            words: words.clone(),
            action,
            approval_id: request.id.clone(),
            requested_at_ms: now,
            expires_at_ms: request.expires_at_ms,
            last_ask_ms: 0,
            state: PendingState::Waiting,
        },
    );
    // This computer's owner already approved this link back in the click that approved the link's
    // first card on the other computer (`/api/approveServerLinkBack`).
    let approved_now = link_back_of.as_ref().is_some_and(|server_id| {
        super::server_link_back::approve_if_owner_approved(
            security,
            paths,
            db,
            &request.id,
            server_id,
            now,
        )
    });

    let identity = read_remote_access_identity()?;
    Ok(PairingStarted {
        pending_id,
        pin,
        words,
        expires_at_ms: request.expires_at_ms,
        user: identity.username,
        computer_name: identity.computer_name,
        server_link: server_link.map(|offer| offer.answer),
        approved_now,
    })
}

/*
CDXC:RemotePairing 2026-11-08 DECISION:
User (GitHub #495, Q1850-Q1852): "Trust this phone" for phones that sign in over Tailscale, the
local network or SSH, with the matching words: such a phone reaches gxserver with the token file
its SSH login reads, which Ghostex treats like an agent on the computer, so its answers, Stop and
typing waited for the owner's approval every time. It now pairs through that login: it sends its
own device key to `/api/pairOverSsh`, becomes Pending with three words worked out from a fresh
nonce and its key (the phone works out the same words from the nonce it gets back), and the
owner approves on the computer with Touch ID, or on a phone already paired with Face ID, only if
the words match the phone in their hand. The finished pairing is the Easy Connect one without
its SSH key line and allow-list entry (the phone keeps its own SSH login): the device row, a
device token bound to the key, and the phone's approver key. An agent on the computer can ask
too, and gets a Pending entry whose words match no phone the owner holds.
SEE-ALSO: apps/mobile/app/src/machines/sshPairing.ts (the phone's side).
*/
/// `/api/pairOverSsh`'s answer: the phone is Pending; `nonce` lets it work out the words itself.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SshPairingStarted {
    pub started: PairingStarted,
    pub nonce: String,
    /// The phone's request still waiting from an earlier ask, handed back instead of a new one.
    pub reused: bool,
    /// Approved without a click (`tailnet_owner.rs`): the phone's next ask finishes the pairing.
    pub auto_approved: bool,
}

/// `/api/pairOverSsh`: a phone signed in over SSH, holding the token file, asks to pair. The body
/// is `/api/pairDevice`'s without the code. The SSH key and the tailcat key count only with
/// `easyConnect: true`, and then both are needed: the phone also pairs for Easy Connect
/// (CDXC:RemotePairing 2026-11-12 in tailnet_owner.rs). An older phone sends neither.
pub fn parse_ssh_pairing_params(body: &Value) -> Result<PairDeviceParams, PairDeviceError> {
    let easy_connect = body.get("easyConnect").and_then(Value::as_bool) == Some(true);
    let mut body = body.clone();
    if let Some(object) = body.as_object_mut() {
        object.insert("secret".to_string(), json!("over-ssh"));
        if !easy_connect {
            object.remove("sshPublicKey");
            object.remove("tailcatClientKey");
        }
        // Such a phone pairs with its own key for this computer already (sshPairing.ts).
        object.remove("tailcatLinkKey");
        object.insert("kind".to_string(), json!("phone"));
    }
    let params = parse_pair_device_params(&body)?;
    if easy_connect {
        if params.tailcat_client_key.is_none() {
            return Err(PairDeviceError::BadRequest(
                "easyConnect needs the phone's tailcatClientKey.".to_string(),
            ));
        }
        parse_ssh_public_key(&params.ssh_public_key)
            .map_err(|error| PairDeviceError::BadRequest(format!("sshPublicKey: {error:#}")))?;
    }
    Ok(PairDeviceParams {
        secret: String::new(),
        ssh_public_key: if easy_connect {
            params.ssh_public_key.trim().to_string()
        } else {
            String::new()
        },
        ..params
    })
}

/// Makes a phone that signs in over SSH Pending, like [`begin_pairing`] does for a QR's phone.
/// `owner` says whether the SSH login is the owner's own tailnet device; it approves only a
/// pairing that includes Easy Connect, and only `TailnetOwnerCheck::Owned` skips the click.
pub fn begin_ssh_pairing(
    db: &Connection,
    pairing_runtime: &RemotePairingRuntime,
    security: &SecurityState,
    params: PairDeviceParams,
    owner: &super::tailnet_owner::TailnetOwnerCheck,
) -> Result<SshPairingStarted, PairDeviceError> {
    /*
    CDXC:RemotePairing 2026-11-09 WHY:
    User (Android phone over Tailscale, 11.2.1): "I'm seeing these approvals on every launch even
    tho I'm connecting through tailscale." The phone asks on every sign-in until it is paired, and
    each ask made a new approval request with new words, so a phone that reconnected while the
    owner hadn't approved yet left a stack of requests on the computer and soon heard "Too many
    pairing attempts". The same phone (the same device key) asking again while its request still
    waits now gets that request back, with the same nonce and words, and counts as no new attempt.
    */
    if let Some(device_key) = params.device_key.as_ref() {
        let now = now_ms();
        if let Some(pending) = pairing_runtime
            .waiting_over_ssh(&device_key.public_key, now)
            // A request for Easy Connect too is another request than one without it, and so is one that
            // shows another PIN, or one where the waiting one shows words (its phone updated
            // meanwhile): the card already on this computer keeps what it was made with.
            .filter(|pending| {
                pending.tailcat_client_key == params.tailcat_client_key
                    && pending.ssh_public_key == params.ssh_public_key
                    && pending.pin.as_deref()
                        == pin_for_asker(
                            &match_pin(&pending.nonce, &pending.device_key.public_key),
                            params.supports_pin,
                            params.supports_full_pin,
                        )
            })
        {
            let still_waiting = security
                .approvals
                .read(&pending.approval_id, &Principal::Anonymous, now)
                .is_some_and(|request| request.status == ApprovalStatus::Pending);
            if still_waiting && !pending.nonce.is_empty() {
                let identity = read_remote_access_identity()?;
                let pin = pending.pin.unwrap_or_else(|| {
                    asker_pin(&params, &pending.nonce, &pending.device_key.public_key)
                });
                return Ok(SshPairingStarted {
                    started: PairingStarted {
                        pending_id: pending.id,
                        pin,
                        words: pending.words,
                        expires_at_ms: pending.expires_at_ms,
                        user: identity.username,
                        computer_name: identity.computer_name,
                        server_link: None,
                        approved_now: false,
                    },
                    nonce: pending.nonce,
                    reused: true,
                    auto_approved: false,
                });
            }
        }
    }
    record_pair_device_attempt()?;
    let device_key = params
        .device_key
        .clone()
        .ok_or(PairDeviceError::NeedsAppUpdate)?;
    let device_key_bytes = validate_device_key(&device_key)?;
    let approver_key = params
        .approver_key
        .as_ref()
        .map(|key| {
            ApproverKeys::default()
                .insert(ApproverKey {
                    key_id: String::new(),
                    device_id: String::new(),
                    label: params.device_name.clone(),
                    platform: params.platform.clone(),
                    algorithm: key.algorithm.clone(),
                    public_key: key.public_key.trim().to_string(),
                    presence: key.presence.clone(),
                    added_at_ms: 0,
                })
                .map_err(|error| PairDeviceError::BadRequest(format!("approverKey: {error}")))
        })
        .transpose()?;
    if waiting_for_approval(pairing_runtime, security) >= PENDING_PAIRING_LIMIT {
        return Err(PairDeviceError::RateLimited);
    }
    let fingerprint = if params.ssh_public_key.is_empty() {
        String::new()
    } else {
        parse_ssh_public_key(&params.ssh_public_key)
            .map_err(|error| PairDeviceError::BadRequest(format!("{error:#}")))?
            .fingerprint()
    };
    // The key another device holds can't be this phone's (as for a QR's phone, `begin_pairing`).
    if let Some(client_key) = params.tailcat_client_key.as_deref() {
        if let Some(holder) = super::paired_devices::tailcat_key_held_by_another_device(
            db,
            client_key,
            &device_key.public_key,
        )? {
            return Err(key_held_by(&holder));
        }
    }
    let auto_approved = match owner {
        super::tailnet_owner::TailnetOwnerCheck::Owned { peer_ip, node_name }
            if params.tailcat_client_key.is_some() =>
        {
            Some(format!("{node_name} ({peer_ip})"))
        }
        _ => None,
    };
    let mut nonce_bytes = [0_u8; 24];
    rand::Rng::fill_bytes(&mut rand::rng(), &mut nonce_bytes);
    let nonce = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(nonce_bytes);
    let pending_id = format!("pd_{}", uuid::Uuid::new_v4().simple());
    let pin = asker_pin(&params, &nonce, &device_key.public_key);
    let words = match_words(&nonce, &device_key.public_key);
    let key_id = approver_key_id(&device_key_bytes);
    let action = approval_action(
        &pending_id,
        &params,
        &key_id,
        &fingerprint,
        &pin,
        &words,
        approver_key.as_ref().map(|key| key.key_id.as_str()),
        true,
    );
    let now = now_ms();
    if let Some(node) = auto_approved {
        // No request and no card: the phone's next signed ask finishes it (`pairing_status`).
        let expires_at_ms = now + PRE_APPROVED_PAIRING_TTL_MS;
        pairing_runtime.insert_pending(PendingPairing {
            id: pending_id.clone(),
            name: params.device_name.clone(),
            platform: params.platform.clone(),
            ssh_public_key: params.ssh_public_key.clone(),
            kind: PairingDeviceKind::Phone,
            over_ssh: true,
            auto_approved: Some(node),
            nonce: nonce.clone(),
            tailcat_client_key: params.tailcat_client_key.clone(),
            tailcat_link_key: params.tailcat_link_key.clone(),
            device_key: StoredDeviceKey {
                algorithm: device_key.algorithm.clone(),
                public_key: device_key.public_key.clone(),
                key_id,
            },
            approver_key,
            pin: action.pin.clone(),
            words: words.clone(),
            action,
            approval_id: String::new(),
            requested_at_ms: now,
            expires_at_ms,
            last_ask_ms: 0,
            state: PendingState::Waiting,
        });
        let identity = read_remote_access_identity()?;
        return Ok(SshPairingStarted {
            started: PairingStarted {
                pending_id,
                pin,
                words,
                expires_at_ms,
                user: identity.username,
                computer_name: identity.computer_name,
                server_link: None,
                approved_now: false,
            },
            nonce,
            reused: false,
            auto_approved: true,
        });
    }
    let requester = ApprovalRequester {
        kind: "newDevice".to_string(),
        label: format!(
            "A {} phone signing in over SSH, \"{}\"",
            params.platform, params.device_name
        ),
        device_id: Some(pending_id.clone()),
        ..Default::default()
    };
    let created = security.open_request(&Principal::Anonymous, requester, &action, now);
    pairing_runtime.drop_replaced(&created.replaced);
    let request = created.request;
    pairing_runtime.insert_waiting(
        security,
        PendingPairing {
            id: pending_id.clone(),
            name: params.device_name.clone(),
            platform: params.platform.clone(),
            ssh_public_key: params.ssh_public_key.clone(),
            kind: PairingDeviceKind::Phone,
            over_ssh: true,
            auto_approved: None,
            nonce: nonce.clone(),
            tailcat_client_key: params.tailcat_client_key.clone(),
            tailcat_link_key: params.tailcat_link_key.clone(),
            device_key: StoredDeviceKey {
                algorithm: device_key.algorithm.clone(),
                public_key: device_key.public_key.clone(),
                key_id,
            },
            approver_key,
            pin: action.pin.clone(),
            words: words.clone(),
            action,
            approval_id: request.id.clone(),
            requested_at_ms: now,
            expires_at_ms: request.expires_at_ms,
            last_ask_ms: 0,
            state: PendingState::Waiting,
        },
    );
    let identity = read_remote_access_identity()?;
    Ok(SshPairingStarted {
        started: PairingStarted {
            pending_id,
            pin,
            words,
            expires_at_ms: request.expires_at_ms,
            user: identity.username,
            computer_name: identity.computer_name,
            server_link: None,
            approved_now: false,
        },
        nonce,
        reused: false,
        auto_approved: false,
    })
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SignedAskParams {
    /// `pendingId` for `/api/pairingStatus`, `deviceId` for `/api/renewDeviceToken`.
    #[serde(alias = "pendingId", alias = "deviceId")]
    pub id: String,
    pub timestamp_ms: u64,
    pub signature: String,
}

pub fn parse_signed_ask(body: &Value) -> Result<SignedAskParams, PairDeviceError> {
    serde_json::from_value(body.clone())
        .map_err(|error| PairDeviceError::BadRequest(format!("Invalid signed ask: {error}")))
}

/// Everything finishing a pairing touches.
pub struct PairingContext<'a> {
    pub paths: &'a GxserverPaths,
    pub db: &'a Connection,
    pub tailcat_runtime: &'a TailcatRuntime,
    pub pairing_runtime: &'a RemotePairingRuntime,
    pub device_tokens: &'a DeviceApiTokens,
    pub security: &'a SecurityState,
    pub logger: &'a GxserverLogger,
    /// Writes a device's SSH key line ([`append_authorized_key`] outside tests).
    pub append_key: &'a dyn Fn(&ParsedSshPublicKey, &str, &str) -> Result<()>,
    /// Removes a device's SSH key line ([`remove_authorized_key`] outside tests).
    pub remove_key: &'a dyn Fn(&str) -> Result<bool>,
    /// Runs [`finish_pairing_in_background`] for a pairing on a thread of its own, for an approval
    /// whose finish can outlast the phone's ask (a Windows SSH setup, windows_phone_ssh.rs).
    /// `None` finishes every pairing on the ask, as before (tests, and that thread itself).
    pub finish_in_background: Option<&'a dyn Fn(PendingPairing)>,
}

/// `/api/pairingStatus`'s answer.
#[derive(Clone, Debug, PartialEq)]
pub struct PairingStatusAnswer {
    pub status: PairingStatus,
    /// On `approved`: `deviceId`, `deviceApiToken`, `deviceTokenExpiresAtMs`, `user`,
    /// `computerName`.
    pub approved: Option<Value>,
}

/// Whether `ask` is newer than the last one of `pending` and signed over `payload` by the key that
/// is pairing.
fn check_signed_ask(
    pending: &PendingPairing,
    ask: &SignedAskParams,
    payload: &[u8],
    now_ms: u64,
) -> Result<(), PairDeviceError> {
    if timestamp_is_fresh(ask.timestamp_ms, now_ms)
        && ask.timestamp_ms > pending.last_ask_ms
        && verify_device_signature(&pending.device_key.public_key, payload, &ask.signature)
    {
        return Ok(());
    }
    Err(PairDeviceError::BadSignature(
        "This ask isn't signed by the phone that is pairing, or its clock is more than five minutes off.".to_string(),
    ))
}

/// `/api/cancelPairing`: a pending phone, signing with its device key, takes its request back
/// (Cancel on the phone): its card goes and nothing pairs, also when the owner's Approve came first
/// and the phone hasn't picked it up. False when the pairing is being written or just done: then the
/// phone asks for its answer and pairs, so both sides say the same. Undoing it instead would take
/// an older pairing of the same phone with it, which the new one replaced. A request not known here
/// (any more) has nothing left to take back, which is true.
pub fn cancel_pairing(
    pairing_runtime: &RemotePairingRuntime,
    security: &SecurityState,
    ask: &SignedAskParams,
) -> Result<bool, PairDeviceError> {
    let now = now_ms();
    let Some(pending) = pairing_runtime.pending(&ask.id, now) else {
        return Ok(true);
    };
    check_signed_ask(
        &pending,
        ask,
        &pairing_cancel_payload(&ask.id, ask.timestamp_ms),
        now,
    )?;
    // A computer's ask to link back is settled in more places than its card (server_links.rs), and
    // a computer has no Cancel that comes here.
    if pending.kind != PairingDeviceKind::Phone {
        return Err(PairDeviceError::BadRequest(
            "Only a phone takes its pairing request back this way.".to_string(),
        ));
    }
    pairing_runtime.note_ask(&ask.id, ask.timestamp_ms);
    if !pairing_runtime.take_unpaired(&ask.id) {
        return Ok(false);
    }
    security.withdraw_unspent(&pending.approval_id, "cancelled on the phone", now);
    Ok(true)
}

/// `/api/pairingStatus`: a pending phone, signing with its device key, asks where its pairing
/// stands. The ask that finds the approval signed finishes the pairing.
pub fn pairing_status(
    context: &PairingContext<'_>,
    ask: SignedAskParams,
) -> Result<PairingStatusAnswer, PairDeviceError> {
    let now = now_ms();
    let runtime = context.pairing_runtime;
    let Some(pending) = runtime.pending(&ask.id, now) else {
        return Ok(PairingStatusAnswer {
            status: PairingStatus::Expired,
            approved: None,
        });
    };
    check_signed_ask(
        &pending,
        &ask,
        &pairing_status_payload(&ask.id, ask.timestamp_ms),
        now,
    )?;
    runtime.note_ask(&ask.id, ask.timestamp_ms);
    match &pending.state {
        PendingState::Finished { answer, .. } => {
            return Ok(PairingStatusAnswer {
                status: PairingStatus::Approved,
                approved: Some(answer.clone()),
            })
        }
        PendingState::Finalizing => {
            return Ok(PairingStatusAnswer {
                status: PairingStatus::Pending,
                approved: None,
            })
        }
        PendingState::Failed { failure, .. } => {
            runtime.remove_pending(&ask.id);
            return Err(failure_error(failure));
        }
        PendingState::Waiting => {}
    }
    if pending.auto_approved.is_some() {
        if !runtime.start_finalizing(&ask.id) {
            return Ok(PairingStatusAnswer {
                status: PairingStatus::Pending,
                approved: None,
            });
        }
        return match finish_pairing(context, &pending) {
            Ok(answer) => {
                runtime.finish_pending(&ask.id, answer.clone(), now_ms());
                Ok(PairingStatusAnswer {
                    status: PairingStatus::Approved,
                    approved: Some(answer),
                })
            }
            Err(error) => {
                runtime.remove_pending(&ask.id);
                Err(error)
            }
        };
    }
    let request = context
        .security
        .approvals
        .read(&pending.approval_id, &Principal::Anonymous, now);
    // Who approved it: the token file (`localAgent`) on a computer that has an owner device did
    // so only for a computer joining through `ghostex computer-code` (CDXC:Security 2026-11-17
    // DECISIONs at `terminal_may_approve` in security/policy.rs). Read from the stored request,
    // so a restart between the Approve and this ask changes nothing.
    let by_token_file = request
        .as_ref()
        .and_then(|request| request.decided_by.as_deref())
        == Some(Principal::LocalAgent.kind());
    // Whether a server link may come in through this approval: one of the owner's own devices,
    // whose card worded it as a link (CDXC:ServerLinks 2026-12-05 in server_links.rs).
    let here = super::probe_cache::cached_remote_access_identity()
        .map(|identity| identity.computer_name)
        .unwrap_or_else(|_| crate::connected_computers::this_computer_name());
    let link_verdict: Result<(), String> = match request.as_ref() {
        Some(request) => super::server_links::link_approval(
            request,
            &super::server_links::LinkSides {
                here: &here,
                asking: &pending.name,
                here_has_owner: context.security.has_owner_device(),
            },
        ),
        None => Err("The approval could not be read.".to_string()),
    };
    let status = request.map(|request| request.status);
    match status {
        Some(ApprovalStatus::Pending) => Ok(PairingStatusAnswer {
            status: PairingStatus::Pending,
            approved: None,
        }),
        Some(ApprovalStatus::Denied) => {
            runtime.remove_pending(&ask.id);
            // A computer's ask to link back that was denied here is settled for
            // `ghostex computers remove` and `add` (its card can't come back).
            if pending.kind == PairingDeviceKind::Computer {
                super::server_links::note_link_back_ended(
                    context.paths,
                    &pending.device_key.public_key,
                    super::server_links::LinkBackEnd::Denied,
                );
            }
            Ok(PairingStatusAnswer {
                status: PairingStatus::Denied,
                approved: None,
            })
        }
        Some(ApprovalStatus::Approved) => {
            if !runtime.start_finalizing(&ask.id) {
                return Ok(PairingStatusAnswer {
                    status: PairingStatus::Pending,
                    approved: None,
                });
            }
            let approval = match context.security.approvals.consume(
                &pending.approval_id,
                &Principal::Anonymous,
                &pending.action,
                now,
            ) {
                Ok(approval) => approval,
                Err(_) => {
                    runtime.remove_pending(&ask.id);
                    return Ok(PairingStatusAnswer {
                        status: PairingStatus::Expired,
                        approved: None,
                    });
                }
            };
            context
                .security
                .publish(SecurityEvent::SensitiveActionAuthorized {
                    action: SensitiveAction::PairingApproveDevice,
                    target: Some(pending.id.clone()),
                    approval_id: approval.id.clone(),
                    caller: Principal::Anonymous,
                });
            // A phone whose card promised the Windows SSH setup: the setup (an OpenSSH install can
            // take minutes) runs off this ask, which an 11.2.1 phone gives up on after 180 seconds;
            // its asks hear "pending" meanwhile, then the answer (CDXC:RemotePairing 2026-12-06
            // DECISION in windows_phone_ssh.rs).
            if pending.kind == PairingDeviceKind::Phone
                && super::windows_phone_ssh::approval_sets_up_ssh(&pending.action.params)
            {
                if let Some(finish_in_background) = context.finish_in_background {
                    finish_in_background(pending);
                    return Ok(PairingStatusAnswer {
                        status: PairingStatus::Pending,
                        approved: None,
                    });
                }
            }
            // A computer the terminal let in while this computer has an owner gets the Easy
            // Connect tunnel only: no SSH key line, so it signs in with the user's own SSH login
            // (the user's Q1 "Tunnel only" on the review of 8abb0a8db).
            let tunnel_only = by_token_file
                && pending.kind == PairingDeviceKind::Computer
                && context.security.has_owner_device();
            let finished = if tunnel_only {
                let mut tunnel = pending.clone();
                tunnel.ssh_public_key = String::new();
                finish_pairing(context, &tunnel)
            } else {
                finish_pairing(context, &pending)
            };
            match finished {
                Ok(mut answer) => {
                    if let Some(server_id) = pending
                        .action
                        .params
                        .get("serverLink")
                        .and_then(Value::as_str)
                    {
                        let verdict = if tunnel_only {
                            Err(super::server_links::terminal_approval_refusal(&here))
                        } else {
                            link_verdict
                        };
                        let linked = super::server_links::settle_door_link(
                            context.paths,
                            &mut answer,
                            server_id,
                            &pending,
                            verdict.as_ref().map(|_| ()).map_err(String::as_str),
                        );
                        // Not let in as a link: the pairing it made goes too, so no row is left
                        // that nothing uses (review of #674, finding 12).
                        if !linked {
                            // When it was the other computer's ask to link back, that ask is
                            // settled here too, with the reason (`ghostex computers add/remove`).
                            super::server_links::note_link_back_ended(
                                context.paths,
                                &pending.device_key.public_key,
                                super::server_links::LinkBackEnd::Refused(
                                    answer
                                        .get("serverLinkReason")
                                        .and_then(Value::as_str)
                                        .unwrap_or("The link back was refused here."),
                                ),
                            );
                            if let Some(device_id) = answer.get("deviceId").and_then(Value::as_str)
                            {
                                let _ = super::paired_devices::remove_paired_device_using(
                                    context.paths,
                                    context.db,
                                    context.tailcat_runtime,
                                    context.device_tokens,
                                    device_id,
                                    |id| (context.remove_key)(id),
                                );
                            }
                            answer["deviceId"] = Value::Null;
                        }
                    }
                    // Let in by this computer's terminal while only its own app owned it: the
                    // computer that joined may now ask to manage it once it has signed in over
                    // SSH, with the one-time secret only it gets here (CDXC:Security 2026-11-17
                    // DECISIONs at `terminal_may_approve`).
                    if tunnel_only {
                        answer["sshKeyInstalled"] = serde_json::json!(false);
                        answer["tunnelOnly"] = serde_json::json!(true);
                        if let Some(secret) = context
                            .security
                            .terminal_join_secret(&pending.approval_id, now)
                        {
                            answer["looksAfter"] = serde_json::json!(true);
                            answer["handover"] = serde_json::json!(secret);
                        }
                    }
                    runtime.finish_pending(&ask.id, answer.clone(), now_ms());
                    Ok(PairingStatusAnswer {
                        status: PairingStatus::Approved,
                        approved: Some(answer),
                    })
                }
                Err(error) => {
                    runtime.remove_pending(&ask.id);
                    Err(error)
                }
            }
        }
        // Expired, consumed elsewhere, or dropped by a restart.
        _ => {
            runtime.remove_pending(&ask.id);
            Ok(PairingStatusAnswer {
                status: PairingStatus::Expired,
                approved: None,
            })
        }
    }
}

/// [`finish_pairing`] for an approved phone off its ask ([`PairingContext::finish_in_background`]):
/// the answer, or why it failed, waits for the phone's next ask.
pub fn finish_pairing_in_background(context: &PairingContext<'_>, pending: &PendingPairing) {
    match finish_pairing(context, pending) {
        Ok(answer) => context
            .pairing_runtime
            .finish_pending(&pending.id, answer, now_ms()),
        Err(error) => {
            context
                .pairing_runtime
                .fail_pending(&pending.id, finish_failure(error), now_ms())
        }
    }
}

/// `error` kept for the phone's next ask.
pub fn finish_failure(error: PairDeviceError) -> FinishFailure {
    match error {
        PairDeviceError::ApprovalDeclined => FinishFailure::Declined,
        PairDeviceError::KeyHeldByAnotherDevice { name, paired } => {
            FinishFailure::KeyHeld { name, paired }
        }
        PairDeviceError::BadRequest(message) | PairDeviceError::BadSignature(message) => {
            FinishFailure::BadRequest(message)
        }
        PairDeviceError::Internal(error) => FinishFailure::Internal(format!("{error:#}")),
        other => FinishFailure::Internal(format!("{other:?}")),
    }
}

fn failure_error(failure: &FinishFailure) -> PairDeviceError {
    match failure {
        FinishFailure::Declined => PairDeviceError::ApprovalDeclined,
        FinishFailure::KeyHeld { name, paired } => PairDeviceError::KeyHeldByAnotherDevice {
            name: name.clone(),
            paired: paired.clone(),
        },
        FinishFailure::BadRequest(message) => PairDeviceError::BadRequest(message.clone()),
        FinishFailure::Internal(message) => PairDeviceError::Internal(anyhow::anyhow!("{message}")),
    }
}

/// The earlier entries a pairing retires, and the phone's own key if it was saved with the new one.
type SavedEntry = (Vec<RemotePairedDeviceRecord>, Option<String>);

/// Writes what an approved pairing grants: the restricted SSH key line, the device row with its
/// device key, a device token bound to that key, the tailcat allow-list entry, and the phone's
/// approver key.
fn finish_pairing(
    context: &PairingContext<'_>,
    pending: &PendingPairing,
) -> Result<Value, PairDeviceError> {
    let phone = pending.kind == PairingDeviceKind::Phone;
    // Nothing is written for a pairing that would add a key while Easy Connect is off
    // (CDXC:RemotePairing 2026-11-13 in tailcat/status.rs).
    if pending.tailcat_client_key.is_some() && !crate::tailcat::easy_connect_turned_on(context.db)?
    {
        return Err(PairDeviceError::BadRequest(
            crate::tailcat::EASY_CONNECT_OFF_REFUSAL.to_string(),
        ));
    }
    // A computer gets no token, and its key line only when it sent a key (CDXC:RemotePairing
    // 2026-11-14 above); a phone that paired over its own SSH login gets the token only
    // (`begin_ssh_pairing`), and the key line too when it paired for Easy Connect (it sent its key).
    let computer_key = !phone && !pending.ssh_public_key.trim().is_empty();
    let key =
        if computer_key || (phone && (!pending.over_ssh || !pending.ssh_public_key.is_empty())) {
            Some(
                parse_ssh_public_key(&pending.ssh_public_key)
                    .map_err(|error| PairDeviceError::BadRequest(format!("{error:#}")))?,
            )
        } else {
            None
        };
    let device_id = uuid::Uuid::new_v4().simple().to_string();
    let device_api_token = phone.then(mint_device_api_token);
    let token_expires_at = chrono::Utc::now() + DEVICE_API_TOKEN_TTL;
    let approver_key = pending.approver_key.clone().map(|mut key| {
        key.device_id = device_id.clone();
        key.added_at_ms = now_ms();
        key
    });
    let record = RemotePairedDeviceRecord {
        id: device_id.clone(),
        name: pending.name.clone(),
        platform: pending.platform.clone(),
        ssh_key_fingerprint: key
            .as_ref()
            .map(|key| key.fingerprint())
            .unwrap_or_default(),
        tailcat_client_key: pending.tailcat_client_key.clone(),
        api_token_hash: device_api_token.as_deref().map(hash_device_api_token),
        paired_at: now_iso(),
        last_seen_at: None,
        status: PairedDeviceStatus::Paired,
        device_key: Some(pending.device_key.clone()),
        api_token_expires_at: device_api_token
            .as_ref()
            .map(|_| token_expires_at.to_rfc3339_opts(chrono::SecondsFormat::Millis, true)),
        approver_key_id: approver_key.as_ref().map(|key| key.key_id.clone()),
        legacy_key_line_removed: false,
    };
    let repository = RemotePairingRepository::new(context.db);
    /*
    CDXC:RemotePairing 2026-11-11 SECURITY:
    Review of 951cab347, finding 5: each pairing finishes on its own database connection, and nothing
    held the key check, the new entry's insert and the choice of the entries it retires together, so
    two approved pairings stating one key that finished at the same moment could both pass the check
    and both be saved, neither retiring the other. The three now run in one IMMEDIATE transaction
    (SQLite's write lock, taken at its start), so the second waits for the first and then finds its
    entry; the same goes for link and purpose key registration (paired_devices.rs). Nothing slow runs
    under the lock: the SSH key line is written after the commit (the entry is taken back if that
    fails, and no token is live before `reload_device_api_tokens` below), and the earlier entries are
    retired after it (their key lines, the push store, the allow-list).
    */
    // The holder check, the new entry and the entries it retires, read in one IMMEDIATE transaction.
    let save_entry = || -> Result<Result<SavedEntry, PairDeviceError>, anyhow::Error> {
        // Checked again here: a device may have paired with that key while this one waited.
        let held_by_another = |key: &str| {
            super::paired_devices::tailcat_key_held_by_another_device(
                context.db,
                key,
                &pending.device_key.public_key,
            )
        };
        if let Some(client_key) = pending.tailcat_client_key.as_deref() {
            if let Some(holder) = held_by_another(client_key)? {
                return Ok(Err(key_held_by(&holder)));
            }
        }
        repository.insert_device(&record)?;
        let mut earlier = super::paired_devices::earlier_pairings_of_same_device(
            context.db,
            &device_id,
            pending.tailcat_client_key.as_deref(),
            // Proven: `pairing_status` checked this key's signature before finishing the pairing.
            &pending.device_key.public_key,
        )?;
        // A phone trusted over SSH earlier and now pairing for Easy Connect too: this entry replaces
        // its SSH-only one, so Settings › Devices lists the phone once.
        if pending.over_ssh && pending.tailcat_client_key.is_some() {
            for device in super::paired_devices::earlier_ssh_trusts_of_same_device(
                context.db,
                &device_id,
                &pending.device_key.public_key,
            )? {
                if !earlier.iter().any(|known| known.id == device.id) {
                    earlier.push(device);
                }
            }
        }
        /*
        CDXC:RemotePairing 2027-01-01 WHY:
        A phone registered its own key for this computer (`register_device_link_key`) right after it
        had paired, and each new key starts the Easy Connect helpers again: the connection a phone
        had just opened ended about a second later (2.5 s without one on the user's phone, 5 s on a
        slow line in the lab). The key now comes with the pairing. It waits with the request, counts
        for nothing until the owner approved it, and is saved with the entry and its allow-list line
        or not at all, so the helpers start again once, before the phone dials. It leaves with the
        entry like a registered one, and the answer names it. An earlier entry of this phone with
        another key keeps that one for the new entry (`retire_earlier_pairings`): a phone that finds
        out only from the answer which saved computer this is goes on dialing with it. Not told that
        its key was taken, a phone registers it as before.
        SEE-ALSO: apps/mobile/app/src/machines/pairing.ts.
        */
        let mut link_key = pending.tailcat_link_key.clone();
        if let Some(key) = pending.tailcat_link_key.as_deref() {
            if held_by_another(key)?.is_some() {
                link_key = None;
            }
        }
        for device in &earlier {
            let known = repository.device_link_key(&device.id)?;
            if known.is_some() && known != link_key {
                link_key = None;
            }
        }
        if let Some(link_key) = link_key.as_deref() {
            repository.set_device_link_key(&device_id, link_key)?;
        }
        Ok(Ok((earlier, link_key)))
    };
    let (earlier, link_key) = match pending.tailcat_client_key.as_deref() {
        // With an Easy Connect key, the entry and its allow-list line are one write under the
        // tailcat lock, refused whole while Easy Connect is off (CDXC:RemotePairing 2026-11-13 in
        // tailcat/status.rs), so a pairing refused there leaves no entry behind.
        Some(client_key) => crate::tailcat::with_tailcat_state(
            context.paths,
            context.db,
            Some(context.tailcat_runtime),
            |state| {
                if !state.enabled {
                    return Ok(Err(PairDeviceError::BadRequest(
                        crate::tailcat::EASY_CONNECT_OFF_REFUSAL.to_string(),
                    )));
                }
                let saved = save_entry()?;
                if let Ok((_, link_key)) = &saved {
                    for key in [Some(client_key), link_key.as_deref()]
                        .into_iter()
                        .flatten()
                    {
                        state.allowed_client_keys = super::paired_devices::allow_list_adding(
                            &state.allowed_client_keys,
                            key,
                        );
                    }
                }
                Ok(saved)
            },
        )??,
        None => {
            let transaction = rusqlite::Transaction::new_unchecked(
                context.db,
                rusqlite::TransactionBehavior::Immediate,
            )
            .map_err(anyhow::Error::from)?;
            let saved = save_entry()??;
            transaction.commit().map_err(anyhow::Error::from)?;
            saved
        }
    };
    if let Some(key) = &key {
        // A card that promised it sets SSH up in the same administrator prompt as the key
        // (CDXC:RemotePairing 2026-12-06 DECISION in windows_phone_ssh.rs).
        #[cfg(windows)]
        let appended =
            if phone && super::windows_phone_ssh::approval_sets_up_ssh(&pending.action.params) {
                super::windows_phone_ssh::append_key_setting_up_ssh(key, &device_id, &pending.name)
            } else {
                (context.append_key)(key, &device_id, &pending.name)
            };
        #[cfg(not(windows))]
        let appended = (context.append_key)(key, &device_id, &pending.name);
        if let Err(error) = appended {
            // No key line, no entry, and no allow-list line for it.
            let _ = repository.remove_device(&device_id);
            let _ = repository.remove_device_link_key(&device_id);
            for key in [&link_key, &pending.tailcat_client_key]
                .into_iter()
                .flatten()
            {
                let _ = super::paired_devices::remove_tailcat_client_key(
                    context.paths,
                    context.db,
                    context.tailcat_runtime,
                    key,
                    Some(&pending.device_key.public_key),
                );
            }
            return Err(if error.is::<AdministratorApprovalDeclined>() {
                PairDeviceError::ApprovalDeclined
            } else {
                PairDeviceError::Internal(error)
            });
        }
        // The key line grants access; never leave it behind without its entry.
        if repository.find_device(&device_id)?.is_none() {
            return Err(match (context.remove_key)(&device_id) {
                Ok(_) => {
                    anyhow::anyhow!("The new pairing was removed while it was being saved.").into()
                }
                Err(rollback_error) => {
                    log_authorized_key_rollback_failure(
                        context.logger,
                        &device_id,
                        &rollback_error,
                    );
                    anyhow::anyhow!(
                        "The new pairing was removed while it was being saved, and the SSH key line ghostex-paired:{device_id} could not be removed from authorized_keys and must be deleted by hand: {rollback_error:#}"
                    )
                    .into()
                }
            });
        }
    }

    if phone {
        crate::connected_computers::mesh::phone_paired(
            context.paths,
            &pending.device_key.public_key,
        );
    }
    let (replaced, dropped_keys) = super::paired_devices::retire_earlier_pairings(
        context.paths,
        context.db,
        &device_id,
        earlier,
        |id: &str| (context.remove_key)(id),
        |device, error| log_replaced_pairing_kept(context.logger, device, error),
        |id| {
            context.device_tokens.revoke_device(id);
            crate::remote_screen::forget_device(context.paths, id);
        },
    )?;
    // One an earlier entry got while this pairing was being saved.
    for own_key in &dropped_keys {
        let removed = super::paired_devices::remove_tailcat_client_key(
            context.paths,
            context.db,
            context.tailcat_runtime,
            own_key,
            Some(&pending.device_key.public_key),
        );
        // The phone is paired by now: it still gets its answer.
        if let Err(error) = removed {
            log_dropped_key_kept(context.logger, &device_id, &error);
        }
    }
    for device in &replaced {
        super::paired_devices::forget_approver_key(context.security, device, &Principal::Anonymous);
    }
    if !replaced.is_empty() {
        log_replaced_pairings(context.logger, &device_id, &replaced);
    }

    super::paired_devices::reload_device_api_tokens(context.db, context.device_tokens)?;
    // A phone with its own token keeps the door from now on (CDXC:Security 2026-11-16 in
    // security/policy.rs); a computer gets no token.
    if context.device_tokens.names_any_device() {
        context.security.note_owner_device(now_ms());
    }

    if let Some(approver_key) = approver_key {
        // The same approval that let the phone in enrolls its Face ID / fingerprint key, saved
        // with the other approver keys (`SecurityState::add_approver_key`).
        let _ = context.security.add_approver_key(approver_key, now_ms());
    }
    let caller = Principal::Device {
        device_id: device_id.clone(),
    };
    context.security.record_performed(
        SensitiveAction::PairingApproveDevice,
        Some(device_id.clone()),
        &caller,
        true,
    );
    let summary = match (&pending.auto_approved, pending.over_ssh) {
        // The notice the owner sees for a pairing nobody clicked (bell, phones, Settings › Security).
        // Its title in the bell; the phone's name is the row's subtitle. Remove is in Settings › Devices.
        (Some(node), _) => {
            format!("Your phone was added for Easy Connect, from your Tailscale device {node}")
        }
        (None, true) if pending.tailcat_client_key.is_some() => {
            "A phone that signs in over SSH paired with this computer, Easy Connect included"
                .to_string()
        }
        (None, true) => "A phone that signs in over SSH paired with this computer".to_string(),
        (None, false) if phone => "A phone paired with this computer".to_string(),
        (None, false) => "A computer paired with this computer through Easy Connect".to_string(),
    };
    crate::audit::record(
        crate::audit::Action::new("pairing.pair", summary).target(pending.name.clone()),
        crate::audit::Actor::PairedDevice {
            id: Some(device_id.clone()),
            name: pending.name.clone(),
        },
        if pending.auto_approved.is_some() {
            crate::audit::Outcome::Done
        } else {
            crate::audit::Outcome::Approved
        },
        pending
            .auto_approved
            .is_none()
            .then(|| crate::audit::ApprovalRef {
                id: pending.approval_id.clone(),
                signer: None,
            }),
    );

    if link_key.is_some() {
        // The same line as for a key registered later (`/api/registerEasyConnectClientKey`).
        crate::audit::record(
            crate::audit::Action::new(
                "pairing.linkKey",
                "A paired device gave its own Easy Connect key for this computer",
            )
            .target(device_id.clone()),
            crate::audit::Actor::PairedDevice {
                id: Some(device_id.clone()),
                name: pending.name.clone(),
            },
            crate::audit::Outcome::Done,
            None,
        );
    }

    let identity = read_remote_access_identity()?;
    let mut answer = json!({
        "deviceId": device_id,
        "user": identity.username,
        "computerName": identity.computer_name,
    });
    if let Some(token) = device_api_token {
        answer["deviceApiToken"] = json!(token);
        answer["deviceTokenExpiresAtMs"] = json!(token_expires_at.timestamp_millis());
    }
    if let Some(link_key) = &link_key {
        answer["tailcatLinkKey"] = json!(link_key);
    }
    // The connecting computer signs in with its key from now on; an older one never asks.
    if computer_key {
        answer["sshKeyInstalled"] = json!(true);
    }
    Ok(answer)
}

/// `/api/renewDeviceToken`: a paired phone signs with its device key and gets a fresh token; the
/// old one stops working.
pub fn renew_device_token(
    db: &Connection,
    pairing_runtime: &RemotePairingRuntime,
    device_tokens: &DeviceApiTokens,
    ask: SignedAskParams,
) -> Result<Value, PairDeviceError> {
    let now = now_ms();
    let repository = RemotePairingRepository::new(db);
    let refused = || {
        PairDeviceError::BadSignature(
            "This computer doesn't know this phone's key any more, or the phone's clock is more than five minutes off. Pair the phone again if it was removed.".to_string(),
        )
    };
    let device = repository
        .find_device(&ask.id)?
        .filter(|device| device.status == PairedDeviceStatus::Paired)
        .ok_or_else(refused)?;
    let device_key = device.device_key.as_ref().ok_or_else(refused)?;
    // The signature is checked before the timestamp is remembered, so a forged ask can't push
    // the phone's next genuine renewal out.
    if !timestamp_is_fresh(ask.timestamp_ms, now)
        || !verify_device_signature(
            &device_key.public_key,
            &device_token_renew_payload(&device.id, ask.timestamp_ms),
            &ask.signature,
        )
        || !pairing_runtime.accept_renewal_timestamp(&device.id, ask.timestamp_ms)
    {
        return Err(refused());
    }
    let token = mint_device_api_token();
    let expires_at = chrono::Utc::now() + DEVICE_API_TOKEN_TTL;
    if !repository.replace_api_token(
        &device.id,
        &hash_device_api_token(&token),
        &expires_at.to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
    )? {
        return Err(refused());
    }
    super::paired_devices::reload_device_api_tokens(db, device_tokens)?;
    Ok(json!({
        "deviceId": device.id,
        "deviceApiToken": token,
        "deviceTokenExpiresAtMs": expires_at.timestamp_millis(),
    }))
}

/// `/api/registerComputerEasyConnectKeys`: the parameters a paired computer signs.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SignedComputerKeysParams {
    /// The computer's pairing device key (base64 P-256 point), which names its row here.
    pub device_key: String,
    pub timestamp_ms: u64,
    pub signature: String,
    /// `purpose` → `nodekey:…` (`app`, `server`).
    pub keys: std::collections::BTreeMap<String, String>,
}

/*
CDXC:RemotePairing 2026-11-10 DECISION:
User (Q2106, with the conditions "it must not break older iPhone versions and must not require
re-pairing"): a computer that is already paired gets Easy Connect keys of its own on this computer,
on its own, with nothing to approve or click. It holds no device token (a computer never gets one),
so it signs the request with the pairing device key this computer already stored for it; the row
is found by that key, the timestamp must be fresh and newer than its last, and only then do the
keys go on the allow-list beside its pairing key, which stays valid. Phones keep their own route
(`/api/registerEasyConnectClientKey`, device token), and an older computer never asks.
SEE-ALSO: server/src/remote_access/computer_link_keys.rs (the asking side),
server/src/remote_access/paired_devices.rs (`register_device_purpose_keys`).
*/
/// Verifies a paired computer's signed request and registers its keys. Answers `{ changed }`.
pub fn register_computer_keys_signed(
    paths: &GxserverPaths,
    db: &Connection,
    tailcat_runtime: &TailcatRuntime,
    pairing_runtime: &RemotePairingRuntime,
    ask: SignedComputerKeysParams,
) -> Result<Value, PairDeviceError> {
    let now = now_ms();
    let refused = || {
        PairDeviceError::BadSignature(
            "This computer doesn't know that device key, or the clocks are more than five minutes apart.".to_string(),
        )
    };
    // Never a server link's own row (review of #674, finding 1): the keys belong with the pairing
    // the computer's app uses, and must not go when the link is removed. A computer linked only as
    // a server has no such row, and keeps dialing as it paired.
    let link_rows = super::server_links::pinned_device_ids(paths);
    let device = RemotePairingRepository::new(db)
        .list_devices()?
        .into_iter()
        .find(|device| {
            device.status == PairedDeviceStatus::Paired
                && !link_rows.contains(&device.id)
                && device
                    .device_key
                    .as_ref()
                    .is_some_and(|key| key.public_key == ask.device_key)
        })
        .ok_or_else(refused)?;
    let keys: Vec<(String, String)> = ask
        .keys
        .iter()
        .map(|(purpose, key)| (purpose.clone(), key.trim().to_string()))
        .collect();
    let payload = ghostex_gx_protocol::pairing::easy_connect_client_keys_payload(
        &ask.device_key,
        ask.timestamp_ms,
        &keys,
    );
    // As with a token renewal, the signature is checked before the timestamp is remembered.
    if !timestamp_is_fresh(ask.timestamp_ms, now)
        || !verify_device_signature(&ask.device_key, &payload, &ask.signature)
        || !pairing_runtime
            .accept_renewal_timestamp(&format!("easyConnectKeys:{}", device.id), ask.timestamp_ms)
    {
        return Err(refused());
    }
    match super::paired_devices::register_device_purpose_keys(
        paths,
        db,
        tailcat_runtime,
        &device.id,
        &keys,
    )? {
        Ok(changed) => Ok(json!({ "changed": changed })),
        Err(super::paired_devices::LinkKeyError::HeldByAnotherDevice { name, paired }) => {
            Err(PairDeviceError::KeyHeldByAnotherDevice { name, paired })
        }
        Err(super::paired_devices::LinkKeyError::EasyConnectOff) => Err(
            PairDeviceError::BadRequest(crate::tailcat::EASY_CONNECT_OFF_REFUSAL.to_string()),
        ),
        Err(_) => Err(PairDeviceError::BadRequest(
            "keys must name app or server, each with a nodekey: public key.".to_string(),
        )),
    }
}

fn log_authorized_key_rollback_failure(
    logger: &GxserverLogger,
    device_id: &str,
    error: &anyhow::Error,
) {
    let _ = logger.log(GxserverLogInput {
        level: LogLevel::Error,
        event: "remotePairing.authorizedKeyRollbackFailed".to_string(),
        server_id: None,
        request_id: None,
        client: None,
        duration_ms: None,
        error: Some(format!("{error:#}")),
        details: Some(serde_json::json!({ "deviceId": device_id })),
    });
}

fn log_replaced_pairings(
    logger: &GxserverLogger,
    device_id: &str,
    replaced: &[RemotePairedDeviceRecord],
) {
    let replaced_ids: Vec<&str> = replaced.iter().map(|device| device.id.as_str()).collect();
    let _ = logger.log(GxserverLogInput {
        level: LogLevel::Info,
        event: "remotePairing.earlierPairingsReplaced".to_string(),
        server_id: None,
        request_id: None,
        client: None,
        duration_ms: None,
        error: None,
        details: Some(serde_json::json!({
            "deviceId": device_id,
            "replacedDeviceIds": replaced_ids,
        })),
    });
}

/// An earlier entry stays listed when its key line or its push registrations could not be removed.
fn log_replaced_pairing_kept(
    logger: &GxserverLogger,
    device: &RemotePairedDeviceRecord,
    error: &anyhow::Error,
) {
    let _ = logger.log(GxserverLogInput {
        level: LogLevel::Warn,
        event: "remotePairing.earlierPairingKept".to_string(),
        server_id: None,
        request_id: None,
        client: None,
        duration_ms: None,
        error: Some(format!("{error:#}")),
        details: Some(serde_json::json!({ "deviceId": device.id })),
    });
}

/// The key of its own that an earlier entry had is still on the allow-list.
fn log_dropped_key_kept(logger: &GxserverLogger, device_id: &str, error: &anyhow::Error) {
    let _ = logger.log(GxserverLogInput {
        level: LogLevel::Warn,
        event: "remotePairing.droppedKeyKept".to_string(),
        server_id: None,
        request_id: None,
        client: None,
        duration_ms: None,
        error: Some(format!("{error:#}")),
        details: Some(serde_json::json!({ "deviceId": device_id })),
    });
}

/// The refusal naming the entry that holds the key (review of finding 6, finding 2): its name and
/// the day it paired, in the words Settings > Devices uses for it ("today", "yesterday", "Nov 10").
fn key_held_by(holder: &RemotePairedDeviceRecord) -> PairDeviceError {
    PairDeviceError::KeyHeldByAnotherDevice {
        name: holder.name.clone(),
        paired: paired_day(&holder.paired_at, chrono::Local::now()),
    }
}

/// As `format_paired_device_day` in the desktop's Settings > Devices model.
pub(crate) fn paired_day(iso: &str, now: chrono::DateTime<chrono::Local>) -> String {
    use chrono::Datelike as _;
    let Ok(time) = chrono::DateTime::parse_from_rfc3339(iso) else {
        return "on an unknown day".to_string();
    };
    let time = time.with_timezone(&chrono::Local);
    match (now.date_naive() - time.date_naive()).num_days() {
        days if days <= 0 => "today".to_string(),
        1 => "yesterday".to_string(),
        _ if time.year() == now.year() => format!("{} {}", time.format("%b"), time.day()),
        _ => format!("{} {}, {}", time.format("%b"), time.day(), time.year()),
    }
}

fn record_pair_device_attempt() -> Result<(), PairDeviceError> {
    let now = Instant::now();
    {
        let mut locked_until = PAIR_DEVICE_LOCKED_UNTIL
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(until) = *locked_until {
            if now < until {
                return Err(PairDeviceError::RateLimited);
            }
            *locked_until = None;
        }
    }
    let mut attempts = PAIR_DEVICE_ATTEMPTS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    attempts.retain(|attempt| now.duration_since(*attempt) < PAIR_DEVICE_ATTEMPT_WINDOW);
    if attempts.len() >= PAIR_DEVICE_ATTEMPT_LIMIT {
        return Err(PairDeviceError::RateLimited);
    }
    attempts.push(now);
    Ok(())
}
