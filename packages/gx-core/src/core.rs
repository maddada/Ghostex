//! The top-level state machine: events in, state plus effects out.

use ghostex_gx_protocol::{
    EventParseError, PresentationSession, PresentationSnapshot, ServerEvent,
    GXSERVER_PROTOCOL_VERSION,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::change::{ChangeSummary, IgnoredReason};
use crate::connection::ConnectionUpdate;
use crate::focus::{ExternalFocusUpdate, FocusOutcome, FocusState};
use crate::keys::{MachineId, ProjectKey, SessionKey};
use crate::main_coordinators::ProjectJoining;
use crate::overlay::SessionPatch;
use crate::presentation_store::{PresentationStore, SideStateUpdate, SnapshotOrigin};
use crate::selectors::{Loadable, TabDirection, TabSession};

/// Something the user or the host did. Applied synchronously; never waits on the daemon.
///
/// New variants are added by later milestones; match with a wildcard arm.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub enum Intent {
    /// Focus a session. `visible` is the host's exact rendered set when the selection came from
    /// the workspace (tab click, next or previous tab); leave it `None` for a sidebar click. The
    /// active project and group follow from where the session lives.
    FocusSession {
        session: SessionKey,
        visible: Option<Vec<SessionKey>>,
    },
    /// Make a project active without choosing a session.
    FocusProject {
        project: ProjectKey,
    },
    /// Make one of a project's USER-MADE session groups active without choosing a session, which
    /// is what creating a group from a session does.
    FocusSubgroup {
        project: ProjectKey,
        group_id: String,
    },
    /// A client-owned document, after a LOCAL edit or after an echo its guard let through: the
    /// workspace session groups document, the project collections document, or the Spaces
    /// document. The list draws all three from the store's side state, so the only way an edit
    /// reaches the screen is to put it there; it carries no revision, because the client owns these
    /// documents and the daemon keeps a copy.
    ///
    /// ONE variant for all three rather than one each: the three differ only in which field of the
    /// side state they land in, and `SideStateUpdate` already says that.
    SetSideState {
        machine: MachineId,
        update: Box<SideStateUpdate>,
    },
    /// Show project groups or Spaces changed on another computer until it publishes them; `ends`
    /// when that failed or had its time.
    EditDocument {
        machine: MachineId,
        document: Box<SideStateUpdate>,
        ends: bool,
    },
    /// The host reports the exact set of sessions that own a pane.
    SetVisibleSessions {
        sessions: Vec<SessionKey>,
    },
    /// The host reports which sessions are on screen (Auto Sleep safety).
    SetDisplayedSessions {
        sessions: Vec<SessionKey>,
    },
    /// A focus update that did not start here; dropped when older than the newest local intent,
    /// and anything it names that the store does not hold is dropped too.
    ExternalFocus(ExternalFocusUpdate),
    /// Local-first close: hide the row now, let the daemon catch up.
    HideSession {
        session: SessionKey,
    },
    /// The close request failed: show the row again.
    UnhideSession {
        session: SessionKey,
    },
    /// Local-first open: show a pending row in the sidebar before gxserver confirms creation.
    StagePendingSession {
        session: SessionKey,
        row: Box<PresentationSession>,
        expires_at_ms: u64,
        focus: bool,
    },
    /// Replace a staged pending row's temporary key with the real key returned by gxserver.
    PromotePendingSession {
        from: SessionKey,
        to: SessionKey,
    },
    /// Remove a staged pending row (create failed, cancelled, or closed before response).
    RemovePendingSession {
        session: SessionKey,
    },
    /// Local-first close to recent.
    HideProject {
        project: ProjectKey,
    },
    UnhideProject {
        project: ProjectKey,
    },
    /// Show a project's new name until its computer publishes it.
    RenameProject {
        project: ProjectKey,
        title: String,
    },
    /// That rename failed.
    TakeBackProjectRename {
        project: ProjectKey,
        title: String,
    },
    /// Say on a session's row what is being done to it, or that it is over.
    ShowRowWork {
        session: SessionKey,
        work: Option<crate::RowWork>,
    },
    /// Show an optimistic lifecycle or activity value until the daemon reports it, reports
    /// something newer, or the patch expires.
    PatchSession {
        session: SessionKey,
        patch: SessionPatch,
    },
    /// The request a patch anticipated failed.
    ClearSessionPatch {
        session: SessionKey,
    },
    /// The request that showed `refused` failed: only what it showed goes.
    TakeBackSessionPatch {
        session: SessionKey,
        refused: SessionPatch,
    },
    /// The user saw the session: acknowledge its attention now, or once it has been visible for
    /// the minimum time (`attention.rs`).
    AcknowledgeAttention {
        session: SessionKey,
    },
    /// The timer an [`Effect::ArmAttentionAcknowledge`] asked for fired.
    AttentionAcknowledgeDue {
        session: SessionKey,
        entered_at_ms: u64,
    },
    /// Escape was pressed in the session's terminal (`attention.rs`).
    TerminalEscape {
        session: SessionKey,
    },
    /// The user marked an idle session unread from the session or bulk menu (`attention.rs`).
    MarkSessionUnread {
        session: SessionKey,
    },
    /// The manual order of a project's sessions, written locally before `/api/updateSessionOrder`
    /// is awaited so the rows move under the user's finger.
    ReorderProjectSessions {
        project: ProjectKey,
        session_ids: Vec<String>,
    },
}

