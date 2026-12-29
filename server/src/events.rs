use std::{
    collections::{HashMap, VecDeque},
    sync::{
        atomic::{AtomicU64, AtomicUsize, Ordering},
        Arc, OnceLock,
    },
    time::Duration,
};

use serde_json::{json, Map, Value};
use tokio::sync::{broadcast, mpsc, oneshot, watch, Mutex};
use uuid::Uuid;

use crate::constants::GXSERVER_PROTOCOL_VERSION;

pub(crate) const EVENT_STREAM_QUEUE_CAPACITY: usize = 256;

/// CDXC:StateSync 2026-09-13 WHY:
/// Every renderer used to clone each broadcast's JSON tree and serialize it again.
/// Share the immutable value and its lazy wire encoding across bounded client queues.
#[derive(Clone, Debug)]
pub struct EventPayload(Arc<EventPayloadInner>);

#[derive(Debug)]
struct EventPayloadInner {
    value: Value,
    text: OnceLock<axum::extract::ws::Utf8Bytes>,
    /// A chat state frame's side field digests and trimmed copies, shared by every socket
    /// (server/chat_frame_dedupe.rs); `None` for any other event.
    chat_frame: OnceLock<Option<Box<crate::server::chat_frame_dedupe::ChatFrameShare>>>,
}

impl From<Value> for EventPayload {
    fn from(value: Value) -> Self {
        Self(Arc::new(EventPayloadInner {
            value,
            text: OnceLock::new(),
            chat_frame: OnceLock::new(),
        }))
    }
}

impl std::ops::Deref for EventPayload {
    type Target = Value;

    fn deref(&self) -> &Value {
        &self.0.value
    }
}

impl EventPayload {
    /// Creates an `EventPayload` with pre-serialized wire text (ending in `\n`) and a lightweight
    /// envelope `Value` (`type`, `revision`, `serverId`, `protocolVersion`, optional `clientId`)
    /// so WebSocket `presentationSnapshot` delivery reuses cached `RawValue` fragments without
    /// cloning or re-serializing the full snapshot tree.
    pub(crate) fn from_preencoded_text(
        envelope: Value,
        text: axum::extract::ws::Utf8Bytes,
    ) -> Self {
        let cell = OnceLock::new();
        let _ = cell.set(text);
        Self(Arc::new(EventPayloadInner {
            value: envelope,
            text: cell,
            chat_frame: OnceLock::new(),
        }))
    }

    pub(crate) fn chat_frame_share(
        &self,
    ) -> &OnceLock<Option<Box<crate::server::chat_frame_dedupe::ChatFrameShare>>> {
        &self.0.chat_frame
    }

    pub(crate) fn text(&self) -> axum::extract::ws::Utf8Bytes {
        self.0
            .text
            .get_or_init(|| format!("{}\n", self.0.value).into())
            .clone()
    }
}

#[derive(Clone)]
pub struct EventClientSender {
    sender: mpsc::Sender<EventPayload>,
    overflow_tx: watch::Sender<bool>,
    /// Broadcasts kept back while this client's list is built (`hold_revisions`).
    held: Arc<std::sync::Mutex<Option<Vec<EventPayload>>>>,
}

pub type EventClientReceiver = mpsc::Receiver<EventPayload>;

impl EventClientSender {
    pub fn try_send(
        &self,
        event: impl Into<EventPayload>,
    ) -> Result<(), mpsc::error::TrySendError<EventPayload>> {
        match self.sender.try_send(event.into()) {
            Ok(()) => Ok(()),
            Err(error @ mpsc::error::TrySendError::Full(_)) => {
                self.signal_overflow();
                Err(error)
            }
            Err(error @ mpsc::error::TrySendError::Closed(_)) => Err(error),
        }
    }

    pub fn is_closed(&self) -> bool {
        self.sender.is_closed()
    }

    pub fn signal_overflow(&self) {
        self.overflow_tx.send_replace(true);
    }

    fn held(&self) -> std::sync::MutexGuard<'_, Option<Vec<EventPayload>>> {
        self.held
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Passes one hub broadcast on to this client, or keeps it back while its list is built.
    pub(crate) fn forward_broadcast(
        &self,
        event: EventPayload,
    ) -> Result<(), mpsc::error::TrySendError<EventPayload>> {
        // Locked until the event is queued, so none can overtake a list that is being delivered.
        let mut held = self.held();
        match held.as_mut() {
            Some(waiting) if event.get("revision").is_some_and(Value::is_number) => {
                waiting.push(event);
                Ok(())
            }
            _ => self.try_send(event),
        }
    }

