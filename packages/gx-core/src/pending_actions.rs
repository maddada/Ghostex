//! Pending actions: something the user did that the app shows as done at once while it still has
//! to reach gxserver. The app queues it on this computer (kept across a restart), shows one small
//! row for it in the sidebar while it is on its way, retries it on its own, clears the row once it
//! landed, and turns the row into a failed one with Retry and Dismiss when it really failed.
//!
//! CDXC:PendingActions 2026-12-07 DECISION:
//! User: "PLEASE AGAIN MAKE SURE WHEN I CLICK ON THE SEND BUTTON END OF A LIVE PAGE IT CLOSES THE LIVE PAGE INSTANTLY!! we can have a new "in progress" thing that appears in the sidebar when something is pending ex and it shows failed status when fails to happen so we can have real optimistic updates for this (like linear has for example. We can use this for many things in the future but for now i need this for the send to agent button/ archive button at the end of live pages PLEASE". One queue and one row type for every such action; on the desktop a Live page's Send to agent (and Send answers, Skip all) and Archive use it, and Create on the Share link popover (CDXC:Sharing 2026-12-07 in apps/desktop/src/app/window/share_link_popover.rs).
//!
//! This file holds the rules every client shares: what an action is (a POST to a route of the
//! gxserver it belongs to, or one of its `/api` calls), when it is tried again, which answers end
//! it, and what its row says.
//! The desktop's queue (apps/desktop/src/app/pending_actions.rs) stores, sends and redraws.

use serde::{Deserialize, Serialize};

/// What the action does, which decides its row's words.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PendingActionKind {
    /// A Live page's answers (Send).
    PageSend,
    /// A Live page that asks nothing, archived from its end (Archive).
    PageArchive,
    /// "Ask for changes" sent from an open Live page: `body` is what the page would post to its
    /// `/request-changes` (CDXC:LivePages 2026-12-24 in server/src/visual_pages/kit/setup.js).
    PageChange,
    /// A share link for a Live page or a port (the Share link popover's Create): `url` is the
    /// `/api/sharing` route and `body` its params, sent as an authenticated gxserver call.
    ShareLink,
    /// Dismiss in a Live page's ⋯ menu.
    ///
    /// CDXC:PendingActions 2026-12-24 DECISION: User, on the page "What else can feel instant", picked "Use a Live page's menu": Dismiss (Withdraw page until later that day) and Snooze close the window on the press. If it fails, the page is still in the Inbox and this row says why. Before, the window stayed until gxserver had answered.
    PageDismiss,
    /// Snooze in the same menu; `body` holds the time it ends, so a later try changes nothing.
    PageSnooze,
}

impl PendingActionKind {
    /// Sent as an authenticated gxserver call (`url` is the route) rather than a plain POST to a
    /// page's address.
    pub fn is_gxserver_call(self) -> bool {
        matches!(self, Self::ShareLink | Self::PageDismiss | Self::PageSnooze)
    }

    /// Hands over what the reader did on a Live page, which its id ends with: the page's chat shows
    /// it as sent meanwhile.
    pub fn is_page(self) -> bool {
        matches!(self, Self::PageSend | Self::PageArchive | Self::PageChange)
    }
}

/// One queued action. Kept as JSON on this computer until it landed or was dismissed.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PendingAction {
    /// One action per id: a newer action with the same id replaces the queued one (a page sent
    /// again replaces its earlier answers).
    pub id: String,
    pub kind: PendingActionKind,
    /// What the row names: the page's title.
    pub subject: String,
    /// The app's id of the remote computer whose gxserver takes it; `None` for this computer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub machine_id: Option<String>,
    /// The full address it is posted to, as it was when it was queued. A remote computer's tunnel
    /// port changes with every connection, so its port is looked up again before each try.
    pub url: String,
    /// The JSON body posted.
    pub body: String,
    pub created_at_ms: i64,
    /// Tries since it was queued or last retried by hand.
    #[serde(default)]
    pub attempts: u32,
    /// Why it failed for good, shown in the failed row's tooltip; `None` while it is on its way.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failure: Option<String>,
    /// It says it isn't there yet (`failure`) and is still tried ([`pending_action_not_through`]).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub still_tried: bool,
    /// It waits behind its Undo; `None` once it is on its way.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub waits: Option<PendingWait>,
    /// The page's draft as it was on the press, as the page posts it to its `/draft`: put back when
    /// the page's gxserver refuses the answers and the page comes back.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub draft: Option<String>,
}

