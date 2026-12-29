//! Every computer's notification feed as this app holds it, and the one merged list the bell
//! draws (gx-core `merged_notification_feed_message` decides what it shows, counts and jumps to).
//!
//! A computer's feed is read when its stream goes live (`Effect::MachineLive`) and whenever its
//! daemon announces `notificationFeedChanged`; the list is merged again when a feed lands and
//! when a remote computer goes offline, comes back or is removed from the sidebar. An offline
//! computer's last feed is kept, so its rows come back as they were the moment it reconnects,
//! before the read that refreshes them answers.

use std::borrow::Cow;
use std::collections::{BTreeMap, HashSet};

use ghostex_gx_core::{
    ConnectionPhase, MachineId, MachineNotificationFeed, NotificationFeedTab,
    merged_notification_feed_message,
};
use serde_json::Value;

use super::feed::read_notification_feed;
use crate::GhostexGpuiApp;
use crate::app::model::GpuiRemoteGxserverRequestTarget;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum PendingFeedOpKind {
    MarkRead(Vec<String>),
    MarkUnread(String),
    Dismiss(String),
    MarkAllRead(Vec<String>),
    ClearAll(Vec<String>),
}

impl PendingFeedOpKind {
    fn is_bulk(&self) -> bool {
        matches!(self, Self::MarkAllRead(_) | Self::ClearAll(_))
    }

    fn affects_id(&self, id: &str) -> bool {
        match self {
            Self::MarkRead(ids) | Self::MarkAllRead(ids) | Self::ClearAll(ids) => {
                ids.iter().any(|item| item == id)
            }
            Self::MarkUnread(target) | Self::Dismiss(target) => target == id,
        }
    }

    fn overlaps(&self, other: &Self) -> bool {
        if self.is_bulk() || other.is_bulk() {
            return true;
        }
        match self {
            Self::MarkRead(ids) | Self::MarkAllRead(ids) | Self::ClearAll(ids) => {
                ids.iter().any(|id| other.affects_id(id))
            }
            Self::MarkUnread(id) | Self::Dismiss(id) => other.affects_id(id),
        }
    }

    /// Removes target ids superseded by a newer completed operation `newer`. Returns `true` when
    /// no target remains so this older pending overlay should no longer project over newer state.
    fn strip_superseded_by(&mut self, newer: &Self) -> bool {
        match self {
            Self::MarkRead(ids) | Self::MarkAllRead(ids) | Self::ClearAll(ids) => {
                ids.retain(|id| !newer.affects_id(id));
                ids.is_empty()
            }
            Self::MarkUnread(id) | Self::Dismiss(id) => newer.affects_id(id),
        }
    }
}

#[derive(Clone, Debug)]
pub(super) struct PendingFeedOp {
    pub(super) id: u64,
    pub(super) epoch: u64,
    pub(super) kind: PendingFeedOpKind,
    /// When true, a newer completed operation superseded all targets of this still-in-flight op,
    /// so `overlaid_feed` skips projecting it until its late response finishes and is discarded.
    pub(super) superseded: bool,
    /// Approval (or bulk-seen) rows marked seen only as part of this op, promoted into
    /// `optimistically_seen` only if the op succeeds (so failure restores prior `seen` state).
    pub(super) seen_on_success: Vec<(String, String)>,
}

#[derive(Default)]
pub(crate) struct NotificationFeedsHost {
    /// Each computer's last state message.
    feeds: BTreeMap<MachineId, Value>,
    /// The remote computers in the sidebar and whether each was online, as the last merge saw
    /// them: a store change that moves neither merges nothing.
    remote_machines: Vec<(MachineId, bool)>,
    /// Per-machine mutation epoch, bumped whenever a local optimistic seen/read mutation begins so
    /// an earlier in-flight `readNotificationFeed` or `markAllSeen` response cannot overwrite it.
    epochs: BTreeMap<MachineId, u64>,
    /// Rows `(id, kind)` already seen in the bell panel on each machine (removed on explicit
    /// `markUnread`, when the row disappears, or when the server changes its `kind` such as
    /// `finished` -> `needsInput`). Overlaid during merge so in-flight refreshes, multi-machine
    /// merges, or older daemons predating `markAllSeen` never flash the badge back.
    optimistically_seen: BTreeMap<MachineId, HashSet<(String, String)>>,
    /// Monotonic id generator for optimistic bell operations.
    next_op_id: u64,
    /// Ordered in-flight optimistic operations per machine, replayed on top of every incoming feed
    /// snapshot so intermediate refreshes never flicker rows back, and removed on settle or
    /// rollback on failure.
    pending_ops: BTreeMap<MachineId, Vec<PendingFeedOp>>,
    /// Highest mutation epoch whose server response has been applied to `feeds[machine]`,
    /// preventing an older out-of-order HTTP reply (including `markShownRead` after `markAllSeen`)
    /// from overwriting a newer mutation's server state.
    last_applied_epoch: BTreeMap<MachineId, u64>,
    /// Computers that disconnected or just came live and have not yet delivered a fresh feed
    /// snapshot since: `deliver_coordinator_ask_banners` updates its seen set silently for them so
    /// asks that arrived while disconnected never play a sound or banner on reconnect.
    awaiting_live_feed: HashSet<MachineId>,
}