    /// Keeps this client's revisioned broadcasts back until its list is queued, or the hold is
    /// dropped. A socket answers one message at a time, so there is only ever one hold.
    ///
    /// CDXC:StateSync 2026-12-26 WHY:
    /// A client applies revisions in order and never treats a gap as loss, so a list at R that
    /// arrives behind R+1 would undo R+1 for good. Subscribing kept that order by holding the
    /// presentation event sequencer across the list build, and on an overloaded computer every
    /// session change then waited seconds for one app that reconnected. Only the subscriber's own
    /// events wait now. Events without a revision (chat frames) pass, as they always did.
    pub(crate) fn hold_revisions(&self) -> RevisionHold<'_> {
        self.held().get_or_insert_with(Vec::new);
        RevisionHold { client: self }
    }

    pub async fn wait_for_overflow(&self) {
        let mut overflow_rx = self.overflow_tx.subscribe();
        while !*overflow_rx.borrow_and_update() {
            if overflow_rx.changed().await.is_err() {
                return;
            }
        }
    }
}

/// See `EventClientSender::hold_revisions`. Dropping it passes on whatever it kept back.
pub(crate) struct RevisionHold<'a> {
    client: &'a EventClientSender,
}

impl RevisionHold<'_> {
    /// Whether what came after `revision` still leaves room in the client's bounded queue.
    pub(crate) fn fits_after(&self, revision: i64) -> bool {
        let held = self.client.held();
        let waiting = held.iter().flatten();
        waiting
            .filter(|event| !list_replaces(event, revision))
            .count()
            <= EVENT_STREAM_QUEUE_CAPACITY / 2
    }

    /// Queues the list at `revision`, then everything kept back that it does not replace.
    pub(crate) fn deliver(self, list: EventPayload, revision: i64) -> bool {
        let mut held = self.client.held();
        let waiting = held.take().unwrap_or_default();
        self.client.try_send(list).is_ok()
            && waiting
                .into_iter()
                .filter(|event| !list_replaces(event, revision))
                .all(|event| self.client.try_send(event).is_ok())
    }
}

impl Drop for RevisionHold<'_> {
    fn drop(&mut self) {
        let mut held = self.client.held();
        for event in held.take().unwrap_or_default() {
            if self.client.try_send(event).is_err() {
                break;
            }
        }
    }
}

/// Whether the list at `revision` replaces this event: a delta it already holds (the client would
/// drop it too), or an older list, which would take the client back behind the deltas dropped here.
/// A list at the same revision stays: switching workspaces sends one without a new revision.
fn list_replaces(event: &Value, revision: i64) -> bool {
    let Some(held) = event.get("revision").and_then(Value::as_i64) else {
        return false;
    };
    match event.get("type").and_then(Value::as_str) {
        Some("presentationDelta") => held <= revision,
        Some("presentationSnapshot") => held < revision,
        _ => false,
    }
}

#[derive(Clone)]
pub struct GxserverEventHub {
    inner: Arc<EventHubInner>,
}

struct EventHubInner {
    broadcast_tx: broadcast::Sender<EventPayload>,
    /// Events broadcast so far (`change_count`).
    broadcasts: AtomicU64,
    /// Events that can change session/project presentation or tray status (`tray_change_count`).
    tray_changes: AtomicU64,
    /// Events that can change what `/api/readPresentationSnapshot` returns
    /// (`presentation_change_count`). High-frequency chat streaming events do not bump this.
    presentation_changes: AtomicU64,
    /// Events that announce a Cloud Box registry update (`cloudBoxesChanged`).
    cloud_boxes_changes: AtomicU64,
    /// Notifies listeners (such as `/api/events?stream=sessionsList`) immediately when a
    /// presentation-relevant or cloud-box event is broadcast without waking on `sessionChat*`.
    presentation_changes_tx: watch::Sender<u64>,
    /// Client sockets open now that can show a chat (`viewer_count`).
    viewers: AtomicUsize,
    /// Authenticated client event-stream WebSockets open now across all stream modes
    /// (`client_socket_count`), excluding gxserver's own internal `subscribe()` listeners.
    client_sockets: AtomicUsize,
    /// Freefall streams open now (`freefall_watched`).
    freefall_sockets: AtomicUsize,
    pending_renderer_commands: Mutex<HashMap<String, oneshot::Sender<Value>>>,
    renderer_clients: Mutex<VecDeque<RendererClient>>,
    server_id: String,
}

