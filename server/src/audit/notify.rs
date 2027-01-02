//! The notification for an important sensitive action: a row in the notification bell of every
//! client of this computer and a push to its paired phones. Every action stays in the log
//! (Settings > Permissions, `ghostex security log`); only those `notifies` picks reach the bell.
//!
//! CDXC:Security 2026-11-08 DECISION:
//! User: "i don't get why i see these notifications? please don't make them show blue dot there for these and make them only show essential stuff not basic ones here in notifications (can be still in settings logs but notification only for important security stuff not all", then "I mean the enable collab one is important i guess". So the bell and the phone hear about: anything that opens this computer to other people or devices (Collab on, sharing a chat, Send mode, pairing a phone, SSH for phones, Easy Connect on or widened, a computer let in for the first time or widened), a new owner or approver key, security weakened (a security-relaxing setting, Autopilot widened, GBots on or given a bot), even when you did it; anything an agent's session token, a phone, another computer, an extension or a Collab guest did; the same action refused or denied three times in ten minutes; and a broken log chain. They don't hear about what you did yourself on this computer otherwise, a request still waiting for your approval (its card in the Needs you pill already asks), renewing a computer's grant, Autopilot answering a prompt it was allowed to answer, or settings sync from your own computers.
//! CDXC:Security 2026-12-05 DECISION:
//! User, after a new Linux computer's ask to link its agents with an existing one showed no Approve on the phone: "Yes, add the push". A request that lets a new device or computer in (a phone or a computer pairing through `/api/pairDevice`, a server link: the `pairing.request` entry while it waits) now reaches the bell and pushes the paired phones, as an exception to "a request still waiting for your approval" above; every other waiting request still doesn't, the SSH pairing's ask (`/api/pairOverSsh`) included. Tapping it only opens that computer's Approvals page on the phone (`data.url` `ghostex://approvals`, apps/mobile/app/src/app/deepLinkHandler.ts); it never approves and has no approve action, so approving stays the person's own tap there.
//! CDXC:Security 2026-12-06 FIX:
//! Security review of #1253: the push named the asker by the name it chose itself, and its title was the log entry's summary, which on the SSH pairing path carries a diagnostic reason; an agent may start an SSH pairing (`/api/pairOverSsh` takes the token file), so it could have sent a made-up prompt or diagnostic text to the push relay. The push and its bell row now say only fixed words with this computer's own name ("A device asks to pair with M7-Desktop", "A computer asks to link with M7-Desktop"), never the asker's text and never the three words, and only the entries `/api/pairDevice` writes with its fixed summaries (`DEVICE_PAIRING_SUMMARIES`, `SERVER_LINK_SUMMARY`) count; the SSH path's entry is no door request here.
//! CDXC:Security 2026-12-26 DECISION: User, of the "Raise the cloud box limit?" card: "it has to be a blocker so I can notice it, and it gets a notification on my phone". What agents ask gxserver itself for and only the user may allow alerts as a blocked question of its chat (owner_asks/), not from here; every other waiting approval stays as decided above.
//!
//! CDXC:Security 2026-11-08 WHY: the shared token is used by this computer's own app as much as by agents, so on its own it does not make an action "someone else's"; the sensitive ones it can reach go through a signed approval, which the rule above already covers by action.

use std::sync::{Arc, OnceLock};

use crate::logging::{GxserverLogInput, LogLevel};
use crate::notification_feed::store::{
    insert_notification_feed_row, NewNotificationFeedRow, NOTIFICATION_FEED_KIND_SECURITY,
    SECURITY_NOTIFICATION_PROJECT_ID,
};
use crate::server::AppState;

use super::chain::StoredEntry;
use super::types::Action;

static STATE: OnceLock<Arc<AppState>> = OnceLock::new();

/// Called once at gxserver start, so entries written from then on notify.
pub(crate) fn install_notifier(state: Arc<AppState>) {
    if let Err(error) = super::live_log().prime() {
        log(&state, "securityLog.readFailed", format!("{error:#}"));
    }
    remove_unimportant_rows(&state);
    alert_broken_chain(&state);
    let _ = STATE.set(state);
}