impl NotificationFeedsHost {
    pub(crate) fn mark_awaiting_live_feed(&mut self, machine: MachineId) {
        self.awaiting_live_feed.insert(machine);
    }

    pub(crate) fn is_awaiting_live_feed(&self, machine: &MachineId) -> bool {
        self.awaiting_live_feed.contains(machine)
    }

    pub(crate) fn clear_awaiting_live_feed(&mut self, machine: &MachineId) {
        self.awaiting_live_feed.remove(machine);
    }
    /// The computers whose rows the last merge listed: this one and every online one, once read.
    fn shown_machines(&self) -> Vec<MachineId> {
        let online = |machine: &MachineId| {
            machine.is_local()
                || self
                    .remote_machines
                    .iter()
                    .any(|(remote, online)| *online && remote == machine)
        };
        let read = self.feeds.keys().filter(|machine| online(machine));
        read.cloned().collect()
    }

    pub(crate) fn epoch(&self, machine: &MachineId) -> u64 {
        self.epochs.get(machine).copied().unwrap_or(0)
    }

    pub(crate) fn bump_epoch(&mut self, machine: &MachineId) -> u64 {
        let next = self.epoch(machine).wrapping_add(1);
        self.epochs.insert(machine.clone(), next);
        next
    }

    pub(crate) fn mark_item_seen(&mut self, machine: &MachineId, id: String, kind: &str) {
        self.optimistically_seen
            .entry(machine.clone())
            .or_default()
            .insert((id, kind.to_string()));
    }

    pub(crate) fn clear_item_seen(&mut self, machine: &MachineId, id: &str) {
        if let Some(seen) = self.optimistically_seen.get_mut(machine) {
            seen.retain(|(row_id, _)| row_id != id);
            if seen.is_empty() {
                self.optimistically_seen.remove(machine);
            }
        }
    }

    /// Records that a mutation snapshot at `epoch` (such as `markAllSeen`) has been applied, so
    /// older in-flight replies from an earlier epoch cannot overwrite it later.
    pub(super) fn note_applied_epoch(&mut self, machine: &MachineId, epoch: u64) {
        let entry = self.last_applied_epoch.entry(machine.clone()).or_insert(0);
        if epoch > *entry {
            *entry = epoch;
        }
    }

    /// Starts an optimistic feed mutation on `machine`. Returns `None` only if the most recent
    /// in-flight mutation touching the same row(s) is identical (suppressing double-clicks while
    /// still permitting `MarkRead(A)` -> `MarkUnread(A)` -> `MarkRead(A)`).
    pub(super) fn begin_op(
        &mut self,
        machine: &MachineId,
        kind: PendingFeedOpKind,
        seen_on_success: Vec<(String, String)>,
    ) -> Option<(u64, u64)> {
        if let Some(ops) = self.pending_ops.get(machine)
            && let Some(last_matching) = ops
                .iter()
                .rev()
                .find(|op| !op.superseded && op.kind.overlaps(&kind))
            && last_matching.kind == kind
        {
            return None;
        }
        self.next_op_id = self.next_op_id.wrapping_add(1).max(1);
        let op_id = self.next_op_id;
        let epoch = self.bump_epoch(machine);
        self.pending_ops
            .entry(machine.clone())
            .or_default()
            .push(PendingFeedOp {
                id: op_id,
                epoch,
                kind,
                superseded: false,
                seen_on_success,
            });
        Some((op_id, epoch))
    }

