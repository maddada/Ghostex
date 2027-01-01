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
    /// An agent waiting for user approval or permission (the red dot): follows `approvals` on the
    /// phone and rides `needsInput` on the wire so older phones handle taps identically.
    Approval,
    /// An agent waiting for an answer to a question (the pink dot): follows `questions` on the
    /// phone (or `workerQuestions` / `threadReports` for a coordinator's worker) and rides
    /// `needsInput` on the wire.
    Question,
    /// An agent waiting for user input that is neither an approval nor a question.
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
    /// A Claude sign-in or cloud box token ends within a week (server/src/accounts/sign_in_ends.rs):
    /// the phone's Error switch, as `failed`, so phones of every version show it.
    SignInEnds,
    /// The computer's home disk is under 20 GB free (server/src/storage_extension/notices.rs): the
    /// phone's Error switch, as `failed`, so phones of every version show it; its tap carries
    /// `ghostex://storage`, a link phones ignore, so it opens no session.
    LowDisk,
    /// This computer is running low on disk or memory (server/src/computer_load/notice.rs): the
    /// phone's Error switch, as `failed`, so phones of every version show it; the title names the
    /// computer and a tap opens `ghostex://computer-load` (`url`), which a phone that does not
    /// know it ignores.
    ComputerLoad,
}

impl AlertKind {
    pub(crate) fn wire(self) -> &'static str {
        match self {
            Self::Finished => "finished",
            // Approvals, questions and plain waits share the `needsInput` wire kind so older
            // phones keep tapping and deduplicating identically.
            Self::Approval | Self::Question | Self::NeedsInput => "needsInput",
            // CDXC:Notifications 2026-11-08: the red dots ride the phone's existing `failed`
            // kind (its Error switch and Failed section); only the words differ.
            Self::Failed
            | Self::Stuck
            | Self::Blocked
            | Self::OutOfMemory
            | Self::UsageLow
            | Self::SignInEnds
            | Self::LowDisk => "failed",
            Self::ComputerLoad => "failed",
            Self::Security | Self::ApprovalWaiting => "security",
            Self::ThreadReport => "threadReport",
        }
    }

    /// What the push says while Broadcast mode is on: an agent's news in the words the desktop
    /// banner uses, and the computer's own notices (disk, memory, security) in their usual fixed
    /// words, which name nothing private.
    fn broadcast_words(self) -> &'static str {
        match self {
            Self::Finished => "An agent finished.",
            Self::Approval
            | Self::Question
            | Self::NeedsInput
            | Self::ApprovalWaiting
            | Self::ThreadReport
            | Self::Failed
            | Self::Stuck
            | Self::Blocked => "An agent needs you.",
            other => other.words(),
        }
    }

    /// The push relay's name for this event (`ALERT_WORDS` in server/push-relay/src/native.rs),
    /// which picks the fixed words the relay shows: the same as [`Self::words`].
    pub(crate) fn relay_kind(self) -> &'static str {
        match self {
            Self::Finished => "finished",
            Self::Approval => "approval",
            Self::Question => "question",
            Self::NeedsInput => "waiting",
            Self::Failed => "failed",
            Self::Security => "security",
            Self::Stuck => "stuck",
            Self::Blocked => "blocked",
            Self::ThreadReport => "threadReport",
            Self::OutOfMemory => "outOfMemory",
            Self::UsageLow => "usageLow",
            Self::SignInEnds => "signInEnds",
            Self::ApprovalWaiting => "approvalWaiting",
            Self::LowDisk => "lowDisk",
            Self::ComputerLoad => "computerLoad",
        }
    }

    pub(crate) fn words(self) -> &'static str {
        match self {
            Self::Finished => "Finished",
            Self::Approval => "Waiting for approval",
            Self::Question => "Has a question",
            Self::NeedsInput => "Waiting for you",
            Self::Failed => "Ended with an error",
            Self::Security => "Check this was you",
            Self::ApprovalWaiting => "Waiting for your approval: tap to open Approvals",
            Self::Stuck => "Not moving: it may be stuck",
            Self::Blocked => "Blocked: out of usage on every account",
            Self::ThreadReport => "Reported to its coordinator",
            Self::OutOfMemory => "Stopped to free memory",
            Self::UsageLow => "Running low: sign in to another account on your computer",
            Self::SignInEnds => "Renew it before then, or chats using it stop.",
            Self::LowDisk => "Under 20 GB free. Storage on your computer shows what fills it.",
            Self::ComputerLoad => "Tap to have an agent free up room",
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
            Self::Approval | Self::Question | Self::NeedsInput => kinds.waiting,
            Self::Failed
            | Self::Stuck
            | Self::Blocked
            | Self::OutOfMemory
            | Self::UsageLow
            | Self::SignInEnds
            | Self::LowDisk => kinds.error,
            Self::ComputerLoad => kinds.error,
            // CDXC:Security 2026-11-08 WHY: the point of the notice is that the owner sees every sensitive action at once, so no per-kind switch turns it off.
            Self::Security | Self::ApprovalWaiting => true,
            // A phone older than the choices never asked for thread reports.
            Self::ThreadReport => false,
        }
    }

    /// How `registration`'s phone wants this kind: its choice when it sent choices, else its switch
    /// for the kind with the sound, as before the choices.
    /// CDXC:Notifications 2026-11-27 DECISION:
    /// The phone's Sound, Silent or Off for each kind (apps/mobile/app/src/notifications/settings.ts) decides here, so the computer sends nothing the phone would drop and a Silent kind without its sound.
    /// Approvals, Questions and Waiting are separate choices on phones that send them; an older registration that sent only `needs_you` uses it for all three.
    /// The security notice, also a pairing or server link waiting for approval, is never Off: it takes Approvals' sound, silent when Approvals is Off.
    /// This replaces the 2026-11-11 entry, where one Needs you choice covered approvals, questions and waits and the security notice took its sound.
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
            Self::Approval => alerts.approvals_choice(),
            Self::Question => alerts.questions_choice(),
            Self::NeedsInput => alerts.waiting_choice(),
            Self::Failed
            | Self::Stuck
            | Self::Blocked
            | Self::OutOfMemory
            | Self::UsageLow
            | Self::SignInEnds
            | Self::LowDisk => alerts.errors,
            Self::ComputerLoad => alerts.errors,
            Self::ThreadReport => alerts.thread_reports,
            Self::Security | Self::ApprovalWaiting => match alerts.approvals_choice() {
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
    /// kind's (a worker's question also by Questions when the phone includes worker questions),
    /// and a phone older than the choices never gets it (CDXC:Notifications 2026-11-14 in
    /// server/src/worker_alerts.rs).
    pub(crate) worker: bool,
    /// The session a tap opens when it is not the event's own: a thread's approval opens its
    /// coordinator, where the card is relayed (`openSessionId`; an older phone ignores it and
    /// opens the thread).
    pub(crate) open_session_id: Option<String>,
    /// The line of the Inbox a tap opens (its id in `/api/readInbox`). An older phone ignores it
    /// and opens the session.
    pub(crate) inbox_item: Option<String>,
    /// Optional deep-link URL carried in `data.url` (e.g. `ghostex://accounts` for pool-level
    /// alerts that have no single session behind them; v11.2.1+ phones pass `data.url` to
    /// `handleDeepLink` instead of trying to open `sessionId` as a session).
    pub(crate) url: Option<String>,
    /// Optional privacy-safe screen target routing metadata: carries only opaque
    /// window/display IDs, reason, host mode and app name (redacted in broadcast mode).
    /// Never carries pixels, window titles, prompts or secrets; older phones ignore it.
    pub(crate) screen_target: Option<crate::notification_feed::screen_target::PushScreenTarget>,
}