impl PendingAction {
    /// Whether an action kept from before a restart is dropped, so the user presses again: a share
    /// link always, and a page's Dismiss or Snooze that isn't what its menu sends.
    pub fn needs_a_new_click(&self) -> bool {
        let body = serde_json::from_str::<serde_json::Value>(&self.body).unwrap_or_default();
        let is_menu_call = |kind: &str, flag: &str| {
            self.url == "/api/answerSessionChatPrompt" && body["kind"] == kind && body[flag] == true
        };
        match self.kind {
            PendingActionKind::ShareLink => true,
            PendingActionKind::PageDismiss => !is_menu_call("questionRemove", "dismissed"),
            PendingActionKind::PageSnooze => !is_menu_call("questionForLater", "later"),
            PendingActionKind::PageSend
            | PendingActionKind::PageArchive
            | PendingActionKind::PageChange => false,
        }
    }
}

/// The wait of an action that can be taken back before it goes out.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PendingWait {
    pub until_ms: i64,
    /// The copy the page's gxserver keeps, which goes out if this app is closed meanwhile
    /// (server/src/visual_pages/held.rs).
    pub hold_id: String,
}

/// How much longer than the wait gxserver keeps its copy, for a slow link.
pub const PENDING_WAIT_COPY_GRACE_MS: i64 = 4_000;
/// How long what tells no agent (Archive) can at least be taken back, also with Unsend set to less.
pub const PENDING_WAIT_QUIET_MS: u64 = 5_000;

/// How long an action of this kind waits behind its Undo, `setting_ms` being how long an
/// answer can be taken back (gx-chat-core `answer_wait_from_settings`).
pub fn pending_action_wait_ms(kind: PendingActionKind, setting_ms: u64) -> u64 {
    match kind {
        PendingActionKind::PageSend | PendingActionKind::PageChange => setting_ms,
        PendingActionKind::PageArchive => setting_ms.max(PENDING_WAIT_QUIET_MS),
        PendingActionKind::ShareLink
        | PendingActionKind::PageDismiss
        | PendingActionKind::PageSnooze => 0,
    }
}

/// What the toast says while `kind` waits, with the page's title under it.
pub fn pending_action_undo_title(kind: PendingActionKind) -> &'static str {
    match kind {
        PendingActionKind::PageChange => "Asked for changes",
        PendingActionKind::PageArchive => "Page archived",
        _ => "Answers sent",
    }
}

/// What the page's gxserver is asked to keep while `action` waits, for its `/hold` address, which
/// is the second.
pub fn pending_action_hold(
    action: &PendingAction,
    now_ms: i64,
) -> Option<(serde_json::Value, String)> {
    let waits = action.waits.as_ref()?;
    let (page, route) = action.url.rsplit_once('/')?;
    let hold = serde_json::json!({
        "op": "hold",
        "holdId": waits.hold_id,
        "forMs": (waits.until_ms - now_ms).max(0) + PENDING_WAIT_COPY_GRACE_MS,
        "route": route,
        "body": action.body,
    });
    Some((hold, format!("{page}/hold")))
}

/// Tries that fail for a reason that may pass (gxserver unreachable or busy) before the row says
/// it failed: about half a minute when gxserver is down, a few minutes when it answers too slowly.
pub const PENDING_ACTION_AUTO_ATTEMPTS: u32 = 6;

/// Notes a try of `action` that did not get through because of `reason`, which may pass. The wait
/// before the next try, or `None` when only the reader's Retry tries again.
///
/// CDXC:PendingActions 2026-12-30 DECISION:
/// User, on a Live page whose answers never arrived: "whatever I sent, I have to send it again. It didn't send, which sucks. Please, man, fix this fully." What the reader did on a Live page is tried for as long as it takes, also after a restart and after its row says it isn't sent yet: it goes out by itself once the page's computer is back. Before, the tries ended after about half a minute and the answers waited for a press on Retry.
pub fn pending_action_not_through(action: &mut PendingAction, reason: String) -> Option<u64> {
    action.attempts = action.attempts.saturating_add(1);
    if action.attempts >= PENDING_ACTION_AUTO_ATTEMPTS {
        action.failure = Some(reason);
        action.still_tried = action.kind.is_page();
        if !action.still_tried {
            return None;
        }
    }
    Some(pending_action_retry_delay_ms(action.attempts))
}