    /// Finishes an optimistic feed mutation. Always removes the op from `pending_ops`. Applies
    /// `message` only if no newer mutation epoch (including `markAllSeen`) already applied its
    /// server reply, and marks older in-flight ops whose targets this completion superseded so
    /// they cannot replay stale state over the newer result. On `None` (failure), drops only this
    /// op (and its scoped seen markers) so the row restores to its exact previous state.
    pub(super) fn finish_op(
        &mut self,
        machine: &MachineId,
        op_id: u64,
        message: Option<Value>,
    ) -> bool {
        let mut completed: Option<PendingFeedOp> = None;
        if let Some(ops) = self.pending_ops.get_mut(machine) {
            if let Some(pos) = ops.iter().position(|op| op.id == op_id) {
                completed = Some(ops.remove(pos));
            }
            if let (Some(done), Some(_)) = (&completed, &message) {
                for older in ops.iter_mut() {
                    if older.id < done.id && !older.superseded {
                        if older.kind.strip_superseded_by(&done.kind) {
                            older.superseded = true;
                        }
                    }
                }
            }
            if ops.is_empty() {
                self.pending_ops.remove(machine);
            }
        }
        let Some(message) = message else {
            return false;
        };
        let op_epoch = completed.as_ref().map(|op| op.epoch).unwrap_or(0);
        if let Some(done) = completed {
            for (item_id, wire_kind) in done.seen_on_success {
                self.mark_item_seen(machine, item_id, &wire_kind);
            }
        }
        let last = self.last_applied_epoch.get(machine).copied().unwrap_or(0);
        if op_epoch >= last {
            self.last_applied_epoch.insert(machine.clone(), op_epoch);
            self.hold(machine.clone(), message);
        }
        true
    }

    pub(super) fn has_in_flight_ops(&self, machine: &MachineId) -> bool {
        self.pending_ops
            .get(machine)
            .is_some_and(|ops| !ops.is_empty())
    }

    /// Keeps a computer's fresh feed without merging; the caller merges once for several.
    pub(super) fn hold(&mut self, machine: MachineId, message: Value) {
        let in_flight = self.has_in_flight_ops(&machine);
        if let Some(seen) = self.optimistically_seen.get_mut(&machine) {
            if let Some(items) = message.get("items").and_then(Value::as_array) {
                seen.retain(|(id, kind)| {
                    items.iter().any(|item| {
                        item.get("id").and_then(Value::as_str) == Some(id.as_str())
                            && item.get("kind").and_then(Value::as_str) == Some(kind.as_str())
                            && (in_flight || item.get("read") != Some(&Value::Bool(true)))
                    })
                });
            }
            if seen.is_empty() {
                self.optimistically_seen.remove(&machine);
            }
        }
        self.feeds.insert(machine, message);
    }

    /// The notice about these pages' new answers is closed here at once; the computer's next feed
    /// says the same.
    fn close_page_answers(&mut self, machine: &MachineId, pages: &[String]) {
        let notices = self
            .feeds
            .get_mut(machine)
            .and_then(|feed| feed.get_mut("pageAnswers"))
            .and_then(Value::as_array_mut);
        for notice in notices.into_iter().flatten() {
            if pages.iter().any(|page| notice["pageId"] == page.as_str()) {
                notice["closed"] = Value::Bool(true);
            }
        }
    }

