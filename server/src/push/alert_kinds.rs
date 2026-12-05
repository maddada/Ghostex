//! The separate Approvals, Questions and Waiting choices of the phones that send them
//! (`approvals`, `questions`, `waiting` and `workerQuestions` in `/api/registerPushToken`).
//!
//! CDXC:Notifications 2026-12-01 WHY: the choices live in their own file next to the
//! registrations, as the sound files do (push/sounds.rs), not in `push-registrations.json`: that
//! file is read with unknown fields refused, so a new field there would make an older gxserver
//! (after going back a version) read every phone's registration as damaged and stop all pushes.
//! Each entry names the registration it belongs to (`registeredAt`), so an entry left from before
//! the phone registered again (on an older gxserver, which does not know this file) is not used.
//! A missing or unreadable file only costs the separate choices: the phone's combined Needs you
//! choice, which every registration keeps, decides as for an older phone.

use std::{collections::BTreeMap, fs, io, path::Path};

use serde::{Deserialize, Serialize};

use super::store::{AlertChoice, PushRegistration};

pub(crate) const ALERT_KINDS_FILE_NAME: &str = "push-alert-kinds.json";
pub(crate) const ALERT_KINDS_TEMP_FILE_NAME: &str = "push-alert-kinds.json.tmp";

/// One phone's separate choices, with the `registeredAt` of the registration they came with.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct SplitAlertChoices {
    pub(crate) registered_at: String,
    pub(crate) approvals: AlertChoice,
    pub(crate) questions: AlertChoice,
    pub(crate) waiting: AlertChoice,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(crate) worker_questions: bool,
}

/// The separate choices of `registrations` that hold them, by computer id.
pub(crate) fn alert_kinds_of(
    registrations: &[PushRegistration],
) -> BTreeMap<String, SplitAlertChoices> {
    registrations
        .iter()
        .filter_map(|registration| {
            let alerts = registration.alerts?;
            Some((
                registration.machine_id.clone(),
                SplitAlertChoices {
                    registered_at: registration.registered_at.clone(),
                    approvals: alerts.approvals?,
                    questions: alerts.questions?,
                    waiting: alerts.waiting?,
                    worker_questions: alerts.worker_questions,
                },
            ))
        })
        .collect()
}

/// Puts each entry of `kinds` into the registration it belongs to: same computer id, same
/// `registeredAt`, and choices of its own (`alerts`).
pub(crate) fn apply_alert_kinds(
    registrations: &mut [PushRegistration],
    kinds: &BTreeMap<String, SplitAlertChoices>,
) {
    for registration in registrations {
        let Some(split) = kinds.get(&registration.machine_id) else {
            continue;
        };
        if split.registered_at != registration.registered_at {
            continue;
        }
        if let Some(alerts) = registration.alerts.as_mut() {
            alerts.approvals = Some(split.approvals);
            alerts.questions = Some(split.questions);
            alerts.waiting = Some(split.waiting);
            alerts.worker_questions = split.worker_questions;
        }
    }
}

/// The phones' separate choices by computer id; none when the file is missing or unreadable.
pub(crate) fn read_alert_kinds(file: &Path) -> BTreeMap<String, SplitAlertChoices> {
    let Ok(bytes) = fs::read(file) else {
        return BTreeMap::new();
    };
    serde_json::from_slice(&bytes).unwrap_or_default()
}

/// The bytes to write for `kinds`, or `None` when the file should not exist.
pub(crate) fn alert_kinds_bytes(
    kinds: &BTreeMap<String, SplitAlertChoices>,
) -> io::Result<Option<Vec<u8>>> {
    if kinds.is_empty() {
        return Ok(None);
    }
    serde_json::to_vec(kinds).map(Some).map_err(io::Error::from)
}
