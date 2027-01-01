use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};

use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};

use crate::domain::{now_iso, sql_error, DomainRepository, DomainResult, DomainStateError};

static NOTIFICATION_FEED_WRITE_GEN: AtomicU64 = AtomicU64::new(1);
static NOTIFICATION_FEED_ACTIVE_WRITERS: AtomicUsize = AtomicUsize::new(0);

/// Monotonic in-process generation bumped whenever `notification_feed` is written.
pub(crate) fn notification_feed_write_generation() -> u64 {
    NOTIFICATION_FEED_WRITE_GEN.load(Ordering::Acquire)
}

/// Number of active/uncommitted pooled writers to `notification_feed`.
pub(crate) fn notification_feed_active_writers() -> usize {
    NOTIFICATION_FEED_ACTIVE_WRITERS.load(Ordering::Acquire)
}

pub(crate) fn note_notification_feed_write_started() {
    NOTIFICATION_FEED_ACTIVE_WRITERS.fetch_add(1, Ordering::AcqRel);
    NOTIFICATION_FEED_WRITE_GEN.fetch_add(1, Ordering::Release);
}

pub(crate) fn note_notification_feed_write_finished() {
    NOTIFICATION_FEED_WRITE_GEN.fetch_add(1, Ordering::Release);
    NOTIFICATION_FEED_ACTIVE_WRITERS.fetch_sub(1, Ordering::AcqRel);
}

pub(crate) fn note_notification_feed_written() {
    NOTIFICATION_FEED_WRITE_GEN.fetch_add(1, Ordering::Release);
}

/// Newest rows the read endpoint returns. Mirrors NOTIFICATION_FEED_READ_LIMIT in the shared contract.
pub(crate) const NOTIFICATION_FEED_READ_LIMIT: usize = 40;
/// CDXC:Notifications 2026-09-30 DECISION:
/// User: "make notifications dropdown show max of 40 last notifications please and clear after that". The feed keeps 40 rows; active approval requests take a slot ahead of older ordinary rows under the 2026-11-02 decision below, so they stay visible until answered. Supersedes the 500-row retention that only pruned read rows.
/// Mirrors NOTIFICATION_FEED_RETENTION_LIMIT in the shared contract.
pub(crate) const NOTIFICATION_FEED_RETENTION_LIMIT: usize = 40;
/// Longest stored body, in characters. Mirrors NOTIFICATION_FEED_BODY_MAX_CHARS in the shared contract.
pub(crate) const NOTIFICATION_FEED_BODY_MAX_CHARS: usize = 280;

pub(crate) const NOTIFICATION_FEED_KIND_FINISHED: &str = "finished";
pub(crate) const NOTIFICATION_FEED_KIND_NEEDS_INPUT: &str = "needsInput";
pub(crate) const NOTIFICATION_FEED_KIND_BELL: &str = "bell";
pub(crate) const NOTIFICATION_FEED_KIND_CUSTOM: &str = "custom";
/// A chat message could not be sent for good (session_chat_send_failure.rs), drawn red.
pub(crate) const NOTIFICATION_FEED_KIND_SEND_FAILED: &str = "sendFailed";
/// The `attentionEventId` (a column clients never receive) that marks a coordinator's "stopped
/// getting reports" row (server/src/server/coordinator_runtime/): a `sendFailed` row the chat's
/// own failed sends neither replace nor clear.
///
/// CDXC:Coordinators 2026-11-10 WHY:
/// The row is `sendFailed` so the desktop and phones already in use draw it red as "Not sent" and open the coordinator, but it is not a chat message that failed: a chat-send failure on the same coordinator must not delete it or mark it read, and it must not delete theirs. Only its owner replaces it (`insert_coordinator_reports_notice`) and marks it read (`mark_coordinator_reports_notice_read`); retention and the user reading or dismissing it treat it like any row.
pub(crate) const COORDINATOR_REPORTS_NOTICE_MARK: &str = "coordinator-reports";
/// The `attentionEventId` (never sent to clients) of a row filed under a chat that a mute of its
/// project doesn't hide: an account that is signed out, a guest who joined (inbox_list/mutes.rs).
/// It isn't about the chat's turn, so the chat's next row or the end of its attention leaves it.
pub(crate) const NEVER_MUTED_MARK: &str = "never-muted";
/// The `attentionEventId` prefix (never sent raw to clients) marking a coordinator-owned
/// `needsInput` row fired directly from a worker question filed into the coordinator's Inbox
/// (CDXC:Notifications 2026-12-23, GitHub #2069, Q1126/Q1127). Clients receive only the additive
/// boolean `coordinatorAsk: true`.
pub(crate) const WORKER_ASK_NOTIFICATION_PREFIX: &str = "worker-ask:";
/// A question only the user may answer for gxserver (owner_asks/): a worker's ask in every way but
/// one, that it goes read by itself and not with the coordinator's last ask.
pub(crate) const OWNER_ASK_NOTIFICATION_PREFIX: &str = "worker-ask:owner:";
/// Ghostex's own question about a usage reset (accounts/reset_asks/), which goes read by itself too.
pub(crate) const RESET_ASK_NOTIFICATION_PREFIX: &str = "worker-ask:reset:";
/// A worker its coordinator could not get going again (stuck_worker.rs), which goes read once it
/// moves.
pub(crate) const STUCK_WORKER_NOTIFICATION_PREFIX: &str = "worker-ask:stuck:";
/// An agent's turn ended on an error Ghostex positively identified (failure.rs); clients draw it red.
pub(crate) const NOTIFICATION_FEED_KIND_FAILED: &str = "failed";
/// A banked usage reset of a saved account expires soon; clients draw it red.
pub(crate) const NOTIFICATION_FEED_KIND_RESET_EXPIRING: &str = "resetExpiring";
/// Ghostex used an expiring banked reset on its own.
pub(crate) const NOTIFICATION_FEED_KIND_RESET_REDEEMED: &str = "resetRedeemed";

/// CDXC:Notifications 2026-10-05 WHY:
/// Account rows (banked reset warnings) belong to no session, but the feed's one-live-row-per-session rule is exactly what they need per account: the 24-hour warning replaces the unread 3-day one, and an automatic redeem replaces both. Their `sessionId` is this prefix plus the saved account id, which no real session id can collide with; the orphan sweep and the read-acknowledges-the-thread rule skip them, and every row carries `accountId` so a client opens the account instead of a session.
pub(crate) const ACCOUNT_NOTIFICATION_SESSION_PREFIX: &str = "account:";
/// The `projectId` account rows are stored under.
pub(crate) const ACCOUNT_NOTIFICATION_PROJECT_ID: &str = "accounts";

/// A sensitive action recorded in the security log (server/src/audit/notify.rs): one row per log
/// entry, under this prefix plus the entry's number, so a click opens Settings > Permissions and the
/// orphan sweep keeps it. Clients draw it like an account row, with no session to open.
pub(crate) const NOTIFICATION_FEED_KIND_SECURITY: &str = "security";
pub(crate) const SECURITY_NOTIFICATION_SESSION_PREFIX: &str = "security:";
/// The `projectId` security rows are stored under.
pub(crate) const SECURITY_NOTIFICATION_PROJECT_ID: &str = "security";