/// One counted viewer (`GxserverEventHub::viewer_opened`); dropping it uncounts the socket however
/// its handler ended.
pub(crate) struct EventViewerGuard {
    hub: GxserverEventHub,
}

impl Drop for EventViewerGuard {
    fn drop(&mut self) {
        self.hub.inner.viewers.fetch_sub(1, Ordering::Relaxed);
    }
}

/// One counted client event-stream socket (`GxserverEventHub::client_socket_opened`); dropping it
/// uncounts the socket however its handler ended.
pub(crate) struct EventClientSocketGuard {
    hub: GxserverEventHub,
}

impl Drop for EventClientSocketGuard {
    fn drop(&mut self) {
        self.hub
            .inner
            .client_sockets
            .fetch_sub(1, Ordering::Relaxed);
    }
}

pub(crate) struct EventFreefallGuard {
    hub: GxserverEventHub,
}

impl Drop for EventFreefallGuard {
    fn drop(&mut self) {
        self.hub
            .inner
            .freefall_sockets
            .fetch_sub(1, Ordering::Relaxed);
    }
}

#[derive(Clone)]
struct RendererClient {
    client_id: String,
    sender: EventClientSender,
}

/// The message of a renderer command that found no app to send it to. A renderer that does not
/// answer in time reports the same `dependencyUnavailable` code with another message, and a CLI
/// verb that tells the user to open Ghostex has to tell the two apart.
///
/// CDXC:Copy 2026-11-30 WHY: every caller that has no words of its own passes this message on as it is, and people read it: on the phone under a setting that could not be saved on the computer (Settings › Voice, the session mode rows, the Analytics switch), and in a terminal after a `ghostex` verb that needs the app. So it follows the card wording rules: what happened and what to do, with no internal words. It names no platform (CDXC:PlatformSupport 2026-06-23 at `dependency_unavailable`). Supersedes "No renderer is connected to gxserver for renderer-only commands.".
pub(crate) const NO_RENDERER_MESSAGE: &str =
    "The Ghostex app isn't open on the computer. Open it there and try again.";

#[derive(Debug)]
pub struct RendererCommandError {
    pub code: &'static str,
    pub message: String,
}

/*
CDXC:StateSync 2026-06-15-09:55:
Phase 4 Rust WebSockets must move beyond eventStreamReady and own the same server event hub contract as TypeScript: broadcast lifecycle/API/presentation events, let clients subscribe for fresh snapshots, and route renderer-only commands through the authenticated event stream without changing the default product port.

CDXC:StateSync 2026-06-22-04:30:
TypeScript keeps renderer-capable WebSocket clients in insertion order and dispatches renderer commands to the first open subscriber. Rust must retain multiple subscribers instead of replacing the earlier renderer so native command ownership stays stable across secondary clients and reconnect races.
*/
impl GxserverEventHub {
    pub fn new(server_id: impl Into<String>) -> Self {
        let (broadcast_tx, _) = broadcast::channel(EVENT_STREAM_QUEUE_CAPACITY);
        let (presentation_changes_tx, _) = watch::channel(0u64);
        Self {
            inner: Arc::new(EventHubInner {
                broadcast_tx,
                broadcasts: AtomicU64::new(0),
                tray_changes: AtomicU64::new(0),
                presentation_changes: AtomicU64::new(0),
                cloud_boxes_changes: AtomicU64::new(0),
                presentation_changes_tx,
                viewers: AtomicUsize::new(0),
                client_sockets: AtomicUsize::new(0),
                freefall_sockets: AtomicUsize::new(0),
                pending_renderer_commands: Mutex::new(HashMap::new()),
                renderer_clients: Mutex::new(VecDeque::new()),
                server_id: server_id.into(),
            }),
        }
    }