/// An input to the core.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum Event {
    /// A parsed frame from a machine's event stream. Parse off the UI thread with
    /// [`ServerEvent::parse`]; [`Core::handle_raw_frame`] does both for tools.
    Frame {
        machine: MachineId,
        frame: Box<ServerEvent>,
    },
    /// The result of an HTTP `readPresentationSnapshot`.
    SnapshotRead {
        machine: MachineId,
        /// A computer link knows the server from its registration, without a stream handshake.
        server_id: String,
        snapshot: Box<PresentationSnapshot>,
    },
    /// The result of an HTTP `listProjects`: the full domain project rows.
    DomainProjectsRead {
        machine: MachineId,
        projects: Vec<Value>,
    },
    /// What the socket client reports about a machine's event stream.
    Connection {
        machine: MachineId,
        update: ConnectionUpdate,
    },
    /// A machine was removed or its state must be forgotten.
    MachineUnloaded {
        machine: MachineId,
    },
    Intent(Intent),
    /// Time passed. The host decides how often; the core only compares deadlines to `now_ms`.
    Tick,
    /// Home gxserver's `/api/cloudBoxes` `list` answer: the whole box registry
    /// (`cloud_boxes.rs`). Read on this computer's first connect and whenever a
    /// `cloudBoxesChanged` frame without a row asks for it ([`Effect::RefetchCloudBoxes`]).
    CloudBoxesListed {
        boxes: Vec<ghostex_gx_protocol::cloud_box::CloudBox>,
    },
}

/// Why the host must subscribe to a machine's presentation again.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub enum ResubscribeReason {
    /// The daemon answered `presentationSnapshotCurrent` but the store holds nothing.
    CurrentWithoutSnapshot,
    /// A frame named another daemon than the loaded snapshot.
    ServerChanged,
}

/// A request the host must perform. The core never performs I/O itself.
///
/// New variants are added by later milestones; match with a wildcard arm.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub enum Effect {
    /// Send `subscribePresentation` again without `lastRevision`, which forces a full snapshot.
    /// Asked once per cause: further frames that have to be ignored until the snapshot arrives do
    /// not repeat it.
    ResubscribePresentation {
        machine: MachineId,
        reason: ResubscribeReason,
    },
    /// `globalSidebarCommandsChanged` carries no payload: read `/api/readSidebarHud`.
    RefetchSidebarHud { machine: MachineId },
    /// `notificationFeedChanged` carries no payload: read `/api/readNotificationFeed`.
    RefetchNotificationFeed { machine: MachineId },
    /// `inboxChanged` carries no payload: read `/api/readInbox`.
    RefetchInbox { machine: MachineId },
    /// A `cloudBoxesChanged` frame without a row: read this computer's `/api/cloudBoxes` `list`
    /// again and hand it back as [`Event::CloudBoxesListed`].
    RefetchCloudBoxes,
    /// Re-read visible usage after a saved account changed on any connected computer.
    AccountMetersChanged { machine: MachineId },
    /// `connectorsChanged`: an open Settings › Connectors page reads `/api/readConnectors` again.
    ConnectorsChanged { machine: MachineId },
    /// `flowLanesChanged` from this computer, whose gxserver holds the lanes of every computer:
    /// Ghostex Flow reads `/api/readFlowLanes` again.
    FlowLanesChanged,
    /// `remoteScreenStateChanged` from a computer's gxserver: this computer's drives the
    /// shared-screen bar and the ask-once prompt, a connected one's its Open screen entries.
    RemoteScreenChanged {
        machine: MachineId,
        status: Box<ghostex_gx_protocol::remote_screen::RemoteScreenStatus>,
    },
    /// `settingsSyncNote` from this computer's gxserver: a synced setting changed on two computers
    /// apart and the later edit won (the "changed on X · Undo" note; `note` as gxserver sends it).
    SettingsSyncNote { note: Value },
    /// `approvalRequestsChanged` from a computer's gxserver: show a new approval request as a card
    /// with Approve and Deny, or drop the card of one decided elsewhere.
    ApprovalRequestsChanged {
        machine: MachineId,
        change: String,
        request: Option<ghostex_gx_protocol::approval::ApprovalRequest>,
    },
    /// `switchRequest` from a computer's gxserver: an agent asked to switch what the user is
    /// looking at; show a clickable toast instead of switching right away.
    SwitchRequest {
        machine: MachineId,
        request: Box<ghostex_gx_protocol::SwitchRequest>,
    },
    /// The machine's stream just went live: a first connect, or back after a loss, when the
    /// payload-less announcements above may have been missed. Read the HUD, the recent projects
    /// and the notification feed again (`refetch.rs`).
    MachineLive { machine: MachineId },
    /// An applied delta carried a project's domain row, or removed a project. Agents and project
    /// Actions are project metadata, so the HUD is read again; the recent projects too when
    /// `removed`, when the row says `is_recent_project`, or when the host lists the project as
    /// recent (`refetch.rs`).
    DomainProjectChanged {
        machine: MachineId,
        project_id: String,
        is_recent_project: bool,
        removed: bool,
    },
    /// Call back with [`Intent::AttentionAcknowledgeDue`] after `delay_ms`: the attention has not
    /// been visible for the minimum time yet.
    ArmAttentionAcknowledge {
        session: SessionKey,
        delay_ms: u64,
        entered_at_ms: u64,
    },
    /// Tell the session's daemon: `/api/updateAgentActivity` with `event` and `agentName` when known.
    ReportAgentActivity {
        session: SessionKey,
        report: crate::attention::AgentActivityReport,
        agent_name: Option<String>,
    },
    /// The user saw an orchestrator with threads that may have finished unseen: ask its machine
    /// (`/api/acknowledgeCoordinatorThreads`) to mark their finished turns seen. `on_screen` is
    /// true when nobody asked: a thread finished while the orchestrator was the focused session,
    /// which the host performs only while somebody is there to see it (`user_presence`).
    AcknowledgeCoordinatorThreads {
        session: SessionKey,
        on_screen: bool,
    },
    /// A live delta moved a session of this or a connected computer into unacknowledged attention:
    /// play the configured sound (`needsYouSound` when `needs_you` is true, else
    /// `completionSound`) unless the user turned it off.
    SessionAttentionRaised {
        session: SessionKey,
        needs_you: bool,
    },
    /// A live delta showed a session of this or a connected computer newly stuck (gxserver's
    /// `stuckSince`): play the not-moving sound and show a banner unless the user turned those
    /// off.
    SessionStuckRaised { session: SessionKey },
    /// A live delta showed a session of this or a connected computer newly blocked (gxserver's
    /// `blockedSince`: out of usage on every account, or an error recovery could not get past):
    /// play the not-moving sound and show a banner with `reason` unless the user turned those off.
    SessionBlockedRaised { session: SessionKey, reason: String },
    /// Persist the user's last selected session of a project (it must survive restarts, and the
    /// project being closed and reopened).
    ///
    /// This fires for every focus change to another session, so a held "next tab" key produces
    /// one per repeat. The host must coalesce: keep only the newest per project and write it after
    /// the burst (a short debounce, and on quit), never once per effect on the UI thread.
    RememberProjectSession {
        project: ProjectKey,
        session: SessionKey,
    },
    /// A snapshot carried rows that did not fit their type and were left out. The machine still
    /// loaded; the host logs this, because it means a damaged daemon row or a moved wire contract.
    ReportSkippedRows {
        machine: MachineId,
        projects: usize,
        groups: usize,
        sessions: usize,
        first_error: String,
    },
}