/// CDXC:Storage 2026-12-16 WHY:
/// The Storage notices (a computer low on space, what a cleanup freed) belong to no session. Their `sessionId` starts with the account prefix so the phones already installed treat them as rows with no session behind them: the Notifications list shows them, a tap only marks them read, and the low-space push (`ghostex://storage`, a link they ignore) shows as sent, with no phone update. They carry no `accountId`, so an older desktop opens no account, and `openView: "storage"` tells a newer one to open Storage. The low-space row is `custom`; the "Freed 12 GB" row is written read with no push and as [`NOTIFICATION_FEED_KIND_STORAGE`], a kind phones skip by design (user Q6: the phone shows only the low-space notice).
pub(crate) const STORAGE_NOTIFICATION_SESSION_PREFIX: &str = "account:storage:";
/// What a Storage cleanup freed: the desktop's bell only.
pub(crate) const NOTIFICATION_FEED_KIND_STORAGE: &str = "storage";
/// The `projectId` Storage rows are stored under.
pub(crate) const STORAGE_NOTIFICATION_PROJECT_ID: &str = "storage";
/// Share links that can't come back (server/src/sharing/notice.rs): one row per notice, with the
/// account prefix for the same reason as the Storage rows above, and `openView: "shareLinks"`, which
/// opens Settings > Share Links.
pub(crate) const SHARE_LINKS_NOTIFICATION_SESSION_PREFIX: &str = "account:share-links:";
/// The `projectId` share link rows are stored under.
pub(crate) const SHARE_LINKS_NOTIFICATION_PROJECT_ID: &str = "sharing";
/// A feedback report that waited and is out now (feedback/outbox.rs): the account prefix as above,
/// and `openView: "feedback"`, which opens Send Bug / Feedback, where its link is.
pub(crate) const FEEDBACK_NOTIFICATION_SESSION_PREFIX: &str = "account:feedback:";
/// The `projectId` feedback rows are stored under.
pub(crate) const FEEDBACK_NOTIFICATION_PROJECT_ID: &str = "feedback";
/// Rows about an account that runs low (accounts/usage_warning.rs) or a pool of accounts at its limit
/// (accounts/limit_wait.rs): clients head them "Limit".
fn is_limit_row(session_id: &str) -> bool {
    session_id
        .strip_prefix(ACCOUNT_NOTIFICATION_SESSION_PREFIX)
        .is_some_and(|account| {
            account.starts_with(crate::accounts::usage_warning::BELL_ACCOUNT_PREFIX)
                || account.starts_with("pool:")
        })
}

/// A failed update and a computer that can't be reached (standing_still.rs), with the account prefix
/// for the same reason; `openView` is `updates` and `computers`.
pub(crate) const UPDATE_NOTIFICATION_SESSION_PREFIX: &str = "account:update:";
pub(crate) const SILENT_COMPUTER_NOTIFICATION_SESSION_PREFIX: &str = "account:silent-computer:";
/// This computer running low on disk or memory (server/src/computer_load/notice.rs): one row per
/// episode under `COMPUTER_LOAD_NOTIFICATION_SESSION_ID`, which names no session, so the orphan
/// sweep keeps it; it carries `computerLoad: true`, and a click starts a No project session with
/// the fix message (`/api/readComputerLoad`'s `fixDraft`) typed but not sent.
pub(crate) const NOTIFICATION_FEED_KIND_COMPUTER_LOAD: &str = "computerLoad";
pub(crate) const COMPUTER_NOTIFICATION_SESSION_PREFIX: &str = "computer:";
pub(crate) const COMPUTER_LOAD_NOTIFICATION_SESSION_ID: &str = "computer:load";
/// The `projectId` computer rows are stored under.
pub(crate) const COMPUTER_NOTIFICATION_PROJECT_ID: &str = "computer";

pub(crate) fn account_notification_session_id(account_id: &str) -> String {
    format!("{ACCOUNT_NOTIFICATION_SESSION_PREFIX}{account_id}")
}

pub(crate) struct NewNotificationFeedRow {
    pub project_id: String,
    pub session_id: String,
    pub kind: &'static str,
    pub title: String,
    pub subtitle: String,
    pub body: String,
    pub agent_name: Option<String>,
    pub attention_event_id: Option<String>,
}

/// Collapse whitespace and cap the body at the shared character limit with a trailing ellipsis.
/// Any `<ghostex-page-change>` envelope is unwrapped to the user's words plus page name, and
/// hidden Ghostex notes (`<ghostex-system>`, `<ghostex-page-withdrawn>`) are stripped.
pub(crate) fn bounded_notification_body(text: &str) -> String {
    let cleaned = ghostex_gx_chat_core::transcript::page_change::preview_line(
        &ghostex_gx_chat_core::session::appended_notes::without_added_notes(text),
    );
    let collapsed = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
    if collapsed.chars().count() <= NOTIFICATION_FEED_BODY_MAX_CHARS {
        return collapsed;
    }
    let mut truncated: String = collapsed
        .chars()
        .take(NOTIFICATION_FEED_BODY_MAX_CHARS.saturating_sub(1))
        .collect();
    truncated.push('…');
    truncated
}

/// Insert a row, superseding the session's unread rows first, then prune rows past the retention limit.
/// One live row per session keeps the unread count equal to the number of sessions waiting, not the number of events.
pub(crate) fn insert_notification_feed_row(
    db: &Connection,
    row: NewNotificationFeedRow,
) -> DomainResult<Value> {
    let id = uuid::Uuid::new_v4().to_string();
    let created_at = now_iso();
    // A finished turn says nothing about a message that was not sent, so it never replaces that row.
    // A newer row of any other kind (finished, needs input, failed) therefore sits next to an unread
    // Not sent row: a session can hold two unread rows, Not sent and the newer one.
    db.execute(
        "DELETE FROM notification_feed WHERE sessionId = ?1 AND readAt IS NULL AND (kind <> ?2 OR ?3 = ?2) AND COALESCE(attentionEventId, '') <> ?4 AND COALESCE(attentionEventId, '') NOT LIKE 'live-page-delivery:%' AND COALESCE(attentionEventId, '') NOT LIKE ?7 AND NOT (?3 = ?5 AND COALESCE(attentionEventId, '') LIKE ?6)",
        params![
            row.session_id,
            NOTIFICATION_FEED_KIND_SEND_FAILED,
            row.kind,
            COORDINATOR_REPORTS_NOTICE_MARK,
            NOTIFICATION_FEED_KIND_FINISHED,
            format!("{WORKER_ASK_NOTIFICATION_PREFIX}%"),
            format!("{NEVER_MUTED_MARK}%")
        ],
    )
    .map_err(sql_error)?;
    db.execute(
        r#"
        INSERT INTO notification_feed (
          id, projectId, sessionId, kind, title, subtitle, body, agentName, attentionEventId, createdAt, readAt, deferredAt
        ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, NULL, NULL)
        "#,
        params![
            id,
            row.project_id,
            row.session_id,
            row.kind,
            row.title,
            row.subtitle,
            row.body,
            row.agent_name,
            row.attention_event_id,
            created_at,
        ],
    )
    .map_err(sql_error)?;
    prune_notification_feed(db)?;
    read_notification_feed_item(db, &id)?
        .ok_or_else(|| DomainStateError::not_found("Notification was not stored."))
}