    pub fn broadcast(&self, event: Value) {
        self.inner.broadcasts.fetch_add(1, Ordering::Relaxed);
        if event_affects_tray_status(&event) {
            self.inner.tray_changes.fetch_add(1, Ordering::Relaxed);
        }
        let mut wake_sessions_list = false;
        if event_affects_presentation_snapshot(&event) {
            self.inner
                .presentation_changes
                .fetch_add(1, Ordering::Relaxed);
            wake_sessions_list = true;
        }
        if event.get("type").and_then(Value::as_str) == Some("cloudBoxesChanged") {
            self.inner
                .cloud_boxes_changes
                .fetch_add(1, Ordering::Relaxed);
            wake_sessions_list = true;
        }
        if wake_sessions_list {
            self.inner
                .presentation_changes_tx
                .send_modify(|gen| *gen = gen.wrapping_add(1));
        }
        let _ = self.inner.broadcast_tx.send(event.into());
    }

    /// How many events were broadcast so far.
    #[allow(dead_code)]
    pub(crate) fn change_count(&self) -> u64 {
        self.inner.broadcasts.load(Ordering::Relaxed)
    }

    /// How many session/project events that can change what the tray menu shows were broadcast so
    /// far. High-frequency chat streaming, settings, and unrelated UI events do not bump this,
    /// keeping `tray::status`'s cache warm while agents stream.
    pub(crate) fn tray_change_count(&self) -> u64 {
        self.inner.tray_changes.load(Ordering::Relaxed)
    }

    /// How many events that can change what `/api/readPresentationSnapshot` returns were broadcast
    /// so far. Excludes high-frequency `sessionChat*` streaming frames and non-presentation UI
    /// notifications so the snapshot cache stays warm while agents stream.
    pub(crate) fn presentation_change_count(&self) -> u64 {
        self.inner.presentation_changes.load(Ordering::Relaxed)
    }

    /// How many `cloudBoxesChanged` events were broadcast so far.
    pub(crate) fn cloud_boxes_change_count(&self) -> u64 {
        self.inner.cloud_boxes_changes.load(Ordering::Relaxed)
    }

    /// Subscribes to presentation-relevant and cloud-box broadcast wakeups (never fires on
    /// high-frequency `sessionChat*` streaming frames).
    pub(crate) fn subscribe_presentation_changes(&self) -> watch::Receiver<u64> {
        self.inner.presentation_changes_tx.subscribe()
    }

    pub fn subscribe(&self) -> broadcast::Receiver<EventPayload> {
        self.inner.broadcast_tx.subscribe()
    }

    /// Receivers on the hub, gxserver's own included; who is looking is `viewer_count`.
    #[cfg(test)]
    pub(crate) fn subscriber_count(&self) -> usize {
        self.inner.broadcast_tx.receiver_count()
    }

    /// Counts one client socket that can show a chat, until the returned guard is dropped.
    pub(crate) fn viewer_opened(&self) -> EventViewerGuard {
        self.inner.viewers.fetch_add(1, Ordering::Relaxed);
        EventViewerGuard { hub: self.clone() }
    }

    /// Client sockets open right now that can show a chat: the app, the web build, a phone.
    ///
    /// CDXC:SessionSleep 2026-12-23 WHY:
    /// Auto Sleep pauses while a client that does not say what it shows is connected (`sweep_allowed` in session_auto_sleep.rs). It used to count the hub's broadcast receivers, and gxserver subscribes itself (the script extensions' session watcher, for as long as it runs), so with the app closed the count never reached zero and nothing slept. Count sockets, never `receiver_count()`.
    pub(crate) fn viewer_count(&self) -> usize {
        self.inner.viewers.load(Ordering::Relaxed)
    }

    /// Counts one open Freefall stream until the returned guard is dropped.
    pub(crate) fn freefall_opened(&self) -> EventFreefallGuard {
        self.inner.freefall_sockets.fetch_add(1, Ordering::Relaxed);
        EventFreefallGuard { hub: self.clone() }
    }

    /// Whether somebody watches Freefall now.
    pub(crate) fn freefall_watched(&self) -> bool {
        self.inner.freefall_sockets.load(Ordering::Relaxed) > 0
    }

    /// Counts one authenticated client event-stream WebSocket until the returned guard is dropped.
    pub(crate) fn client_socket_opened(&self) -> EventClientSocketGuard {
        self.inner.client_sockets.fetch_add(1, Ordering::Relaxed);
        EventClientSocketGuard { hub: self.clone() }
    }

