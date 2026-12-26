//! What a computer asks the `/push/` routes to send, checked, and the Apple payload built from it.
//!
//! An alert's visible words are the relay's own: the caller names an event (`kind`) and the relay shows that
//! event's fixed words from `ALERT_WORDS` (`OTHER_WORDS` for an event it does not know) under the fixed title
//! `ALERT_TITLE`, so nobody can put their own words into the alert's clear text through the relay. The names are meant to travel only inside `envelope`, which the
//! computer is meant to encrypt for the phone's notification service extension. What else reaches Apple readable
//! is held to the form of identifiers: `threadId` is one identifier, `data` carries the identifiers a
//! tap needs and an app link, and `sound` names a sound file of the app. The relay enforces form and size; that the
//! envelope really is encrypted and that the identifiers carry no names only the computer that sends and the phone
//! that receives can guarantee. A widget push carries no snapshot content: its fixed payload, the token, push type,
//! topic, priority and expiry go to Apple.

use base64::engine::general_purpose::STANDARD;
use base64::Engine as _;
use serde::{Deserialize, Serialize};
use serde_json::{json, Map};

use crate::apns::{Outgoing, PushType};
use crate::request::{valid_token, Environment, Refusal};
use crate::MAX_APNS_PAYLOAD_BYTES;

/// The title every alert shows unless the phone decrypts the envelope and replaces it.
pub const ALERT_TITLE: &str = "Ghostex";
/// Each event's fixed words: gxserver's alert words for each of its kinds (`server/src/push/message.rs`,
/// `AlertKind::words` and `AlertKind::relay_kind`).
pub const ALERT_WORDS: &[(&str, &str)] = &[
    ("finished", "Finished"),
    ("approval", "Waiting for approval"),
    ("waiting", "Waiting for you"),
    ("question", "Has a question"),
    ("failed", "Ended with an error"),
    ("security", "Check this was you"),
    ("stuck", "Not moving: it may be stuck"),
    ("blocked", "Blocked: out of usage on every account"),
    ("threadReport", "Reported to its coordinator"),
    ("outOfMemory", "Stopped to free memory"),
    (
        "usageLow",
        "Running low: sign in to another account on your computer",
    ),
    (
        "approvalWaiting",
        "Waiting for your approval: tap to open Approvals",
    ),
    (
        "lowDisk",
        "Under 20 GB free. Storage on your computer shows what fills it.",
    ),
    ("computerLoad", "Tap to have an agent free up room"),
    (
        "signInEnds",
        "Renew it before then, or chats using it stop.",
    ),
];
/// What the relay calls an event it does not know, in its log, and the words such an alert shows.
///
/// CDXC:Notifications 2026-12-26 WHY: computers get new kinds of notifications and new fields before this relay does, and a refusal would lose those alerts without anybody noticing. So an unknown event goes out with these words (a phone that opens the envelope shows the computer's own), and a field the relay does not know is left out of the push instead of failing it. It never passes such a field on, because nothing here has checked what is in it.
pub const OTHER_KIND: &str = "other";
pub const OTHER_WORDS: &str = "Open Ghostex to see what is new";
/// The kind of a background push: no alert, only `content-available`.
pub const BACKGROUND_KIND: &str = "background";
/// The longest envelope, in base64 characters: with every other field at its limit, the payload stays under Apple's
/// 4 KB as long as the identifiers hold no characters JSON escapes (`"` or `\`); a payload that grows past it is
/// refused with 413 by the size check before sending.
pub const MAX_ENVELOPE_CHARS: usize = 2880;
/// The envelope's format version, its first byte once decoded; then a 12-byte nonce, then the ciphertext with its
/// 16-byte tag.
pub const ENVELOPE_VERSION: u8 = 1;
const ENVELOPE_NONCE_BYTES: usize = 12;
const ENVELOPE_TAG_BYTES: usize = 16;
/// Meant to match the phone's limits for the identifiers of a push (`src/notifications/pushMessage.ts` in the
/// phone app; not checked here).
const IDENTIFIER_MAX: usize = 64;
/// gxserver's machine id and session id, each up to `IDENTIFIER_MAX`, joined by `:`.
const THREAD_ID_MAX: usize = 2 * IDENTIFIER_MAX + 1;
const NOTIFICATION_ID_MAX: usize = 128;
const INBOX_ITEM_MAX: usize = 128;
/// The only links an alert carries open the phone app.
const APP_LINK_PREFIX: &str = "ghostex://";
const APP_LINK_MAX: usize = 128;
/// The standard notification sound.
const DEFAULT_SOUND: &str = "default";
const SOUND_NAME_MAX: usize = 64;
/// How far the event's time may lie from the relay's clock, as for a Live Activity push.
const TIMESTAMP_PAST_S: i64 = 3600;
const TIMESTAMP_FUTURE_S: i64 = 300;
/// Apple's expiry: an alert an hour after its event (gxserver's `ALERT_TTL_MS`), a background push 10 minutes
/// after it, a widget push an hour after the relay received it.
const ALERT_TTL_S: i64 = 3600;
const BACKGROUND_TTL_S: i64 = 600;
const WIDGETS_TTL_S: i64 = 3600;