/// Marks one row read as it is written: a row the alert rule keeps quiet (CDXC:Notifications
/// 2026-11-08 in packages/gx-core/src/alert_rule.rs) stays in the bell without lighting it.
pub(crate) fn mark_notification_feed_row_read(db: &Connection, id: &str) -> DomainResult<()> {
    db.execute(
        "UPDATE notification_feed SET readAt = ?1, seenAt = COALESCE(seenAt, ?1) WHERE id = ?2 AND readAt IS NULL",
        params![now_iso(), id],
    )
    .map_err(sql_error)?;
    Ok(())
}

/// The id, kind and body of the session's newest row, while the user has not read it.
pub(super) fn newest_unread_row(
    db: &Connection,
    session_id: &str,
) -> DomainResult<Option<(String, String, String)>> {
    db.query_row(
        "SELECT id, kind, body FROM notification_feed WHERE sessionId = ?1 AND readAt IS NULL ORDER BY createdAt DESC, id DESC LIMIT 1",
        params![session_id],
        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
    )
    .optional()
    .map_err(sql_error)
}

pub(super) fn set_row_body(db: &Connection, id: &str, body: &str) -> DomainResult<()> {
    db.execute(
        "UPDATE notification_feed SET body = ?1 WHERE id = ?2",
        params![body, id],
    )
    .map_err(sql_error)?;
    Ok(())
}

/// Insert a row beside the session's unread rows instead of superseding them: only an earlier
/// unread row with the same title goes. For news about a chat that is not about its agent (a
/// Ghostex Collab guest joining, `collab_shim::http`, `notify_guest_joined`), which must not hide an
/// approval or a finished turn waiting in that chat.
pub(crate) fn insert_notification_feed_row_beside(
    db: &Connection,
    row: NewNotificationFeedRow,
) -> DomainResult<Value> {
    db.execute(
        "DELETE FROM notification_feed WHERE sessionId = ?1 AND readAt IS NULL AND kind = ?2 AND title = ?3 AND COALESCE(attentionEventId, '') <> ?4 AND COALESCE(attentionEventId, '') NOT LIKE 'live-page-delivery:%'",
        params![
            row.session_id,
            row.kind,
            row.title,
            COORDINATOR_REPORTS_NOTICE_MARK
        ],
    )
    .map_err(sql_error)?;
    insert_row_superseding_nothing(db, row)
}

/// Inserts the row as it is, removing no other row, then prunes past the retention limit.
pub(crate) fn insert_row_superseding_nothing(
    db: &Connection,
    row: NewNotificationFeedRow,
) -> DomainResult<Value> {
    let id = uuid::Uuid::new_v4().to_string();
    db.execute(
        r#"
        INSERT INTO notification_feed (
          id, projectId, sessionId, kind, title, subtitle, body, agentName, attentionEventId, createdAt, readAt, deferredAt
        ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, NULL, NULL)
        "#,
        params![
            id,
            row.project_id,
            row.session_id,
            row.kind,
            row.title,
            row.subtitle,
            row.body,
            row.agent_name,
            row.attention_event_id,
            now_iso(),
        ],
    )
    .map_err(sql_error)?;
    prune_notification_feed(db)?;
    read_notification_feed_item(db, &id)?
        .ok_or_else(|| DomainStateError::not_found("Notification was not stored."))
}

/// Keep active approvals before older ordinary rows, within the feed's 40-row limit.
fn prune_notification_feed(db: &Connection) -> DomainResult<()> {
    let mut statement = db
        .prepare("SELECT id, projectId, sessionId FROM notification_feed ORDER BY createdAt DESC, id DESC")
        .map_err(sql_error)?;
    let rows = statement
        .query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
            ))
        })
        .map_err(sql_error)?
        .collect::<rusqlite::Result<Vec<_>>>()
        .map_err(sql_error)?;
    if rows.len() <= NOTIFICATION_FEED_RETENTION_LIMIT {
        return Ok(());
    }
    let mut protected = std::collections::HashSet::new();
    for (id, project, session) in &rows {
        if approval_row_waits(db, id, project, session)? {
            protected.insert(id.as_str());
        }
    }
    let mut ordinary_left = NOTIFICATION_FEED_RETENTION_LIMIT.saturating_sub(protected.len());
    for (id, _, _) in &rows {
        if protected.contains(id.as_str()) {
            continue;
        }
        if ordinary_left > 0 {
            ordinary_left -= 1;
        } else {
            db.execute("DELETE FROM notification_feed WHERE id = ?1", params![id])
                .map_err(sql_error)?;
        }
    }
    Ok(())
}

/// Rows whose session was deleted have nothing to open; drop them before listing.
fn drop_orphaned_notification_feed_rows(db: &Connection) -> DomainResult<()> {
    const FILTER: &str = "WHERE sessionId NOT IN (SELECT sessionId FROM sessions)
        AND substr(sessionId, 1, length(?1)) <> ?1
        AND substr(sessionId, 1, length(?2)) <> ?2
        AND substr(sessionId, 1, length(?3)) <> ?3
        AND COALESCE(attentionEventId, '') NOT LIKE 'live-page-delivery:%'";
    let prefixes = [
        ACCOUNT_NOTIFICATION_SESSION_PREFIX,
        SECURITY_NOTIFICATION_SESSION_PREFIX,
        COMPUTER_NOTIFICATION_SESSION_PREFIX,
    ];
    let orphan: bool = db
        .query_row(
            &format!("SELECT EXISTS(SELECT 1 FROM notification_feed {FILTER})"),
            prefixes,
            |r| r.get(0),
        )
        .map_err(sql_error)?;
    if orphan {
        db.execute(&format!("DELETE FROM notification_feed {FILTER}"), prefixes)
            .map_err(sql_error)?;
    }
    Ok(())
}

/// Deletes the unread computer-load row once nothing is low any more, so it does not linger.
pub(crate) fn delete_unread_computer_load_rows(db: &Connection) -> DomainResult<usize> {
    db.execute(
        "DELETE FROM notification_feed WHERE sessionId = ?1 AND readAt IS NULL",
        params![COMPUTER_LOAD_NOTIFICATION_SESSION_ID],
    )
    .map_err(sql_error)
}

/// Marks the unread computer-load row read, when the user dismisses the warning.
pub(crate) fn mark_unread_computer_load_rows_read(db: &Connection) -> DomainResult<usize> {
    db.execute(
        "UPDATE notification_feed SET readAt = ?2 WHERE sessionId = ?1 AND readAt IS NULL",
        params![COMPUTER_LOAD_NOTIFICATION_SESSION_ID, now_iso()],
    )
    .map_err(sql_error)
}

/// The `sessionId` of one row, if it exists.
pub(crate) fn notification_session_id(db: &Connection, id: &str) -> DomainResult<Option<String>> {
    db.query_row(
        "SELECT sessionId FROM notification_feed WHERE id = ?1",
        params![id],
        |row| row.get(0),
    )
    .optional()
    .map_err(sql_error)
}