    fn overlaid_feed(&self, machine: &MachineId) -> Option<Cow<'_, Value>> {
        let raw = self.feeds.get(machine)?;
        let seen = self.optimistically_seen.get(machine);
        let ops = self.pending_ops.get(machine);
        if seen.is_none_or(HashSet::is_empty) && ops.is_none_or(Vec::is_empty) {
            return Some(Cow::Borrowed(raw));
        }
        let mut message = raw.clone();
        let next_unread_id = message
            .get("nextUnreadId")
            .and_then(Value::as_str)
            .map(str::to_string);
        let mut counts: Option<(u64, u64, bool)> = None;
        if let Some(items) = message.get_mut("items").and_then(Value::as_array_mut) {
            let mut changed = false;
            if let Some(rows) = seen.filter(|rows| !rows.is_empty()) {
                for item in items.iter_mut() {
                    let Some(object) = item.as_object_mut() else {
                        continue;
                    };
                    let id = object.get("id").and_then(Value::as_str).unwrap_or_default();
                    let kind = object
                        .get("kind")
                        .and_then(Value::as_str)
                        .unwrap_or_default();
                    if rows
                        .iter()
                        .any(|(seen_id, seen_kind)| seen_id == id && seen_kind == kind)
                        && object.get("seen") != Some(&Value::Bool(true))
                    {
                        object.insert("seen".into(), Value::Bool(true));
                        changed = true;
                    }
                }
            }
            if let Some(ops) = ops {
                for op in ops.iter().filter(|op| !op.superseded) {
                    if !op.seen_on_success.is_empty() {
                        for item in items.iter_mut() {
                            let Some(object) = item.as_object_mut() else {
                                continue;
                            };
                            let id = object.get("id").and_then(Value::as_str).unwrap_or_default();
                            let kind = object
                                .get("kind")
                                .and_then(Value::as_str)
                                .unwrap_or_default();
                            if op
                                .seen_on_success
                                .iter()
                                .any(|(seen_id, seen_kind)| seen_id == id && seen_kind == kind)
                                && object.get("seen") != Some(&Value::Bool(true))
                            {
                                object.insert("seen".into(), Value::Bool(true));
                                changed = true;
                            }
                        }
                    }
                    match &op.kind {
                        PendingFeedOpKind::MarkRead(ids) | PendingFeedOpKind::MarkAllRead(ids) => {
                            for item in items.iter_mut() {
                                let Some(object) = item.as_object_mut() else {
                                    continue;
                                };
                                let id =
                                    object.get("id").and_then(Value::as_str).unwrap_or_default();
                                let awaiting_approval =
                                    object.get("awaitingApproval") == Some(&Value::Bool(true));
                                if !awaiting_approval && ids.iter().any(|target| target == id) {
                                    if object.get("read") != Some(&Value::Bool(true)) {
                                        object.insert("read".into(), Value::Bool(true));
                                        changed = true;
                                    }
                                    if object.get("seen") != Some(&Value::Bool(true)) {
                                        object.insert("seen".into(), Value::Bool(true));
                                        changed = true;
                                    }
                                }
                            }
                        }
                        PendingFeedOpKind::MarkUnread(target) => {
                            for item in items.iter_mut() {
                                let Some(object) = item.as_object_mut() else {
                                    continue;
                                };
                                if object.get("id").and_then(Value::as_str) == Some(target.as_str())
                                {
                                    if object.get("read") != Some(&Value::Bool(false)) {
                                        object.insert("read".into(), Value::Bool(false));
                                        changed = true;
                                    }
                                    if object.get("seen") != Some(&Value::Bool(false)) {
                                        object.insert("seen".into(), Value::Bool(false));
                                        changed = true;
                                    }
                                }
                            }
                        }
                        PendingFeedOpKind::Dismiss(target) => {
                            let before = items.len();
                            items.retain(|item| {
                                let awaiting_approval =
                                    item.get("awaitingApproval") == Some(&Value::Bool(true));
                                awaiting_approval
                                    || item.get("id").and_then(Value::as_str)
                                        != Some(target.as_str())
                            });
                            if items.len() != before {
                                changed = true;
                            }
                        }
                        PendingFeedOpKind::ClearAll(ids) => {
                            let before = items.len();
                            items.retain(|item| {
                                let awaiting_approval =
                                    item.get("awaitingApproval") == Some(&Value::Bool(true));
                                if awaiting_approval {
                                    return true;
                                }
                                let id = item.get("id").and_then(Value::as_str).unwrap_or_default();
                                !ids.iter().any(|target| target == id)
                            });
                            if items.len() != before {
                                changed = true;
                            }
                        }
                    }
                }
            }
            if changed {
                let unread = |item: &&Value| item.get("read") != Some(&Value::Bool(true));
                let unseen = |item: &&Value| {
                    ghostex_gx_core::counts_in_bell(item)
                        && item.get("seen") != Some(&Value::Bool(true))
                };
                let unread_count = items.iter().filter(unread).count() as u64;
                let unseen_count = items.iter().filter(unseen).count() as u64;
                let next_still_unread = next_unread_id.as_deref().is_some_and(|next| {
                    items
                        .iter()
                        .filter(unread)
                        .any(|item| item.get("id").and_then(Value::as_str) == Some(next))
                });
                counts = Some((unread_count, unseen_count, next_still_unread));
            }
        }
        if let Some((unread_count, unseen_count, next_still_unread)) = counts
            && let Some(object) = message.as_object_mut()
        {
            object.insert("unreadCount".into(), Value::from(unread_count));
            object.insert("unseenCount".into(), Value::from(unseen_count));
            if !next_still_unread {
                object.remove("nextUnreadId");
                object.remove("nextUnreadDeferredAt");
            }
        }
        Some(Cow::Owned(message))
    }
}