impl AlertEvent {
    /// How `registration`'s phone wants this event as `kind` (its own kind, or for an approval,
    /// question or waiting event what its session waits on when the push goes out: `Approval`,
    /// `Question` or `NeedsInput`): its Workers choice for a worker's news (with worker questions
    /// also following `questions` when `workerQuestions` is on), else its choice for the kind.
    pub(crate) fn delivery_for_kind(
        &self,
        kind: AlertKind,
        registration: &PushRegistration,
    ) -> AlertChoice {
        if !self.worker {
            return kind.delivery(registration);
        }
        let Some(alerts) = registration.alerts else {
            return AlertChoice::Off;
        };
        if kind == AlertKind::Question && alerts.worker_questions {
            return alerts
                .questions_choice()
                .more_alerting(alerts.thread_reports);
        }
        alerts.thread_reports
    }

    /// How `registration`'s phone wants this event sent as `kind`, what its session waits on when
    /// the push goes out (`alert_kind_at_send`): the choice for `kind` when it is the event's own
    /// kind or ranks above it (a wait that became an approval follows Approvals). When it ranks
    /// below (an approval or a question answered meanwhile), and for a question on the route to the
    /// coordinator (a worker's approval or wait, Q3243), at most the choice for the event's own
    /// kind: a kind the phone turned Off or Silent stays so, and a worker's question reaches no
    /// phone through Questions alone.
    pub(crate) fn delivery_at_send(
        &self,
        kind: AlertKind,
        registration: &PushRegistration,
    ) -> AlertChoice {
        let at_send = self.delivery_for_kind(kind, registration);
        let raised = needs_you_rank(kind) > needs_you_rank(self.kind)
            && !(kind == AlertKind::Question && self.open_session_id.is_some());
        if kind == self.kind || raised {
            return at_send;
        }
        at_send.less_alerting(self.delivery_for_kind(self.kind, registration))
    }

    pub(crate) fn is_valid(&self) -> bool {
        is_printable_id(&self.session_id, SESSION_ID_MAX)
            && is_printable_id(&self.notification_id, NOTIFICATION_ID_MAX)
    }
}

