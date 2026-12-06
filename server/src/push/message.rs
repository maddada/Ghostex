use serde_json::{json, Map, Value};

use super::registration::{is_printable_id, NOTIFICATION_ID_MAX, SESSION_ID_MAX};
use super::store::{AlertChoice, PushKinds, PushRegistration};

/// How long an alert may wait for the phone, counted from the event.
pub(crate) const ALERT_TTL_MS: i64 = 3_600_000;
/// How long a background-only start message may wait for the phone, counted from the start.
pub(crate) const SILENT_TTL_MS: i64 = 60_000;
/// Expo's limit for one message.
const MESSAGE_BYTES_MAX: usize = 4096;
const TEXT_CHARS_MAX: usize = 120;

/// CDXC:Notifications 2026-10-31 WHY:
/// Field names and values follow Expo's page "Send notifications with the Expo Push Service" (docs.expo.dev/push-notifications/sending-notifications, read 2026-10-31): `contentAvailable` sets iOS `aps.content-available` and replaces the deprecated `_contentAvailable`; `sound` is "default", a bundled file name with its extension (push/sounds.rs), or left out for no sound; `ttl` is in seconds; `priority` is default, normal or high.
/// An alert names the agent and the project and says what happened in a few fixed words; it never carries the prompt, the reply, the feed row's text, the session title or tool details. It carries `contentAvailable` too, so the app may refresh its Live Activity, and plays the notification sound because the Live Activity has none of its own. A start message has no title, body or sound and only lets iOS start the app briefly in the background.
const CONTENT_AVAILABLE_FIELD: &str = "contentAvailable";
const ALERT_PRIORITY: &str = "high";
const SILENT_PRIORITY: &str = "normal";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AlertKind {
    Finished,
    NeedsInput,
    Failed,
    /// A sensitive action recorded in the security log (server/src/audit/notify.rs).
    Security,
    /// A device or computer waiting for your approval to pair or link here
    /// (CDXC:Security 2026-12-05 in server/src/audit/notify.rs): `security` on the wire, so phones
    /// of every version show it, with words that say it waits; its tap opens Approvals (`url`).
    ApprovalWaiting,
    /// A session not moving that nobody heals (the red dot): the phone's Error switch, as `failed`.
    Stuck,
    /// A session blocked on every account being out of usage (the red dot): the phone's Error
    /// switch, as `failed`. An error recovery could not get past is a `Failed` row already.
    Blocked,
    /// A thread under a coordinator finished a turn: the alert rule keeps it quiet on the computer,
    /// and only a phone whose Thread reports choice is not Off hears of it.
    ThreadReport,
    /// The memory guard stopped a command, restarted an agent or stopped a session because the
    /// computer was running out of memory (server/src/memory_guard/): the phone's Error switch, as
    /// `failed`, so phones of every version show it.
    OutOfMemory,
    /// An account a coordinator runs on is close to its limit and no other account can take over
    /// on this computer (server/src/accounts/usage_warning.rs): the phone's Error switch, as
    /// `failed`, so phones of every version show it.
    UsageLow,
}