/// Actions that open this computer to other people or devices, add a key that may act as you, or
/// weaken a protection: they notify whoever did them. `kind`s are the approval names
/// (`SensitiveAction`) and the dotted ids handlers log.
const OPENING_ACTIONS: &[&str] = &[
    // Collab
    "collabEnable",
    "collabShareChat",
    "collabEnableSendMode",
    // Phones
    "pairingApproveDevice",
    "pairing.pair",
    "pairing.enableSsh",
    // Easy Connect
    "easyConnectEnable",
    "easyConnect.enable",
    "easyConnectAllowList",
    "easyConnect.allowList",
    "easyConnectPorts",
    "easyConnect.ports",
    PHONE_KEY_LEFT,
    PHONE_CAME,
    // Remote screen (remote_screen/switch.rs)
    "remoteScreen.enable",
    // Apps outside Ghostex (outside_apps/): the door opened, an app let in or given more, and one
    // signed out because somebody used an old copy of its sign-in
    "outsideApps.on",
    "outsideApps.connect",
    "outsideApps.widen",
    "outsideApps.copyUsed",
    // Connected computers (`computers.grant` only when a signed approval let it in, below)
    "computerRegister",
    "computerChangeAccess",
    "computers.pairCreate",
    "computers.pairOpen",
    // Keys
    "ownerKey.add",
    "approverKey.add",
    "addApproverKey",
    // Protections weakened
    "settingsWeakenSecurity",
    "autopilotAnswerApprovals",
    "autopilotLiftLimits",
    "autopilot.widen",
    "gbotsEnable",
    "gbotsAddBot",
    "gbots.create",
    "gbotsApiKey",
    "gbots.apiOn",
    "gbots.apiNewKey",
    "gbotsSetComputer",
    // Main Hub (Chief of Staff steers every agent) or GBots turned on from another computer's
    // Settings > Extensions (machine_extensions.rs)
    crate::machine_extensions::AGENT_POWERS_ON_ACTION,
    // Installing Collab: downloads a component and runs it
    "installExtensionComponent",
];

/// A phone was removed, but its SSH key stays here until somebody clicks Delete the key
/// (connected_computers/mesh/phone_rows.rs). Nobody may be looking at this computer.
pub(crate) const PHONE_KEY_LEFT: &str = "computers.phoneKeyLeft";

/// A phone approved for all of the computers can use this one since its update to a Ghostex that
/// knows of that. Somebody may have removed it here before.
pub(crate) const PHONE_CAME: &str = "computers.phoneCame";

/// Actor kinds that are not you at this computer: an agent's own session token, a paired phone,
/// another computer's agents, an extension, a Collab guest.
const OTHER_ACTORS: &[&str] = &[
    "session",
    "pairedDevice",
    "connectedComputer",
    "extension",
    "collabGuest",
];

/// An agent on Skip permissions started a terminal with a command (agents/own_terminal.rs). The
/// user sees that terminal in the sidebar, so it is logged without a bell.
pub(crate) const AGENT_TERMINAL: &str = "terminal.agentOpen";

/// CDXC:Browser 2026-11-26 DECISION:
/// User (Q4999, #762): an agent's background Browser open goes into the security log quietly, with
/// no bell and no phone; its uploads into a page's file field are logged the same way (security
/// review of #762), and so is an on-screen open "Let agents open and switch pages without asking"
/// let through without a toast (#762 follow-up). A refusal repeated three times still notifies
/// (above).
const QUIET_AGENT_ACTIONS: &[&str] = &[
    "browser.agentOpen",
    "browser.backgroundOpen",
    "browser.showRequested",
    "browser.upload",
    AGENT_TERMINAL,
];

/// Whether `action` is an agent's browser action that is logged without a bell.
pub(crate) fn is_quiet_agent_action(action: &str) -> bool {
    QUIET_AGENT_ACTIONS.contains(&action)
}