/// Approval before question before plain wait, as `classify_needs_input` ranks them; other kinds
/// are never re-ranked when the push goes out.
fn needs_you_rank(kind: AlertKind) -> u8 {
    match kind {
        AlertKind::Approval => 2,
        AlertKind::Question => 1,
        _ => 0,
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
/// CDXC:ScreenshotMode 2026-12-16 WHY: a phone's banner shows on its lock screen and over every app, where no screen mask reaches, and OrcDev's Broadcast mode syncs to the phone too. So while `broadcast` (the computer's `screenshotMode`) is on, the title is "Ghostex" and the body the generic words (`broadcast_words`); every field, the data a tap opens and the stacking stay as they are, so every phone version handles it the same.
pub(crate) fn alert_message(
    token: &str,
    machine_id: &str,
    event: &AlertEvent,
    session_names: bool,
    hide_project_names: bool,
    broadcast: bool,
    sound: Option<&str>,
    channel: Option<&str>,
    kind: AlertKind,
    ttl_secs: i64,
) -> Option<String> {
    let mut message = Map::new();
    message.insert("to".into(), json!(token));
    let (title, body) = alert_text(event, kind, session_names, hide_project_names, broadcast);
    message.insert("title".into(), json!(title));
    message.insert("body".into(), json!(body));
    let mut data = alert_data(machine_id, event);
    if let Some(target) = &event.screen_target {
        let mut sanitized = target.clone();
        if broadcast {
            sanitized.app_name = None;
        }
        if let Ok(value) = serde_json::to_value(sanitized) {
            data["screenTarget"] = value;
        }
    }
    message.insert("data".into(), data);
    message.insert(CONTENT_AVAILABLE_FIELD.into(), json!(true));
    // A Silent kind, or a notice right after another one sounded, shows without the sound; the
    // sound is the file the phone chose for the kind (push/sounds.rs), else `default`.
    if let Some(sound) = sound {
        message.insert("sound".into(), json!(sound));
    }
    // Android plays what the channel says (push/channels.rs), not `sound`.
    if let Some(channel) = channel {
        message.insert("channelId".into(), json!(channel));
    }
    // The notices of one session of one computer stack together on iOS (`aps.thread-id`), and
    // replace each other on Android (`tag`), instead of a row each.
    let stack = thread_id(machine_id, &event.session_id);
    message.insert("threadId".into(), json!(stack));
    message.insert("tag".into(), json!(stack));
    message.insert("ttl".into(), json!(ttl_secs));
    message.insert("priority".into(), json!(ALERT_PRIORITY));
    within_limit(Value::Object(message))
}

/// The title and body the phone shows, alike for Expo and for the text sealed for a phone on the
/// push relay: without any name while `broadcast` is on (the reason is on [`alert_message`]).
pub(crate) fn alert_text(
    event: &AlertEvent,
    kind: AlertKind,
    session_names: bool,
    hide_project_names: bool,
    broadcast: bool,
) -> (String, &'static str) {
    if broadcast {
        return ("Ghostex".to_string(), kind.broadcast_words());
    }
    (
        alert_title_for(event, session_names, hide_project_names),
        kind.words(),
    )
}

/// The alert's title for a phone's switches (the reason is on [`alert_message`]): the
/// agent's name, or the session's title with "Show session names" on, and the project unless
/// "Hide project names" is on.
fn alert_title_for(event: &AlertEvent, session_names: bool, hide_project_names: bool) -> String {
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
    alert_title(leading_name, project)
}

/// What a tap on the alert opens: identifiers only, with the session a tap opens instead
/// (`openSessionId`), the line of the Inbox (`inboxItem`) and a deep link into the app (`url`),
/// alike for Expo and the push relay. The window an alert waits on (`screenTarget`) is not among
/// them: [`alert_message`] adds it for Expo only, since the relay leaves out a field it does not
/// know and gets `window_link` as `url` instead.
pub(crate) fn alert_data(machine_id: &str, event: &AlertEvent) -> Value {
    let mut data = json!({
        "kind": event.kind.wire(),
        "machineId": machine_id,
        "sessionId": event.session_id,
        "notificationId": event.notification_id,
    });
    if let Some(open) = event.open_session_id.as_deref().filter(|id| !id.is_empty()) {
        data["openSessionId"] = json!(open);
    }
    if let Some(item) = &event.inbox_item {
        data["inboxItem"] = json!(item);
    }
    if let Some(url) = event.url.as_deref().filter(|value| !value.is_empty()) {
        data["url"] = json!(url);
    }
    // A worker's news, which the phone shows by its Workers choice as it came.
    if event.worker {
        data["worker"] = json!(true);
    }
    data
}

/// `<machineId>:<sessionId>`: the notices of one session of one computer stack together.
pub(crate) fn thread_id(machine_id: &str, session_id: &str) -> String {
    format!("{machine_id}:{session_id}")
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