impl AlertKind {
    pub(crate) fn wire(self) -> &'static str {
        match self {
            Self::Finished => "finished",
            Self::NeedsInput => "needsInput",
            // CDXC:Notifications 2026-11-08: the red dots ride the phone's existing `failed`
            // kind (its Error switch and Failed section); only the words differ.
            Self::Failed | Self::Stuck | Self::Blocked | Self::OutOfMemory | Self::UsageLow => {
                "failed"
            }
            Self::Security | Self::ApprovalWaiting => "security",
            Self::ThreadReport => "threadReport",
        }
    }

    fn words(self, has_question: bool) -> &'static str {
        match self {
            Self::Finished => "Finished",
            Self::NeedsInput if has_question => "Has a question",
            Self::NeedsInput => "Waiting for you",
            Self::Failed => "Ended with an error",
            Self::Security => "Security: check this was you",
            Self::ApprovalWaiting => "Waiting for your approval: tap to open Approvals",
            Self::Stuck => "Not moving: it may be stuck",
            Self::Blocked => "Blocked: out of usage on every account",
            Self::ThreadReport => "Reported to its coordinator",
            Self::OutOfMemory => "Stopped to free memory",
            Self::UsageLow => "Running low: sign in to another account on your computer",
        }
    }

    /// Security alerts (sensitive actions and device/computer pairing waits) always push to the
    /// phone immediately, even while active at a computer (CDXC:Notifications 2026-12-06).
    pub(crate) fn bypasses_quiet_while_active(self) -> bool {
        matches!(self, Self::Security | Self::ApprovalWaiting)
    }

    /// The phone's switch for this kind: finished, waiting (needs input) or error (failed).
    pub(crate) fn enabled(self, kinds: &PushKinds) -> bool {
        match self {
            Self::Finished => kinds.finished,
            Self::NeedsInput => kinds.waiting,
            Self::Failed | Self::Stuck | Self::Blocked | Self::OutOfMemory | Self::UsageLow => {
                kinds.error
            }
            // CDXC:Security 2026-11-08 WHY: the point of the notice is that the owner sees every sensitive action at once, so no per-kind switch turns it off.
            Self::Security | Self::ApprovalWaiting => true,
            // A phone older than the choices never asked for thread reports.
            Self::ThreadReport => false,
        }
    }

    /// How `registration`'s phone wants this kind: its choice when it sent choices, else its switch
    /// for the kind with the sound, as before the choices.
    /// CDXC:Notifications 2026-11-11 DECISION: the phone's Sound, Silent or Off for each kind
    /// (apps/mobile/app/src/notifications/settings.ts) decides here, so the computer sends nothing
    /// the phone would drop and a Silent kind without its sound. The security notice is never Off:
    /// it takes Needs you's sound, silent when Needs you is Off.
    pub(crate) fn delivery(self, registration: &PushRegistration) -> AlertChoice {
        let Some(alerts) = registration.alerts else {
            return if self.enabled(&registration.kinds) {
                AlertChoice::Sound
            } else {
                AlertChoice::Off
            };
        };
        match self {
            Self::Finished => alerts.finished,
            Self::NeedsInput => alerts.needs_you,
            Self::Failed | Self::Stuck | Self::Blocked | Self::OutOfMemory | Self::UsageLow => {
                alerts.errors
            }
            Self::ThreadReport => alerts.thread_reports,
            Self::Security | Self::ApprovalWaiting => match alerts.needs_you {
                AlertChoice::Off => AlertChoice::Silent,
                choice => choice,
            },
        }
    }
}

/// One committed feed row to announce on the phones.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct AlertEvent {
    pub(crate) kind: AlertKind,
    pub(crate) project_id: String,
    pub(crate) session_id: String,
    /// The feed row's id, so the phone shows the push and the row as one notice.
    pub(crate) notification_id: String,
    pub(crate) agent_name: String,
    pub(crate) project_name: String,
    /// The session's title as the app shows it; an alert's title uses it only for a phone whose "Show session names"
    /// switch is on (`PushRegistration::session_names`).
    pub(crate) session_title: String,
    /// When the event happened, in wall-clock milliseconds; the alert expires an hour later.
    pub(crate) occurred_at_ms: i64,
    /// A coordinator's thread's own news (its finished turn, question, stall, error or memory
    /// stop): it goes by the phone's Workers choice (`threadReports` on the wire) instead of the
    /// kind's, and a phone older than the choices never gets it (CDXC:Notifications 2026-11-14 in
    /// server/src/worker_alerts.rs).
    pub(crate) worker: bool,
    /// The session a tap opens when it is not the event's own: a thread's approval opens its
    /// coordinator, where the card is relayed (`openSessionId`; an older phone ignores it and
    /// opens the thread).
    pub(crate) open_session_id: Option<String>,
    /// Optional deep-link URL carried in `data.url` (e.g. `ghostex://accounts` for pool-level
    /// alerts that have no single session behind them; v11.2.1+ phones pass `data.url` to
    /// `handleDeepLink` instead of trying to open `sessionId` as a session).
    pub(crate) url: Option<String>,
}

impl AlertEvent {
    /// How `registration`'s phone wants this event: its Workers choice for a worker's news, else
    /// its choice for the kind.
    pub(crate) fn delivery(&self, registration: &PushRegistration) -> AlertChoice {
        if !self.worker {
            return self.kind.delivery(registration);
        }
        registration
            .alerts
            .map_or(AlertChoice::Off, |alerts| alerts.thread_reports)
    }

    pub(crate) fn is_valid(&self) -> bool {
        is_printable_id(&self.session_id, SESSION_ID_MAX)
            && is_printable_id(&self.notification_id, NOTIFICATION_ID_MAX)
    }
}

/// An agent of a top-level session started working.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct AgentStartEvent {
    pub(crate) session_id: String,
    pub(crate) occurred_at_ms: i64,
}

