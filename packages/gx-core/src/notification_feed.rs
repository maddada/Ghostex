//! The notification feed as the host keeps it: the daemon's answer normalized into the one message
//! the bell and its panel read, and the command vocabulary the panel and the jump keys send.
//!
//! CDXC:Notifications 2026-09-25 WHY:
//! gxserver owns the rows, their read state and the jump order; a client only reads, normalizes and
//! asks for updates. This is the normalizer the old QuickJS runtime ran on every read
//! (`normalizeNotificationFeedState` in packages/shared/notification-feed/notification-feed-contract.ts),
//! moved here so the desktop, the web build and mobile keep the same lenient reading: a row with a
//! missing id, project, session, time or an unknown kind is dropped rather than failing the feed.
//!
//! SEE-ALSO: apps/desktop/src/app/gx_store/notifications/ (the desktop performs the reads),
//! apps/desktop/src/notification_feed/mod.rs (the bell, which parses this message strictly),
//! server/src/notification_feed/.

use serde_json::{Map, Value};

pub const NOTIFICATION_FEED_READ_ENDPOINT: &str = "/api/readNotificationFeed";
pub const NOTIFICATION_FEED_UPDATE_ENDPOINT: &str = "/api/updateNotificationFeed";

/// `type` of the state message the bell reads.
pub const NOTIFICATION_FEED_STATE_MESSAGE_TYPE: &str = "notificationFeedState";

/// `resetExpiring` and `resetRedeemed` are account rows (banked usage resets): they carry
/// `accountId`, and their `sessionId` names no session. `failed` is a session row for a run
/// that ended on an error (server/src/notification_feed/failure.rs). `security` is a security log
/// entry (server/src/audit/notify.rs): it carries `securityEntry`, and its `sessionId` names no
/// session either. `computerLoad` is this computer running low on disk or memory
/// (server/src/computer_load/notice.rs): its `sessionId` is `computer:load` and it carries
/// `computerLoad: true`.
const KINDS: [&str; 11] = [
    "finished",
    "needsInput",
    "bell",
    "custom",
    "sendFailed",
    "failed",
    "resetExpiring",
    "resetRedeemed",
    "security",
    // A Storage cleanup's "Freed 12 GB" row (server/src/notification_feed/store.rs); phones skip it.
    "storage",
    "computerLoad",
];

/// What the panel and the jump keys ask for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NotificationFeedCommand {
    Open,
    Dismiss,
    MarkRead,
    MarkUnread,
    MarkAllRead,
    /// The bell panel opened (or a new row arrived while open): mark unseen rows seen to clear
    /// the badge without clearing each row's unread highlight.
    MarkAllSeen,
    /// Legacy action kept for backwards compatibility.
    MarkFinishedSeen,
    ClearAll,
    JumpToLatestUnread,
    DeferAndJumpNext,
}

impl NotificationFeedCommand {
    pub fn from_action(action: &str) -> Option<Self> {
        Some(match action {
            "open" => Self::Open,
            "dismiss" => Self::Dismiss,
            "markRead" => Self::MarkRead,
            "markUnread" => Self::MarkUnread,
            "markAllRead" => Self::MarkAllRead,
            "markAllSeen" => Self::MarkAllSeen,
            "markFinishedSeen" => Self::MarkFinishedSeen,
            "clearAll" => Self::ClearAll,
            "jumpToLatestUnread" => Self::JumpToLatestUnread,
            "deferAndJumpNext" => Self::DeferAndJumpNext,
            _ => return None,
        })
    }

    /// The update endpoint's action for the commands that are one update and nothing else.
    pub fn update_action(self) -> Option<&'static str> {
        Some(match self {
            Self::Dismiss => "dismiss",
            Self::MarkRead => "markRead",
            Self::MarkUnread => "markUnread",
            Self::MarkAllRead => "markAllRead",
            Self::MarkAllSeen => "markAllSeen",
            Self::MarkFinishedSeen => "markFinishedSeen",
            Self::ClearAll => "clearAll",
            _ => return None,
        })
    }

    /// Whether the update names one row. `markAllRead`, `markAllSeen`, `markFinishedSeen` and `clearAll` take nothing, and a
    /// row command without a row id does nothing at all.
    pub fn takes_notification_id(self) -> bool {
        matches!(
            self,
            Self::Open | Self::Dismiss | Self::MarkRead | Self::MarkUnread
        )
    }
}