/// Marks every unread row of a project read, its questions too: nobody reads the chats of the
/// project Autopilot's supervisor runs in (`autopilot::never_asks`).
pub(crate) fn mark_every_project_notification_read(
    db: &Connection,
    project_id: &str,
) -> DomainResult<usize> {
    db.execute(
        "UPDATE notification_feed SET readAt = ?1, seenAt = COALESCE(seenAt, ?1), deferredAt = NULL WHERE projectId = ?2 AND readAt IS NULL",
        params![now_iso(), project_id],
    )
    .map_err(sql_error)
}

/// A project was unmuted (inbox_list/mutes.rs): its finished and failed turns are old news, so they
/// are read. What still waits stays as it was: a question, a message that was not sent, a worker's
/// question, and a row the user pushed back.
pub(crate) fn mark_project_notifications_read(
    db: &Connection,
    project_id: &str,
) -> DomainResult<usize> {
    db.execute(
        "UPDATE notification_feed SET readAt = ?1, seenAt = COALESCE(seenAt, ?1) WHERE projectId = ?2 AND readAt IS NULL AND deferredAt IS NULL AND kind NOT IN (?3, ?4) AND COALESCE(attentionEventId, '') NOT LIKE ?5 AND COALESCE(attentionEventId, '') NOT LIKE ?6",
        params![
            now_iso(),
            project_id,
            NOTIFICATION_FEED_KIND_NEEDS_INPUT,
            NOTIFICATION_FEED_KIND_SEND_FAILED,
            format!("{WORKER_ASK_NOTIFICATION_PREFIX}%"),
            format!("{NEVER_MUTED_MARK}%")
        ],
    )
    .map_err(sql_error)
}

/// Mark the session's unread rows read. Automatic activity transitions preserve deferred rows; explicit acknowledgement includes them.
pub(crate) fn mark_session_notifications_read(
    db: &Connection,
    session_id: &str,
    include_deferred: bool,
) -> DomainResult<usize> {
    let sql = if include_deferred {
        "UPDATE notification_feed SET readAt = ?1, seenAt = COALESCE(seenAt, ?1), deferredAt = NULL WHERE sessionId = ?2 AND readAt IS NULL"
    } else {
        // Attention ending on its own says nothing about a message that was not sent, nor about a
        // worker's question: that one is read once it is answered, snoozed or marked read
        // (`mark_worker_ask_notifications_read`).
        "UPDATE notification_feed SET readAt = ?1, seenAt = COALESCE(seenAt, ?1) WHERE sessionId = ?2 AND readAt IS NULL AND deferredAt IS NULL AND kind <> 'sendFailed' AND COALESCE(attentionEventId, '') NOT LIKE 'worker-ask:%' AND COALESCE(attentionEventId, '') NOT LIKE 'never-muted%'"
    };
    db.execute(sql, params![now_iso(), session_id])
        .map_err(sql_error)
}

/// The failed send's row goes read once the failure is dealt with.
pub(crate) fn mark_session_send_failure_read(
    db: &Connection,
    session_id: &str,
) -> DomainResult<usize> {
    db.execute(
        "UPDATE notification_feed SET readAt = ?1, seenAt = COALESCE(seenAt, ?1) WHERE sessionId = ?2 AND readAt IS NULL AND kind = ?3 AND COALESCE(attentionEventId, '') <> ?4 AND COALESCE(attentionEventId, '') NOT LIKE 'live-page-delivery:%'",
        params![
            now_iso(),
            session_id,
            NOTIFICATION_FEED_KIND_SEND_FAILED,
            COORDINATOR_REPORTS_NOTICE_MARK
        ],
    )
    .map_err(sql_error)
}

/// Writes a coordinator's "stopped getting reports" row (marked with
/// `COORDINATOR_REPORTS_NOTICE_MARK`), replacing only its own earlier unread one: the coordinator's
/// other unread rows stay, a chat-send failure with the same title included.
pub(crate) fn insert_coordinator_reports_notice(
    db: &Connection,
    mut row: NewNotificationFeedRow,
) -> DomainResult<Value> {
    row.attention_event_id = Some(COORDINATOR_REPORTS_NOTICE_MARK.to_string());
    db.execute(
        "DELETE FROM notification_feed WHERE sessionId = ?1 AND readAt IS NULL AND attentionEventId = ?2",
        params![row.session_id, COORDINATOR_REPORTS_NOTICE_MARK],
    )
    .map_err(sql_error)?;
    insert_row_superseding_nothing(db, row)
}

/// Whether this coordinator already has an unread "stopped getting reports" row in the feed.
pub(crate) fn has_unread_coordinator_reports_notice(
    db: &Connection,
    session_id: &str,
) -> DomainResult<bool> {
    db.query_row(
        "SELECT EXISTS(SELECT 1 FROM notification_feed WHERE sessionId = ?1 AND readAt IS NULL AND attentionEventId = ?2)",
        params![session_id, COORDINATOR_REPORTS_NOTICE_MARK],
        |row| row.get::<_, bool>(0),
    )
    .map_err(sql_error)
}

/// The coordinator's reports went out again: its "stopped getting reports" row goes read.
/// Returns how many rows changed.
pub(crate) fn mark_coordinator_reports_notice_read(
    db: &Connection,
    session_id: &str,
) -> DomainResult<usize> {
    db.execute(
        "UPDATE notification_feed SET readAt = ?1, seenAt = COALESCE(seenAt, ?1) WHERE sessionId = ?2 AND readAt IS NULL AND attentionEventId = ?3",
        params![now_iso(), session_id, COORDINATOR_REPORTS_NOTICE_MARK],
    )
    .map_err(sql_error)
}

/// Updates the body of a still-unread feed row in-place so coalesced worker asks in the same turn
/// keep one row id (no second sound, banner, or push) while reflecting the updated count.
pub(crate) fn update_unread_notification_feed_body(
    db: &Connection,
    id: &str,
    body: &str,
) -> DomainResult<bool> {
    let updated = db
        .execute(
            "UPDATE notification_feed SET body = ?1 WHERE id = ?2 AND readAt IS NULL",
            params![body, id],
        )
        .map_err(sql_error)?;
    Ok(updated > 0)
}

/// A coalesced worker ask that now holds work counts from here on (blocks.rs).
pub(crate) fn mark_worker_ask_holds(db: &Connection, id: &str) -> DomainResult<()> {
    use super::blocks::WORKER_ASK_HOLDS_PREFIX;
    db.execute(
        "UPDATE notification_feed SET attentionEventId = ?1 || substr(attentionEventId, ?2) WHERE id = ?3 AND attentionEventId LIKE ?4 AND attentionEventId NOT LIKE ?5",
        params![
            WORKER_ASK_HOLDS_PREFIX,
            WORKER_ASK_NOTIFICATION_PREFIX.len() as i64 + 1,
            id,
            format!("{WORKER_ASK_NOTIFICATION_PREFIX}%"),
            format!("{WORKER_ASK_HOLDS_PREFIX}%")
        ],
    )
    .map_err(sql_error)?;
    Ok(())
}