    /// Authenticated client event-stream WebSockets open right now (all modes, including phone
    /// notification sockets, excluding gxserver's own internal `subscribe()` listeners).
    pub(crate) fn client_socket_count(&self) -> usize {
        self.inner.client_sockets.load(Ordering::Relaxed)
    }

    pub fn client_channel(&self) -> (EventClientSender, EventClientReceiver) {
        /*
        Match the hub's 256-event broadcast retention with one bounded
        per-client delivery queue. Producers use only try_send: a slow socket
        is disconnected on overflow and must resubscribe for a fresh snapshot
        rather than accumulating memory or dropping/reordering deltas.
        */
        let (sender, receiver) = mpsc::channel(EVENT_STREAM_QUEUE_CAPACITY);
        let (overflow_tx, _) = watch::channel(false);
        (
            EventClientSender {
                sender,
                overflow_tx,
                held: Arc::default(),
            },
            receiver,
        )
    }

    pub async fn register_renderer_client(
        &self,
        client_id: impl Into<String>,
        sender: EventClientSender,
    ) -> String {
        let client_id = client_id.into();
        self.inner
            .renderer_clients
            .lock()
            .await
            .push_back(RendererClient {
                client_id: client_id.clone(),
                sender,
            });
        client_id
    }

    pub async fn unregister_renderer_client(&self, client_id: &str) {
        self.inner
            .renderer_clients
            .lock()
            .await
            .retain(|client| client.client_id != client_id);
    }

    /// Whether a desktop app is connected now, for code that isn't async (`false` while the list
    /// is in use: the caller asks again in its next round).
    pub(crate) fn has_open_app(&self) -> bool {
        self.inner
            .renderer_clients
            .try_lock()
            .is_ok_and(|clients| clients.iter().any(|client| !client.sender.is_closed()))
    }

    /// The desktop apps connected now, each by the id of its connection (none while the list is in
    /// use).
    pub(crate) fn open_apps(&self) -> std::collections::BTreeSet<String> {
        let clients = self.inner.renderer_clients.try_lock();
        let clients = clients.iter().flat_map(|clients| clients.iter());
        clients
            .filter(|client| !client.sender.is_closed())
            .map(|client| client.client_id.clone())
            .collect()
    }

    pub async fn has_renderer_client(&self) -> bool {
        self.open_renderer_client().await.is_some()
    }

    async fn open_renderer_client(&self) -> Option<RendererClient> {
        let mut clients = self.inner.renderer_clients.lock().await;
        while clients
            .front()
            .map(|client| client.sender.is_closed())
            .unwrap_or(false)
        {
            clients.pop_front();
        }
        clients.front().cloned()
    }

    pub async fn handle_renderer_command_result(&self, message: &Map<String, Value>) {
        let command_id = message
            .get("commandId")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let Some(sender) = self
            .inner
            .pending_renderer_commands
            .lock()
            .await
            .remove(command_id)
        else {
            return;
        };
        let result = if message.get("ok").and_then(Value::as_bool) == Some(false) {
            json!({
                "error": message
                    .get("error")
                    .and_then(Value::as_str)
                    .unwrap_or("renderer command failed."),
                "ok": false,
            })
        } else {
            message
                .get("result")
                .and_then(Value::as_object)
                .cloned()
                .map(Value::Object)
                .unwrap_or_else(|| json!({ "ok": true }))
        };
        let _ = sender.send(result);
    }

    pub async fn dispatch_renderer_command(
        &self,
        action: String,
        payload: Map<String, Value>,
        timeout_ms: u64,
    ) -> Result<Value, RendererCommandError> {
        let Some(renderer) = self.open_renderer_client().await else {
            return Err(RendererCommandError::dependency_unavailable());
        };
        let command_id = format!("renderer-{}", Uuid::new_v4());
        let command = json!({
            "action": action,
            "commandId": command_id,
            "createdAt": now_iso(),
            "payload": Value::Object(payload),
            "timeoutMs": timeout_ms,
        });
        let event = json!({
            "command": command,
            "protocolVersion": GXSERVER_PROTOCOL_VERSION,
            "serverId": self.inner.server_id,
            "type": "rendererCommand",
        });
        let (result_tx, result_rx) = oneshot::channel();
        self.inner
            .pending_renderer_commands
            .lock()
            .await
            .insert(command_id.clone(), result_tx);
        if renderer.sender.try_send(event).is_err() {
            self.inner
                .pending_renderer_commands
                .lock()
                .await
                .remove(&command_id);
            self.unregister_renderer_client(&renderer.client_id).await;
            return Err(RendererCommandError::dependency_unavailable());
        }
        match tokio::time::timeout(Duration::from_millis(timeout_ms), result_rx).await {
            Ok(Ok(result)) => Ok(result),
            Ok(Err(_)) => {
                self.inner
                    .pending_renderer_commands
                    .lock()
                    .await
                    .remove(&command_id);
                Err(RendererCommandError::disconnected(&action))
            }
            Err(_) => {
                self.inner
                    .pending_renderer_commands
                    .lock()
                    .await
                    .remove(&command_id);
                Err(RendererCommandError::timeout(&action, timeout_ms))
            }
        }
    }
}