/// The alert as one JSON object, or `None` if it would pass Expo's size limit.
///
/// CDXC:Notifications 2026-11-04 WHY:
/// The phone shows the same events through its own notifications while the app is open, so the push uses the phone's `agent · project` title and event words and an alert reads the same whether the app is open or closed. The push title is kept to one line and at most 120 characters (the push message's title limit): line breaks in a name become spaces, and a longer title is cut with an ellipsis.
/// CDXC:Notifications 2026-11-11 DECISION: the push's first name follows the phone's "Show session names" switch, as its Live Activity and widgets do: off (the default), the agent's name as the app shows it; on, the session's title (the agent's name when the session has none). The switch reaches the computer with the phone's registration (`sessionNames`), so a session title never goes into a push for a phone that did not turn names on, an older phone included.
pub(crate) fn alert_message(
    token: &str,
    machine_id: &str,
    event: &AlertEvent,
    session_names: bool,
    hide_project_names: bool,
    sound: Option<&str>,
    has_question: bool,
    ttl_secs: i64,
) -> Option<String> {
    let mut message = Map::new();
    message.insert("to".into(), json!(token));
    let session_title = one_line(&event.session_title);
    let project = if hide_project_names {
        ""
    } else {
        &event.project_name
    };
    let leading_name = if session_names && !session_title.is_empty() {
        session_title.as_str()
    } else {
        event.agent_name.as_str()
    };
    message.insert("title".into(), json!(alert_title(leading_name, project)));
    message.insert("body".into(), json!(event.kind.words(has_question)));
    message.insert("data".into(), {
        let mut data = json!({
            "kind": event.kind.wire(),
            "machineId": machine_id,
            "sessionId": event.session_id,
            "notificationId": event.notification_id,
        });
        if let Some(open) = event.open_session_id.as_deref().filter(|id| !id.is_empty()) {
            data["openSessionId"] = json!(open);
        }
        if let Some(url) = event.url.as_deref().filter(|value| !value.is_empty()) {
            data["url"] = json!(url);
        }
        // A worker's news, which the phone shows by its Workers choice as it came.
        if event.worker {
            data["worker"] = json!(true);
        }
        data
    });
    message.insert(CONTENT_AVAILABLE_FIELD.into(), json!(true));
    // A Silent kind, or a notice right after another one sounded, shows without the sound; the
    // sound is the file the phone chose for the kind (push/sounds.rs), else `default`.
    if let Some(sound) = sound {
        message.insert("sound".into(), json!(sound));
    }
    // The notices of one session of one computer stack together on iOS (`aps.thread-id`), and
    // replace each other on Android (`tag`), instead of a row each.
    let stack = format!("{machine_id}:{}", event.session_id);
    message.insert("threadId".into(), json!(stack));
    message.insert("tag".into(), json!(stack));
    message.insert("ttl".into(), json!(ttl_secs));
    message.insert("priority".into(), json!(ALERT_PRIORITY));
    within_limit(Value::Object(message))
}

/// The background-only start message as one JSON object.
pub(crate) fn silent_message(
    token: &str,
    machine_id: &str,
    session_id: &str,
    ttl_secs: i64,
) -> Option<String> {
    let mut message = Map::new();
    message.insert("to".into(), json!(token));
    message.insert(
        "data".into(),
        json!({ "kind": "agentStarted", "machineId": machine_id, "sessionId": session_id }),
    );
    message.insert(CONTENT_AVAILABLE_FIELD.into(), json!(true));
    message.insert("ttl".into(), json!(ttl_secs));
    message.insert("priority".into(), json!(SILENT_PRIORITY));
    within_limit(Value::Object(message))
}

fn within_limit(message: Value) -> Option<String> {
    let text = message.to_string();
    (text.len() <= MESSAGE_BYTES_MAX).then_some(text)
}

/// `<name> · <project>`, or the one name that is there, on one line and at most 120 characters.
fn alert_title(agent_name: &str, project_name: &str) -> String {
    let agent = one_line(agent_name);
    let project = one_line(project_name);
    let title = match (agent.is_empty(), project.is_empty()) {
        (false, false) => format!("{agent} · {project}"),
        (false, true) => agent,
        (true, false) => project,
        (true, true) => "Ghostex".to_string(),
    };
    if title.chars().count() <= TEXT_CHARS_MAX {
        return title;
    }
    let mut shortened: String = title.chars().take(TEXT_CHARS_MAX - 1).collect();
    shortened.push('…');
    shortened
}

fn one_line(name: &str) -> String {
    name.split(|character: char| character.is_whitespace() || character.is_control())
        .filter(|word| !word.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}