/// Marks unread coordinator worker-ask rows read once no open asks remain on that coordinator.
pub(crate) fn mark_worker_ask_notifications_read(
    db: &Connection,
    session_id: &str,
) -> DomainResult<usize> {
    db.execute(
        "UPDATE notification_feed SET readAt = ?1, seenAt = COALESCE(seenAt, ?1) WHERE sessionId = ?2 AND readAt IS NULL AND COALESCE(attentionEventId, '') LIKE ?3 AND COALESCE(attentionEventId, '') NOT LIKE ?4 AND COALESCE(attentionEventId, '') NOT LIKE ?5 AND COALESCE(attentionEventId, '') NOT LIKE ?6",
        params![
            now_iso(),
            session_id,
            format!("{WORKER_ASK_NOTIFICATION_PREFIX}%"),
            format!("{OWNER_ASK_NOTIFICATION_PREFIX}%"),
            format!("{RESET_ASK_NOTIFICATION_PREFIX}%"),
            format!("{STUCK_WORKER_NOTIFICATION_PREFIX}%")
        ],
    )
    .map_err(sql_error)
}

/// Every unread row made for `attention_event_id`.
pub(crate) fn mark_event_notifications_read(
    db: &Connection,
    attention_event_id: &str,
) -> DomainResult<usize> {
    db.execute(
        "UPDATE notification_feed SET readAt = ?1, seenAt = COALESCE(seenAt, ?1), deferredAt = NULL WHERE attentionEventId = ?2 AND readAt IS NULL",
        params![now_iso(), attention_event_id],
    )
    .map_err(sql_error)
}

/// Turns the session's unread turn-end row into a Needs input row with `body`, when its finished
/// turn left questions waiting (`session_chat_open_questions/`). Returns how many rows changed.
pub(crate) fn mark_unread_session_notification_needs_input(
    db: &Connection,
    session_id: &str,
    body: &str,
) -> DomainResult<usize> {
    db.execute(
        "UPDATE notification_feed SET kind = ?2, body = ?3, seenAt = NULL WHERE sessionId = ?1 AND readAt IS NULL AND kind IN (?4, ?2) AND NOT (kind = ?2 AND body = ?3)",
        params![
            session_id,
            NOTIFICATION_FEED_KIND_NEEDS_INPUT,
            body,
            NOTIFICATION_FEED_KIND_FINISHED
        ],
    )
    .map_err(sql_error)
}

/// Returns the newest unread notification feed row id for `session_id`, if any.
pub(crate) fn latest_unread_notification_id(
    db: &Connection,
    session_id: &str,
) -> DomainResult<Option<String>> {
    db.query_row(
        "SELECT id FROM notification_feed WHERE sessionId = ?1 AND readAt IS NULL ORDER BY createdAt DESC LIMIT 1",
        params![session_id],
        |row| row.get::<_, String>(0),
    )
    .optional()
    .map_err(sql_error)
}

/// Sessions of the unread rows, of one row when `id` is given; read before a mark-read so the caller knows which threads it read.
pub(crate) fn unread_notification_session_ids(
    db: &Connection,
    id: Option<&str>,
) -> DomainResult<Vec<String>> {
    let mut statement = db
        .prepare(
            "SELECT DISTINCT sessionId FROM notification_feed WHERE readAt IS NULL AND (?1 IS NULL OR id = ?1) AND substr(sessionId, 1, length(?2)) <> ?2 AND substr(sessionId, 1, length(?3)) <> ?3 AND substr(sessionId, 1, length(?4)) <> ?4",
        )
        .map_err(sql_error)?;
    let rows = statement
        .query_map(
            params![
                id,
                ACCOUNT_NOTIFICATION_SESSION_PREFIX,
                SECURITY_NOTIFICATION_SESSION_PREFIX,
                COMPUTER_NOTIFICATION_SESSION_PREFIX
            ],
            |row| row.get::<_, String>(0),
        )
        .map_err(sql_error)?
        .collect::<rusqlite::Result<Vec<_>>>()
        .map_err(sql_error)?;
    Ok(rows)
}

pub(crate) fn mark_notification_read(db: &Connection, id: &str) -> DomainResult<usize> {
    db.execute(
        "UPDATE notification_feed SET readAt = ?1, seenAt = COALESCE(seenAt, ?1), deferredAt = NULL WHERE id = ?2 AND readAt IS NULL",
        params![now_iso(), id],
    )
    .map_err(sql_error)
}

/// CDXC:Notifications 2026-11-24 DECISION:
/// Opening the bell panel clears the unread count badge immediately across devices by marking every
/// unseen row seen (`seenAt`), while leaving `readAt` untouched so rows keep their unread highlight
/// while the panel stays open. Closing the panel then marks the shown rows read (`mark_notifications_shown_read`).
pub(crate) fn mark_all_notifications_seen(db: &Connection) -> DomainResult<usize> {
    db.execute(
        "UPDATE notification_feed SET seenAt = ?1 WHERE seenAt IS NULL",
        params![now_iso()],
    )
    .map_err(sql_error)
}

/// Marks the rows that were shown in the bell panel read when the panel closes, without
/// acknowledging their sessions (sidebar session dots clear when a session is opened or explicitly
/// marked read). Active approval rows stay unread in `read_notification_feed_state` until answered.
pub(crate) fn mark_notifications_shown_read(
    db: &Connection,
    ids: &[String],
) -> DomainResult<usize> {
    let now = now_iso();
    let mut changed = 0usize;
    for id in ids {
        changed += db
            .execute(
                "UPDATE notification_feed SET readAt = ?1, seenAt = COALESCE(seenAt, ?1), deferredAt = NULL WHERE id = ?2 AND readAt IS NULL",
                params![now, id],
            )
            .map_err(sql_error)?;
    }
    Ok(changed)
}

/// Legacy action kept for older desktop and phone clients (CDXC:Notifications 2026-11-20).
/// Newer clients use `markAllSeen` on open and `markShownRead` on close.
pub(crate) fn mark_finished_notifications_seen(db: &Connection) -> DomainResult<usize> {
    db.execute(
        "UPDATE notification_feed SET readAt = ?1, seenAt = COALESCE(seenAt, ?1) WHERE readAt IS NULL AND deferredAt IS NULL AND kind = ?2",
        params![now_iso(), NOTIFICATION_FEED_KIND_FINISHED],
    )
    .map_err(sql_error)
}

pub(crate) fn mark_notification_unread(db: &Connection, id: &str) -> DomainResult<usize> {
    db.execute(
        "UPDATE notification_feed SET readAt = NULL, seenAt = NULL, deferredAt = NULL WHERE id = ?1",
        params![id],
    )
    .map_err(sql_error)
}