/// The result of handling one event.
#[derive(Clone, Debug, Default, PartialEq)]
#[non_exhaustive]
pub struct Output {
    pub effects: Vec<Effect>,
    pub changes: ChangeSummary,
}

/// The one owner of product state.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Core {
    presentation: PresentationStore,
    cloud_boxes: crate::cloud_boxes::CloudBoxes,
    focus: FocusState,
    /// Optimistically staged pending row currently highlighted in the sidebar, kept separate from
    /// [`FocusState`] so workspace tab reconciliation never sees a synthetic pending session id.
    pending_focus: Option<SessionKey>,
    tabs_generation: u64,
    attention: crate::attention::AttentionTracker,
}

impl Core {
    pub fn new() -> Self {
        Self::default()
    }

    /// A core for one look at these computers' lists, each with its server id. It holds what
    /// [`Event::SnapshotRead`] and a live connection leave in the store, and follows nothing after.
    ///
    /// CDXC:Islands 2026-12-26 WHY:
    /// gxserver works out Flow's list this way. Through [`Core::handle`] it also carried the code
    /// for every other event (stream frames, clicks, notices), 0.4 MB that never ran there.
    pub fn reading(
        computers: impl IntoIterator<Item = (MachineId, String, PresentationSnapshot)>,
        now_ms: u64,
    ) -> Self {
        let mut core = Self::default();
        for (machine, server_id, snapshot) in computers {
            core.presentation
                .apply_snapshot(&machine, &server_id, snapshot, SnapshotOrigin::Read);
            core.presentation
                .apply_connection(&machine, ConnectionUpdate::Live, now_ms);
        }
        core.presentation
            .settle_main_coordinators(&mut ChangeSummary::default());
        core.focus.reconcile(&core.presentation);
        core
    }

    /// Says which of the computers of [`Core::reading`] are away now: their lists are the last seen.
    pub fn mark_away(&mut self, away: &[MachineId]) {
        for machine in away {
            let lost = ConnectionUpdate::Lost { error: None };
            self.presentation.apply_connection(machine, lost, 0);
        }
        self.presentation
            .settle_main_coordinators(&mut ChangeSummary::default());
    }

    /// Sets which projects the lists draw as one, whenever Settings may have changed. Returns the
    /// rows whose mark as main coordinator moved with it.
    pub fn set_project_joining(&mut self, joining: ProjectJoining) -> ChangeSummary {
        self.presentation.set_project_joining(joining)
    }

    pub fn presentation(&self) -> &PresentationStore {
        &self.presentation
    }

