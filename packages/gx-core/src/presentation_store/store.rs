//! The store and its per-machine entries.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::Arc;

use ghostex_gx_protocol::{
    CustomSessionTagsState, PresentationSession, SidebarProjectCollectionsState,
    SidebarSpacesState, SidebarWorkspacesState, WorkspaceSessionGroupsState,
};
use serde_json::Value;

use super::loaded::LoadedPresentation;
use crate::connection::ConnectionState;
use crate::keys::MachineId;
use crate::main_coordinators::{ComputersMain, ProjectJoining};
use crate::overlay::{Overlays, PendingSession, SessionPatch};

/// The side-state documents of one machine. `None` means the daemon never published that
/// document (an older daemon), which is different from an empty document.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SideState {
    pub workspace_groups: Option<WorkspaceSessionGroupsState>,
    pub project_collections: Option<SidebarProjectCollectionsState>,
    pub spaces: Option<SidebarSpacesState>,
    /// The daemon's own Spaces switch (`sidebarSpacesEnabled` on that machine). `None` from a
    /// daemon that does not publish it.
    pub spaces_enabled: Option<bool>,
    pub custom_session_tags: Option<CustomSessionTagsState>,
    /// The daemon's workspaces; `None` from a daemon without them, whose projects and Spaces show
    /// unfiltered.
    pub workspaces: Option<SidebarWorkspacesState>,
    /// Sidebar extensions' panels (`extensionPanels`); `None` while none is on, and from an older
    /// daemon. Only this computer's are drawn.
    pub extension_panels: Option<ghostex_gx_protocol::extension_panel::ExtensionPanels>,
    /// Script extensions' chat actions and slots (`chatExtensions`); `None` while none is on, and
    /// from an older daemon. The chat host hands each chat its own machine's.
    pub chat_extensions: Option<ghostex_gx_protocol::chat_extension::ChatExtensions>,
}

/// One side-state replacement, from a change frame or from a local edit of a client-owned
/// document. `Serialize`/`Deserialize` because `Intent` carries it and `Intent` crosses the
/// boundary.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum SideStateUpdate {
    WorkspaceGroups(WorkspaceSessionGroupsState),
    ProjectCollections(SidebarProjectCollectionsState),
    Spaces(SidebarSpacesState),
    CustomSessionTags(CustomSessionTagsState),
    Workspaces(SidebarWorkspacesState),
    ExtensionPanels(ghostex_gx_protocol::extension_panel::ExtensionPanels),
    ChatExtensions(ghostex_gx_protocol::chat_extension::ChatExtensions),
}

/// Whether a machine's presentation has arrived.
///
/// `NotLoaded` and "loaded with no rows" are different facts and must stay different types: a consumer that reads "no tab sessions" before the first snapshot clears every restored tab, split, and session mapping.
#[derive(Clone, Debug, PartialEq)]
pub enum PresentationState {
    NotLoaded,
    Loaded(Box<LoadedPresentation>),
}

/// Everything the store holds for one machine.
#[derive(Clone, Debug, PartialEq)]
pub struct MachinePresentation {
    pub(crate) state: PresentationState,
    pub(crate) side: SideState,
    pub(crate) overlays: Overlays,
    /// Full domain project rows by project id, as far as the store has seen them (deltas carry
    /// one; the host can load the full list). Kept loose until a narrow typed view is needed.
    pub(crate) domain_projects: BTreeMap<String, Value>,
    /// Shared `Arc<str>` copies of validated custom project icon data URLs extracted from
    /// `domain_projects`, updated whenever `domain_projects` changes so `build_project_meta`
    /// shares icons by `Arc::clone` instead of copying base64 strings across hundreds of projects.
    pub(crate) domain_project_icons: HashMap<String, Arc<str>>,
    pub(crate) connection: ConnectionState,
    /// A resubscribe was requested and no stream snapshot has answered it yet. Keeps the core from
    /// asking again for every frame it has to ignore in the meantime.
    pub(crate) resubscribe_requested: bool,
    /// This computer's main coordinators, as (project, session), whose project has its one main
    /// coordinator elsewhere (main_coordinators.rs).
    pub(crate) mains_set_aside: BTreeSet<(String, String)>,
    /// Its rows no list draws for now, some of them only until a time (waiting_rows.rs).
    pub(super) waiting_rows: BTreeMap<(String, String), Option<u64>>,
    /// The coordinators that stand in for another one, and how long a missing one is waited for.
    pub(super) stand_ins: BTreeMap<(String, String), Option<u64>>,
}