pub(crate) fn dismiss_notification(db: &Connection, id: &str) -> DomainResult<usize> {
    let session: Option<(String, String)> = db
        .query_row(
            "SELECT projectId, sessionId FROM notification_feed WHERE id = ?1",
            params![id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()
        .map_err(sql_error)?;
    if let Some((project, session)) = session {
        if approval_row_waits(db, id, &project, &session)? {
            return Ok(0);
        }
    }
    db.execute("DELETE FROM notification_feed WHERE id = ?1", params![id])
        .map_err(sql_error)
}

/// The session's newest row becomes unread and moves to the back of the unread queue.
pub(crate) fn defer_session_notification(db: &Connection, session_id: &str) -> DomainResult<usize> {
    db.execute(
        r#"
        UPDATE notification_feed SET readAt = NULL, seenAt = NULL, deferredAt = ?1
        WHERE id = (SELECT id FROM notification_feed WHERE sessionId = ?2 ORDER BY createdAt DESC LIMIT 1)
        "#,
        params![now_iso(), session_id],
    )
    .map_err(sql_error)
}

pub(crate) fn mark_all_notifications_read(db: &Connection) -> DomainResult<usize> {
    db.execute(
        "UPDATE notification_feed SET readAt = ?1, seenAt = COALESCE(seenAt, ?1), deferredAt = NULL WHERE readAt IS NULL",
        params![now_iso()],
    )
    .map_err(sql_error)
}

pub(crate) fn clear_notification_feed(db: &Connection) -> DomainResult<usize> {
    let mut statement = db
        .prepare("SELECT id, projectId, sessionId FROM notification_feed")
        .map_err(sql_error)?;
    let rows = statement
        .query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
            ))
        })
        .map_err(sql_error)?
        .collect::<rusqlite::Result<Vec<_>>>()
        .map_err(sql_error)?;
    let mut removed = 0;
    for (id, project, session) in rows {
        if !approval_row_waits(db, &id, &project, &session)? {
            removed += db
                .execute("DELETE FROM notification_feed WHERE id = ?1", params![id])
                .map_err(sql_error)?;
        }
    }
    Ok(removed)
}

/// Clears the finished rows from before `before`. Everything else stays: a question (a thread's ask
/// is a finished row under its own prefix), a Live page, a message not sent, an error, a security
/// notice and an approval still waiting.
pub(crate) fn clear_finished_before(db: &Connection, before: &str) -> DomainResult<usize> {
    let mut statement = db
        .prepare("SELECT id, projectId, sessionId FROM notification_feed WHERE createdAt < ?1 AND kind = ?2 AND COALESCE(attentionEventId, '') NOT LIKE ?3 AND COALESCE(attentionEventId, '') NOT LIKE 'live-page-delivery:%'")
        .map_err(sql_error)?;
    let rows = statement
        .query_map(
            params![
                before,
                NOTIFICATION_FEED_KIND_FINISHED,
                format!("{WORKER_ASK_NOTIFICATION_PREFIX}%")
            ],
            |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                ))
            },
        )
        .map_err(sql_error)?
        .collect::<rusqlite::Result<Vec<_>>>()
        .map_err(sql_error)?;
    let mut removed = 0;
    for (id, project, session) in rows {
        if !approval_row_waits(db, &id, &project, &session)? {
            removed += db
                .execute("DELETE FROM notification_feed WHERE id = ?1", params![id])
                .map_err(sql_error)?;
        }
    }
    Ok(removed)
}

/// The approval the agent reported (a hook's card) or a coordinator's screen detector saw; a
/// screen-only approval of any other session leaves the bell as it was (CDXC:SessionStatus
/// 2026-11-21 on `session_awaits_reported_approval`).
fn approval_waits(db: &Connection, project_id: &str, session_id: &str) -> DomainResult<bool> {
    let repository = DomainRepository::new(db, "");
    Ok(repository
        .get_session(project_id, session_id)?
        .is_some_and(|session| {
            !crate::autopilot::never_asks(&session)
                && crate::session_approval::session_awaits_reported_approval(&session, &now_iso())
        }))
}

/// What the card says that a safety check left in the row's chat (model_switch_question.rs), which
/// waits for the user as an approval does.
fn safety_card_title(db: &Connection, row: &Value) -> DomainResult<Option<String>> {
    let (Some(project_id), Some(session_id)) =
        (row["projectId"].as_str(), row["sessionId"].as_str())
    else {
        return Ok(None);
    };
    Ok(DomainRepository::new(db, "")
        .get_session(project_id, session_id)?
        .and_then(|session| crate::model_switch_question::open_card_title(&session)))
}

/// Whether all this session asks of the user is snoozed in the Inbox: its rows that ask for them
/// leave the bell's count and the app icon's until a snooze ends or something new is asked
/// (CDXC:SessionStatus 2026-12-27 in session_snoozed_waits.rs).
fn asks_are_snoozed(db: &Connection, project_id: &str, session_id: &str) -> DomainResult<bool> {
    let Some(session) = DomainRepository::new(db, "").get_session(project_id, session_id)? else {
        return Ok(false);
    };
    let now = now_iso();
    let waits_snoozed = crate::session_snoozed_waits::all_snoozed(&session, &now);
    let waits = !waits_snoozed
        && (crate::session_approval::session_asks_permission(&session, &now)
            || crate::session_approval::session_awaits_answer(&session));
    let key = (project_id.to_string(), session_id.to_string());
    if waits
        || crate::session_chat_async_questions::pending_question_count(&session) > 0
        || crate::session_chat_open_questions::open_question_count(&session) > 0
        || crate::session_needs_you::open_count(&session) > 0
        || crate::coordinators::open_unsnoozed_ask_count(db, &key) > 0
    {
        return Ok(false);
    }
    Ok(waits_snoozed || crate::session_snoozed_waits::has_snoozed_asks(db, &session))
}

fn approval_row_waits(
    db: &Connection,
    id: &str,
    project_id: &str,
    session_id: &str,
) -> DomainResult<bool> {
    if !approval_waits(db, project_id, session_id)? {
        return Ok(false);
    }
    let newest: Option<String> = db
        .query_row(
            "SELECT id FROM notification_feed WHERE sessionId = ?1 ORDER BY createdAt DESC, id DESC LIMIT 1",
            params![session_id],
            |row| row.get(0),
        )
        .optional()
        .map_err(sql_error)?;
    Ok(newest.as_deref() == Some(id))
}

pub(crate) fn notification_exists(db: &Connection, id: &str) -> DomainResult<bool> {
    db.query_row(
        "SELECT EXISTS(SELECT 1 FROM notification_feed WHERE id = ?1)",
        params![id],
        |row| row.get::<_, bool>(0),
    )
    .map_err(sql_error)
}

/// The row written for this attention event of this session (the newest when several share it).
/// A read row still counts: reading a row does not end the attention it was written for.
pub(crate) fn attention_notification_id(
    db: &Connection,
    project_id: &str,
    session_id: &str,
    attention_event_id: &str,
) -> DomainResult<Option<String>> {
    db.query_row(
        "SELECT id FROM notification_feed WHERE projectId = ?1 AND sessionId = ?2 AND attentionEventId = ?3 ORDER BY createdAt DESC, id DESC LIMIT 1",
        params![project_id, session_id, attention_event_id],
        |row| row.get::<_, String>(0),
    )
    .optional()
    .map_err(sql_error)
}

const ITEM_COLUMNS: &str =
    "id, projectId, sessionId, kind, title, subtitle, body, agentName, createdAt, readAt, seenAt, attentionEventId";