/// Where a computer's feed calls go: `Some(None)` is this computer, `Some(Some(_))` a remote one
/// through its tunnel, and `None` a computer that cannot be reached now.
pub(in crate::app::gx_store) type NotificationFeedRoute =
    Option<Option<GpuiRemoteGxserverRequestTarget>>;

impl GhostexGpuiApp {
    /// The notice about new answers to these pages of `machine` was closed or clicked
    /// (native_sidebar/page_answers_notice.rs). The Inbox keeps its line until they are seen.
    pub(crate) fn gx_store_close_page_answers(
        &mut self,
        machine: MachineId,
        pages: Vec<String>,
        cx: &mut gpui::Context<Self>,
    ) {
        let Some(route) = self.gx_store_notification_feed_route(&machine) else {
            return;
        };
        self.gx_store
            .notifications
            .close_page_answers(&machine, &pages);
        self.gx_store_publish_notification_feeds(cx);
        cx.spawn(async move |this, cx| {
            let params = serde_json::json!({ "action": "closePageAnswers", "pageIds": pages });
            if let Some(message) = super::feed::update_notification_feed(route, params).await {
                let _ = this.update(cx, |this, cx| {
                    this.gx_store_store_notification_feed(machine, message, cx);
                });
            }
        })
        .detach();
    }

    pub(crate) fn gx_store_mark_notification_item_seen(
        &mut self,
        machine: &MachineId,
        id: String,
        kind: &str,
    ) {
        self.gx_store
            .notifications
            .mark_item_seen(machine, id, kind);
    }

    pub(in crate::app::gx_store) fn gx_store_notification_feed_route(
        &self,
        machine: &MachineId,
    ) -> NotificationFeedRoute {
        let Some(machine_id) = machine.remote_id() else {
            return Some(None);
        };
        if !self.gx_store_notification_machine_online(machine) {
            return None;
        }
        self.remote_gxserver_connections
            .get(machine_id)
            .map(|connection| Some(connection.request_target()))
    }

    /// A remote computer is online while its stream is live and its tunnel is up: the same "live"
    /// that keeps its sidebar rows from drawing stale.
    fn gx_store_notification_machine_online(&self, machine: &MachineId) -> bool {
        let Some(machine_id) = machine.remote_id() else {
            return true;
        };
        self.remote_gxserver_connections.contains_key(machine_id)
            && self
                .gx_store
                .core
                .presentation()
                .machine(machine)
                .is_some_and(|entry| entry.connection().phase == ConnectionPhase::Live)
    }

    /// The remote computers the sidebar has tabs for, in its order, with their names.
    fn gx_store_notification_remote_machines(&self) -> Vec<(MachineId, String)> {
        self.gx_store
            .remote
            .tabs()
            .iter()
            .filter(|tab| !tab.is_local())
            .map(|tab| (MachineId::Remote(tab.machine_id.clone()), tab.label.clone()))
            .collect()
    }

    /// Every computer that can be reached now: this one first, then the online remote ones.
    pub(super) fn gx_store_online_notification_machines(&self) -> Vec<MachineId> {
        self.gx_store_notification_machines_on(NotificationFeedTab::All)
    }

    /// The computers an all-rows command on `tab` goes to (gx-core decides which).
    pub(super) fn gx_store_notification_machines_on(
        &self,
        tab: NotificationFeedTab,
    ) -> Vec<MachineId> {
        let machines = self.gx_store_notification_machine_list();
        let feeds: Vec<MachineNotificationFeed<'_>> = machines
            .iter()
            .map(|(machine, name, online)| MachineNotificationFeed {
                machine,
                machine_name: name,
                online: *online,
                message: None,
            })
            .collect();
        tab.command_machines(&feeds)
    }

    /// This computer, then every remote computer in the sidebar, with its name and whether it is
    /// online.
    pub(in crate::app::gx_store) fn gx_store_notification_machine_list(
        &self,
    ) -> Vec<(MachineId, String, bool)> {
        let mut machines = vec![(MachineId::Local, String::new(), true)];
        machines.extend(
            self.gx_store_notification_remote_machines()
                .into_iter()
                .map(|(machine, name)| {
                    let online = self.gx_store_notification_machine_online(&machine);
                    (machine, name, online)
                }),
        );
        machines
    }

    /// The computers whose rows the bell has now (`NotificationFeedsHost::shown_machines`).
    pub(crate) fn gx_store_notification_shown_machines(&self) -> Vec<MachineId> {
        self.gx_store.notifications.shown_machines()
    }