/// The body of `POST /push/v1/alert`. A field that is not listed here is ignored (`OTHER_KIND` has the reason).
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AlertRequest {
    /// The app's device token, hex.
    pub token: String,
    #[serde(default)]
    pub environment: Environment,
    /// An event of `ALERT_WORDS`, one this relay does not know yet, or `background`.
    pub kind: String,
    /// The title and body for the phone, standard base64, meant to be encrypted by the computer (the relay checks
    /// only the form). Alerts only.
    #[serde(default)]
    pub envelope: Option<String>,
    /// gxserver's `<machineId>:<sessionId>`, taken whole; iOS stacks the alerts of one thread together (Apple's
    /// documentation). Alerts only.
    #[serde(default)]
    pub thread_id: Option<String>,
    /// What a tap on the alert is meant to open, as the phone reads it (not checked here). Alerts only.
    #[serde(default)]
    pub data: Option<AlertData>,
    /// The sound the alert plays: `default`, or a sound file the phone app bundles (`valid_sound`). Without it the
    /// alert is silent. Alerts only.
    #[serde(default)]
    pub sound: Option<String>,
    /// Unix seconds of the event.
    pub timestamp: i64,
}

/// The identifiers a tap needs and the app link it may follow, as gxserver's Expo push carries them in `data`
/// (`server/src/push/message.rs`). Meant to be identifiers and app links only, never names or text; the relay
/// checks only their form. A field that is not listed here is left out of the push (`OTHER_KIND` has the reason).
#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AlertData {
    pub kind: String,
    pub machine_id: String,
    pub session_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notification_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worker: Option<bool>,
    /// The session a tap opens when it is not `sessionId`: gxserver names the coordinator for a thread's approval,
    /// where the card is relayed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub open_session_id: Option<String>,
    /// The line of the Inbox a tap opens, by its id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inbox_item: Option<String>,
    /// A link into the phone app that a tap follows instead of opening a session: gxserver sends
    /// `ghostex://accounts` when every account of a provider is out of usage, and
    /// `ghostex://remote-screen?…` with the window's and the screen's number when an agent waits on a window.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
}

/// The body of `POST /push/v1/widgets`.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct WidgetsRequest {
    /// The widget extension's push token, hex.
    pub token: String,
    #[serde(default)]
    pub environment: Environment,
}

/// A checked `/push/` request, ready for Apple.
#[derive(Debug, Clone)]
pub struct NativePush {
    pub token: String,
    pub environment: Environment,
    pub push_type: PushType,
    /// For the log: the event (`other` for one this relay does not know), `background` or `widgets`.
    pub kind: &'static str,
    pub priority: u8,
    pub payload: Vec<u8>,
    pub expiration: i64,
}

impl NativePush {
    pub fn outgoing(&self) -> Outgoing<'_> {
        Outgoing {
            token: &self.token,
            environment: self.environment,
            push_type: self.push_type,
            priority: self.priority,
            expiration: self.expiration,
            payload: &self.payload,
        }
    }
}

/// The fixed words of `kind`, with the table's own name for it.
pub fn alert_words(kind: &str) -> Option<(&'static str, &'static str)> {
    ALERT_WORDS
        .iter()
        .find(|(name, _)| *name == kind)
        .map(|(name, words)| (*name, *words))
}

