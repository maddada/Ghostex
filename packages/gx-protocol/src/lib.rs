//! Typed client-side description of the gxserver wire protocol.
//!
//! Rules every type in this crate follows:
//!
//! - Unknown fields never fail a parse (`deny_unknown_fields` is never used), because older and
//!   newer remote daemons are merged into one client.
//! - Every optional wire key is an `Option<T>` (or [`Tri<T>`] where absent and `null` mean
//!   different things) with `#[serde(default)]`.
//! - String enums are open: known variants plus `Other(String)`, so an unknown value round-trips
//!   instead of failing the frame that carries it.
//! - Fields whose shape the protocol survey flagged as loose stay `serde_json::Value`.
//!
//! The crate has no transport code: sockets, HTTP, and reconnect live in the client crate.

#[macro_use]
mod open_enum;

pub mod agent_message_delivery;
/// Built-in entries that run another agent's CLI (Neon Hub); used module-qualified.
pub mod agent_presets;
pub mod agentbox;
pub mod answer_note;
/// Signed approvals for sensitive actions (GitHub #495); used module-qualified.
pub mod approval;
/// The Beads view's snapshot (`/api/beadsView`); used module-qualified.
pub mod beads_view;
pub mod card_words;
pub mod chat;
/// Cards a `ghostex` command prints for the chat to draw; used module-qualified.
pub mod chat_card;
/// Script extensions' chat actions and slots; used module-qualified (`chat_extension::ChatExtensions`).
pub mod chat_extension;
pub mod client_message;
/// Cloud Boxes; used module-qualified (`cloud_box::CloudBox`), not glob re-exported, because its
/// param names (`ListParams`, `BoxParams`) are generic.
pub mod cloud_box;
pub mod collab_component;
pub mod collab_icon;
pub mod component_signing;
pub mod coordinator;
pub mod coordinator_icon;
pub mod de;
pub mod delta;
pub mod download_failure;
pub mod event;
/// Sidebar and side panel extension panels; used module-qualified (`extension_panel::PanelDocument`).
pub mod extension_panel;
/// Freefall remote state and command wire contract; used module-qualified.
pub mod freefall;
/// Git hosting provider identity, remote detection, URL validation and host-specific wording.
pub mod git_provider;
/// Whether a saved limit reset helps with what ran out; used module-qualified.
pub mod limit_resets;
/// A Claude account's one-year token for the user's other computers; used module-qualified.
pub mod long_token;
/// Remote screen's status and its `remoteScreenStateChanged` frame; used module-qualified.
pub mod mac_permissions;
/// Sound in Media Gen: what a model offers and what a sound costs; used module-qualified.
pub mod media_sound;
/// What gxserver says to an answer for an agent's approval that is already over; used module-qualified.
pub mod over_approval;
/// Pairing v2 (GitHub #495): device keys, Pending and the three match words; used module-qualified.
pub mod pairing;
pub mod peek;
pub mod plain_ask;
pub mod plural;
pub mod presentation;
pub mod project_icon;
pub mod remote_screen;
/// What a viewer is told when a screen could not be shown; used module-qualified.
pub mod remote_screen_words;
pub mod rpc;
pub mod session_chat_agents;
pub mod session_ref;
pub mod shared;
pub mod side_state;
/// The Snooze menu's lengths and how a snooze's end is sent and stored; used module-qualified.
pub mod snooze;
/// Which files are sounds, how long they play and the names they are saved under; used module-qualified.
pub mod sound_file;
pub mod space_icon;
pub mod starting;
pub mod storage_component;
/// How much a suggestion counts, P0 to P3; used module-qualified.
pub mod suggestion_ratings;
/// The words in front of an agent's suggestions; used module-qualified.
pub mod suggestion_types;
pub mod tri;
pub mod worktree_name;
pub mod year_sign_in;

pub use answer_note::{answer_in_words, answer_to_note, answer_with_note, note_beside, split_note};
pub use chat::*;
pub use client_message::*;
pub use coordinator::*;
pub use de::{Rows, SkippedRow};
pub use delta::*;
pub use event::*;
pub use peek::peek_event_type;
pub use plural::{plural, plural_word};
pub use presentation::*;
pub use project_icon::*;
pub use rpc::*;
pub use session_chat_agents::*;
pub use session_ref::*;
pub use side_state::*;
pub use space_icon::*;
pub use starting::*;
pub use tri::Tri;