impl Default for MachinePresentation {
    fn default() -> Self {
        Self {
            state: PresentationState::NotLoaded,
            side: SideState::default(),
            overlays: Overlays::default(),
            domain_projects: BTreeMap::new(),
            domain_project_icons: HashMap::new(),
            connection: ConnectionState::default(),
            resubscribe_requested: false,
            mains_set_aside: BTreeSet::new(),
            waiting_rows: BTreeMap::new(),
            stand_ins: BTreeMap::new(),
        }
    }
}

impl MachinePresentation {
    pub fn state(&self) -> &PresentationState {
        &self.state
    }

    pub fn is_loaded(&self) -> bool {
        matches!(self.state, PresentationState::Loaded(_))
    }

    pub fn loaded(&self) -> Option<&LoadedPresentation> {
        match &self.state {
            PresentationState::Loaded(loaded) => Some(loaded),
            PresentationState::NotLoaded => None,
        }
    }

    pub(crate) fn loaded_mut(&mut self) -> Option<&mut LoadedPresentation> {
        match &mut self.state {
            PresentationState::Loaded(loaded) => Some(loaded),
            PresentationState::NotLoaded => None,
        }
    }

    /// The daemon numbered its rows for Manual, so a Session order nobody saved is Manual there
    /// (server/src/session_order_start.rs).
    pub fn manual_order_ready(&self) -> bool {
        self.loaded()
            .and_then(|loaded| loaded.capabilities.as_ref())
            .is_some_and(|capabilities| capabilities.manual_session_order)
    }

    pub fn side_state(&self) -> &SideState {
        &self.side
    }

    pub fn domain_project(&self, project_id: &str) -> Option<&Value> {
        self.domain_projects.get(project_id)
    }

    /// Validated custom project icon data URL as a shared `Arc<str>`, avoiding base64 string
    /// copies across `build_project_meta` / `ProjectOverlay` / `ProjectContextInput`.
    pub(crate) fn domain_project_icon_url(&self, project_id: &str) -> Option<Arc<str>> {
        self.domain_project_icons.get(project_id).cloned()
    }

    /// Every domain project row the store holds, by project id.
    pub fn domain_projects(&self) -> impl Iterator<Item = (&String, &Value)> {
        self.domain_projects.iter()
    }

    pub fn is_session_hidden(&self, project_id: &str, session_id: &str) -> bool {
        self.overlays.is_session_hidden(project_id, session_id)
    }

    pub fn is_pending_session(&self, project_id: &str, session_id: &str) -> bool {
        self.overlays
            .pending_sessions
            .contains(project_id, session_id)
    }

    pub(crate) fn pending_project_sessions(
        &self,
        project_id: &str,
    ) -> Option<&BTreeMap<String, PendingSession>> {
        self.overlays.pending_sessions.project(project_id)
    }

    pub(super) fn loaded_project_mut(
        &mut self,
        project_id: &str,
    ) -> Option<&mut ghostex_gx_protocol::PresentationProject> {
        let PresentationState::Loaded(loaded) = &mut self.state else {
            return None;
        };
        let index = *loaded.project_index.get(project_id)?;
        loaded.projects.get_mut(index)
    }

    pub fn is_project_hidden(&self, project_id: &str) -> bool {
        self.overlays.hidden_projects.contains(project_id)
    }

    pub fn session_patch(&self, project_id: &str, session_id: &str) -> Option<&SessionPatch> {
        self.overlays
            .session_patches
            .get(project_id, session_id)
            .map(|stored| &stored.patch)
    }

    pub fn connection(&self) -> &ConnectionState {
        &self.connection
    }

    /// Whether the project is muted there, by itself or by its Space: nothing of it draws a dot,
    /// sounds or notifies (server/src/inbox_list/mutes.rs).
    pub fn project_is_muted(&self, project_id: &str) -> bool {
        self.loaded()
            .and_then(|loaded| loaded.project(project_id))
            .is_some_and(|project| project.muted || project.muted_by_space)
    }

    /// Whether one of this computer's rows is its project's one main coordinator. The row's own
    /// `is_main_coordinator` says only what that computer picked (main_coordinators.rs).
    pub fn is_main_coordinator(&self, session: &PresentationSession) -> bool {
        session.is_main_coordinator
            && !self
                .mains_set_aside
                .iter()
                .any(|(project, id)| *project == session.project_id && *id == session.session_id)
    }