    /// Whether `machine` just connected or reconnected and has not yet delivered its first fresh
    /// feed snapshot since.
    pub(crate) fn gx_store_notification_machine_awaiting_live_feed(
        &self,
        machine: &MachineId,
    ) -> bool {
        self.gx_store.notifications.is_awaiting_live_feed(machine)
    }

    /// Reads one computer's feed and merges it into the bell. A computer that cannot be reached
    /// keeps what the bell has.
    pub(crate) fn gx_store_refresh_notification_feed(
        &mut self,
        machine: MachineId,
        cx: &mut gpui::Context<Self>,
    ) {
        let Some(route) = self.gx_store_notification_feed_route(&machine) else {
            return;
        };
        let started_epoch = self.gx_store.notifications.epoch(&machine);
        cx.spawn(async move |this, cx| {
            let Some(message) = read_notification_feed(route).await else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                if this.gx_store.notifications.epoch(&machine) != started_epoch {
                    return;
                }
                this.gx_store_store_notification_feed(machine, message, cx);
            });
        })
        .detach();
    }

    /// One computer's fresh feed: kept, then the bell is merged again. Returns the merged message.
    pub(super) fn gx_store_store_notification_feed(
        &mut self,
        machine: MachineId,
        message: Value,
        cx: &mut gpui::Context<Self>,
    ) -> Value {
        self.gx_store.notifications.hold(machine.clone(), message);
        crate::app::computer_load_warning::refresh_soon();
        let merged = self.gx_store_publish_notification_feeds(cx);
        self.gx_store
            .notifications
            .clear_awaiting_live_feed(&machine);
        merged
    }

    /// Merges every held feed into the bell's state, dropping the feeds of computers removed from
    /// the sidebar. Returns the merged message.
    pub(crate) fn gx_store_publish_notification_feeds(
        &mut self,
        cx: &mut gpui::Context<Self>,
    ) -> Value {
        let machines = self.gx_store_notification_machine_list();
        let host = &mut self.gx_store.notifications;
        let listed = |machine: &MachineId| machines.iter().any(|(listed, ..)| listed == machine);
        host.feeds.retain(|machine, _| listed(machine));
        host.epochs.retain(|machine, _| listed(machine));
        host.optimistically_seen
            .retain(|machine, _| listed(machine));
        host.pending_ops.retain(|machine, _| listed(machine));
        host.last_applied_epoch.retain(|machine, _| listed(machine));
        host.awaiting_live_feed.retain(listed);
        host.remote_machines = machines
            .iter()
            .filter(|(machine, ..)| !machine.is_local())
            .map(|(machine, _, online)| (machine.clone(), *online))
            .collect();
        let overlaid: Vec<Option<Cow<'_, Value>>> = machines
            .iter()
            .map(|(machine, ..)| host.overlaid_feed(machine))
            .collect();
        let feeds: Vec<MachineNotificationFeed<'_>> = machines
            .iter()
            .zip(overlaid.iter())
            .map(
                |((machine, name, online), message)| MachineNotificationFeed {
                    machine,
                    machine_name: name,
                    online: *online,
                    message: message.as_deref(),
                },
            )
            .collect();
        let merged = merged_notification_feed_message(&feeds);
        self.receive_notification_feed_state_message(&merged, cx);
        merged
    }

    /// The sidebar list is being brought up to date: merge again when a remote computer went
    /// offline, came back, or joined or left the sidebar. A tab removed in Settings moves no
    /// connection, so this compares the machines themselves rather than reading the changes.
    pub(in crate::app::gx_store) fn gx_store_notification_feeds_store_changed(
        &mut self,
        cx: &mut gpui::Context<Self>,
    ) {
        let remote_machines: Vec<(MachineId, bool)> = self
            .gx_store_notification_machine_list()
            .into_iter()
            .filter(|(machine, ..)| !machine.is_local())
            .map(|(machine, _, online)| (machine, online))
            .collect();
        if remote_machines != self.gx_store.notifications.remote_machines {
            for (machine, online) in &remote_machines {
                let was_online = self
                    .gx_store
                    .notifications
                    .remote_machines
                    .iter()
                    .find(|(previous, _)| previous == machine)
                    .map(|(_, previous_online)| *previous_online);
                if was_online != Some(*online) {
                    self.gx_store
                        .notifications
                        .mark_awaiting_live_feed(machine.clone());
                }
            }
            self.gx_store_publish_notification_feeds(cx);
        }
    }
}