/// How long one try waits for gxserver's answer: a busy gxserver has taken over 15 seconds.
pub const PENDING_ACTION_TRY_TIMEOUT_MS: u64 = 30_000;

/// Wait before try number `attempt + 1` after `attempt` failed tries: 1, 2, 4, 8, 16 seconds, then
/// 30.
pub fn pending_action_retry_delay_ms(attempts: u32) -> u64 {
    let step = attempts.saturating_sub(1).min(5);
    (1_000u64 << step).min(30_000)
}

/// How a try ended.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PendingActionOutcome {
    /// It landed (or had landed before: the page was already answered).
    Done,
    /// It may land on a later try; the reason is shown if the tries run out.
    TryAgain(String),
    /// It never will as it is; the reason is shown at once.
    Failed(String),
}

/// What gxserver's answer means. `status` is `None` when gxserver was not reached (refused, timed
/// out, the tunnel down); `error` is the answer's `error` text, if any.
pub fn pending_action_outcome(
    kind: PendingActionKind,
    status: Option<u16>,
    error: Option<&str>,
) -> PendingActionOutcome {
    let unreachable = || "Ghostex could not be reached.".to_string();
    let Some(status) = status else {
        return PendingActionOutcome::TryAgain(unreachable());
    };
    let said = error.map(str::trim).filter(|text| !text.is_empty());
    match status {
        200..=299 => PendingActionOutcome::Done,
        // The page took answers before (an earlier try that landed after its answer was lost, or
        // another device): nothing is left to send. A change request is refused with it instead,
        // when the page was answered or replaced meanwhile or its chat is closed.
        409 if kind != PendingActionKind::PageChange => PendingActionOutcome::Done,
        404 => PendingActionOutcome::Failed(match kind {
            PendingActionKind::PageSend
            | PendingActionKind::PageArchive
            | PendingActionKind::PageChange
            | PendingActionKind::PageDismiss
            | PendingActionKind::PageSnooze => "The page is no longer on its computer.".to_string(),
            PendingActionKind::ShareLink => failed_default(kind),
        }),
        408 | 429 => PendingActionOutcome::TryAgain(
            said.map_or_else(|| "Ghostex was busy.".to_string(), str::to_string),
        ),
        500..=599 => PendingActionOutcome::TryAgain(
            said.map_or_else(|| "Ghostex was busy.".to_string(), str::to_string),
        ),
        _ => {
            PendingActionOutcome::Failed(said.map_or_else(|| failed_default(kind), str::to_string))
        }
    }
}

fn failed_default(kind: PendingActionKind) -> String {
    match kind {
        PendingActionKind::PageSend => "Ghostex did not take the answers.",
        PendingActionKind::PageArchive => "Ghostex did not archive the page.",
        PendingActionKind::PageChange => "Ghostex did not take the change request.",
        PendingActionKind::ShareLink => "Ghostex could not create the link.",
        PendingActionKind::PageDismiss => "Ghostex did not dismiss the page.",
        PendingActionKind::PageSnooze => "Ghostex did not snooze the page.",
    }
    .to_string()
}

/// What a gxserver call's result means: no answer at all (gxserver down, the tunnel to it down) is
/// tried again; an answer that refused it (sharing turned off, the tunnel provider unreachable)
/// fails at once with gxserver's words, since trying the same call again would only wait as long
/// again for the same answer.
pub fn pending_action_call_outcome(
    kind: PendingActionKind,
    result: Result<(), (bool, &str)>,
) -> PendingActionOutcome {
    match result {
        Ok(()) => PendingActionOutcome::Done,
        Err((true, _)) => {
            PendingActionOutcome::TryAgain("Ghostex could not be reached.".to_string())
        }
        Err((false, message)) => {
            let message = message.trim();
            PendingActionOutcome::Failed(if message.is_empty() {
                failed_default(kind)
            } else {
                message.to_string()
            })
        }
    }
}

/// How long one try of `action` waits: longer for a change request that brings pictures the page
/// had not saved yet, which a slow link to another computer takes a while to carry, and for a share
/// link, whose first tunnel and first copy online each take half a minute. Asked again before it is
/// there, a second link would be made in its place.
pub fn pending_action_try_timeout_ms(action: &PendingAction) -> u64 {
    let base = match action.kind {
        PendingActionKind::ShareLink => 4 * PENDING_ACTION_TRY_TIMEOUT_MS,
        _ => PENDING_ACTION_TRY_TIMEOUT_MS,
    };
    base + action.body.len() as u64 / 50
}

