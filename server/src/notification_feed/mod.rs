/*
CDXC:Notifications 2026-09-11 DECISION:
User: "copy a notifications system into Ghostex, put the bell to the right of the Next button" and, on the recommended design, "ok let's do it": gxserver owns a persisted notification feed (one live row per session, superseded when the session rings again, read state shared by every client), the desktop titlebar shows a bell with an unread count, and the panel body is the agent's last message so the row says what happened.
This supersedes the earlier rule that attention notification content is never persisted: the macOS banner path still keeps nothing, but the feed table here is the durable list the bell, the web app, and mobile read.
SEE-ALSO: packages/shared/notification-feed/notification-feed-contract.ts (wire contract), server/src/server/agent_http.rs (the transition observer call), apps/desktop/src/notification_feed (the titlebar bell and panel).
*/

pub(crate) mod api;
pub(crate) mod blocks;
pub(crate) mod body;
pub(crate) mod failure;
pub(crate) mod producer;
pub(crate) mod screen_target;
pub(crate) mod security_actions;
pub(crate) mod standing_still;
pub(crate) mod store;
pub(crate) mod stuck_worker;
pub(crate) mod thread_read;
pub(crate) mod worker_ask;

pub(crate) use api::*;
pub(crate) use failure::*;
pub(crate) use producer::*;
pub(crate) use stuck_worker::*;
pub(crate) use worker_ask::*;