fn item_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<Value> {
    let agent_name: Option<String> = row.get(7)?;
    let read_at: Option<String> = row.get(9)?;
    let seen_at: Option<String> = row.get(10)?;
    let attention_event_id: Option<String> = row.get(11)?;
    let mut item = json!({
        "id": row.get::<_, String>(0)?,
        "projectId": row.get::<_, String>(1)?,
        "sessionId": row.get::<_, String>(2)?,
        "kind": row.get::<_, String>(3)?,
        "title": row.get::<_, String>(4)?,
        "subtitle": row.get::<_, String>(5)?,
        "body": row.get::<_, String>(6)?,
        "createdAt": row.get::<_, String>(8)?,
        "read": read_at.is_some(),
        "seen": seen_at.is_some() || read_at.is_some(),
    });
    if let Some(agent_name) = agent_name.filter(|value| !value.trim().is_empty()) {
        item["agentName"] = Value::String(agent_name);
    }
    // Its kind on the wire stays `failed`, for the apps that drop a kind they don't know.
    if item["sessionId"].as_str().is_some_and(is_limit_row) {
        item["limit"] = Value::Bool(true);
    }
    item["blocks"] = Value::Bool(super::blocks::row_blocks(
        item["kind"].as_str().unwrap_or_default(),
        item["sessionId"].as_str().unwrap_or_default(),
        attention_event_id.as_deref().unwrap_or_default(),
    ));
    if attention_event_id
        .as_deref()
        .is_some_and(|id| id.starts_with(WORKER_ASK_NOTIFICATION_PREFIX))
    {
        item["coordinatorAsk"] = Value::Bool(true);
    }
    // The line of the Inbox it is about, as `/api/readInbox` names it (inbox_list/approvals.rs).
    if let Some(request) = attention_event_id
        .as_deref()
        .and_then(|id| id.strip_prefix(OWNER_ASK_NOTIFICATION_PREFIX))
    {
        item["inboxItem"] = Value::String(crate::inbox_list::approval_row_id(request));
    }
    if item["sessionId"]
        .as_str()
        .is_some_and(|id| id.starts_with(STORAGE_NOTIFICATION_SESSION_PREFIX))
    {
        item["openView"] = Value::String("storage".to_string());
    } else if item["sessionId"]
        .as_str()
        .is_some_and(|id| id.starts_with(SHARE_LINKS_NOTIFICATION_SESSION_PREFIX))
    {
        item["openView"] = Value::String("shareLinks".to_string());
    } else if item["sessionId"]
        .as_str()
        .is_some_and(|id| id.starts_with(FEEDBACK_NOTIFICATION_SESSION_PREFIX))
    {
        item["openView"] = Value::String("feedback".to_string());
    } else if item["sessionId"]
        .as_str()
        .is_some_and(|id| id.starts_with(UPDATE_NOTIFICATION_SESSION_PREFIX))
    {
        item["openView"] = Value::String("updates".to_string());
    } else if item["sessionId"]
        .as_str()
        .is_some_and(|id| id.starts_with(SILENT_COMPUTER_NOTIFICATION_SESSION_PREFIX))
    {
        item["openView"] = Value::String("computers".to_string());
    } else if let Some(account_id) = item["sessionId"]
        .as_str()
        .and_then(|id| id.strip_prefix(ACCOUNT_NOTIFICATION_SESSION_PREFIX))
    {
        item["accountId"] = Value::String(account_id.to_string());
    }
    if let Some(entry) = item["sessionId"]
        .as_str()
        .and_then(|id| id.strip_prefix(SECURITY_NOTIFICATION_SESSION_PREFIX))
        .and_then(|seq| seq.parse::<u64>().ok())
    {
        item["securityEntry"] = Value::from(entry);
    }
    if item["sessionId"]
        .as_str()
        .is_some_and(|id| id.starts_with(COMPUTER_NOTIFICATION_SESSION_PREFIX))
    {
        item["computerLoad"] = Value::Bool(true);
    }
    Ok(item)
}

pub(crate) fn read_notification_feed_item(
    db: &Connection,
    id: &str,
) -> DomainResult<Option<Value>> {
    db.query_row(
        &format!("SELECT {ITEM_COLUMNS} FROM notification_feed WHERE id = ?1"),
        params![id],
        item_from_row,
    )
    .optional()
    .map_err(sql_error)
}