fn checked_token(token: &str) -> Result<String, Refusal> {
    if !valid_token(token) {
        return Err(Refusal::bad(
            "token must be a device token in hex (64 to 512 characters).",
        ));
    }
    Ok(token.to_ascii_lowercase())
}

fn too_large(payload: &[u8]) -> Refusal {
    Refusal {
        status: 413,
        code: "too-large",
        detail: format!(
            "The push is {} bytes; Apple takes at most {MAX_APNS_PAYLOAD_BYTES}.",
            payload.len()
        ),
    }
}

/// Printable ASCII without spaces, at most `max` characters: meant to match how the computer writes its
/// identifiers and the phone reads them.
fn identifier(value: &str, max: usize) -> bool {
    (1..=max).contains(&value.len()) && value.bytes().all(|byte| (0x21..=0x7e).contains(&byte))
}

/// One identifier of up to `THREAD_ID_MAX` characters, not split.
///
/// CDXC:Notifications 2026-12-07 WHY: gxserver writes `<machineId>:<sessionId>` (server/src/push/message.rs, `thread_id`), but the machine id the phone registers may itself hold a colon, so splitting at the first `:` refused alerts that gxserver's Expo push delivers (a machine id `:lab`, or a colon in a long one). Expo takes the thread id as an opaque string; so does the relay, with the identifier rule for its characters.
fn valid_thread_id(thread_id: &str) -> bool {
    identifier(thread_id, THREAD_ID_MAX)
}

fn valid_data(data: &AlertData) -> bool {
    identifier(&data.kind, IDENTIFIER_MAX)
        && identifier(&data.machine_id, IDENTIFIER_MAX)
        && identifier(&data.session_id, IDENTIFIER_MAX)
        && data
            .notification_id
            .as_deref()
            .is_none_or(|id| identifier(id, NOTIFICATION_ID_MAX))
        && data
            .open_session_id
            .as_deref()
            .is_none_or(|id| identifier(id, IDENTIFIER_MAX))
        && data
            .inbox_item
            .as_deref()
            .is_none_or(|id| identifier(id, INBOX_ITEM_MAX))
        && data.url.as_deref().is_none_or(valid_app_link)
}

/// `ghostex://` and the rest of an identifier: printable ASCII without spaces, at most `APP_LINK_MAX` in all.
fn valid_app_link(link: &str) -> bool {
    link.starts_with(APP_LINK_PREFIX) && identifier(link, APP_LINK_MAX)
}

/// `default`, or a file name of letters, digits, `_` and `-` ending in `.caf`, `.wav` or `.aiff` (the formats iOS
/// plays for a notification), at most 64 characters.
/// CDXC:Notifications 2026-12-04 SEE-ALSO: server/src/push/sounds.rs (`is_sound_name`, the rule gxserver applies to the sound the phone chose). The relay is its own crate, so the rule lives in both and changes in both.
fn valid_sound(value: &str) -> bool {
    if value == DEFAULT_SOUND {
        return true;
    }
    let Some((base, extension)) = value.rsplit_once('.') else {
        return false;
    };
    value.len() <= SOUND_NAME_MAX
        && !base.is_empty()
        && matches!(extension, "caf" | "wav" | "aiff")
        && base
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-')
}

/// Standard base64 of version 1, a 12-byte nonce and at least 16 more bytes (the ciphertext's tag); whether the
/// rest really is a ciphertext is not checked.
fn valid_envelope(envelope: &str) -> bool {
    STANDARD.decode(envelope.as_bytes()).is_ok_and(|bytes| {
        bytes.len() >= 1 + ENVELOPE_NONCE_BYTES + ENVELOPE_TAG_BYTES && bytes[0] == ENVELOPE_VERSION
    })
}

