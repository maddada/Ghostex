//! Pushes to a phone that registered an APNs device token: its alerts and start messages go to the
//! push relay's `POST /push/v1/alert` (server/push-relay/README.md), never to Expo.

use base64::Engine as _;
use ring::{
    aead::{Aad, LessSafeKey, Nonce, UnboundKey, CHACHA20_POLY1305, NONCE_LEN},
    rand::{SecureRandom, SystemRandom},
};
use serde_json::{json, Value};

use crate::live_activity::relay::{relay_url_from_env, RelayClient, RelayOutcome};
use crate::notification_feed::screen_target::{PushScreenTarget, REASON_WAITING_WINDOW};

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

/// The link to the window an alert waits on, if any: at most 106 of the relay's 128 characters.
///
/// CDXC:RemoteScreen 2026-12-24 WHY: `mode` is `fullDisplayZoom` whatever "Opened from a notification" says. The computer applies that setting itself when it takes the picture and shows only the window while it says "That window" (`effective_mode` in remote_screen/snapshot.rs), but the phone app reads a link without `mode` as a wish for the window alone, which would win over "Whole screen". A fixed word also tells the relay and Apple nothing about the setting.
/// SEE-ALSO: apps/mobile/app/src/notifications/screenTarget.ts (`shouldRouteTapToRemoteScreen`, `parseRemoteScreenParams`).
fn window_link(target: &PushScreenTarget) -> Option<String> {
    let link = format!("ghostex://remote-screen?reason={}", target.reason);
    let Some(window_id) = target.window_id else {
        return (target.reason == REASON_WAITING_WINDOW).then_some(link);
    };
    let display = target
        .display_id
        .map(|display_id| format!("&displayId={display_id}"))
        .unwrap_or_default();
    Some(format!(
        "{link}&windowId={window_id}{display}&mode=fullDisplayZoom"
    ))
}

/// The relay request for one alert.
///
/// CDXC:Notifications 2026-11-11 WHY: a phone app that takes its pushes straight from Apple has no Expo token, so a phone that registered an APNs device token gets its alerts through the push relay, which sends them to Apple's push service; a phone that registered an Expo token keeps the Expo path unchanged, as phones from 11.2.1 on must keep working.
/// CDXC:Notifications 2026-11-14 WHY: an alert's text can name agents, projects and sessions, and neither the relay nor Apple needs it to deliver the alert, so it travels end to end encrypted with the pairing key and they see only a generic text. The title and body go only into `envelope`: UTF-8 JSON `{"title","body"}` sealed with ChaCha20-Poly1305 under the phone's pairing key, no associated data, as the version byte 1, the 12-byte nonce, then the ciphertext with its 16-byte tag, in standard base64 (the phone app's notification service extension opens exactly this, GhostexAlertEnvelope.swift). `kind` picks the relay's fixed words for the event, `data` and `threadId` carry identifiers only. A phone without a key gets the fixed words alone, never the text in the clear.
/// CDXC:Notifications 2026-12-04 WHY: the relay takes `openSessionId` and the `ghostex://` link `url` in `data` and the sound file the phone chose for the kind (server/push-relay/src/native.rs, `AlertData` and `valid_sound`), so a tap on a worker's approval opens its coordinator, a tap on an accounts alert opens the accounts screen, and the alert plays the chosen sound, as through Expo.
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
    let mut data = alert_data(machine_id, event);
    if data.get("url").is_none() {
        if let Some(link) = event.screen_target.as_ref().and_then(window_link) {
            data["url"] = json!(link);
        }
    }
    let mut request = json!({
        "token": token,
        "environment": environment.as_str(),
        "kind": relay_kind,
        "timestamp": timestamp_secs,
        "threadId": thread_id(machine_id, &event.session_id),
        "data": data,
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