impl RendererCommandError {
    /*
    CDXC:PlatformSupport 2026-06-23-07:52:
    Renderer-only RPC behavior must stay protocol-identical on macOS and Ubuntu. Report the same no-renderer dependency failure without naming macOS so Linux clients do not receive platform-specific error copy.
    */
    fn dependency_unavailable() -> Self {
        Self {
            code: "dependencyUnavailable",
            message: NO_RENDERER_MESSAGE.to_string(),
        }
    }

    /// The renderer had the command and went away before it answered, so the command may have been
    /// performed; [`NO_RENDERER_MESSAGE`] is only for a command no renderer received.
    ///
    /// CDXC:VoiceMode 2026-11-30 SEE-ALSO: the phone's Settings › Voice tells a save whose outcome is unclear by the first words of this message and of `timeout`'s (`UNCLEAR_SAVE_ANSWERS` in apps/mobile/app/src/voice/voiceAgentSaves.ts), and the phones already installed keep those patterns, so both messages keep their wording.
    fn disconnected(action: &str) -> Self {
        Self {
            code: "dependencyUnavailable",
            message: format!(
                "The renderer disconnected before it answered renderer command {action}."
            ),
        }
    }

    fn timeout(action: &str, timeout_ms: u64) -> Self {
        Self {
            code: "dependencyUnavailable",
            message: format!("Timed out waiting {timeout_ms}ms for renderer command {action}."),
        }
    }

    /// True only when no desktop renderer was attached when the command was dispatched
    /// (never true for a timeout or disconnect while an attached desktop may still be writing).
    pub fn is_no_renderer(&self) -> bool {
        self.message == NO_RENDERER_MESSAGE
    }
}

/// Whether a broadcast event can change what `/api/trayStatus` reports (working/needsYou/done
/// counts, project names, or session titles). High-frequency chat stream frames and unrelated UI
/// or settings notifications return false so the tray cache stays warm while agents stream.
fn event_affects_tray_status(event: &Value) -> bool {
    let Some(kind) = event.get("type").and_then(Value::as_str) else {
        return true;
    };
    if kind.starts_with("sessionChat") {
        return false;
    }
    !matches!(
        kind,
        "sharedSettingsChanged"
            | "agentModelCatalogChanged"
            | "notificationFeedChanged"
            | "inboxChanged"
            | "settingsSyncNote"
            | "sharingChanged"
            | "connectorsChanged"
            | "flowLanesChanged"
            | "accountMetersChanged"
            | "cloudBoxesChanged"
            | "chatExtensionsChanged"
            | "extensionPanelsChanged"
            | "customSessionTagsChanged"
            | "globalSidebarCommandsChanged"
            | "sidebarProjectCollectionsChanged"
            | "sidebarSpacesChanged"
            | "sidebarWorkspacesChanged"
            | "workspaceGroupsChanged"
            | "remoteScreenStateChanged"
            | "remoteScreenApprovalRequested"
            | "freefallStateChanged"
            | "approvalsChanged"
            | "switchRequest"
            | "switchRequestChanged"
            | "rendererCommand"
            | "rendererCommandResult"
    )
}