/// Whether a row stops the user's work. gxserver decides that (`blocks`,
/// server/src/notification_feed/blocks.rs). A computer from before it doesn't say, so there only
/// the kinds that never stop anything are left out.
pub fn blocks_work(item: &Value) -> bool {
    item["blocks"].as_bool().unwrap_or_else(|| {
        !matches!(
            item["kind"].as_str(),
            Some("finished" | "bell" | "resetRedeemed" | "storage")
        ) || item["awaitingApproval"] == Value::Bool(true)
    })
}

/// Whether a row counts in the bell's number and is listed under UNREAD: unread, and it blocks.
pub fn counts_in_bell(item: &Value) -> bool {
    item["read"] != Value::Bool(true) && blocks_work(item)
}

fn text<'a>(raw: &'a Map<String, Value>, key: &str) -> Option<&'a str> {
    raw.get(key).and_then(Value::as_str)
}

/// One row, or `None` when it lacks what a row needs. Key order is the TypeScript's.
fn normalize_item(value: &Value) -> Option<Value> {
    let raw = value.as_object()?;
    let non_empty = |key: &str| text(raw, key).filter(|value| !value.is_empty());
    let id = non_empty("id")?;
    let project_id = non_empty("projectId")?;
    let session_id = non_empty("sessionId")?;
    let created_at = non_empty("createdAt")?;
    let kind = non_empty("kind").filter(|kind| KINDS.contains(kind))?;
    let mut item = Map::new();
    if let Some(account_id) = non_empty("accountId") {
        item.insert("accountId".into(), Value::from(account_id));
    }
    if let Some(agent_name) = non_empty("agentName") {
        item.insert("agentName".into(), Value::from(agent_name));
    }
    // A row a click answers with a view, not a session: `storage` opens Storage.
    if let Some(open_view) = non_empty("openView") {
        item.insert("openView".into(), Value::from(open_view));
    }
    item.insert("body".into(), Value::from(text(raw, "body").unwrap_or("")));
    item.insert("createdAt".into(), Value::from(created_at));
    item.insert("id".into(), Value::from(id));
    item.insert("kind".into(), Value::from(kind));
    if raw.get("awaitingApproval") == Some(&Value::Bool(true)) {
        item.insert("awaitingApproval".into(), Value::Bool(true));
    }
    if let Some(blocks) = raw.get("blocks").and_then(Value::as_bool) {
        item.insert("blocks".into(), Value::Bool(blocks));
    }
    if raw.get("limit") == Some(&Value::Bool(true)) {
        item.insert("limit".into(), Value::Bool(true));
    }
    if raw.get("muted") == Some(&Value::Bool(true)) {
        item.insert("muted".into(), Value::Bool(true));
    }
    if raw.get("coordinatorAsk") == Some(&Value::Bool(true)) {
        item.insert("coordinatorAsk".into(), Value::Bool(true));
    }
    item.insert("projectId".into(), Value::from(project_id));
    if let Some(entry) = raw.get("securityEntry").and_then(Value::as_u64) {
        item.insert("securityEntry".into(), Value::from(entry));
    }
    if raw.get("computerLoad") == Some(&Value::Bool(true)) {
        item.insert("computerLoad".into(), Value::Bool(true));
    }
    let read = raw.get("read") == Some(&Value::Bool(true));
    let seen = raw.get("seen").and_then(Value::as_bool).unwrap_or(read);
    item.insert("read".into(), Value::Bool(read));
    item.insert("seen".into(), Value::Bool(seen));
    item.insert("sessionId".into(), Value::from(session_id));
    item.insert(
        "subtitle".into(),
        Value::from(text(raw, "subtitle").unwrap_or("")),
    );
    item.insert(
        "title".into(),
        Value::from(text(raw, "title").unwrap_or("")),
    );
    Some(Value::Object(item))
}

