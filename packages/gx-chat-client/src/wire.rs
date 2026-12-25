//! What travels on the chat socket, whichever target opens it.

use std::collections::BTreeMap;

use ghostex_gx_protocol::{
    ChatStreamResume, ClientMessage, GXSERVER_EVENTS_PATH, GXSERVER_EVENTS_STREAM_SESSION_CHAT,
    GXSERVER_PROTOCOL_VERSION,
};
use serde_json::Value;

/// Delay before reconnect attempt `n`; the last entry repeats.
///
/// CDXC:SessionChat 2026-10-08 WHY: `socket.ts`'s ladder climbed to 10 s, so a chat opened while
/// Ghostex's service was down kept streaming nothing for up to 10 s after its transcript loaded.
/// It now stops at the user's 2 s retry interval (`UNREACHABLE_RETRY_DELAY_MS` in
/// packages/gx-chat-core/src/session/constants.rs), one connect attempt at a time, for as long as
/// a chat follows the machine.
pub const RECONNECT_DELAYS_MS: [u64; 3] = [150, 500, 2_000];

/// The four chat frame types a chat-only stream carries.
const FRAME_TYPES: [&str; 4] = [
    "sessionChatSnapshot",
    "sessionChatReplaced",
    "sessionChatAppended",
    "sessionChatState",
];

/// The frame gxserver pushes when the published model lineup changes, and once as a socket opens.
const MODEL_CATALOG_CHANGED: &str = "agentModelCatalogChanged";

/// gxserver's push when a chat's view pick changed (server/src/session_chat_view.rs): no stream
/// position, delivered like a frame to the chat that follows the conversation.
const CHAT_VIEW_CHANGED: &str = "sessionChatViewChanged";

/// Where one machine's gxserver is: `http://<host>:<port>` and its bearer token.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Endpoint {
    pub base_url: String,
    pub auth_token: String,
}

impl Endpoint {
    pub fn new(base_url: impl Into<String>, auth_token: impl Into<String>) -> Self {
        Self {
            base_url: base_url.into(),
            auth_token: auth_token.into(),
        }
    }

    /// Both halves present. A socket is never opened without them.
    pub fn usable(&self) -> bool {
        !self.base_url.is_empty() && !self.auth_token.is_empty()
    }
}

/// Written by hand so the token can never reach a log through `{:?}`.
impl std::fmt::Debug for Endpoint {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Endpoint")
            .field("base_url", &self.base_url)
            .field("auth_token", &"[redacted]")
            .finish()
    }
}

/// What the socket hands its host.
#[derive(Clone, Debug)]
pub enum Inbound {
    /// A chat frame for a conversation this machine's socket follows, already parsed.
    Frame {
        machine_id: String,
        project_id: String,
        session_id: String,
        frame: Value,
    },
    /// gxserver's published model catalog, as it sent it.
    ModelCatalog { machine_id: String, catalog: Value },
}

/// A followed conversation: `(projectId, sessionId)`, the pair gxserver routes by.
pub(crate) type StreamKey = (String, String);

/// Per-conversation follow state kept by the socket: requested window size and the newest stream
/// position handed to the host, so a reconnect can resume from it (`chatResume`).
#[derive(Clone, Debug)]
pub(crate) struct FollowerState {
    pub(crate) limit: u32,
    pub(crate) position: Option<ChatStreamResume>,
}

impl FollowerState {
    pub(crate) fn new(limit: u32) -> Self {
        Self {
            limit,
            position: None,
        }
    }
}

/// Every conversation one machine's socket follows, with the window each asked for and its last
/// delivered stream position.
pub(crate) type Followers = BTreeMap<StreamKey, FollowerState>;

/// Stream position carried by an [`Inbound::Frame`], extracted before handing the frame to the
/// host sink so we only advance the follower's resume cursor once the frame is admitted.
pub(crate) struct PositionUpdate {
    pub(crate) key: StreamKey,
    pub(crate) position: ChatStreamResume,
    pub(crate) authoritative: bool,
}

pub(crate) fn position_update(inbound: &Inbound) -> Option<PositionUpdate> {
    let Inbound::Frame {
        project_id,
        session_id,
        frame,
        ..
    } = inbound
    else {
        return None;
    };
    let object = frame.as_object()?;
    let kind = object.get("type")?.as_str()?;
    if !FRAME_TYPES.contains(&kind) {
        return None;
    }
    let server_id = object.get("serverId")?.as_str()?.to_string();
    let epoch = object.get("epoch")?.as_i64()?;
    let seq = object.get("seq")?.as_i64()?;
    let authoritative = matches!(kind, "sessionChatSnapshot" | "sessionChatReplaced");
    Some(PositionUpdate {
        key: (project_id.clone(), session_id.clone()),
        position: ChatStreamResume {
            server_id,
            epoch,
            seq,
        },
        authoritative,
    })
}

pub(crate) fn apply_position_update(followers: &mut Followers, update: PositionUpdate) {
    let Some(follower) = followers.get_mut(&update.key) else {
        return;
    };
    let advance = match &follower.position {
        None => true,
        Some(held) => {
            update.authoritative
                || held.server_id != update.position.server_id
                || update.position.epoch > held.epoch
                || (update.position.epoch == held.epoch && update.position.seq > held.seq)
        }
    };
    if advance {
        follower.position = Some(update.position);
    }
}