/// CDXC:Security 2026-12-27 WHY:
/// The user ticks a computer in an account's settings and its gxserver logs the token it gets as
/// done by the other computer, which would ring the bell and the phone for the user's own click,
/// once per ticked computer. It is logged only.
const QUIET_OWN_ACTIONS: &[&str] = &["accounts.longTokenSave"];

/// What Chief's head role does without an approval (`SecurityState::skips_approval`), logged with the
/// `allowed` outcome.
const HEAD_STEERING_ACTIONS: &[&str] = &[
    "answerOtherSessionPrompt",
    "typeIntoOtherSession",
    "interruptOtherSession",
];

/// Refused or denied this many times in `REPEAT_WINDOW_MS` (the same action), the third notifies.
const REPEATED_REFUSALS: usize = 3;
const REPEAT_WINDOW_MS: i64 = 10 * 60 * 1000;

/// Whether `entry` reaches the bell and the phones. `earlier` is the log before it, newest first
/// (only the last few minutes matter). See the CDXC decision at the top of this file.
pub(crate) fn notifies(entry: &StoredEntry, earlier: &[StoredEntry]) -> bool {
    let refusal = |entry: &StoredEntry| matches!(entry.outcome.as_str(), "refused" | "denied");
    if refusal(entry) {
        let repeats = 1 + earlier
            .iter()
            .take_while(|before| entry.at_ms - before.at_ms <= REPEAT_WINDOW_MS)
            .filter(|before| before.action == entry.action && refusal(before))
            .count();
        if repeats == REPEATED_REFUSALS {
            return true;
        }
    }
    let ended = matches!(entry.outcome.as_str(), "done" | "approved" | "denied");
    match entry.outcome.as_str() {
        // The approval card already asks; the outcome notifies once it comes. A device or
        // computer waiting to be let in pushes too (CDXC:Security 2026-12-05 at the top).
        "pending" => is_waiting_door_request(entry),
        // A refusal on its own is the gate working; only a repeat (above) is news.
        "refused" => false,
        // How a request ended (approved, expired, replaced, withdrawn) is for reading the log;
        // the change an approval allowed notifies on its own (CDXC:Security 2026-11-10 in
        // server/security_http.rs `note_request_event`).
        _ if entry.action.starts_with("approval.") => false,
        // CDXC:Chief 2026-11-08 DECISION: Coordinator, on the user's behalf: Chief's approval-free steering goes into the security log with a quiet outcome and never reaches the bell or the phone, although it is done with an agent's session token (which otherwise always notifies).
        "allowed" if HEAD_STEERING_ACTIONS.contains(&entry.action.as_str()) => false,
        _ if is_quiet_agent_action(&entry.action) => false,
        _ if QUIET_OWN_ACTIONS.contains(&entry.action.as_str()) => false,
        _ if OTHER_ACTORS.contains(&entry.actor.kind.as_str()) => true,
        _ if !ended => false,
        _ if OPENING_ACTIONS.contains(&entry.action.as_str()) => true,
        // A first grant goes through a signed approval; a renewal of one already let in doesn't.
        _ if entry.action == "computers.grant" => entry.outcome == "approved",
        _ => false,
    }
}