    pub fn focus(&self) -> &FocusState {
        &self.focus
    }

    pub fn pending_focus(&self) -> Option<&SessionKey> {
        self.pending_focus.as_ref()
    }

    /// Home gxserver's Cloud Boxes registry, as this client last read it.
    pub fn cloud_boxes(&self) -> &crate::cloud_boxes::CloudBoxes {
        &self.cloud_boxes
    }

    /// Seeds focus from persisted state before anything else happens (startup restore). Does not
    /// count as a local intent. What it names is checked against each machine's rows once that
    /// machine loads.
    pub fn restore_focus(&mut self, focus: FocusState) {
        self.focus = focus;
    }

    /// Seeds a remote machine the host has not connected to in this run from its last-seen
    /// snapshot, so the user sees its sessions faded instead of an empty tab. Not a local intent
    /// and not a frame: nothing here came from a daemon, which is the whole point.
    ///
    /// Returns the changes so the caller can feed them to its list exactly as a frame's are fed.
    /// See [`PresentationStore::seed_last_seen`] for the user decision and the revision rules.
    pub fn seed_last_seen_presentation(
        &mut self,
        machine: &MachineId,
        snapshot: PresentationSnapshot,
    ) -> Output {
        let mut output = Output {
            changes: self.presentation.seed_last_seen(machine, snapshot),
            ..Output::default()
        };
        // The same two follow-ups a frame gets, so a seeded machine cannot leave focus or the tab
        // generation behind, and its effects reach the host rather than being dropped here.
        self.settle_after_change(&mut output, 0);
        output
    }

    /// The workspace tabs of the active group. `NotLoaded` until the owning machine's first
    /// snapshot arrived and while no group is active (no local project exists); never `Missing`
    /// after an event was handled, because focus is re-homed when its project goes away.
    /// `Loaded(vec![])` is a project that has no listed sessions.
    pub fn active_tab_sessions(&self) -> Loadable<Vec<TabSession>> {
        match &self.focus.active_group {
            Some(group) => self.presentation.tab_sessions(group),
            None => Loadable::NotLoaded,
        }
    }

    /// The tab next to the focused session in the active group, wrapping. For a held "next tab"
    /// key: follow it with [`Intent::FocusSession`]. It builds no rows and clones no session; see
    /// [`PresentationStore::adjacent_tab_session`] for what it does allocate.
    pub fn adjacent_tab_session(&self, direction: TabDirection) -> Option<SessionKey> {
        self.presentation.adjacent_tab_session(
            self.focus.active_group.as_ref()?,
            self.focus.focused_session.as_ref(),
            direction,
        )
    }

    /// Moves whenever the ordered keys of some group's tab list may have changed (see
    /// [`ChangeSummary::tab_lists_changed`] for the exact rule). A tab strip keeps the list it
    /// built and rebuilds it when this number moves. It never misses a key change; it can move
    /// without one. Row content (title, activity) is reported through `sessions_changed` and does
    /// not move it.
    pub fn tabs_generation(&self) -> u64 {
        self.tabs_generation
    }

    /// Parses and handles one raw frame. For tools; a real client parses on its socket thread and
    /// sends [`Event::Frame`].
    pub fn handle_raw_frame(
        &mut self,
        machine: MachineId,
        frame: &str,
        now_ms: u64,
    ) -> Result<Output, EventParseError> {
        let frame = ServerEvent::parse(frame)?;
        Ok(self.handle(
            Event::Frame {
                machine,
                frame: Box::new(frame),
            },
            now_ms,
        ))
    }

    /// Applies a burst of events and returns one combined output, so the host repaints once.
    pub fn handle_batch(&mut self, events: impl IntoIterator<Item = Event>, now_ms: u64) -> Output {
        let mut combined = Output::default();
        for event in events {
            let output = self.handle(event, now_ms);
            combined.changes.merge(output.changes);
            for effect in output.effects {
                // A later request of the same kind replaces the earlier one.
                combined
                    .effects
                    .retain(|earlier| !supersedes(&effect, earlier));
                combined.effects.push(effect);
            }
        }
        combined
    }