    /// The session as the UI should see it: the daemon row with the local patch applied, an
    /// optimistically staged pending row while the daemon catches up, or `None` when it does not
    /// exist or is hidden locally.
    pub fn effective_session(
        &self,
        project_id: &str,
        session_id: &str,
    ) -> Option<Cow<'_, PresentationSession>> {
        if self.overlays.is_session_hidden(project_id, session_id) {
            return None;
        }
        if let Some(server) = self
            .loaded()
            .and_then(|loaded| loaded.server_session(project_id, session_id))
        {
            // A stored patch is always pending: one the daemon caught up with, or moved past, is
            // dropped the moment that row arrives.
            let mut session = match self.overlays.session_patches.get(project_id, session_id) {
                Some(stored) => Cow::Owned(stored.patch.apply_to(server)),
                None => Cow::Borrowed(server),
            };
            if session.is_main_coordinator && !self.is_main_coordinator(server) {
                session.to_mut().is_main_coordinator = false;
            }
            return Some(session);
        }
        self.overlays
            .pending_sessions
            .get(project_id, session_id)
            .map(|pending| Cow::Borrowed(&pending.session))
    }
}

/// The presentation of every machine, keyed by [`MachineId`]. The same reducer serves the local
/// daemon and every remote one.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PresentationStore {
    pub(crate) machines: BTreeMap<MachineId, MachinePresentation>,
    /// Which projects the lists draw as one, and what each computer calls its main coordinators
    /// (main_coordinators.rs).
    pub(crate) joining: ProjectJoining,
    pub(crate) mains: Vec<ComputersMain>,
}

impl PresentationStore {
    pub fn machine(&self, machine: &MachineId) -> Option<&MachinePresentation> {
        self.machines.get(machine)
    }

    pub fn machines(&self) -> impl Iterator<Item = (&MachineId, &MachinePresentation)> {
        self.machines.iter()
    }

    /// The machine whose gxserver is `server_id`, for a session that gxserver names
    /// (`serverId:projectId:sessionId`): the one whose stream said it is that server, else one whose
    /// stored last-seen copy, which carries no server id, holds that session.
    ///
    /// CDXC:RemoteMachines 2026-11-04 WHY:
    /// After a restart a remote machine's rows are the last-seen copy until the app connects to it again, and that copy has an empty server id (`seed_last_seen`). Matching the server id alone found no machine then: a coordinator's thread on Windows was not nested under it, and opening it from the Workers list said "Its computer isn't connected" while Windows was connected to this computer. `place_session_link` recognises such a machine by its rows the same way.
    pub fn machine_for_server_session(
        &self,
        server_id: &str,
        project_id: &str,
        session_id: &str,
    ) -> Option<MachineId> {
        if server_id.is_empty() {
            return None;
        }
        let loaded = || {
            self.machines
                .iter()
                .filter_map(|(machine, entry)| Some((machine, entry.loaded()?)))
        };
        loaded()
            .find(|(_, loaded)| loaded.server_id == server_id)
            .or_else(|| {
                loaded().find(|(_, loaded)| {
                    loaded.server_id.is_empty()
                        && loaded.server_session(project_id, session_id).is_some()
                })
            })
            .map(|(machine, _)| machine.clone())
    }

    /// The loaded state of a machine; `None` while it is not loaded.
    pub fn loaded(&self, machine: &MachineId) -> Option<&LoadedPresentation> {
        self.machines.get(machine)?.loaded()
    }

    /// The loaded state of a machine THIS RUN's stream delivered; `None` for one not loaded and
    /// for one whose rows are the stored last-seen copy.
    ///
    /// CDXC:RemoteMachines 2026-09-21 WHY:
    /// The difference exists for the planners that resolve a SET of rows and act on it. Drawing a
    /// last-seen machine is the point of keeping the copy, and `is_stale` fades what it draws; but
    /// the old runtime resolves those sets from `this.remotePresentations`, which holds only what a
    /// stream delivered, NOT from `remoteLastSeenPresentations`, which is the map it draws from. So
    /// a project's Sleep on an offline remote machine has always done nothing at all over there,
    /// and a port that answered it from the last-seen rows would send one doomed request per row
    /// down a tunnel that does not exist, each one a warning toast. (The `not loaded` refusal in
    /// `sidebar_actions/bulk.rs` used to give the right answer here by accident, because the store
    /// held nothing for such a machine until the copy was read back.)
    pub fn loaded_live(&self, machine: &MachineId) -> Option<&LoadedPresentation> {
        self.loaded(machine).filter(|loaded| !loaded.last_seen)
    }

    pub(super) fn machine_mut(&mut self, machine: &MachineId) -> &mut MachinePresentation {
        self.machines.entry(machine.clone()).or_default()
    }
}