/// Takes out of the feed the security rows `notifies` would not have made, written before it
/// existed, so the bell is clean without the user clicking anything. Returns how many went.
///
/// It starts from the feed's security rows (a handful, the feed is pruned), not the log, which only
/// grows: `read_log(oldest)` returns the log's entries newest first, back to `oldest` and the
/// `REPEAT_WINDOW_MS` before it that the repeat rule reads. The deletes run in one transaction.
pub(crate) fn remove_unimportant_security_rows(
    db: &rusqlite::Connection,
    read_log: impl FnOnce(u64) -> Vec<StoredEntry>,
) -> rusqlite::Result<usize> {
    let rows: Vec<(String, u64)> = db
        .prepare("SELECT DISTINCT sessionId FROM notification_feed WHERE kind = ?1")?
        .query_map([NOTIFICATION_FEED_KIND_SECURITY], |row| {
            row.get::<_, String>(0)
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?
        .into_iter()
        .filter_map(|session_id| {
            let seq = session_id
                .strip_prefix(
                    crate::notification_feed::store::SECURITY_NOTIFICATION_SESSION_PREFIX,
                )?
                .parse::<u64>()
                .ok()?;
            Some((session_id, seq))
        })
        .collect();
    let Some(oldest) = rows.iter().map(|(_, seq)| *seq).min() else {
        return Ok(0);
    };
    let entries = read_log(oldest);
    let transaction = db.unchecked_transaction()?;
    let mut removed = 0;
    for (session_id, seq) in &rows {
        // A row whose entry the log no longer has is left alone.
        let Some(index) = entries.iter().position(|entry| entry.seq == *seq) else {
            continue;
        };
        if !notifies(&entries[index], &entries[index + 1..]) {
            removed += transaction.execute(
                "DELETE FROM notification_feed WHERE kind = ?1 AND sessionId = ?2",
                rusqlite::params![NOTIFICATION_FEED_KIND_SECURITY, session_id],
            )?;
        }
    }
    transaction.commit()?;
    Ok(removed)
}

fn remove_unimportant_rows(state: &AppState) {
    let removed = crate::storage::open_gxserver_database(&state.paths)
        .map_err(|error| error.to_string())
        .and_then(|db| {
            remove_unimportant_security_rows(&db, |oldest| {
                super::live_log().read_back_to(oldest, REPEAT_WINDOW_MS)
            })
            .map_err(|error| error.to_string())
        });
    match removed {
        Ok(0) => {}
        Ok(_) => crate::notification_feed::broadcast_notification_feed_changed(state),
        Err(error) => log(state, "securityLog.notifyFailed", error),
    }
}

/// The feed row's `sessionId` for a broken chain: one row however often gxserver starts.
pub(crate) const CHAIN_NOTIFICATION_SESSION_ID: &str = "security:chain";

/// Tells the bell and the phones once that the log was edited, cut short or damaged. A marker
/// beside the log names the break already told, so a restart does not ask again.
fn alert_broken_chain(state: &AppState) {
    let check = super::live_log().check();
    let Some(problem) = check.problem else {
        return;
    };
    let marker = super::live_log().path().with_file_name("chain-alerted");
    let key = format!("{}:{}:{:?}", problem.kind, problem.line, problem.seq);
    if std::fs::read_to_string(&marker).ok().as_deref() == Some(key.as_str()) {
        return;
    }
    let body = format!(
        "{} Every entry is still listed in Settings > Agent Permissions.",
        problem.message
    );
    if notify_feed_and_phones(
        state,
        CHAIN_NOTIFICATION_SESSION_ID.to_string(),
        "The activity log was changed".to_string(),
        "Check this was you".to_string(),
        body,
        chrono::Utc::now().timestamp_millis(),
        AlertShape {
            kind: crate::push::message::AlertKind::Security,
            leading_name: "Ghostex".to_string(),
            with_title: true,
            url: None,
        },
    ) {
        let _ = std::fs::write(&marker, key);
    }
}

/// The log's action for a phone or computer asking to pair or link here (remote_access/http.rs).
const PAIRING_REQUEST_ACTION: &str = "pairing.request";

/// `/api/pairDevice`'s summaries for a phone and for a computer asking to pair here.
pub(crate) const DEVICE_PAIRING_SUMMARIES: [&str; 2] = [
    "A new phone asked to pair with this computer",
    "A computer asked to pair with this computer",
];
/// `/api/pairDevice`'s summary for a computer asking for a server link here.
pub(crate) const SERVER_LINK_SUMMARY: &str =
    "A computer asked to link its agents with this computer";

/// Where a waiting pairing's push opens on the phone: its computer's Approvals page, only.
const APPROVALS_LINK: &str = "ghostex://approvals";

/// What a waiting door request asks (CDXC:Security 2026-12-05 and 2026-12-06 at the top).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DoorRequest {
    /// A phone or a computer asking to pair.
    DevicePairing,
    /// A computer asking for a server link.
    ServerLink,
}

/// Whether `entry` is a phone or computer waiting to pair or link here, and which: only the
/// entries `/api/pairDevice` writes, told apart by the fixed summaries gxserver itself wrote (never
/// the asker's words), so the SSH pairing's ask, with summaries of its own, is none.
pub(crate) fn waiting_door_request(entry: &StoredEntry) -> Option<DoorRequest> {
    if entry.action != PAIRING_REQUEST_ACTION || entry.outcome != "pending" {
        return None;
    }
    if entry.summary == SERVER_LINK_SUMMARY {
        Some(DoorRequest::ServerLink)
    } else if DEVICE_PAIRING_SUMMARIES.contains(&entry.summary.as_str()) {
        Some(DoorRequest::DevicePairing)
    } else {
        None
    }
}

/// Whether `entry` is the one kind of waiting request that notifies ([`waiting_door_request`]).
pub(crate) fn is_waiting_door_request(entry: &StoredEntry) -> bool {
    waiting_door_request(entry).is_some()
}

/// The fixed words a waiting door request's push and bell row say, with `here`, this computer's
/// own name: nothing the asker chose.
pub(crate) fn door_request_title(request: DoorRequest, here: &str) -> String {
    match request {
        DoorRequest::DevicePairing => format!("A device asks to pair with {here}"),
        DoorRequest::ServerLink => format!("A computer asks to link with {here}"),
    }
}

/// The feed row's `sessionId`: one row per entry, never superseded by the next one.
pub(crate) fn security_notification_session_id(seq: u64) -> String {
    format!(
        "{}{seq}",
        crate::notification_feed::store::SECURITY_NOTIFICATION_SESSION_PREFIX
    )
}

/// The bell row's title, subtitle and body for an entry.
pub(crate) fn notification_text(entry: &StoredEntry) -> (String, String, String) {
    if entry.action == PHONE_KEY_LEFT {
        // SEE-ALSO: `SENT` in packages/i18n/src/sent.rs.
        let body = "It was removed, but its SSH key is still there. Click Delete the key in Settings › Devices on that computer.";
        return (
            entry.summary.clone(),
            "Check this was you".into(),
            body.into(),
        );
    }
    if entry.action == PHONE_CAME {
        // SEE-ALSO: `SENT` in packages/i18n/src/sent.rs.
        return (
            entry.summary.clone(),
            "You approved it for all your computers".into(),
            "Remove it in Settings › Devices if you don't want that.".into(),
        );
    }
    let outcome = match entry.outcome.as_str() {
        "pending" => "Waiting for your approval",
        "approved" => "Approved by you",
        "denied" => "You said no",
        "refused" => "Refused",
        "failed" => "Failed",
        _ => "Done",
    };
    let mut body = format!("{outcome}. Asked by {}.", entry.actor.label);
    if let Some(reason) = &entry.reason {
        body.push(' ');
        body.push_str(reason);
    }
    let subtitle = entry
        .target
        .clone()
        .unwrap_or_else(|| "Check this was you".to_string());
    (entry.summary.clone(), subtitle, body)
}

pub(super) fn announce(entry: &StoredEntry) {
    let Some(state) = STATE.get() else {
        return;
    };
    let earlier: Vec<StoredEntry> = super::live_log()
        .read_recent(64)
        .into_iter()
        .filter(|before| before.seq < entry.seq)
        .collect();
    if !notifies(entry, &earlier) {
        return;
    }
    let here = crate::connected_computers::this_computer_name();
    let (title, subtitle, body) = match waiting_door_request(entry) {
        // Fixed words only, as the push says (CDXC:Security 2026-12-06 at the top).
        Some(request) => (
            door_request_title(request, &here),
            "Check this was you".to_string(),
            "Waiting for your approval. Compare the verification code in Approvals before you approve."
                .to_string(),
        ),
        None => notification_text(entry),
    };
    notify_feed_and_phones(
        state,
        security_notification_session_id(entry.seq),
        title,
        subtitle,
        body,
        entry.at_ms,
        alert_shape(entry, &here),
    );
}

/// What a security notice's push says first and where its tap goes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct AlertShape {
    pub(crate) kind: crate::push::message::AlertKind,
    /// The push title's first part: "Ghostex", or a waiting door request's fixed sentence.
    pub(crate) leading_name: String,
    /// Whether the push title goes on with the bell row's title (` · <title>`); a waiting door
    /// request's push title is its fixed sentence alone.
    pub(crate) with_title: bool,
    pub(crate) url: Option<String>,
}