    /// Applies one event. Synchronous and free of I/O; `now_ms` is the host's clock.
    pub fn handle(&mut self, event: Event, now_ms: u64) -> Output {
        let mut output = Output::default();
        let live_delta = match &event {
            Event::Frame { machine, frame } => {
                matches!(**frame, ServerEvent::PresentationDelta(_)).then(|| machine.clone())
            }
            // Linked computers (`gx_store/linked.rs`) poll `/api/readPresentationSnapshot`
            // instead of keeping a WebSocket stream. First connect and reconnect run before
            // `ConnectionUpdate::Live`, so only a poll while already live raises live alerts.
            Event::SnapshotRead { machine, .. }
                if self.is_live(machine) && self.presentation.loaded_live(machine).is_some() =>
            {
                Some(machine.clone())
            }
            _ => None,
        };
        match event {
            Event::Frame { machine, frame } => {
                self.handle_frame(&machine, *frame, now_ms, &mut output)
            }
            Event::SnapshotRead {
                machine,
                server_id,
                snapshot,
            } => {
                report_skipped_rows(&machine, &snapshot, &mut output);
                output.changes = self.presentation.apply_snapshot(
                    &machine,
                    &server_id,
                    *snapshot,
                    SnapshotOrigin::Read,
                );
            }
            Event::DomainProjectsRead { machine, projects } => {
                output.changes = self.presentation.set_domain_projects(&machine, projects);
            }
            Event::Connection { machine, update } => {
                let was_live = self.is_live(&machine);
                output.changes = self.presentation.apply_connection(&machine, update, now_ms);
                self.note_went_live(&machine, was_live, &mut output);
            }
            Event::MachineUnloaded { machine } => {
                output.changes = self.presentation.unload_machine(&machine);
                let focus = self.focus.machine_gone(&machine);
                self.note_focus(focus, &mut output);
            }
            Event::Intent(intent) => self.handle_intent(intent, now_ms, &mut output),
            Event::Tick => output.changes = self.presentation.expire_patches(now_ms),
            Event::CloudBoxesListed { boxes } => {
                output.changes.cloud_boxes_changed = self.cloud_boxes.replace_all(boxes);
            }
        }
        self.settle_after_change(&mut output, now_ms);
        crate::attention::acknowledge_threads_of_focused_coordinator(
            &self.attention,
            &self.presentation,
            self.focus.focused_session.as_ref(),
            &output.changes,
            &mut output.effects,
        );
        self.attention.observe(
            &self.presentation,
            &output.changes,
            live_delta.as_ref(),
            now_ms,
            &mut output.effects,
        );
        output
    }

    /// What every handled event and the last-seen seed both owe once the store has moved: re-home
    /// focus if anything changed, and advance the tab generation if a tab list did. One function
    /// rather than two copies, because a seed that skipped either would leave focus naming a row
    /// nobody holds and a tab strip drawing a list that moved.
    fn settle_after_change(&mut self, output: &mut Output, now_ms: u64) {
        let changes = &output.changes;
        if !(changes.sessions_changed.is_empty()
            && changes.sessions_removed.is_empty()
            && changes.projects_changed.is_empty()
            && changes.projects_removed.is_empty()
            && changes.machines_reloaded.is_empty()
            && changes.connection_changed.is_empty())
        {
            self.presentation
                .settle_main_coordinators(&mut output.changes);
            self.presentation
                .settle_waiting_rows(&mut output.changes, now_ms);
        }
        if let Some(pending) = self.pending_focus.as_ref() {
            let still_pending = self
                .presentation
                .machine(&pending.machine)
                .is_some_and(|entry| {
                    entry.is_pending_session(&pending.project_id, &pending.session_id)
                });
            if !still_pending {
                self.pending_focus = None;
                output.changes.focus_changed = true;
            }
        }
        // Focus can only fall out of step with the store when something changed.
        if !output.changes.is_empty() {
            let focus = self.focus.reconcile(&self.presentation);
            self.note_focus(focus, output);
        }
        if output.changes.tab_lists_changed() {
            self.tabs_generation += 1;
        }
    }

