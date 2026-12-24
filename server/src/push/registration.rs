use axum::http::StatusCode;
use serde_json::{json, Map, Value};

use crate::{
    domain::read_domain_rpc_params,
    paths::GxserverPaths,
    protocol::{rpc_error, rpc_success},
    remote_access::RemotePairingRepository,
    server::{routed_json, AppState, RoutedResponse},
    storage::open_gxserver_database,
};

use super::channels::PushChannels;
use super::relay_registrations::{pairing_stands, ApnsEnvironment, ApnsRoute};
use super::sounds::PushSounds;
use super::store::{
    AlertChoice, AlertChoices, PushKinds, PushRegistration, PushRegistrationStore, PushStoreError,
};

pub(crate) const REGISTER_PUSH_TOKEN_ENDPOINT: &str = "/api/registerPushToken";
pub(crate) const MACHINE_ID_MAX: usize = 64;
pub(crate) const DEVICE_ID_MAX: usize = 128;
pub(crate) const SESSION_ID_MAX: usize = 64;
pub(crate) const NOTIFICATION_ID_MAX: usize = 128;
/// `ghostex server endpoint` lists this when `/api/registerPushToken` takes `apnsToken`,
/// `apnsEnvironment` and `pairingKey` and this computer sends those phones' alerts through the push
/// relay (`push/relay_alert.rs`).
pub(crate) const PUSH_RELAY_ALERTS_CAPABILITY: &str = "pushRelayAlerts";
/// The pairing key's length in bytes (ChaCha20-Poly1305's key).
pub(crate) const PAIRING_KEY_BYTES: usize = 32;

const REGISTER_FIELDS: &[&str] = &[
    "action",
    "token",
    "apnsToken",
    "apnsEnvironment",
    "pairingKey",
    "machineId",
    "kinds",
    "deviceId",
    "sessionNames",
    "hideProjectNames",
    "alerts",
    "sounds",
    "channels",
    "quietWhileActive",
];
const UNREGISTER_FIELDS: &[&str] = &["action", "machineId"];

enum PushTokenRequest {
    Register {
        token: String,
        apns: Option<ApnsRoute>,
        machine_id: String,
        kinds: PushKinds,
        device_id: Option<String>,
        session_names: bool,
        hide_project_names: bool,
        alerts: Option<AlertChoices>,
        sounds: Option<PushSounds>,
        channels: Option<PushChannels>,
        quiet_while_active: Option<bool>,
    },
    Unregister {
        machine_id: String,
    },
}

/// `ExpoPushToken[…]` or `ExponentPushToken[…]` around 8 to 64 URL-safe characters.
pub(crate) fn is_expo_push_token(value: &str) -> bool {
    let Some(inner) = value
        .strip_prefix("ExponentPushToken[")
        .or_else(|| value.strip_prefix("ExpoPushToken["))
        .and_then(|rest| rest.strip_suffix(']'))
    else {
        return false;
    };
    (8..=64).contains(&inner.len())
        && inner
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-')
}

/// 1 to `max` printable ASCII characters without spaces.
pub(crate) fn is_printable_id(value: &str, max: usize) -> bool {
    (1..=max).contains(&value.len()) && value.bytes().all(|byte| (0x21..=0x7e).contains(&byte))
}