/// Checks an alert or background request at `now` (unix seconds) and builds Apple's payload.
pub fn prepare_alert(request: AlertRequest, now: i64) -> Result<NativePush, Refusal> {
    let token = checked_token(&request.token)?;
    if request.timestamp < now - TIMESTAMP_PAST_S || request.timestamp > now + TIMESTAMP_FUTURE_S {
        return Err(Refusal::bad(
            "timestamp must be the current time in unix seconds.",
        ));
    }
    if request.kind == BACKGROUND_KIND {
        if request.envelope.is_some()
            || request.thread_id.is_some()
            || request.data.is_some()
            || request.sound.is_some()
        {
            return Err(Refusal::bad(
                "A background push carries no envelope, threadId, data or sound.",
            ));
        }
        let payload = serde_json::to_vec(&json!({ "aps": { "content-available": 1 } }))
            .expect("a JSON value serializes");
        return Ok(NativePush {
            token,
            environment: request.environment,
            push_type: PushType::Background,
            kind: BACKGROUND_KIND,
            // Apple's documentation: a background push is taken only at priority 5.
            priority: 5,
            payload,
            expiration: request.timestamp + BACKGROUND_TTL_S,
        });
    }
    if !identifier(&request.kind, IDENTIFIER_MAX) {
        return Err(Refusal::bad(
            "kind must be 1 to 64 printable characters without spaces.",
        ));
    }
    let (kind, words) = alert_words(&request.kind).unwrap_or((OTHER_KIND, OTHER_WORDS));
    let mut aps = Map::new();
    aps.insert(
        "alert".into(),
        json!({ "title": ALERT_TITLE, "body": words }),
    );
    // Apple's documentation: the notification service extension runs only for an alert marked mutable.
    aps.insert("mutable-content".into(), json!(1));
    // As gxserver's Expo push sets `contentAvailable` on every alert: iOS may wake the app to refresh its Live
    // Activity and lists, when it sees fit.
    aps.insert("content-available".into(), json!(1));
    if let Some(thread_id) = request.thread_id {
        if !valid_thread_id(&thread_id) {
            return Err(Refusal::bad(
                "threadId must be 1 to 129 printable characters without spaces.",
            ));
        }
        aps.insert("thread-id".into(), json!(thread_id));
    }
    if let Some(sound) = request.sound {
        if !valid_sound(&sound) {
            return Err(Refusal::bad(
                "sound must be default or a sound file name: letters, digits, _ and - ending in .caf, .wav or .aiff, at most 64 characters.",
            ));
        }
        aps.insert("sound".into(), json!(sound));
    }
    let mut body = Map::new();
    body.insert("aps".into(), serde_json::Value::Object(aps));
    if let Some(envelope) = request.envelope {
        if envelope.len() > MAX_ENVELOPE_CHARS {
            return Err(Refusal {
                status: 413,
                code: "too-large",
                detail: format!(
                    "envelope is {} characters; at most {MAX_ENVELOPE_CHARS}.",
                    envelope.len()
                ),
            });
        }
        if !valid_envelope(&envelope) {
            return Err(Refusal::bad(
                "envelope must be standard base64 of version 1, a 12-byte nonce and the ciphertext with its 16-byte tag.",
            ));
        }
        body.insert("envelope".into(), json!(envelope));
    }
    if let Some(data) = request.data {
        if !valid_data(&data) {
            return Err(Refusal::bad(
                "data holds kind, machineId and sessionId (1 to 64 printable characters without spaces), optional notificationId (up to 128), optional worker, optional openSessionId (up to 64), optional inboxItem (up to 128) and optional url (a ghostex:// link of up to 128).",
            ));
        }
        body.insert(
            "data".into(),
            serde_json::to_value(&data).expect("the data serializes"),
        );
    }
    let payload = serde_json::to_vec(&body).expect("a JSON value serializes");
    if payload.len() > MAX_APNS_PAYLOAD_BYTES {
        return Err(too_large(&payload));
    }
    Ok(NativePush {
        token,
        environment: request.environment,
        push_type: PushType::Alert,
        kind,
        priority: 10,
        payload,
        expiration: request.timestamp + ALERT_TTL_S,
    })
}

/// Checks a widget push request at `now` (unix seconds) and builds Apple's payload.
pub fn prepare_widgets(request: WidgetsRequest, now: i64) -> Result<NativePush, Refusal> {
    let token = checked_token(&request.token)?;
    let payload = serde_json::to_vec(&json!({ "aps": { "content-changed": true } }))
        .expect("a JSON value serializes");
    Ok(NativePush {
        token,
        environment: request.environment,
        push_type: PushType::Widgets,
        kind: "widgets",
        // Apple's documentation: WidgetKit budgets these and reloads when it suits the phone; 5 asks Apple to
        // deliver with power in mind.
        priority: 5,
        payload,
        expiration: now + WIDGETS_TTL_S,
    })
}