    fn handle_frame(
        &mut self,
        machine: &MachineId,
        frame: ServerEvent,
        now_ms: u64,
        output: &mut Output,
    ) {
        if let Some(received) = frame.protocol_version() {
            if received != GXSERVER_PROTOCOL_VERSION {
                output.changes =
                    ChangeSummary::ignored(IgnoredReason::ProtocolMismatch { received });
                return;
            }
        }
        match frame {
            ServerEvent::PresentationSnapshot(frame) => {
                report_skipped_rows(machine, &frame.snapshot, output);
                output.changes = self.presentation.apply_snapshot(
                    machine,
                    &frame.header.server_id,
                    *frame.snapshot,
                    SnapshotOrigin::Stream,
                );
                self.note_stream_acknowledged(machine, now_ms, output);
            }
            ServerEvent::PresentationSnapshotCurrent(frame) => {
                output.changes = self.presentation.apply_snapshot_current(
                    machine,
                    &frame.header.server_id,
                    frame.revision,
                );
                match output.changes.ignored {
                    Some(IgnoredReason::NotLoaded) => self.request_resubscribe(
                        machine,
                        ResubscribeReason::CurrentWithoutSnapshot,
                        output,
                    ),
                    Some(_) => self.resubscribe_if_server_changed(machine, output),
                    None => self.note_stream_acknowledged(machine, now_ms, output),
                }
            }
            ServerEvent::PresentationDelta(frame) => {
                let refetch = crate::refetch::delta_refetch(machine, &frame.delta);
                output.changes = self.presentation.apply_delta(
                    machine,
                    &frame.header.server_id,
                    frame.revision,
                    frame.delta,
                );
                self.resubscribe_if_server_changed(machine, output);
                if output.changes.ignored.is_none() {
                    output.effects.extend(refetch);
                }
            }
            ServerEvent::WorkspaceGroupsChanged(frame) => self.handle_side_state(
                machine,
                &frame.header.server_id,
                frame.revision,
                SideStateUpdate::WorkspaceGroups(frame.groups),
                output,
            ),
            ServerEvent::SidebarProjectCollectionsChanged(frame) => self.handle_side_state(
                machine,
                &frame.header.server_id,
                frame.revision,
                SideStateUpdate::ProjectCollections(frame.sidebar_project_collections),
                output,
            ),
            ServerEvent::SidebarSpacesChanged(frame) => {
                let enabled = frame.sidebar_spaces_enabled;
                self.handle_side_state(
                    machine,
                    &frame.header.server_id,
                    frame.revision,
                    SideStateUpdate::Spaces(frame.sidebar_spaces),
                    output,
                );
                if let Some(enabled) = enabled.filter(|_| output.changes.ignored.is_none()) {
                    output.changes.side_state.spaces |=
                        self.presentation.apply_spaces_enabled(machine, enabled);
                }
            }
            ServerEvent::SidebarWorkspacesChanged(frame) => self.handle_side_state(
                machine,
                &frame.header.server_id,
                frame.revision,
                SideStateUpdate::Workspaces(frame.sidebar_workspaces),
                output,
            ),
            // State, not a delta: it carries no presentation revision.
            ServerEvent::ExtensionPanelsChanged(frame) => {
                let frame = *frame;
                self.handle_side_state(
                    machine,
                    &frame.header.server_id,
                    None,
                    SideStateUpdate::ExtensionPanels(frame.extension_panels),
                    output,
                );
                if frame.extensions_changed {
                    output.changes.side_state.installed_extensions = true;
                    output.changes.ignored = None;
                }
            }
            ServerEvent::ChatExtensionsChanged(frame) => {
                let frame = *frame;
                self.handle_side_state(
                    machine,
                    &frame.header.server_id,
                    None,
                    SideStateUpdate::ChatExtensions(frame.chat_extensions),
                    output,
                )
            }
            ServerEvent::CustomSessionTagsChanged(frame) => self.handle_side_state(
                machine,
                &frame.header.server_id,
                frame.revision,
                SideStateUpdate::CustomSessionTags(frame.custom_session_tags),
                output,
            ),
            ServerEvent::GlobalSidebarCommandsChanged(frame) => {
                if let Some(revision) = frame.revision {
                    self.presentation
                        .note_revision(machine, &frame.header.server_id, revision);
                }
                output.effects.push(Effect::RefetchSidebarHud {
                    machine: machine.clone(),
                });
            }
            ServerEvent::InboxChanged(_) => {
                output.effects.push(Effect::RefetchInbox {
                    machine: machine.clone(),
                });
            }
            ServerEvent::NotificationFeedChanged(_) => {
                output.effects.push(Effect::RefetchNotificationFeed {
                    machine: machine.clone(),
                });
            }
            ServerEvent::AccountMetersChanged(_) => {
                output.effects.push(Effect::AccountMetersChanged {
                    machine: machine.clone(),
                });
            }
            ServerEvent::ConnectorsChanged(_) => {
                output.effects.push(Effect::ConnectorsChanged {
                    machine: machine.clone(),
                });
            }
            ServerEvent::FlowLanesChanged(_) if machine.is_local() => {
                output.effects.push(Effect::FlowLanesChanged);
            }
            ServerEvent::RemoteScreenStateChanged(frame) => {
                output.effects.push(Effect::RemoteScreenChanged {
                    machine: machine.clone(),
                    status: Box::new(frame.status),
                });
            }
            // Each computer tells its own clients about its own notes.
            ServerEvent::SettingsSyncNote(frame) if machine.is_local() => {
                output
                    .effects
                    .push(Effect::SettingsSyncNote { note: frame.note });
            }
            // Each computer's gxserver asks for its own approvals; the app answers on that one.
            ServerEvent::ApprovalRequestsChanged(frame) => {
                let frame = *frame;
                output.effects.push(Effect::ApprovalRequestsChanged {
                    machine: machine.clone(),
                    change: frame.change,
                    request: frame.request,
                });
            }
            // Agent-initiated view switch requests become clickable toasts on every connected client.
            ServerEvent::SwitchRequest(frame) => {
                output.effects.push(Effect::SwitchRequest {
                    machine: machine.clone(),
                    request: Box::new(frame.request),
                });
            }
            // Only this computer's gxserver is home to boxes; a box's own gxserver or a remote
            // computer announcing one is not this client's registry.
            ServerEvent::CloudBoxesChanged(frame) if machine.is_local() => {
                let (moved, refetch) = self.cloud_boxes.apply_frame(&frame);
                output.changes.cloud_boxes_changed = moved;
                if refetch {
                    output.effects.push(Effect::RefetchCloudBoxes);
                }
                if !moved && !refetch {
                    output.changes = ChangeSummary::ignored(IgnoredReason::NotOwnedYet);
                }
            }
            ServerEvent::EventStreamReady(_)
            | ServerEvent::ServerStarted(_)
            | ServerEvent::ServerStopping(_)
            | ServerEvent::ApiRequestHandled(_)
            | ServerEvent::RendererCommand(_)
            | ServerEvent::CloudBoxesChanged(_)
            | ServerEvent::SettingsSyncNote(_)
            | ServerEvent::FlowLanesChanged(_)
            | ServerEvent::SessionChatSnapshot(_)
            | ServerEvent::SessionChatReplaced(_)
            | ServerEvent::SessionChatAppended(_)
            | ServerEvent::SessionChatState(_)
            | ServerEvent::Unknown { .. } => {
                output.changes = ChangeSummary::ignored(IgnoredReason::NotOwnedYet);
            }
        }
    }