/// An APNs device token as stored: 64 to 512 lowercase hex characters, whole bytes (the push
/// relay's own limits).
pub(crate) fn is_apns_token(value: &str) -> bool {
    (64..=512).contains(&value.len())
        && value.len().is_multiple_of(2)
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

/// The 32 bytes of a pairing key sent in standard base64.
pub(crate) fn pairing_key_bytes(value: &str) -> Option<[u8; PAIRING_KEY_BYTES]> {
    use base64::Engine as _;
    base64::engine::general_purpose::STANDARD
        .decode(value)
        .ok()?
        .try_into()
        .ok()
}

/// `caller_token_hash` is the SHA-256 of the paired phone's own API token when that token, not the
/// computer's main token, authorized the request (the dispatcher reads it from the request).
pub(crate) async fn handle_register_push_token_http(
    state: &AppState,
    endpoint_path: String,
    request_id: String,
    body: &Value,
    caller_token_hash: Option<String>,
) -> RoutedResponse {
    let request = match parse_push_token_request(body) {
        Ok(request) => request,
        Err(error) => return error.into_response(endpoint_path, request_id),
    };
    let paths = state.paths.clone();
    let outcome = tokio::task::spawn_blocking(move || {
        let caller = match caller_token_hash {
            Some(hash) => Some(paired_device_with_token(&paths, &hash)?),
            None => None,
        };
        apply_push_token_request(&paths, request, caller.as_deref())
    })
    .await
    .unwrap_or_else(|_| {
        Err(PushTokenError::internal(
            "The push registration task stopped before it finished.",
        ))
    });
    match outcome {
        Ok(()) => routed_json(
            Some(endpoint_path),
            StatusCode::OK,
            rpc_success(request_id, json!({})),
        ),
        Err(error) => error.into_response(endpoint_path, request_id),
    }
}

// Messages name the rule a field broke and never repeat what the caller sent: a token pasted
// into the wrong field must not come back in a response or a log.
fn parse_push_token_request(body: &Value) -> Result<PushTokenRequest, PushTokenError> {
    let params =
        read_domain_rpc_params(body).map_err(|error| PushTokenError::bad_request(error.message))?;
    match params.get("action").and_then(Value::as_str) {
        Some("register") => {
            reject_unknown_fields(&params, REGISTER_FIELDS)?;
            let (token, apns) = read_push_target(&params)?;
            let machine_id = read_machine_id(&params)?;
            let kinds = params
                .get("kinds")
                .and_then(|kinds| serde_json::from_value::<PushKinds>(kinds.clone()).ok())
                .ok_or_else(|| {
                    PushTokenError::bad_request(
                        "kinds must hold exactly the booleans finished, waiting and error.",
                    )
                })?;
            let device_id = match params.get("deviceId") {
                None => None,
                Some(value) => Some(
                    value
                        .as_str()
                        .filter(|device_id| is_printable_id(device_id, DEVICE_ID_MAX))
                        .ok_or_else(|| {
                            PushTokenError::bad_request(
                                "deviceId must be 1 to 128 printable characters without spaces.",
                            )
                        })?
                        .to_string(),
                ),
            };
            let hide_project_names = match params.get("hideProjectNames") {
                None => false,
                Some(value) => value.as_bool().ok_or_else(|| {
                    PushTokenError::bad_request("hideProjectNames must be a boolean.")
                })?,
            };
            // The phone's "Show session names" switch; a phone that sends none keeps names off.
            let session_names = match params.get("sessionNames") {
                None => false,
                Some(value) => value.as_bool().ok_or_else(|| {
                    PushTokenError::bad_request("sessionNames must be a boolean.")
                })?,
            };
            // The phone's Sound, Silent or Off for each kind; a phone that sends none keeps `kinds`.
            let alerts = match params.get("alerts") {
                None => None,
                Some(value) => Some(parse_alert_choices(value)?),
            };
            // The phone's sound file for each kind (push/sounds.rs); a phone that sends none keeps
            // the standard sound.
            let sounds = match params.get("sounds") {
                None => None,
                Some(value) => Some(
                    serde_json::from_value::<PushSounds>(value.clone())
                        .ok()
                        .filter(PushSounds::is_valid)
                        .ok_or_else(|| {
                            PushTokenError::bad_request(
                                "sounds must hold exactly finished and needsYou, each default or a .caf, .wav or .aiff file name.",
                            )
                        })?,
                ),
            };
            // An Android phone's notification channels (push/channels.rs); an iPhone sends none.
            let channels = match params.get("channels") {
                None => None,
                Some(value) => Some(
                    serde_json::from_value::<PushChannels>(value.clone())
                        .ok()
                        .filter(PushChannels::is_valid)
                        .ok_or_else(|| {
                            PushTokenError::bad_request(
                                "channels must hold exactly finished, needsYou and silent, each 1 to 64 letters, digits, underscores or hyphens.",
                            )
                        })?,
                ),
            };
            // Optional phone-side "Quiet the phone while I'm at a computer" switch; a phone that
            // sends none follows the computer's setting (default on).
            let quiet_while_active = match params.get("quietWhileActive") {
                None => None,
                Some(value) => Some(value.as_bool().ok_or_else(|| {
                    PushTokenError::bad_request("quietWhileActive must be a boolean.")
                })?),
            };
            Ok(PushTokenRequest::Register {
                token,
                apns,
                machine_id,
                kinds,
                device_id,
                session_names,
                hide_project_names,
                alerts,
                sounds,
                channels,
                quiet_while_active,
            })
        }
        Some("unregister") => {
            reject_unknown_fields(&params, UNREGISTER_FIELDS)?;
            Ok(PushTokenRequest::Unregister {
                machine_id: read_machine_id(&params)?,
            })
        }
        _ => Err(PushTokenError::bad_request(
            "action must be register or unregister.",
        )),
    }
}

/// The token pushes go to, and the relay route when it is an APNs device token.
///
/// CDXC:Notifications 2026-12-01 WHY: a phone that takes pushes straight from Apple sends its device token (`apnsToken`, hex), the token's `apnsEnvironment` and the `pairingKey` it made for this computer (32 random bytes, standard base64) instead of an Expo `token`; one registration holds one of the two, so a phone is never reached twice. The phone makes the key because its notification service extension looks it up by the computer id each push carries (`data.machineId`, this registration's `machineId`); the key arrives over the paired link with the registration, like the token, and each registration replaces the last, key included. Without a key the phone still gets its alerts, with the relay's fixed words only. A phone that sends neither new field keeps its Expo registration exactly as before.
fn read_push_target(
    params: &Map<String, Value>,
) -> Result<(String, Option<ApnsRoute>), PushTokenError> {
    let Some(apns_token) = params.get("apnsToken") else {
        if params.contains_key("apnsEnvironment") || params.contains_key("pairingKey") {
            return Err(PushTokenError::bad_request(
                "apnsEnvironment and pairingKey are sent only with apnsToken.",
            ));
        }
        let token = params
            .get("token")
            .and_then(Value::as_str)
            .filter(|token| is_expo_push_token(token))
            .ok_or_else(|| PushTokenError::bad_request("token must be an Expo push token."))?;
        return Ok((token.to_string(), None));
    };
    if params.contains_key("token") {
        return Err(PushTokenError::bad_request(
            "Send either token or apnsToken, not both.",
        ));
    }
    let token = apns_token
        .as_str()
        .map(str::to_ascii_lowercase)
        .filter(|token| is_apns_token(token))
        .ok_or_else(|| {
            PushTokenError::bad_request(
                "apnsToken must be an APNs device token in hex (64 to 512 characters).",
            )
        })?;
    let environment = params
        .get("apnsEnvironment")
        .and_then(|value| serde_json::from_value::<ApnsEnvironment>(value.clone()).ok())
        .ok_or_else(|| {
            PushTokenError::bad_request("apnsEnvironment must be production or sandbox.")
        })?;
    let pairing_key = match params.get("pairingKey") {
        None => None,
        Some(value) => Some(
            value
                .as_str()
                .filter(|key| pairing_key_bytes(key).is_some())
                .ok_or_else(|| {
                    PushTokenError::bad_request("pairingKey must be 32 bytes in standard base64.")
                })?
                .to_string(),
        ),
    };
    Ok((
        token,
        Some(ApnsRoute {
            environment,
            pairing_key,
        }),
    ))
}

const ALERT_FIELDS: &[&str] = &[
    "needsYou",
    "approvals",
    "questions",
    "waiting",
    "workerQuestions",
    "finished",
    "errors",
    "threadReports",
];

fn parse_alert_choices(value: &Value) -> Result<AlertChoices, PushTokenError> {
    let invalid = || {
        PushTokenError::bad_request(
            "alerts must hold finished, errors, threadReports and either needsYou or approvals, questions and waiting (each sound, silent or off, with optional boolean workerQuestions).",
        )
    };
    let map = value.as_object().ok_or_else(invalid)?;
    if !map.keys().all(|key| ALERT_FIELDS.contains(&key.as_str())) {
        return Err(invalid());
    }
    let choice = |key: &str| -> Result<AlertChoice, PushTokenError> {
        map.get(key)
            .and_then(|field| serde_json::from_value::<AlertChoice>(field.clone()).ok())
            .ok_or_else(invalid)
    };
    let optional_choice = |key: &str| -> Result<Option<AlertChoice>, PushTokenError> {
        match map.get(key) {
            None => Ok(None),
            Some(field) => serde_json::from_value::<AlertChoice>(field.clone())
                .map(Some)
                .map_err(|_| invalid()),
        }
    };
    let finished = choice("finished")?;
    let errors = choice("errors")?;
    let thread_reports = choice("threadReports")?;
    let needs_you = optional_choice("needsYou")?;
    let approvals = optional_choice("approvals")?;
    let questions = optional_choice("questions")?;
    let waiting = optional_choice("waiting")?;
    let worker_questions = match map.get("workerQuestions") {
        None => None,
        Some(field) => Some(field.as_bool().ok_or_else(invalid)?),
    };
    match (approvals, questions, waiting) {
        (Some(approvals), Some(questions), Some(waiting)) => Ok(AlertChoices {
            needs_you: approvals.more_alerting(questions).more_alerting(waiting),
            approvals: Some(approvals),
            questions: Some(questions),
            waiting: Some(waiting),
            worker_questions: worker_questions.unwrap_or(false),
            finished,
            errors,
            thread_reports,
        }),
        (None, None, None) if worker_questions.is_none() => {
            let needs_you = needs_you.ok_or_else(invalid)?;
            Ok(AlertChoices {
                needs_you,
                approvals: None,
                questions: None,
                waiting: None,
                worker_questions: false,
                finished,
                errors,
                thread_reports,
            })
        }
        _ => Err(invalid()),
    }
}

fn reject_unknown_fields(
    params: &Map<String, Value>,
    allowed: &[&str],
) -> Result<(), PushTokenError> {
    if params.keys().all(|key| allowed.contains(&key.as_str())) {
        Ok(())
    } else {
        Err(PushTokenError::bad_request(format!(
            "params may hold only {}.",
            allowed.join(", ")
        )))
    }
}

fn read_machine_id(params: &Map<String, Value>) -> Result<String, PushTokenError> {
    params
        .get("machineId")
        .and_then(Value::as_str)
        .filter(|machine_id| is_printable_id(machine_id, MACHINE_ID_MAX))
        .map(str::to_string)
        .ok_or_else(|| {
            PushTokenError::bad_request(
                "machineId must be 1 to 64 printable characters without spaces.",
            )
        })
}

/// CDXC:Notifications 2026-11-07 DECISION:
/// User, approving PR #473's iPhone push: "yes. fix pairing also": a phone removed from Paired devices must stop getting pushes. A phone that calls with its own API token (`caller_device`, every phone paired since per-device tokens) registers and unregisters only as itself: its registration is bound to its own pairing whatever `deviceId` it sends (another phone's id is refused), so removing it deletes that registration, and it cannot unregister another phone's computer id. This supersedes the 2026-10-31 rule that took the device id from the request body.
/// CDXC:Notifications 2026-10-31 WHY:
/// A caller with the computer's main token proves no phone, so the computer id and device id it sends are names, not proof of which phone is asking. A registration therefore never takes over what another binding holds: a token or a paired device already registered under another computer id is refused, and a computer id keeps the paired device it was registered with until it is unregistered. The phone unregisters and registers again to change either.
/// "It cannot unregister another phone's computer id" in the decision above holds for entries that name a paired device, not for those registered without one. Such an entry belongs to no phone: a registration that names one takes it over, and a phone calling with its own token may remove it, whichever phone made it, as with the Live Activity. Otherwise a phone that registered over SSH and paired later could neither change nor end its registration.
/// A device id must name a phone paired with this computer, checked while the store lock is held; unpairing holds the same lock from deleting that phone's registration until its pairing row is gone, so a registration racing an unpair cannot leave a token behind.
/// SEE-ALSO: server/src/remote_access/paired_devices.rs (unpair deletes the linked registration), `owned_by_another` in server/src/live_activity/registration.rs.
fn apply_push_token_request(
    paths: &GxserverPaths,
    request: PushTokenRequest,
    caller_device: Option<&str>,
) -> Result<(), PushTokenError> {
    let store = PushRegistrationStore::open(paths);
    let mut data = store.read()?;
    let stored = data.registrations.len();
    // Only a pairing known to be gone counts for nothing (`pairing_stands`).
    data.registrations
        .retain(|registration| pairing_stands(paths, registration).unwrap_or(true));
    let registrations = &mut data.registrations;
    match request {
        PushTokenRequest::Unregister { machine_id } => {
            if let Some(caller) = caller_device {
                if registrations.iter().any(|registration| {
                    registration.machine_id == machine_id
                        && registration
                            .device_id
                            .as_deref()
                            .is_some_and(|device_id| device_id != caller)
                }) {
                    return Err(PushTokenError::forbidden(
                        "This computer id is registered by another phone.",
                    ));
                }
            }
            let held = registrations
                .iter()
                .any(|registration| registration.machine_id == machine_id);
            registrations.retain(|registration| registration.machine_id != machine_id);
            if registrations.len() != stored {
                data.sounds.remove(&machine_id);
                data.channels.remove(&machine_id);
                store.write(&data)?;
            }
            // While the relay file cannot be read, `held` is an Expo registration. Its removal, once
            // saved, is confirmed: a released app that hears an error keeps taking itself for
            // registered and sends nothing when its notifications are turned on again. An earlier
            // registration of that phone in the unreadable file counts again once it reads. A phone
            // without an Expo registration may still be in that file: an error, as for an unreadable
            // push-registrations.json, so it does not take itself for signed off.
            if data.relay_file.damaged && !held {
                return Err(PushStoreError::RelayDamaged.into());
            }
        }
        PushTokenRequest::Register {
            token,
            apns,
            machine_id,
            kinds,
            device_id,
            session_names,
            hide_project_names,
            alerts,
            sounds,
            channels,
            quiet_while_active,
        } => {
            if apns.is_some() && data.relay_file.damaged {
                return Err(PushStoreError::RelayDamaged.into());
            }
            let device_id = match (caller_device, device_id) {
                (Some(caller), Some(sent)) if sent != caller => {
                    return Err(PushTokenError::forbidden(
                        "deviceId must name this phone's own pairing.",
                    ));
                }
                (Some(caller), _) => Some(caller.to_string()),
                (None, sent) => sent,
            };
            let existing = registrations
                .iter()
                .position(|registration| registration.machine_id == machine_id);
            // While the paired devices cannot be read, an Expo entry can stand before the relay
            // file's under the same id (`merge_registrations`). A registration for the relay asks and
            // replaces both: with an id twice, that file reads as damaged for every phone in it.
            let reach = existing
                .filter(|_| apns.is_none())
                .map_or(registrations.len(), |first| first + 1);
            if registrations[..reach].iter().any(|held| {
                held.machine_id == machine_id
                    && held.device_id.is_some()
                    && held.device_id != device_id
            }) {
                return Err(PushTokenError::conflict(
                    "This computer id is registered with a different pairing. Unregister it, then register again.",
                ));
            }
            let held_by_another_id = |holds: &dyn Fn(&PushRegistration) -> bool| {
                registrations.iter().any(|registration| {
                    registration.machine_id != machine_id && holds(registration)
                })
            };
            if held_by_another_id(&|registration| registration.token == token) {
                return Err(PushTokenError::conflict(
                    "This push token is registered under another computer id. Unregister that one first.",
                ));
            }
            if let Some(device_id) = device_id.as_deref() {
                if held_by_another_id(&|registration| {
                    registration.device_id.as_deref() == Some(device_id)
                }) {
                    return Err(PushTokenError::conflict(
                        "This paired phone is registered under another computer id. Unregister that one first.",
                    ));
                }
                if !paired_device_exists(paths, device_id)? {
                    return Err(PushTokenError {
                        status: StatusCode::NOT_FOUND,
                        code: "notFound",
                        message: "deviceId does not name a phone paired with this computer."
                            .to_string(),
                    });
                }
            }
            let machine_id_key = machine_id.clone();
            let registration = PushRegistration {
                token,
                machine_id,
                kinds,
                device_id,
                session_names,
                hide_project_names,
                alerts,
                quiet_while_active,
                apns,
                registered_at: chrono::Utc::now()
                    .to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
            };
            let beyond = registrations.split_off(reach);
            registrations.retain(|held| held.machine_id != machine_id_key);
            registrations.push(registration);
            registrations.extend(beyond);
            match sounds {
                Some(sounds) => data.sounds.insert(machine_id_key.clone(), sounds),
                None => data.sounds.remove(&machine_id_key),
            };
            match channels {
                Some(channels) => data.channels.insert(machine_id_key, channels),
                None => data.channels.remove(&machine_id_key),
            };
            store.write(&data)?;
        }
    }
    Ok(())
}

/// The paired phone whose own API token hashes to `token_hash`.
fn paired_device_with_token(
    paths: &GxserverPaths,
    token_hash: &str,
) -> Result<String, PushTokenError> {
    let unreadable = |_| PushTokenError::internal("The paired phones could not be read.");
    let db = open_gxserver_database(paths).map_err(unreadable)?;
    RemotePairingRepository::new(&db)
        .list_devices()
        .map_err(unreadable)?
        .into_iter()
        .find(|device| device.api_token_hash.as_deref() == Some(token_hash))
        .map(|device| device.id)
        .ok_or_else(|| {
            PushTokenError::forbidden("This phone is no longer paired with this computer.")
        })
}

pub(crate) fn paired_device_exists(
    paths: &GxserverPaths,
    device_id: &str,
) -> Result<bool, PushTokenError> {
    let unreadable = |_| PushTokenError::internal("The paired phones could not be read.");
    let db = open_gxserver_database(paths).map_err(unreadable)?;
    RemotePairingRepository::new(&db)
        .find_device(device_id)
        .map(|device| device.is_some())
        .map_err(unreadable)
}

pub(crate) struct PushTokenError {
    status: StatusCode,
    code: &'static str,
    message: String,
}

impl PushTokenError {
    fn bad_request(message: impl Into<String>) -> Self {
        Self {
            status: StatusCode::BAD_REQUEST,
            code: "badRequest",
            message: message.into(),
        }
    }

    fn forbidden(message: &str) -> Self {
        Self {
            status: StatusCode::FORBIDDEN,
            code: "forbidden",
            message: message.to_string(),
        }
    }

    fn conflict(message: &str) -> Self {
        Self {
            status: StatusCode::CONFLICT,
            code: "conflict",
            message: message.to_string(),
        }
    }

    fn internal(message: &str) -> Self {
        Self {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            code: "internalError",
            message: message.to_string(),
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

impl From<PushStoreError> for PushTokenError {
    fn from(error: PushStoreError) -> Self {
        Self {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            code: "internalError",
            message: error.to_string(),
        }
    }
}