/// The words of a change request, from its body.
pub fn page_change_note(body: &str) -> String {
    serde_json::from_str::<serde_json::Value>(body)
        .ok()
        .and_then(|body| body["note"].as_str().map(str::to_string))
        .unwrap_or_default()
}

/// `action` without the pictures its change request brings, for keeping on this computer when they
/// are too large for it. gxserver refuses it then and keeps the words on the page, so the reader
/// hears that a picture is missing.
pub fn without_pictures(action: &PendingAction) -> Option<PendingAction> {
    let mut body = serde_json::from_str::<serde_json::Value>(&action.body).ok()?;
    body.as_object_mut()?.remove("images")?;
    Some(PendingAction {
        body: body.to_string(),
        ..action.clone()
    })
}

/// Which kind a Live page's posted body (`{"answers": …}`) is: Archive when it only says the page
/// was seen (`{"seen": true}` and nothing typed), as gxserver reads it (server/src/visual_pages/
/// answers.rs `is_seen_only_answers`); answers otherwise.
pub fn page_action_kind(body: &str) -> PendingActionKind {
    let seen_only = serde_json::from_str::<serde_json::Value>(body)
        .ok()
        .and_then(|body| body.get("answers")?.as_object().cloned())
        .is_some_and(|answers| {
            answers.get("seen") == Some(&serde_json::Value::Bool(true))
                && answers.iter().all(|(key, value)| {
                    key == "seen"
                        || match value {
                            serde_json::Value::Null => true,
                            serde_json::Value::String(text) => text.trim().is_empty(),
                            _ => false,
                        }
                })
        });
    if seen_only {
        PendingActionKind::PageArchive
    } else {
        PendingActionKind::PageSend
    }
}

/// What a row shows: a title of a few words, the subject under it, and whether it failed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PendingActionRow {
    pub id: String,
    pub title: &'static str,
    pub subject: String,
    /// The reason, for the failed row's tooltip; `None` while it is on its way.
    pub failure: Option<String>,
}

/// The row for `action`.
pub fn pending_action_row(action: &PendingAction) -> PendingActionRow {
    let failed = action.failure.is_some();
    let title = match (action.kind, failed) {
        (PendingActionKind::PageSend, false) => "Sending your answers",
        (PendingActionKind::PageSend, true) => "Answers not sent",
        (PendingActionKind::PageArchive, false) => "Archiving page",
        (PendingActionKind::PageArchive, true) => "Page not archived",
        (PendingActionKind::PageChange, false) => "Sending your change request",
        (PendingActionKind::PageChange, true) => "Change request not sent",
        (PendingActionKind::ShareLink, false) => "Creating share link",
        (PendingActionKind::ShareLink, true) => "Share link not created",
        (PendingActionKind::PageDismiss, false) => "Dismissing page",
        (PendingActionKind::PageDismiss, true) => "Page not dismissed",
        (PendingActionKind::PageSnooze, false) => "Snoozing page",
        (PendingActionKind::PageSnooze, true) => "Page not snoozed",
    };
    let subject = action.subject.trim();
    PendingActionRow {
        id: action.id.clone(),
        title,
        subject: if subject.is_empty() {
            match action.kind {
                PendingActionKind::ShareLink => "Share link",
                PendingActionKind::PageSend
                | PendingActionKind::PageArchive
                | PendingActionKind::PageChange
                | PendingActionKind::PageDismiss
                | PendingActionKind::PageSnooze => "Live page",
            }
            .to_string()
        } else {
            subject.to_string()
        },
        failure: action
            .failure
            .as_deref()
            .map(|reason| failure_words(action, reason)),
    }
}

/// The failed row's tooltip: the reason, and for a change request what the user wrote, which a page
/// that was answered or is gone has no box for.
fn failure_words(action: &PendingAction, reason: &str) -> String {
    const SHOWN_CHARS: usize = 600;
    if action.still_tried {
        return format!("{reason} Ghostex keeps what you sent and goes on trying.");
    }
    if action.kind != PendingActionKind::PageChange {
        return reason.to_string();
    }
    let note = page_change_note(&action.body);
    let shown: String = note.chars().take(SHOWN_CHARS).collect();
    let more = if shown.len() < note.len() {
        "\u{2026}"
    } else {
        ""
    };
    format!("{reason} You wrote: \u{201c}{shown}{more}\u{201d}")
}