    fn handle_side_state(
        &mut self,
        machine: &MachineId,
        server_id: &str,
        revision: Option<i64>,
        update: SideStateUpdate,
        output: &mut Output,
    ) {
        output.changes = self
            .presentation
            .apply_side_state(machine, server_id, revision, update);
        self.resubscribe_if_server_changed(machine, output);
    }

    /// A stream snapshot or a snapshot-current answer means the stream is live.
    fn note_stream_acknowledged(&mut self, machine: &MachineId, now_ms: u64, output: &mut Output) {
        let was_live = self.is_live(machine);
        let connection =
            self.presentation
                .apply_connection(machine, ConnectionUpdate::Live, now_ms);
        output.changes.merge(connection);
        self.note_went_live(machine, was_live, output);
    }

    fn is_live(&self, machine: &MachineId) -> bool {
        self.presentation
            .machine(machine)
            .is_some_and(|entry| entry.connection().phase == crate::ConnectionPhase::Live)
    }

    /// Asks the host to read again what the stream only announces, once per transition to live.
    fn note_went_live(&self, machine: &MachineId, was_live: bool, output: &mut Output) {
        if !was_live && self.is_live(machine) {
            output.effects.push(Effect::MachineLive {
                machine: machine.clone(),
            });
        }
    }

    fn resubscribe_if_server_changed(&mut self, machine: &MachineId, output: &mut Output) {
        if output.changes.ignored == Some(IgnoredReason::ServerChanged) {
            self.request_resubscribe(machine, ResubscribeReason::ServerChanged, output);
        }
    }

    fn request_resubscribe(
        &mut self,
        machine: &MachineId,
        reason: ResubscribeReason,
        output: &mut Output,
    ) {
        if self.presentation.begin_resubscribe(machine) {
            output.effects.push(Effect::ResubscribePresentation {
                machine: machine.clone(),
                reason,
            });
        }
    }