/// The `product` string of every RPC envelope.
pub const GXSERVER_PRODUCT: &str = "gxserver";
/// The only protocol version gxserver accepts; the gate is an exact match, not a negotiation.
pub const GXSERVER_PROTOCOL_VERSION: u64 = 1;
/// Request header that carries the protocol version.
pub const GXSERVER_PROTOCOL_VERSION_HEADER: &str = "x-gxserver-protocol-version";
/// Loopback listener of the local daemon.
pub const GXSERVER_LOCAL_HOST: &str = "127.0.0.1";
pub const GXSERVER_LOCAL_PORT: u16 = 58744;
/// Remote listener (disabled by default, bearer token required).
pub const GXSERVER_REMOTE_PORT: u16 = 58745;
/// WebSocket path of the event stream.
pub const GXSERVER_EVENTS_PATH: &str = "/api/events";
/// `stream` query value that restricts an event socket to subscribed session chat frames.
pub const GXSERVER_EVENTS_STREAM_SESSION_CHAT: &str = "sessionChat";
/// `stream` query value that restricts an event socket to notification feed changes and the
/// daemon's start and stop. A client opens it only when `ghostex server endpoint` lists
/// [`GXSERVER_ENDPOINT_CAPABILITY_NOTIFICATION_STREAM`]; an older daemon would send its whole hub.
pub const GXSERVER_EVENTS_STREAM_NOTIFICATIONS: &str = "notifications";
/// The `ghostex server endpoint` capability that promises [`GXSERVER_EVENTS_STREAM_NOTIFICATIONS`].
pub const GXSERVER_ENDPOINT_CAPABILITY_NOTIFICATION_STREAM: &str = "notificationStream";
/// `stream` query value of the phone's pushed sessions list: the whole mobile summary once, then
/// only what changed (server/src/server/sessions_list_stream.rs). A client opens it only when
/// `ghostex server endpoint` lists [`GXSERVER_ENDPOINT_CAPABILITY_SESSIONS_LIST_STREAM`]; an older
/// daemon would send its whole hub.
pub const GXSERVER_EVENTS_STREAM_SESSIONS_LIST: &str = "sessionsList";
/// The `ghostex server endpoint` capability that promises [`GXSERVER_EVENTS_STREAM_SESSIONS_LIST`].
pub const GXSERVER_ENDPOINT_CAPABILITY_SESSIONS_LIST_STREAM: &str = "sessionsListStream";
/// The `ghostex server endpoint` capability that promises deflated `/api/events` frames on a socket
/// opened with `encoding=deflate` and gzipped JSON answers to a request carrying
/// `x-gxserver-compress: gzip` (server/src/server/link_compression.rs).
pub const GXSERVER_ENDPOINT_CAPABILITY_LINK_COMPRESSION: &str = "linkCompression";
/// The `ghostex server endpoint` capability that promises `catalogRevision` on
/// `agentModelCatalogChanged` and no catalog on a socket opened with the matching
/// `catalogRevision=` (server/src/agent_model_catalog.rs).
pub const GXSERVER_ENDPOINT_CAPABILITY_MODEL_CATALOG_REVISION: &str = "modelCatalogRevision";
/// The `ghostex server endpoint` capability that promises the attach client takes `ZMX_PAUSE` and
/// `ZMX_BATCH` from the phone (.dependencies/zmx/src/loop.zig `ClientDisplay`).
pub const GXSERVER_ENDPOINT_CAPABILITY_TERMINAL_PAUSE: &str = "terminalPause";
/// The `ghostex server endpoint` capability that promises `resume` on `subscribeSessionChat`: a
/// position of the follower's current generation gets `sessionChatResumed` and the frames after it
/// instead of a snapshot (server/src/session_chat_stream.rs).
pub const GXSERVER_ENDPOINT_CAPABILITY_CHAT_RESUME: &str = "chatResume";
/// The `ghostex server endpoint` capability that promises `first=` on `/api/events`: a JSON array of
/// the messages a client would send once the socket is open, taken with the request itself, so a
/// chat's snapshot comes one round trip sooner (server/src/server/ws.rs `first_messages`).
pub const GXSERVER_ENDPOINT_CAPABILITY_FIRST_MESSAGES: &str = "firstMessages";
/// The `ghostex server endpoint` capability that promises `position` on the frames of
/// [`GXSERVER_EVENTS_STREAM_SESSIONS_LIST`], and `sessionsListResumed` with only what changed on a
/// socket opened with `listPosition=<epoch>.<version>` (server/src/server/sessions_list_history.rs).
pub const GXSERVER_ENDPOINT_CAPABILITY_SESSIONS_LIST_RESUME: &str = "sessionsListResume";
/// The `ghostex server endpoint` capability that promises `cloudBoxesList` frames (the answer of
/// `POST /api/cloudBoxes {action: list}`, sent when it changes) on the
/// [`GXSERVER_EVENTS_STREAM_SESSIONS_LIST`] stream.
pub const GXSERVER_ENDPOINT_CAPABILITY_CLOUD_BOXES_PUSH: &str = "cloudBoxesPush";
/// The `ghostex server endpoint` capability that promises long tool outputs cut on a chat socket
/// opened with `toolOutputs=cut` and on a `readSessionChat` with `cutToolOutputs`, and
/// `readSessionChatToolOutput` for the whole text (server/src/session_chat_tool_outputs.rs).
pub const GXSERVER_ENDPOINT_CAPABILITY_TOOL_OUTPUT_CUT: &str = "toolOutputCut";
/// The `ghostex server endpoint` capability that promises `/api/registerPushToken` and push
/// notifications to the phones registered there (finished, needs input, failed, agent starts).
pub const GXSERVER_ENDPOINT_CAPABILITY_PUSH_NOTIFICATIONS: &str = "pushNotifications";
/// The `ghostex server endpoint` capability that promises `remoteScreenStateChanged` frames on
/// [`GXSERVER_EVENTS_STREAM_NOTIFICATIONS`], so mobile Devices and Computer screens reuse the
/// existing narrow notification socket instead of opening the unfiltered event hub.
pub const GXSERVER_ENDPOINT_CAPABILITY_REMOTE_SCREEN_STATE_PUSH: &str = "remoteScreenStatePush";