/// The full feed state every endpoint returns: newest first, unread count, and the jump target.
///
/// CDXC:Notifications 2026-10-18 WHY:
/// `nextUnreadDeferredAt` rides with the jump target when that row was pushed back: a desktop that shows remote computers in its bell merges every daemon's jump target into one order, and ranks deferred targets last the way this query does within one machine.
///
/// CDXC:Notifications 2026-11-02 DECISION:
/// User: "when we have permissions request. it has to stay shown in notifications until it's answered ... we're marking it as read even if not dealt with, this is wrong" and "show red on the notifications to indicate this pls". An open approval is unread in the feed even if focus, a screen read or Mark all read wrote readAt. Dismiss and Clear all preserve its row. When the agent answers it, the stored read state applies again. In a muted project it is left out like the rest (CDXC:Mute in inbox_list/mutes.rs).
pub(crate) fn read_notification_feed_state(db: &Connection) -> DomainResult<Value> {
    drop_orphaned_notification_feed_rows(db)?;
    prune_notification_feed(db)?;
    let mut statement = db
        .prepare(&format!(
            "SELECT {ITEM_COLUMNS} FROM notification_feed ORDER BY createdAt DESC, id DESC LIMIT ?1"
        ))
        .map_err(sql_error)?;
    let mut items = statement
        .query_map(params![NOTIFICATION_FEED_READ_LIMIT as i64], item_from_row)
        .map_err(sql_error)?
        .collect::<rusqlite::Result<Vec<Value>>>()
        .map_err(sql_error)?;
    overlay_live_session_agent_icons(db, &mut items)?;
    super::security_actions::overlay_removable_devices(db, &mut items);
    super::screen_target::overlay_feed_items(&mut items);
    let mut newest_by_session = std::collections::HashMap::new();
    for item in &items {
        if let (Some(session), Some(id)) = (item["sessionId"].as_str(), item["id"].as_str()) {
            newest_by_session
                .entry(session.to_string())
                .or_insert_with(|| id.to_string());
        }
    }
    let mut statement = db
        .prepare(
            "SELECT id, projectId, sessionId, readAt, deferredAt, seenAt, kind, \
             COALESCE(attentionEventId, '') FROM notification_feed \
             ORDER BY (deferredAt IS NOT NULL) ASC, \
             CASE WHEN deferredAt IS NULL THEN createdAt END DESC, deferredAt ASC, id DESC",
        )
        .map_err(sql_error)?;
    let rows = statement
        .query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, Option<String>>(3)?,
                row.get::<_, Option<String>>(4)?,
                row.get::<_, Option<String>>(5)?,
                row.get::<_, String>(6)?,
                row.get::<_, String>(7)?,
            ))
        })
        .map_err(sql_error)?
        .collect::<rusqlite::Result<Vec<_>>>()
        .map_err(sql_error)?;
    let mut approvals = std::collections::HashMap::new();
    let mut snoozed = std::collections::HashMap::new();
    let mut seen_by_id = std::collections::HashMap::new();
    let mut unread_count = 0usize;
    let mut unseen_count = 0usize;
    let mut next_unread: Option<(String, Option<String>)> = None;
    let mut next_unread_rank = u8::MAX;
    let mut quiet_rows = std::collections::HashSet::new();
    let mut plain_notices = std::collections::HashSet::new();
    // CDXC:Mute 2026-12-28 WHY:
    // A muted project's rows count nowhere, but they are still sent, read and with `muted`, and the apps leave them out of the bell. A row that went away and came back would be new to a phone, which would then notify of an old request on every unmute; and apps that predate mute show it as read.
    let muted_projects: std::collections::HashSet<String> = DomainRepository::new(db, "")
        .with_project_metadata(|projects| {
            (crate::inbox_list::muted_ids(projects).into_iter())
                .map(str::to_string)
                .collect()
        })?;
    let mut muted_rows = std::collections::HashMap::new();
    for (id, project, session, read_at, deferred_at, seen_at, kind, event) in rows {
        let never_muted = event.starts_with(NEVER_MUTED_MARK);
        let approval = match approvals.get(&session) {
            Some(approval) => *approval,
            None => {
                let approval = approval_waits(db, &project, &session)?;
                approvals.insert(session.clone(), approval);
                approval
            }
        };
        let muted = muted_projects.contains(&project);
        // A muted chat's approval must not come through on the notice that sits on top of it.
        let approval_row = approval
            && !(never_muted && muted)
            && newest_by_session
                .get(&session)
                .is_some_and(|newest| newest == &id);
        if never_muted && muted {
            plain_notices.insert(id.clone());
        } else if muted {
            muted_rows.insert(id, approval_row);
            continue;
        }
        if approval_row || (read_at.is_none() && kind == NOTIFICATION_FEED_KIND_NEEDS_INPUT) {
            let quiet = match snoozed.get(&session) {
                Some(quiet) => *quiet,
                None => {
                    let quiet = asks_are_snoozed(db, &project, &session)?;
                    snoozed.insert(session.clone(), quiet);
                    quiet
                }
            };
            if quiet {
                quiet_rows.insert(id);
                continue;
            }
        }
        let is_seen = seen_at.is_some() || (read_at.is_some() && !approval_row);
        seen_by_id.insert(id.clone(), is_seen);
        if read_at.is_none() || approval_row {
            unread_count += 1;
            if !is_seen {
                unseen_count += 1;
            }
            let rank = if deferred_at.is_some() {
                2
            } else if approval_row || super::blocks::row_blocks(&kind, &session, &event) {
                0
            } else {
                1
            };
            if rank < next_unread_rank {
                next_unread_rank = rank;
                next_unread = Some((id, deferred_at));
            }
        }
    }
    for item in &mut items {
        if let Some(approval) = item["id"].as_str().and_then(|id| muted_rows.get(id)) {
            item["read"] = Value::Bool(true);
            item["seen"] = Value::Bool(true);
            item["muted"] = Value::Bool(true);
            if *approval {
                item["awaitingApproval"] = Value::Bool(true);
            }
            continue;
        }
        // Stored as it was, so it is unread again when the snooze ends.
        if item["id"]
            .as_str()
            .is_some_and(|id| quiet_rows.contains(id))
        {
            item["read"] = Value::Bool(true);
            item["seen"] = Value::Bool(true);
            continue;
        }
        let plain = (item["id"].as_str()).is_some_and(|id| plain_notices.contains(id));
        let active = !plain
            && item["sessionId"].as_str().is_some_and(|session| {
                approvals.get(session) == Some(&true)
                    && newest_by_session
                        .get(session)
                        .and_then(|id| item["id"].as_str().map(|row| id == row))
                        == Some(true)
            });
        if active {
            let is_seen = item["id"]
                .as_str()
                .and_then(|id| seen_by_id.get(id).copied())
                .unwrap_or(false);
            item["read"] = Value::Bool(false);
            item["seen"] = Value::Bool(is_seen);
            item["awaitingApproval"] = Value::Bool(true);
            item["blocks"] = Value::Bool(true);
            item["kind"] = Value::String(NOTIFICATION_FEED_KIND_NEEDS_INPUT.to_string());
            if let Some(title) = safety_card_title(db, &item)? {
                item["body"] = Value::String(title);
            } else if item["body"]
                .as_str()
                .is_none_or(|body| !body.contains("approval"))
            {
                item["body"] = Value::String("Waiting for your approval".to_string());
            }
            // CDXC:Notifications 2026-11-14 (Q3243 in server/src/worker_alerts.rs): a coordinator's
            // thread's approval opens its coordinator, where the card is relayed. Clients that
            // predate these fields open the thread.
            if let (Some(project), Some(session)) =
                (item["projectId"].as_str(), item["sessionId"].as_str())
            {
                if let Some((open_project, open_session)) =
                    crate::worker_alerts::worker_coordinator(db, project, session)
                {
                    item["openProjectId"] = Value::String(open_project);
                    item["openSessionId"] = Value::String(open_session);
                }
            }
        }
    }
    /*
    The jump order: what blocks first (blocks.rs), then the other unread rows, each newest first; deferred rows come last, oldest deferral first, so cycling with defer walks every pending row before returning to the first one.
    */
    let mut state = json!({
        "items": items,
        "unreadCount": unread_count,
        "unseenCount": unseen_count,
    });
    if let Some((next_unread_id, deferred_at)) = next_unread {
        state["nextUnreadId"] = Value::String(next_unread_id);
        if let Some(deferred_at) = deferred_at {
            state["nextUnreadDeferredAt"] = Value::String(deferred_at);
        }
    }
    Ok(state)
}

/// The icon slug a client should draw for a session: the sidebar agent's icon from launch settings, which is what a `custom-…` agent configuration declares as its CLI family, then the transcript family, then the runtime agent name.
pub(crate) fn notification_agent_icon(session: &Value) -> Option<String> {
    session
        .get("launchSettings")
        .and_then(Value::as_object)
        .and_then(|settings| settings.get("icon"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|icon| !icon.is_empty() && *icon != "browser")
        .map(str::to_string)
        .or_else(|| crate::session_chat_follower::session_chat_agent_for_session(session))
        .or_else(|| crate::presentation::read_runtime_text(session, "agentName"))
}

/// Rows written before the icon resolution existed carry the raw `custom-…` agent id, and a session's agent icon can change after the row was written, so the live session's icon wins over the stored value whenever the session still exists.
fn overlay_live_session_agent_icons(db: &Connection, items: &mut [Value]) -> DomainResult<()> {
    let mut icon_by_session: std::collections::HashMap<String, Option<String>> =
        std::collections::HashMap::new();
    for item in items.iter_mut() {
        let Some(session_id) = item.get("sessionId").and_then(Value::as_str) else {
            continue;
        };
        let icon = match icon_by_session.get(session_id) {
            Some(icon) => icon.clone(),
            None => {
                let icon = db
                    .query_row(
                        "SELECT launchSettingsJson, runtimeSettingsJson FROM sessions WHERE sessionId = ?1",
                        params![session_id],
                        |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)),
                    )
                    .optional()
                    .map_err(sql_error)?
                    .and_then(|(launch_settings, runtime_settings)| {
                        let session = json!({
                            "launchSettings": serde_json::from_str::<Value>(&launch_settings).unwrap_or(Value::Null),
                            "runtimeSettings": serde_json::from_str::<Value>(&runtime_settings).unwrap_or(Value::Null),
                        });
                        notification_agent_icon(&session)
                    });
                icon_by_session.insert(session_id.to_string(), icon.clone());
                icon
            }
        };
        if let Some(icon) = icon {
            item["agentName"] = Value::String(icon);
        }
    }
    Ok(())
}