/// Whether a broadcast event can affect any field in `/api/readPresentationSnapshot` (sessions,
/// projects, coordinators, spaces, workspaces, collections, custom tags, chat/sidebar extensions,
/// settings, or daemon lifecycle). High-frequency chat stream frames (`sessionChat*`) and
/// unrelated notifications return false so the snapshot cache stays warm during streaming.
fn event_affects_presentation_snapshot(event: &Value) -> bool {
    let Some(kind) = event.get("type").and_then(Value::as_str) else {
        return true;
    };
    if kind.starts_with("sessionChat") {
        return false;
    }
    !matches!(
        kind,
        "agentModelCatalogChanged"
            | "notificationFeedChanged"
            | "inboxChanged"
            | "settingsSyncNote"
            | "sharingChanged"
            | "connectorsChanged"
            | "flowLanesChanged"
            | "accountMetersChanged"
            | "cloudBoxesChanged"
            | "remoteScreenStateChanged"
            | "remoteScreenApprovalRequested"
            | "freefallStateChanged"
            | "approvalsChanged"
            | "approvalRequestsChanged"
            | "switchRequest"
            | "switchRequestChanged"
            | "rendererCommand"
            | "rendererCommandResult"
    )
}

fn now_iso() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use tokio::time::{timeout, Duration};

    #[tokio::test]
    async fn renderer_commands_use_first_open_renderer_client() {
        let hub = GxserverEventHub::new("S1a");
        let (first_tx, mut first_rx) = hub.client_channel();
        let (second_tx, mut second_rx) = hub.client_channel();
        hub.register_renderer_client("renderer-first", first_tx)
            .await;
        hub.register_renderer_client("renderer-second", second_tx)
            .await;

        let dispatch = tokio::spawn({
            let hub = hub.clone();
            async move {
                hub.dispatch_renderer_command(
                    "toggleSidebarCollapsed".to_string(),
                    Map::new(),
                    1_000,
                )
                .await
            }
        });

        let event = timeout(Duration::from_millis(250), first_rx.recv())
            .await
            .expect("first renderer received command")
            .expect("first renderer event");
        assert_eq!(event["type"], json!("rendererCommand"));
        assert_eq!(event["command"]["action"], json!("toggleSidebarCollapsed"));
        assert!(matches!(
            second_rx.try_recv(),
            Err(tokio::sync::mpsc::error::TryRecvError::Empty)
        ));

        let command_id = event["command"]["commandId"]
            .as_str()
            .expect("command id")
            .to_string();
        hub.handle_renderer_command_result(&Map::from_iter([
            ("commandId".to_string(), json!(command_id)),
            ("ok".to_string(), json!(true)),
            (
                "result".to_string(),
                json!({ "handledBy": "first", "ok": true }),
            ),
            ("type".to_string(), json!("rendererCommandResult")),
        ]))
        .await;

        let result = timeout(Duration::from_millis(250), dispatch)
            .await
            .expect("renderer command completed")
            .expect("renderer command task")
            .expect("renderer command result");
        assert_eq!(result, json!({ "handledBy": "first", "ok": true }));
    }

    #[tokio::test]
    async fn renderer_commands_skip_closed_first_renderer_client() {
        let hub = GxserverEventHub::new("S1a");
        let (closed_tx, closed_rx) = hub.client_channel();
        hub.register_renderer_client("renderer-closed", closed_tx)
            .await;
        drop(closed_rx);

        let (open_tx, mut open_rx) = hub.client_channel();
        hub.register_renderer_client("renderer-open", open_tx).await;

        let dispatch = tokio::spawn({
            let hub = hub.clone();
            async move {
                hub.dispatch_renderer_command(
                    "toggleSidebarCollapsed".to_string(),
                    Map::new(),
                    1_000,
                )
                .await
            }
        });

        let event = timeout(Duration::from_millis(250), open_rx.recv())
            .await
            .expect("open renderer received command")
            .expect("open renderer event");
        assert_eq!(event["type"], json!("rendererCommand"));
        let command_id = event["command"]["commandId"]
            .as_str()
            .expect("command id")
            .to_string();
        hub.handle_renderer_command_result(&Map::from_iter([
            ("commandId".to_string(), json!(command_id)),
            ("ok".to_string(), json!(true)),
            ("result".to_string(), json!({ "ok": true })),
            ("type".to_string(), json!("rendererCommandResult")),
        ]))
        .await;

        let result = timeout(Duration::from_millis(250), dispatch)
            .await
            .expect("renderer command completed")
            .expect("renderer command task")
            .expect("renderer command result");
        assert_eq!(result, json!({ "ok": true }));
    }
}
