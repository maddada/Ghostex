//! Pushes to a phone that registered an APNs device token: its alerts and start messages go to the
//! push relay's `POST /push/v1/alert` (server/push-relay/README.md), never to Expo.

use base64::Engine as _;
use ring::{
    aead::{Aad, LessSafeKey, Nonce, UnboundKey, CHACHA20_POLY1305, NONCE_LEN},
    rand::{SecureRandom, SystemRandom},
};
use serde_json::{json, Value};

use crate::live_activity::relay::{relay_url_from_env, RelayClient, RelayOutcome};

use super::{
    expo::{Failure, SendOutcome},
    message::{alert_data, thread_id, AlertEvent},
    registration::PAIRING_KEY_BYTES,
    relay_registrations::ApnsEnvironment,
};

/// The relay's route for alerts and background pushes, beside its Live Activity route.
const ALERT_PATH: &str = "/push/v1/alert";
/// The relay's kind for a push that only wakes the app.
const BACKGROUND_KIND: &str = "background";
/// The envelope's format version, its first byte.
const ENVELOPE_VERSION: u8 = 1;

/// The alert route on the host of `relay_url`, the Live Activity relay URL
/// (`GHOSTEX_LIVE_ACTIVITY_RELAY_URL` or Ghostex's own relay): one relay serves both.
pub(crate) fn alert_url(relay_url: &str) -> String {
    let authority = relay_url.find("://").map_or(0, |at| at + 3);
    let origin_end = relay_url[authority..]
        .find('/')
        .map_or(relay_url.len(), |at| authority + at);
    format!("{}{ALERT_PATH}", &relay_url[..origin_end])
}

/// A client for the relay's alert route.
pub(crate) fn alert_client() -> RelayClient {
    RelayClient::new(alert_url(&relay_url_from_env()))
}

/// The envelope for an alert's `title` and `body`, sealed with the phone's pairing key under a fresh
/// random nonce; `None` only when the system's random source fails.
pub(crate) fn seal_alert(key: &[u8; PAIRING_KEY_BYTES], title: &str, body: &str) -> Option<String> {
    let mut nonce = [0u8; NONCE_LEN];
    SystemRandom::new().fill(&mut nonce).ok()?;
    let sealing = LessSafeKey::new(UnboundKey::new(&CHACHA20_POLY1305, key).ok()?);
    let mut sealed = json!({ "title": title, "body": body })
        .to_string()
        .into_bytes();
    sealing
        .seal_in_place_append_tag(
            Nonce::assume_unique_for_key(nonce),
            Aad::empty(),
            &mut sealed,
        )
        .ok()?;
    let mut envelope = Vec::with_capacity(1 + NONCE_LEN + sealed.len());
    envelope.push(ENVELOPE_VERSION);
    envelope.extend_from_slice(&nonce);
    envelope.extend_from_slice(&sealed);
    Some(base64::engine::general_purpose::STANDARD.encode(envelope))
}

/// The relay request for one alert.
///
/// CDXC:Notifications 2026-11-11 DECISION: User: push goes through Apple's push service by the push relay, as native as possible. A phone that registered an APNs device token gets its alerts through the relay; a phone that registered an Expo token keeps the Expo path unchanged, as phones from 11.2.1 on must keep working.
/// CDXC:Notifications 2026-11-14 DECISION: User accepted that an alert's text travels end to end encrypted with the pairing key, so the relay and Apple see only a generic text. The title and body go only into `envelope`: UTF-8 JSON `{"title","body"}` sealed with ChaCha20-Poly1305 under the phone's pairing key, no associated data, as the version byte 1, the 12-byte nonce, then the ciphertext with its 16-byte tag, in standard base64 (the phone app's notification service extension opens exactly this, GhostexAlertEnvelope.swift). `kind` picks the relay's fixed words for the event, `data` and `threadId` carry identifiers only. A phone without a key gets the fixed words alone, never the text in the clear.
/// CDXC:Notifications 2026-12-04 WHY: the relay takes `openSessionId` and the `ghostex://` link `url` in `data` and the sound file the phone chose for the kind (server/push-relay/src/native.rs, `AlertData` and `valid_sound`), so a tap on a worker's approval opens its coordinator, a tap on an accounts alert opens the accounts screen, and the alert plays the chosen sound, as through Expo. This replaces the 2026-12-01 entry, written when the relay refused `openSessionId` and `url` and took only the standard sound.
/// SEE-ALSO: server/push-relay/src/native.rs (`AlertRequest`, `ALERT_WORDS`), server/push-relay/README.md.
#[allow(clippy::too_many_arguments)]
pub(crate) fn alert_request(
    token: &str,
    environment: ApnsEnvironment,
    machine_id: &str,
    event: &AlertEvent,
    relay_kind: &str,
    timestamp_secs: i64,
    sound: Option<&str>,
    envelope: Option<String>,
) -> Value {
    let mut request = json!({
        "token": token,
        "environment": environment.as_str(),
        "kind": relay_kind,
        "timestamp": timestamp_secs,
        "threadId": thread_id(machine_id, &event.session_id),
        "data": alert_data(machine_id, event),
    });
    if let Some(envelope) = envelope {
        request["envelope"] = json!(envelope);
    }
    // A Silent kind, or a notice right after another one sounded, shows without the sound; the
    // sound is the file the phone chose for the kind (push/sounds.rs), else `default`.
    if let Some(sound) = sound {
        request["sound"] = json!(sound);
    }
    request
}

/// The relay request for a start message: a background push that only wakes the app, as the Expo
/// start message does.
pub(crate) fn background_request(
    token: &str,
    environment: ApnsEnvironment,
    timestamp_secs: i64,
) -> Value {
    json!({
        "token": token,
        "environment": environment.as_str(),
        "kind": BACKGROUND_KIND,
        "timestamp": timestamp_secs,
    })
}

/// The relay's answer in the sender's terms: only its "token gone" removes the registration; rate
/// limits, server errors and no answer are retried as Expo's are.
pub(crate) fn send_outcome(outcome: RelayOutcome) -> SendOutcome {
    match outcome {
        RelayOutcome::Sent => SendOutcome::Sent,
        RelayOutcome::RetryAfter(after) => SendOutcome::Retry {
            after: Some(after),
            code: Failure::code("rate-limited"),
        },
        RelayOutcome::TokenGone => SendOutcome::DeviceNotRegistered,
        RelayOutcome::NotConfigured => SendOutcome::Failed(Failure::code("not-configured")),
        RelayOutcome::Failed { code, retry: true } => SendOutcome::Retry {
            after: None,
            code: Failure::code(code),
        },
        RelayOutcome::Failed { code, retry: false } => SendOutcome::Failed(Failure::code(code)),
    }
}