/// The daemon's feed answer as the state message the bell reads:
/// `{ items, nextUnreadId?, nextUnreadDeferredAt?, type, unreadCount, unseenCount }`. Anything that is not an object is the empty
/// feed, as in the TypeScript, which posted it.
///
/// CDXC:Notifications 2026-11-08 DECISION:
/// User: "i'm seeing blue dot on the notification bell ... but when i open it none of the
/// notifications show blue border ... i want what's shown on the bell vs what's inside it to
/// match please!" The daemon's `unreadCount` counted its new `security` rows, which this
/// normalizer did not know and dropped, so the bell lit for rows the panel never listed. The
/// count is now the unread rows this message keeps, never the daemon's number: a row a client
/// cannot show (an unknown or newer kind, a malformed row) cannot light the bell, and reading or
/// clearing the rows the panel shows always clears it. The jump target is likewise dropped
/// unless it is one of those unread rows.
/// Since 2026-12-28 `unseenCount`, the bell's number, counts only the rows that block
/// ([`counts_in_bell`]); the panel lists the others under READ, so the two still match.
pub fn notification_feed_state_message(result: &Value) -> Value {
    let raw = result.as_object();
    let items: Vec<Value> = raw
        .and_then(|raw| raw.get("items"))
        .and_then(Value::as_array)
        .map(|items| items.iter().filter_map(normalize_item).collect())
        .unwrap_or_default();
    let unread = |item: &&Value| item["read"] != Value::Bool(true);
    let unseen = |item: &&Value| counts_in_bell(item) && item["seen"] != Value::Bool(true);
    let unread_count = items.iter().filter(unread).count() as u64;
    let unseen_count = items.iter().filter(unseen).count() as u64;
    let next_unread_id = raw
        .and_then(|raw| text(raw, "nextUnreadId"))
        .filter(|id| !id.is_empty())
        .filter(|id| {
            items
                .iter()
                .filter(unread)
                .any(|item| item["id"].as_str() == Some(id))
        });
    let mut message = Map::new();
    message.insert("items".into(), Value::Array(items));
    if let Some(next_unread_id) = next_unread_id {
        message.insert("nextUnreadId".into(), Value::from(next_unread_id));
        // Set when that row was pushed back; the merge across computers ranks it last
        // (notification_feeds.rs). Older daemons never send it.
        if let Some(deferred_at) = raw
            .and_then(|raw| text(raw, "nextUnreadDeferredAt"))
            .filter(|at| !at.is_empty())
        {
            message.insert("nextUnreadDeferredAt".into(), Value::from(deferred_at));
        }
    }
    message.insert(
        "type".into(),
        Value::from(NOTIFICATION_FEED_STATE_MESSAGE_TYPE),
    );
    message.insert("unreadCount".into(), Value::from(unread_count));
    message.insert("unseenCount".into(), Value::from(unseen_count));
    if let Some(notices) = crate::page_answer_notices::of_feed(result) {
        message.insert("pageAnswers".into(), notices);
    }
    Value::Object(message)
}

/// The row a jump opens, from a state message: the daemon's `nextUnreadId`, unless that row is
/// the session the user is deferring away from.
pub fn notification_feed_jump_target<'a>(
    message: &'a Value,
    deferred_session_id: Option<&str>,
) -> Option<&'a Value> {
    let next = message.get("nextUnreadId")?.as_str()?;
    let item = message
        .get("items")?
        .as_array()?
        .iter()
        .find(|item| item["id"].as_str() == Some(next))?;
    if deferred_session_id.is_some() && item["sessionId"].as_str() == deferred_session_id {
        return None;
    }
    Some(item)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn row(id: &str, kind: &str, read: bool) -> Value {
        json!({
            "id": id, "projectId": "P1", "sessionId": format!("S-{id}"), "kind": kind,
            "title": "Thread", "subtitle": "Project", "body": "The agent run ended with an error.",
            "agentName": "claude", "createdAt": "2026-10-31T12:00:00.000Z", "read": read,
        })
    }

    #[test]
    fn a_failed_row_survives_normalization_and_is_the_jump_target() {
        let message = notification_feed_state_message(&json!({
            "items": [row("f1", "failed", false), row("d1", "finished", true)],
            "unreadCount": 1,
            "nextUnreadId": "f1",
        }));
        let items = message["items"].as_array().expect("items");
        assert_eq!(items.len(), 2);
        assert_eq!(items[0]["kind"], "failed");
        assert_eq!(items[0]["body"], "The agent run ended with an error.");
        assert_eq!(message["unreadCount"], 1);
        // The list, the count and the jump agree on the failed row.
        assert_eq!(
            notification_feed_jump_target(&message, None).map(|item| &item["id"]),
            Some(&json!("f1"))
        );
    }

    #[test]
    fn account_rows_keep_their_account_and_unknown_kinds_are_still_dropped() {
        let mut account = row("a1", "resetExpiring", false);
        account["accountId"] = json!("acct-1");
        let message = notification_feed_state_message(&json!({
            "items": [account, row("x1", "somethingNewer", false), row("r1", "resetRedeemed", true)],
        }));
        let items = message["items"].as_array().expect("items");
        assert_eq!(
            items
                .iter()
                .map(|item| item["kind"].as_str().unwrap())
                .collect::<Vec<_>>(),
            ["resetExpiring", "resetRedeemed"]
        );
        assert_eq!(items[0]["accountId"], "acct-1");
        // Without the daemon's count, the count is the kept unread rows.
        assert_eq!(message["unreadCount"], 1);
    }
}