/// `subscribeSessionChat`. When `resume` is provided on a reconnect, a gxserver with `chatResume`
/// answers `sessionChatResumed` plus only missed frames (falling back to a full snapshot if the
/// generation changed or the buffer cannot bridge the gap); older servers ignore `resume` and send
/// a fresh `sessionChatSnapshot`. When `coordinator_threads_patch` is true (desktop local/remote
/// and web links), requests compact `coordinatorThreadsPatch` diffs instead of resending the full
/// list on every state update.
pub(crate) fn subscribe_message(
    key: &StreamKey,
    limit: u32,
    resume: Option<ChatStreamResume>,
    coordinator_threads_patch: bool,
) -> String {
    serde_json::to_string(&ClientMessage::SubscribeSessionChat {
        project_id: key.0.clone(),
        session_id: key.1.clone(),
        limit: Some(limit),
        resume,
        coordinator_threads_patch: coordinator_threads_patch.then_some(true),
    })
    .unwrap_or_default()
}

pub(crate) fn unsubscribe_message(key: &StreamKey) -> String {
    serde_json::to_string(&ClientMessage::UnsubscribeSessionChat {
        project_id: key.0.clone(),
        session_id: key.1.clone(),
    })
    .unwrap_or_default()
}

/// The ladder step for the `attempts`-th reconnect in a row.
pub(crate) fn reconnect_delay_ms(attempts: usize) -> u64 {
    RECONNECT_DELAYS_MS[attempts.min(RECONNECT_DELAYS_MS.len() - 1)]
}

/// `ws://<host>:<port>/api/events?protocolVersion=1&stream=sessionChat`, from `http://<host>:<port>`
/// (`https` becomes `wss`). The token is added by the caller only where a header cannot carry it.
///
/// When `deflate` is true (remote native links), appends `encoding=deflate` so daemons with
/// `linkCompression` send deflated binary frames; older daemons ignore the parameter and send
/// plain text frames. When `catalog_revision` is set, appends `catalogRevision=<rev>` so daemons
/// with `modelCatalogRevision` skip resending an unchanged catalog. When `cut_tool_outputs` is
/// true, appends `toolOutputs=cut` so long tool outputs are trimmed to head+facts+tail and fetched
/// lazily via `readSessionChatToolOutput` when opened; older daemons ignore the parameter.
pub(crate) fn events_url_with_options(
    base_url: &str,
    deflate: bool,
    catalog_revision: Option<&str>,
    cut_tool_outputs: bool,
) -> Option<String> {
    let base = base_url.trim().trim_end_matches('/');
    let rest = base
        .strip_prefix("http://")
        .map(|rest| ("ws://", rest))
        .or_else(|| base.strip_prefix("https://").map(|rest| ("wss://", rest)))?;
    let mut url = format!(
        "{}{}{GXSERVER_EVENTS_PATH}?protocolVersion={GXSERVER_PROTOCOL_VERSION}&stream={GXSERVER_EVENTS_STREAM_SESSION_CHAT}",
        rest.0, rest.1
    );
    if deflate {
        url.push_str("&encoding=deflate");
    }
    if let Some(revision) = catalog_revision.filter(|rev| {
        !rev.is_empty()
            && rev
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_')
    }) {
        url.push_str("&catalogRevision=");
        url.push_str(revision);
    }
    if cut_tool_outputs {
        url.push_str("&toolOutputs=cut");
    }
    Some(url)
}

/// One routed socket message plus the optional `catalogRevision` carried on
/// `agentModelCatalogChanged` frames.
pub(crate) struct RoutedFrame {
    pub(crate) inbound: Inbound,
    pub(crate) catalog_revision: Option<String>,
}

/// Routes one socket message, or `None` when it is not for anyone this socket follows.
///
/// A frame passes the eight checks `socket.ts` ran before it reached a follower: one of the four
/// chat types, string `projectId` / `sessionId` / `serverId`, numeric `epoch` / `seq`, and this
/// build's protocol version. Anything else (the `eventStreamReady` header, a frame for a
/// conversation unfollowed a moment ago) is dropped here.
pub(crate) fn route_with_revision(
    machine_id: &str,
    text: &str,
    followers: &Followers,
) -> Option<RoutedFrame> {
    let frame: Value = serde_json::from_str(text).ok()?;
    let object = frame.as_object()?;
    let kind = object.get("type")?.as_str()?;
    if kind == MODEL_CATALOG_CHANGED {
        let catalog = object.get("catalog")?.clone();
        let catalog_revision = object
            .get("catalogRevision")
            .and_then(Value::as_str)
            .filter(|rev| !rev.is_empty())
            .map(str::to_string);
        return Some(RoutedFrame {
            inbound: Inbound::ModelCatalog {
                machine_id: machine_id.to_string(),
                catalog,
            },
            catalog_revision,
        });
    }
    if kind == CHAT_VIEW_CHANGED {
        let project_id = object.get("projectId")?.as_str()?.to_string();
        let session_id = object.get("sessionId")?.as_str()?.to_string();
        if !followers.contains_key(&(project_id.clone(), session_id.clone())) {
            return None;
        }
        return Some(RoutedFrame {
            inbound: Inbound::Frame {
                machine_id: machine_id.to_string(),
                project_id,
                session_id,
                frame,
            },
            catalog_revision: None,
        });
    }
    if !FRAME_TYPES.contains(&kind)
        || !object.get("epoch").is_some_and(Value::is_number)
        || !object.get("seq").is_some_and(Value::is_number)
        || !object.get("serverId").is_some_and(Value::is_string)
        || object.get("protocolVersion").and_then(Value::as_u64) != Some(GXSERVER_PROTOCOL_VERSION)
    {
        return None;
    }
    let project_id = object.get("projectId")?.as_str()?.to_string();
    let session_id = object.get("sessionId")?.as_str()?.to_string();
    if !followers.contains_key(&(project_id.clone(), session_id.clone())) {
        return None;
    }
    Some(RoutedFrame {
        inbound: Inbound::Frame {
            machine_id: machine_id.to_string(),
            project_id,
            session_id,
            frame,
        },
        catalog_revision: None,
    })
}