/// A waiting pairing or link says in fixed words that a device or computer asks this computer
/// (`here`, its own name), says it waits and opens Approvals; any other notice is "Ghostex",
/// "Security: check this was you", and opens as before.
pub(crate) fn alert_shape(entry: &StoredEntry, here: &str) -> AlertShape {
    if let Some(request) = waiting_door_request(entry) {
        return AlertShape {
            kind: crate::push::message::AlertKind::ApprovalWaiting,
            leading_name: door_request_title(request, here),
            with_title: false,
            url: Some(APPROVALS_LINK.to_string()),
        };
    }
    AlertShape {
        kind: crate::push::message::AlertKind::Security,
        leading_name: "Ghostex".to_string(),
        with_title: true,
        url: None,
    }
}

/// Writes the bell row and pushes it to the paired phones; false when the row could not be written.
fn notify_feed_and_phones(
    state: &AppState,
    session_id: String,
    title: String,
    subtitle: String,
    body: String,
    occurred_at_ms: i64,
    shape: AlertShape,
) -> bool {
    let row = crate::storage::open_gxserver_database(&state.paths)
        .map_err(|error| error.to_string())
        .and_then(|db| {
            insert_notification_feed_row(
                &db,
                NewNotificationFeedRow {
                    project_id: SECURITY_NOTIFICATION_PROJECT_ID.into(),
                    session_id: session_id.clone(),
                    kind: NOTIFICATION_FEED_KIND_SECURITY,
                    title: title.clone(),
                    subtitle,
                    body: crate::notification_feed::store::bounded_notification_body(&body),
                    agent_name: None,
                    attention_event_id: None,
                },
            )
            .map_err(|error| error.message)
        });
    match row {
        Ok(row) => {
            crate::notification_feed::broadcast_notification_feed_changed(state);
            let id = row
                .get("id")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default()
                .to_string();
            state.push.enqueue_alert(crate::push::message::AlertEvent {
                kind: shape.kind,
                project_id: SECURITY_NOTIFICATION_PROJECT_ID.into(),
                session_id,
                notification_id: id,
                agent_name: shape.leading_name,
                project_name: if shape.with_title {
                    title
                } else {
                    String::new()
                },
                session_title: String::new(),
                occurred_at_ms,
                worker: false,
                open_session_id: None,
                inbox_item: None,
                url: shape.url,
                screen_target: None,
            });
            true
        }
        Err(error) => {
            log(state, "securityLog.notifyFailed", error);
            false
        }
    }
}

pub(super) fn report_write_failure(action: &Action, error: &anyhow::Error) {
    if let Some(state) = STATE.get() {
        log(
            state,
            "securityLog.writeFailed",
            format!("{}: {error:#}", action.kind),
        );
    }
}

fn log(state: &AppState, event: &str, error: String) {
    let _ = state.logger.log(GxserverLogInput {
        level: LogLevel::Error,
        event: event.to_string(),
        server_id: Some(state.metadata.server_id.clone()),
        request_id: None,
        client: None,
        duration_ms: None,
        error: Some(error),
        details: None,
    });
}