    fn handle_intent(&mut self, intent: Intent, now_ms: u64, output: &mut Output) {
        match intent {
            Intent::FocusSession { session, visible } => {
                // Before the first snapshot the target cannot be checked (startup restore); once
                // the machine is loaded a session that does not exist is refused.
                let loaded = self.presentation.loaded(&session.machine).is_some();
                if loaded && self.presentation.session(&session).is_none() {
                    output.changes = ChangeSummary::ignored(IgnoredReason::UnknownTarget);
                    return;
                }
                if crate::overlay::is_pending_session_id(&session.session_id) {
                    if self.pending_focus.as_ref() != Some(&session) {
                        self.pending_focus = Some(session);
                        output.changes.focus_changed = true;
                    }
                    return;
                }
                if self.pending_focus.take().is_some() {
                    output.changes.focus_changed = true;
                }
                let focus = self
                    .focus
                    .focus_session(&self.presentation, session, visible, now_ms);
                self.note_focus(focus, output);
            }
            Intent::FocusProject { project } => {
                let loaded = self.presentation.loaded(&project.machine).is_some();
                if loaded && self.presentation.project(&project).is_none() {
                    output.changes = ChangeSummary::ignored(IgnoredReason::UnknownTarget);
                    return;
                }
                if self.pending_focus.take().is_some() {
                    output.changes.focus_changed = true;
                }
                let focus = self.focus.focus_project(project, now_ms);
                self.note_focus(focus, output);
            }
            Intent::FocusSubgroup { project, group_id } => {
                let loaded = self.presentation.loaded(&project.machine).is_some();
                if loaded && self.presentation.project(&project).is_none() {
                    output.changes = ChangeSummary::ignored(IgnoredReason::UnknownTarget);
                    return;
                }
                if self.pending_focus.take().is_some() {
                    output.changes.focus_changed = true;
                }
                let focus = self.focus.focus_subgroup(project, group_id, now_ms);
                self.note_focus(focus, output);
            }
            Intent::SetSideState { machine, update } => {
                output.changes = self
                    .presentation
                    .apply_side_state(&machine, "", None, *update);
            }
            Intent::EditDocument {
                machine,
                document,
                ends,
            } => {
                output.changes = self.presentation.edit_document(&machine, *document, ends);
            }
            Intent::SetVisibleSessions { sessions } => {
                let focus = self.focus.set_visible_sessions(sessions, now_ms);
                self.note_focus(focus, output);
            }
            Intent::SetDisplayedSessions { sessions } => {
                let focus = self.focus.set_displayed_sessions(sessions);
                self.note_focus(focus, output);
            }
            Intent::ExternalFocus(update) => {
                let focus = self.focus.apply_external(update);
                self.note_focus(focus, output);
            }
            Intent::HideSession { session } => {
                let cleared_pending_focus = self.pending_focus.as_ref() == Some(&session);
                if cleared_pending_focus {
                    self.pending_focus = None;
                }
                output.changes = self.presentation.hide_session(&session);
                if cleared_pending_focus {
                    output.changes.focus_changed = true;
                }
            }
            Intent::UnhideSession { session } => {
                output.changes = self.presentation.unhide_session(&session);
            }
            Intent::StagePendingSession {
                session,
                row,
                expires_at_ms,
                focus,
            } => {
                output.changes =
                    self.presentation
                        .stage_pending_session(&session, *row, expires_at_ms);
                if focus && output.changes.ignored.is_none() {
                    let is_pending =
                        self.presentation
                            .machine(&session.machine)
                            .is_some_and(|entry| {
                                entry.is_pending_session(&session.project_id, &session.session_id)
                            });
                    if is_pending {
                        self.pending_focus = Some(session);
                        output.changes.focus_changed = true;
                    }
                }
            }
            Intent::PromotePendingSession { from, to } => {
                output.changes = self.presentation.promote_pending_session(&from, &to);
                if self.pending_focus.as_ref() == Some(&from) {
                    let moved = self.presentation.machine(&to.machine).is_some_and(|entry| {
                        entry.is_pending_session(&to.project_id, &to.session_id)
                    });
                    self.pending_focus = moved.then_some(to);
                    output.changes.focus_changed = true;
                }
            }
            Intent::RemovePendingSession { session } => {
                let cleared_pending_focus = self.pending_focus.as_ref() == Some(&session);
                if cleared_pending_focus {
                    self.pending_focus = None;
                }
                output.changes = self.presentation.remove_pending_session(&session);
                if cleared_pending_focus {
                    output.changes.focus_changed = true;
                }
            }
            Intent::HideProject { project } => {
                output.changes = self.presentation.hide_project(&project);
            }
            Intent::UnhideProject { project } => {
                output.changes = self.presentation.unhide_project(&project);
            }
            Intent::RenameProject { project, title } => {
                output.changes = self.presentation.rename_project(&project, &title);
            }
            Intent::ShowRowWork { session, work } => {
                output.changes = self.presentation.set_row_work(&session, work);
            }
            Intent::TakeBackProjectRename { project, title } => {
                output.changes = self.presentation.take_back_project_rename(&project, &title);
            }
            Intent::PatchSession { session, patch } => {
                output.changes = self.presentation.patch_session(&session, patch);
            }
            Intent::ClearSessionPatch { session } => {
                output.changes = self.presentation.clear_session_patch(&session);
            }
            Intent::TakeBackSessionPatch { session, refused } => {
                output.changes = self
                    .presentation
                    .take_back_session_patch(&session, &refused);
            }
            Intent::AcknowledgeAttention { session } => crate::attention::acknowledge(
                &mut self.attention,
                &mut self.presentation,
                &session,
                now_ms,
                output,
            ),
            Intent::AttentionAcknowledgeDue {
                session,
                entered_at_ms,
            } => crate::attention::acknowledge_due(
                &mut self.attention,
                &mut self.presentation,
                &session,
                entered_at_ms,
                now_ms,
                output,
            ),
            Intent::TerminalEscape { session } => crate::attention::terminal_escape(
                &mut self.attention,
                &mut self.presentation,
                &session,
                now_ms,
                output,
            ),
            Intent::MarkSessionUnread { session } => crate::attention::mark_unread(
                &mut self.attention,
                &mut self.presentation,
                &session,
                now_ms,
                output,
            ),
            Intent::ReorderProjectSessions {
                project,
                session_ids,
            } => {
                output.changes = self
                    .presentation
                    .reorder_project_sessions(&project, &session_ids);
            }
        }
    }

    fn note_focus(&self, focus: FocusOutcome, output: &mut Output) {
        if let Some((local_stamp, observed_stamp)) = focus.stale_external {
            output.changes.merge(ChangeSummary::ignored(
                IgnoredReason::OlderThanLocalIntent {
                    local_stamp,
                    observed_stamp,
                },
            ));
        }
        if focus.changed || focus.displayed_changed {
            let changes = ChangeSummary {
                focus_changed: focus.changed,
                displayed_changed: focus.displayed_changed,
                ..ChangeSummary::default()
            };
            output.changes.merge(changes);
        }
        if let Some((project, session)) = focus.remembered {
            output
                .effects
                .push(Effect::RememberProjectSession { project, session });
        }
    }
}

/// Whether `later` makes `earlier` pointless inside one batch.
fn supersedes(later: &Effect, earlier: &Effect) -> bool {
    match (later, earlier) {
        (
            Effect::RememberProjectSession { project, .. },
            Effect::RememberProjectSession {
                project: earlier_project,
                ..
            },
        ) => project == earlier_project,
        _ => later == earlier,
    }
}

fn report_skipped_rows(machine: &MachineId, snapshot: &PresentationSnapshot, output: &mut Output) {
    if snapshot.skipped_row_count() == 0 {
        return;
    }
    let first_error = snapshot
        .projects
        .skipped
        .iter()
        .chain(&snapshot.groups.skipped)
        .chain(&snapshot.sessions.skipped)
        .next()
        .map(|row| row.error.clone())
        .unwrap_or_default();
    output.effects.push(Effect::ReportSkippedRows {
        machine: machine.clone(),
        projects: snapshot.projects.skipped.len(),
        groups: snapshot.groups.skipped.len(),
        sessions: snapshot.sessions.skipped.len(),
        first_error,
    });
}
