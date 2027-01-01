//! The facade a host builds a drawn list's menus through.
//!
//! Holds no state of its own: the tag catalog, the Spaces and the collections are derived from the
//! store when it is made, and every menu is built from the view it was made for, so a menu can
//! never be older than the row it belongs to.

use crate::selectors::QUICK_AUTOMATIONS_PROJECT_ID;
use ghostex_gx_protocol::PresentationProject;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::Arc;

use crate::core::Core;
use crate::keys::{parse_workspace_subgroup_id, MachineId, ProjectKey, SessionKey};
use crate::sidebar_view::collections::CollectionsState;
use crate::sidebar_view::home_space::without_home_only;
use crate::sidebar_view::machine_spaces::spaces_enabled_on;
use crate::sidebar_view::spaces::SpacesState;
use crate::sidebar_view::tags::TagCatalog;
use crate::sidebar_view::{
    CollectionView, GroupView, SessionRow, SessionView, SidebarInputs, SidebarView,
    LOCAL_MACHINE_ID,
};

use super::delete_chat::delete_offer;
use super::group::MenuGroup;
use super::host::MenuHost;
use super::hover::HoverAction;
use super::item::MenuItem;
use super::session::SessionActions;
use super::{bulk, collection, header, navigation, project, session};

/// Focused-session menu commands that can be triggered directly by a hotkey or Quick Access
/// (Q5432). Resolving them through `SidebarMenus` guarantees identical guards, toggles, submenus
/// and payloads to the session context menu.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FocusedSessionMenuAction {
    Pin,
    Snooze,
    Park,
    CopyLink,
}

impl FocusedSessionMenuAction {
    pub fn from_hotkey_action_id(action_id: &str) -> Option<Self> {
        match action_id {
            "pinFocusedSession" => Some(Self::Pin),
            "snoozeFocusedSession" => Some(Self::Snooze),
            "parkFocusedSession" => Some(Self::Park),
            "copyFocusedSessionLink" => Some(Self::CopyLink),
            _ => None,
        }
    }
}

/// Builds the menus of one drawn list. Holds no state of its own: everything is derived from the
/// store and the list it was made for, so a menu can never be older than the row it belongs to.
pub struct SidebarMenus<'a> {
    core: &'a Core,
    view: &'a SidebarView,
    inputs: &'a SidebarInputs,
    host: &'a MenuHost,
    /// The catalog of the machine whose rows are drawn: what a ROW's own tag submenu offers, which
    /// is the `customTags` the TypeScript hands `createNativeSessionActions`.
    catalog: TagCatalog,
    /// Every machine's catalog, this computer's first: what a tag id RESOLVES to for a label or an
    /// icon (`getSessionTagCatalogs`).
    label_catalog: TagCatalog,
    /// This computer's alone: which tag filters the Sort & Filter menu offers at all
    /// (`normalizeSidebarSessionTagListItems(settings, state.customSessionTags)`).
    filter_catalog: TagCatalog,
    spaces: Option<SpacesState>,
    collections: CollectionsState,
    /// The project groups of the other computers that have any: the one list draws projects of all of
    /// them, and a project's group is on its own computer. One without groups is left out, so that
    /// its connecting alone changes no menu.
    collections_of: std::collections::BTreeMap<MachineId, CollectionsState>,
    /// This computer's workspaces, while this computer's section is drawn and its daemon has them.
    workspaces: Option<ghostex_gx_protocol::SidebarWorkspacesState>,
    /// The workspace each of this computer's projects is in (worktrees follow their parent).
    project_workspaces: std::collections::BTreeMap<String, String>,
    /// The workspace this window shows, while `workspaces` is set.
    window_workspace_id: Option<String>,
    /// While a remote machine's section is drawn and this computer's daemon has workspaces: those
    /// workspaces, and for each of that machine's projects the project its placement follows (a
    /// worktree's parent) and the workspace it shows in.
    remote_workspaces: Option<(
        ghostex_gx_protocol::SidebarWorkspacesState,
        std::collections::BTreeMap<String, (String, String)>,
    )>,
    /// The drawn machine's daemon id (`S…`), the first part of a session's global ref; absent
    /// until a stream frame has named it.
    server_id: Option<String>,
    /// Every loaded machine's daemon id, for a row drawn here that belongs to another computer
    /// (`row_menu_group`).
    server_ids: std::collections::BTreeMap<MachineId, String>,
    /// The drawn orchestrators that have a thread Sleep Inactive Threads would sleep. Left empty
    /// when no orchestrator is drawn, so a list without one never walks the rows for it.
    coordinators_with_inactive_threads: std::collections::HashSet<SessionKey>,
    /// The drawn projects with a row that looks inactive whose Sleep Inactive would leave every
    /// session alone, as the click resolves it.
    sleeps_nothing: HashSet<String>,
    /// The drawn projects with a row that looks inactive whose Close Inactive would leave every
    /// session alone, as the click resolves it.
    closes_nothing: HashSet<String>,
    /// This computer has a Cloud Box, so the Sort & Filter menu offers the Cloud Box filter.
    has_cloud_boxes: bool,
    now_ms: u64,
    /// The rows under a row where another list draws it (Ghostex Flow's); `None` for the row's place
    /// in `view`.
    below: Option<Vec<Arc<SessionRow>>>,
}

/// Computes [`SidebarMenus::sleeps_nothing`], [`SidebarMenus::closes_nothing`], and
/// [`SidebarMenus::coordinators_with_inactive_threads`] in a single `O(S)` pass per live machine.
/// A project whose machine is not live (refused by the click) is left out so its menu stays as it
/// was.
fn compute_bulk_menu_state(
    core: &Core,
    view: &SidebarView,
    selected_machine: &MachineId,
) -> (HashSet<String>, HashSet<String>, HashSet<SessionKey>) {
    let mut summaries: HashMap<MachineId, Option<crate::sidebar_actions::MachineBulkSummary>> =
        HashMap::new();
    let has_coordinator = view.groups.iter().any(|group| {
        group
            .core
            .sessions
            .iter()
            .any(|session| session.row.is_coordinator)
    });
    let coordinators = if has_coordinator {
        summaries
            .entry(selected_machine.clone())
            .or_insert_with(|| {
                crate::sidebar_actions::MachineBulkSummary::build(core, selected_machine)
            })
            .as_mut()
            .map(crate::sidebar_actions::MachineBulkSummary::take_coordinators_with_inactive)
            .unwrap_or_default()
    } else {
        HashSet::new()
    };

    let mut sleeps_nothing = HashSet::new();
    let mut closes_nothing = HashSet::new();
    for group in &view.groups {
        if !group.core.sessions.iter().any(project::looks_inactive) {
            continue;
        }
        let id = group.core.group_id.as_str();
        let Some(project) = ProjectKey::parse_sidebar_group_id(id) else {
            continue;
        };
        let Some(summary) = summaries
            .entry(project.machine.clone())
            .or_insert_with(|| {
                crate::sidebar_actions::MachineBulkSummary::build(core, &project.machine)
            })
            .as_ref()
        else {
            continue;
        };
        if !summary.has_sleep_inactive(&project.project_id) {
            sleeps_nothing.insert(id.to_string());
        }
        if !summary.has_close_inactive(&project.project_id) {
            closes_nothing.insert(id.to_string());
        }
    }
    (sleeps_nothing, closes_nothing, coordinators)
}

impl<'a> SidebarMenus<'a> {
    pub fn project_can_be_muted(&self, group_id: &str) -> bool {
        crate::keys::ProjectKey::parse_sidebar_group_id(group_id).is_some_and(|project| {
            project.machine.is_local()
                || (self.core.presentation().loaded(&project.machine))
                    .and_then(|loaded| loaded.capabilities.as_ref())
                    .is_some_and(|capabilities| capabilities.mutes)
        })
    }

    pub fn new(
        core: &'a Core,
        view: &'a SidebarView,
        inputs: &'a SidebarInputs,
        host: &'a MenuHost,
        now_ms: u64,
    ) -> Self {
        let machine = if view.selected_machine_id == LOCAL_MACHINE_ID {
            MachineId::Local
        } else {
            MachineId::Remote(view.selected_machine_id.clone())
        };
        let store = core.presentation();
        let side_state = store.machine(&machine).map(|entry| entry.side_state());
        let (sleeps_nothing, closes_nothing, coordinators_with_inactive_threads) =
            compute_bulk_menu_state(core, view, &machine);
        Self {
            core,
            view,
            inputs,
            host,
            catalog: TagCatalog::from_state(
                side_state.and_then(|side| side.custom_session_tags.as_ref()),
            ),
            label_catalog: TagCatalog::merged(
                std::iter::once(MachineId::Local)
                    .chain(
                        store
                            .machines()
                            .map(|(machine, _)| machine.clone())
                            .filter(|machine| !machine.is_local()),
                    )
                    .map(|machine| {
                        store
                            .machine(&machine)
                            .and_then(|entry| entry.side_state().custom_session_tags.as_ref())
                    })
                    .collect::<Vec<_>>(),
            ),
            filter_catalog: TagCatalog::from_state(
                store
                    .machine(&MachineId::Local)
                    .and_then(|entry| entry.side_state().custom_session_tags.as_ref()),
            ),
            // The Spaces submenu follows the same switch the drawn list does, the drawn machine's:
            // with Spaces off the sidebar has none to offer.
            // Only the window's workspace's Spaces (`sidebar_view/workspaces.rs`).
            spaces: spaces_enabled_on(store, inputs, &machine)
                .then(|| crate::sidebar_view::window_spaces(store, inputs, &machine))
                .flatten()
                .map(|spaces| SpacesState::from_wire(&spaces))
                .map(|spaces| without_home_only(store, inputs, &machine, spaces)),
            workspaces: crate::sidebar_view::window_workspace(store, inputs, &machine)
                .map(|workspace| workspace.state.clone()),
            window_workspace_id: crate::sidebar_view::window_workspace(store, inputs, &machine)
                .map(|workspace| workspace.workspace_id.to_string()),
            project_workspaces: match (
                crate::sidebar_view::window_workspace(store, inputs, &machine),
                store.loaded(&machine),
            ) {
                (Some(workspace), Some(loaded)) => loaded
                    .projects()
                    .iter()
                    .map(|project| {
                        (
                            project.project_id.clone(),
                            crate::sidebar_view::project_workspace_id(
                                workspace.state,
                                loaded,
                                project,
                            )
                            .to_string(),
                        )
                    })
                    .collect(),
                _ => std::collections::BTreeMap::new(),
            },
            remote_workspaces: match (
                crate::sidebar_view::remote_window_workspace(store, inputs, &machine),
                store.loaded(&machine),
            ) {
                (Some(workspace), Some(loaded)) => Some((
                    workspace.state.clone(),
                    loaded
                        .projects()
                        .iter()
                        .map(|project| {
                            (
                                project.project_id.clone(),
                                (
                                    crate::sidebar_view::workspaces::placed_project_id(
                                        loaded, project,
                                    )
                                    .to_string(),
                                    workspace.project_workspace_id(loaded, project).to_string(),
                                ),
                            )
                        })
                        .collect(),
                )),
                _ => None,
            },
            collections: match side_state.and_then(|side| side.project_collections.as_ref()) {
                Some(state) => CollectionsState::from_wire(state),
                None => inputs
                    .host
                    .stored_project_collections
                    .as_ref()
                    .map(CollectionsState::from_local_json)
                    .unwrap_or_default(),
            },
            collections_of: store
                .machines()
                .filter(|(machine, _)| matches!(machine, MachineId::Remote(_)))
                .filter_map(|(machine, entry)| {
                    let state = entry.side_state().project_collections.as_ref()?;
                    let groups = CollectionsState::from_wire(state);
                    (groups != CollectionsState::default()).then(|| (machine.clone(), groups))
                })
                .collect(),
            server_id: store
                .loaded(&machine)
                .map(|loaded| loaded.server_id.clone())
                .filter(|server_id| !server_id.is_empty()),
            server_ids: store
                .machines()
                .filter_map(|(machine, _)| {
                    let server_id = &store.loaded(machine)?.server_id;
                    (!server_id.is_empty()).then(|| (machine.clone(), server_id.clone()))
                })
                .collect(),
            coordinators_with_inactive_threads,
            sleeps_nothing,
            closes_nothing,
            has_cloud_boxes: !core.cloud_boxes().is_empty(),
            now_ms,
            below: None,
        }
    }

    /// Whether Sleep Inactive (`0`) or Close Inactive (`1`) would leave every session in
    /// `group_id` alone. Snapshot caches compare this per-group so a session flip in one project
    /// never invalidates unrelated groups' menus.
    pub fn group_takes_nothing(&self, group_id: &str) -> (bool, bool) {
        (
            self.sleeps_nothing.contains(group_id),
            self.closes_nothing.contains(group_id),
        )
    }

    /// One number over what `row_actions` (the per-publish row hover buttons) reads from the store
    /// besides the row itself and `SidebarSettings`: only `self.catalog` (this machine's custom
    /// tag catalog). Keeping this separate from [`Self::context_fingerprint`] preserves cached
    /// session rows across HUD/host, Spaces, collections, workspace, server-id and `takes_nothing`
    /// updates.
    pub fn row_context_fingerprint(&self) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        self.catalog.hash(&mut hasher);
        hasher.finish()
    }

    /// One number over what `collection_menu` reads from the store besides the collection itself
    /// and `SidebarSettings`.
    pub fn collection_context_fingerprint(&self) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        self.catalog.hash(&mut hasher);
        self.spaces.hash(&mut hasher);
        self.workspaces.hash(&mut hasher);
        self.window_workspace_id.hash(&mut hasher);
        hasher.finish()
    }

    /// One number over what `more_menu` reads from the store besides `SidebarSettings`, `MenuHost`
    /// and drawn groups/filters.
    pub fn more_menu_context_fingerprint(&self) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        self.label_catalog.hash(&mut hasher);
        self.filter_catalog.hash(&mut hasher);
        self.has_cloud_boxes.hash(&mut hasher);
        for computer in &self.view.computers {
            computer.machine_id.hash(&mut hasher);
            computer.label.hash(&mut hasher);
            computer.connected.hash(&mut hasher);
            computer.hidden.hash(&mut hasher);
            computer
                .hidden_needs_you
                .map(|wait| wait.as_str())
                .hash(&mut hasher);
        }
        hasher.finish()
    }

    /// One number over what project/group menus read from the store besides the group itself,
    /// `SidebarSettings`, `MenuHost`, per-group `group_takes_nothing`, and per-group
    /// `project_can_be_muted`.
    ///
    /// CDXC:Sidebar 2026-12-28 WHY: `server_id` and `server_ids` are read only by lazy session row menus (`clipboard.rs` / `copy.rs`), never by cached project, collection or more menus, and `takes_nothing` is checked per-group (`group_takes_nothing`). Leaving them out stops startup live/remote connections and single-session idle/working flips from evicting every cached menu. `clone_on` machine tab connectivity (`inputs.host.machines`) and the active Space/machine for `AgentChoicePlace::for_group` are hashed here so remote connects and Space switches refresh affected menus accurately.
    pub fn context_fingerprint(&self) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        self.catalog.hash(&mut hasher);
        self.label_catalog.hash(&mut hasher);
        self.filter_catalog.hash(&mut hasher);
        self.spaces.hash(&mut hasher);
        self.collections.hash(&mut hasher);
        self.collections_of.hash(&mut hasher);
        self.workspaces.hash(&mut hasher);
        self.project_workspaces.hash(&mut hasher);
        self.remote_workspaces.hash(&mut hasher);
        self.window_workspace_id.hash(&mut hasher);
        self.view.selected_machine_id.hash(&mut hasher);
        self.view.spaces_enabled.hash(&mut hasher);
        self.view
            .spaces
            .iter()
            .find(|space| space.selected)
            .map(|space| space.id.as_str())
            .hash(&mut hasher);
        if !self.inputs.settings.separate_by_machine {
            for tab in &self.inputs.host.machines {
                tab.machine_id.hash(&mut hasher);
                tab.label.hash(&mut hasher);
                tab.this_computer.hash(&mut hasher);
                tab.is_connected().hash(&mut hasher);
            }
        }
        hasher.finish()
    }

    /// Whether the computer of the project this group is drawn as is out of reach. A project on
    /// several computers draws as one of them, and is not faded while another can be reached.
    pub fn own_computer_is_away(&self, group: &GroupView) -> bool {
        let id = &group.core.group_id;
        self.view
            .project_copies(id)
            .and_then(|copies| copies.iter().find(|copy| copy.group_id == *id))
            .map_or(group.core.is_stale, |copy| !copy.connected)
    }

    /// The group facts every menu of a group and of its rows reads.
    pub fn menu_group(&self, group: &'a GroupView) -> MenuGroup<'a> {
        let core = &group.core;
        MenuGroup {
            group_id: core.group_id.as_str(),
            storage_id: core.storage_id.as_str(),
            title: core.title.as_str(),
            is_remote: core.remote_machine.is_some(),
            remote_machine_name: core
                .remote_machine
                .as_ref()
                .map(|remote| remote.machine_name.as_str()),
            is_stale: self.own_computer_is_away(group),
            // A project group and a user-made group can take a session into a new group.
            //
            // CDXC:ContextMenus 2026-09-20 WHY:
            // Asked of the project row rather than of the group id, which is what
            // `createGpuiRemotePresentationSidebarGroups` does (`project !== undefined`). The id
            // test alone was written for this computer, where a project group always has a row;
            // a remote group whose project the machine did not publish is the case it was never
            // asked about, and a group-id test would offer the item on a group with nothing to put
            // in it.
            //
            // A bot's sessions stay under the bot: Bots lists them flat, with no groups (the bot
            // row's own menu has no New Group, see sidebar_menu/project.rs), so a group made from
            // one would leave Bots for Projects > Other.
            can_create_session_group: core
                .project_context
                .as_ref()
                .is_some_and(|project| project.bot_profile.is_none())
                || is_user_made_group(core.group_id.as_str()),
            // The projection never sets it, so the Focus item never appears.
            can_focus_mode: false,
            project: core.project_context.as_ref(),
            // The projection marks every project group removable; only a remote machine's are not.
            can_remove_project: true,
            git_remote_origin_url: core
                .project_context
                .as_ref()
                .and_then(|project| project.git_remote_origin_url.as_deref()),
            server_id: self.server_id.clone(),
            agent_place: super::AgentChoicePlace::for_group(self.view, group),
        }
    }

    /// The group facts the header's creating actions read: for an entry the one-list sidebar
    /// merged, the copy a session of it last started in (`GroupCore::action_target`), so New
    /// Terminal, Create Agent and the ⋯ menu's Add Worktree, History and the rest run there. The
    /// rest of the menu (fold, hide, Spaces, collections) stays the entry's own.
    pub fn action_menu_group(&self, group: &'a GroupView) -> MenuGroup<'a> {
        let mut menu_group = self.menu_group(group);
        if let Some(target) = &group.core.action_target {
            menu_group.group_id = target.group_id.as_str();
            menu_group.is_stale = group.core.is_stale;
            menu_group.is_remote = target.remote_machine.is_some();
            menu_group.remote_machine_name = target
                .remote_machine
                .as_ref()
                .map(|remote| remote.machine_name.as_str());
            menu_group.project = Some(&target.project_context);
            menu_group.git_remote_origin_url =
                target.project_context.git_remote_origin_url.as_deref();
        }
        menu_group
    }

    /// For a row that another list draws, with these under it.
    pub fn with_rows_below(mut self, below: Option<Vec<Arc<SessionRow>>>) -> Self {
        self.below = below;
        self
    }

    /// The group facts a row's own menus read. Another machine's session in an entry the
    /// one-list sidebar merged (`SessionRow::machine_name`) is that machine's, so its menus offer
    /// what a remote row offers, and no session group of this entry to make or join.
    fn row_menu_group(&self, group: &'a GroupView, row: &'a SessionRow) -> MenuGroup<'a> {
        let mut menu_group = self.menu_group(group);
        menu_group.is_stale = row.is_out_of_reach.unwrap_or(group.core.is_stale);
        // CDXC:ContextMenus 2026-11-12 WHY: a row of another computer drawn in this list (the one
        // list of every computer, a thread under a coordinator here) took the drawn machine's
        // daemon id, so its Copy ID, Copy Link, Copy Details and a drop on a chat box named this
        // computer (`S90:P715t:G39v8` for a session on the Windows computer `S8g`). The ref names
        // the row's own computer; one not loaded yet has no ref, so those rows wait for it.
        if let Some(key) = row.key.as_ref() {
            menu_group.server_id = self.server_ids.get(&key.machine).cloned();
        }
        if let Some(machine_name) = row.machine_name.as_deref() {
            menu_group.is_remote = true;
            menu_group.remote_machine_name = Some(machine_name);
            menu_group.can_create_session_group = false;
        }
        if row.is_autopilot_supervisor {
            menu_group.can_create_session_group = false;
        }
        // A worktree session its parent project lists (`sidebar_view/worktree_fold.rs`) is the
        // worktree project's: its menus act there, and it joins no session group of the parent.
        if let Some(folded) = row.worktree.as_ref().and_then(|worktree| {
            group
                .core
                .folded_worktrees
                .iter()
                .find(|folded| folded.group_id == worktree.group_id)
        }) {
            menu_group.group_id = folded.group_id.as_str();
            menu_group.project = Some(&folded.project_context);
            menu_group.git_remote_origin_url =
                folded.project_context.git_remote_origin_url.as_deref();
            menu_group.can_create_session_group = false;
        }
        menu_group
    }

    /// The hover buttons and the placeholder menu a row publishes.
    pub fn row_actions(&self, group: &GroupView, session: &SessionView) -> SessionActions {
        let menu_group = self.row_menu_group(group, &session.row);
        session::session_hover_actions(&self.session_input(&menu_group, &session.row, &[], None))
    }

    /// The menu of the whole multi-selection when `sidebar_session_id` is one of its rows, `None`
    /// for any other row and below two selected rows. Only the list the user selects in (the
    /// Project sidebar's) holds a selection, so a host asks that list first: every other list
    /// answers with the one row's own menu.
    pub fn selection_menu(&self, sidebar_session_id: &str) -> Option<Vec<MenuItem>> {
        let selected = &self.inputs.ui.selected_session_ids;
        if !selected.iter().any(|id| id == sidebar_session_id) {
            return None;
        }
        self.bulk_menu()
    }

    /// The whole context menu of one row: the bulk menu when the row is part of a multi-selection,
    /// its own menu otherwise. `None` when the list no longer draws the row.
    pub fn row_menu(&self, sidebar_session_id: &str) -> Option<Vec<MenuItem>> {
        let (group, session) = self.find_row(sidebar_session_id)?;
        if let Some(menu) = self.selection_menu(sidebar_session_id) {
            return Some(menu);
        }
        let below: Vec<&SessionRow> = match &self.below {
            Some(below) => below.iter().map(|row| &**row).collect(),
            None => {
                let below = self.rows_below(group, &session.row);
                below.into_iter().map(|session| &*session.row).collect()
            }
        };
        let menu_group = self.row_menu_group(group, &session.row);
        let group_moves = self.group_moves(group, &session.row);
        let mut menu = session::session_menu(&session::SessionMenuInput {
            delete: delete_offer(self.core, &session.row, &menu_group),
            ..self.session_input(&menu_group, &session.row, &below, group_moves.as_ref())
        });
        // A worktree session its parent project lists carries its worktree's Rename and Delete
        // Worktree, since the worktree has no header here (`sidebar_view/worktree_fold.rs`).
        if let Some(worktree) = &session.row.worktree {
            menu.extend(super::project::folded_worktree_rows(
                worktree.group_id.as_str(),
            ));
        }
        Some(menu)
    }

    /// The rows each place of the one session menu holds for this row, for a menu outside the
    /// sidebar (the chat box ⋯; layout.rs). `None` when the list does not draw the row.
    pub fn row_menu_places(
        &self,
        sidebar_session_id: &str,
    ) -> Option<Vec<(&'static str, Vec<MenuItem>)>> {
        let (group, session) = self.find_row(sidebar_session_id)?;
        let menu_group = self.row_menu_group(group, &session.row);
        let group_moves = self.group_moves(group, &session.row);
        Some(session::session_menu_places(&session::SessionMenuInput {
            delete: delete_offer(self.core, &session.row, &menu_group),
            ..self.session_input(&menu_group, &session.row, &[], group_moves.as_ref())
        }))
    }

    /// What the row's Copy ID copies (`[<session title>](<Global Ref>)`), which a session row
    /// dropped on a chat's composer types too. `None` when the list does not draw the row or its
    /// machine's daemon id is not known yet.
    pub fn row_mention(&self, sidebar_session_id: &str) -> Option<String> {
        let (group, session) = self.find_row(sidebar_session_id)?;
        let menu_group = self.row_menu_group(group, &session.row);
        super::clipboard::session_mention_text(&session.row, &menu_group.details())
    }

    /// Resolves one of the focused-session menu commands (Pin / Unpin, Snooze / Unsnooze,
    /// Park / Unpark, Copy Link) using the exact same menu rules as the session context menu.
    pub fn row_focused_action(
        &self,
        sidebar_session_id: &str,
        action: FocusedSessionMenuAction,
    ) -> Option<MenuItem> {
        let (group, session) = self.find_row(sidebar_session_id)?;
        let menu_group = self.row_menu_group(group, &session.row);
        match action {
            FocusedSessionMenuAction::CopyLink => {
                super::copy::copy_link_row(&session.row, &menu_group)
            }
            FocusedSessionMenuAction::Pin
            | FocusedSessionMenuAction::Snooze
            | FocusedSessionMenuAction::Park => {
                let place = match action {
                    FocusedSessionMenuAction::Pin => "pin",
                    FocusedSessionMenuAction::Snooze => "snooze",
                    FocusedSessionMenuAction::Park => "park",
                    FocusedSessionMenuAction::CopyLink => unreachable!(),
                };
                let places = session::session_menu_places(&self.session_input(
                    &menu_group,
                    &session.row,
                    &[],
                    None,
                ));
                places
                    .into_iter()
                    .find(|(id, _)| *id == place)
                    .and_then(|(_, items)| items.into_iter().next())
            }
        }
    }

    /// A card's menu in the Unified sidebar: the row's own menu, ending with Delete Worktree
    /// when the session is in a worktree project, since the Unified sidebar draws no header of
    /// the worktree's own to carry it (`unified_delete_worktree_menu`). A multi-selection's bulk
    /// menu stays as it is.
    pub fn unified_row_menu(&self, sidebar_session_id: &str) -> Option<Vec<MenuItem>> {
        let mut menu = self.row_menu(sidebar_session_id)?;
        let (group, _) = self.find_row(sidebar_session_id)?;
        let bulk = self.selection_menu(sidebar_session_id).is_some();
        let worktree = group
            .core
            .project_context
            .as_ref()
            .is_some_and(|project| project.worktree.is_some());
        if worktree && !bulk {
            menu.extend(super::project::unified_card_delete_worktree(
                group.core.group_id.as_str(),
            ));
        }
        Some(menu)
    }

    /// The submenu behind one hover button of one row.
    pub fn row_hover_submenu(
        &self,
        sidebar_session_id: &str,
        action: HoverAction,
    ) -> Option<Vec<MenuItem>> {
        let (group, session) = self.find_row(sidebar_session_id)?;
        let menu_group = self.row_menu_group(group, &session.row);
        Some(session::session_hover_submenu(
            &self.session_input(&menu_group, &session.row, &[], None),
            action,
        ))
    }

    /// The submenu of one of a row's actions whatever the hover strip shows
    /// (`session::session_action_submenu`). `None` when the list does not draw the row.
    pub fn row_action_submenu(
        &self,
        sidebar_session_id: &str,
        action: HoverAction,
    ) -> Option<Vec<MenuItem>> {
        let (group, session) = self.find_row(sidebar_session_id)?;
        let menu_group = self.row_menu_group(group, &session.row);
        Some(session::session_action_submenu(
            &self.session_input(&menu_group, &session.row, &[], None),
            action,
        ))
    }

    /// The menu a multi-selection carries, or `None` below two selected rows.
    pub fn bulk_menu(&self) -> Option<Vec<MenuItem>> {
        let selected: Vec<&SessionRow> = self
            .inputs
            .ui
            .selected_session_ids
            .iter()
            .filter_map(|session_id| self.find_row(session_id).map(|(_, session)| &*session.row))
            .collect();
        bulk::bulk_menu(&bulk::BulkMenuInput {
            selected: &selected,
            settings: &self.inputs.settings,
            catalog: &self.catalog,
        })
    }

    /// A section heading's context menu, or `None` for a heading that has none (Parked and
    /// Autopilot have one).
    pub fn section_menu(
        &self,
        group: &GroupView,
        section: &crate::sidebar_view::SectionView,
    ) -> Option<Vec<MenuItem>> {
        super::section::section_menu(group, section, self.host.menu_panels)
    }

    /// A project header's context menu, with the buttons the header no longer draws (layout.rs
    /// `project_menu_layout`).
    pub fn project_menu(&self, group: &GroupView) -> Vec<MenuItem> {
        // A chat's own line has the menu of that chat.
        if let Some(lane) = &group.core.lane {
            let lead = lane.lead.as_ref();
            let menu = lead.map(|lead| session::lazy_menu(&lead.row.sidebar_session_id, None));
            return menu.unwrap_or_default();
        }
        let menu_group = self.menu_group(group);
        // The worktrees whose sessions this project lists (`sidebar_view/worktree_fold.rs`) have
        // no header of their own, so their Delete Worktree is here, as on a Unified repository.
        let folded_worktrees: Vec<(String, String)> = group
            .core
            .folded_worktrees
            .iter()
            .map(|folded| {
                let label = match &folded.remote_machine {
                    Some(remote) => format!("{} · {}", folded.label(), remote.machine_name),
                    None => folded.label().to_string(),
                };
                (label, folded.group_id.clone())
            })
            .collect();
        let project_spaces = self.spaces_of_workspace(
            group
                .core
                .project_context
                .as_ref()
                .and_then(|context| self.project_workspaces.get(&context.project_id))
                .map(String::as_str),
        );
        let (sleeps_nothing, closes_nothing) =
            self.group_takes_nothing(group.core.group_id.as_str());
        let no_groups = CollectionsState::default();
        project::project_menu(&project::ProjectMenuInput {
            sleeps_nothing,
            closes_nothing,
            header: header::project_header_rows(
                &self.action_menu_group(group),
                &self.inputs.settings,
                self.host,
            ),
            folded_worktrees: &folded_worktrees,
            group: &menu_group,
            sessions: &group.core.sessions,
            collection_id: group.collection_id.as_deref(),
            collections: match &group.core.remote_machine {
                Some(remote) => {
                    let machine = MachineId::Remote(remote.machine_id.clone());
                    self.collections_of.get(&machine).unwrap_or(&no_groups)
                }
                None => &self.collections,
            },
            spaces: project_spaces.as_deref(),
            hidden_group: self
                .inputs
                .ui
                .hidden_items
                .hides_group(&group.core.group_id),
            mutes: self.project_can_be_muted(&group.core.group_id),
            open_targets: &self.host.open_targets,
            clone_on: super::clone_on::clone_on_menu(group, self.inputs),
            close_group_id: shown_copy_group_id(group),
            computers: super::computers::project_computers_menu(
                &group.core.group_id,
                &group.core.machine_names,
                &self.view.computers,
            ),
            workspace: self.workspaces.as_ref().and_then(|workspaces| {
                let project_id = group.core.project_context.as_ref()?.project_id.as_str();
                Some((
                    workspaces,
                    self.project_workspaces.get(project_id)?.as_str(),
                ))
            }),
            remote_workspace: self.remote_workspaces.as_ref().and_then(
                |(state, project_workspaces)| {
                    let remote = group.core.remote_machine.as_ref()?;
                    let (placed_project_id, workspace_id) =
                        project_workspaces.get(remote.project_id.as_deref()?)?;
                    Some(project::RemoteProjectWorkspace {
                        state,
                        machine_id: remote.machine_id.as_str(),
                        project_id: placed_project_id.as_str(),
                        workspace_id: workspace_id.as_str(),
                    })
                },
            ),
        })
    }

    /// A project header's buttons: the ⋯ menu, the last-used agent and the agent picker.
    ///
    /// CDXC:Sidebar 2026-10-08 DECISION:
    /// User (for the phone, applied to the desktop header too): keep only the agent picker and New agent on the project row and move the other buttons into the 3-dots menu. The ⋯ button opens the same menu as a right click.
    pub fn header_actions(&self, group: &GroupView) -> Vec<MenuItem> {
        let (has_more, mut actions) = self.header_actions_without_more(group);
        if has_more {
            actions.insert(
                0,
                MenuItem {
                    label: Some("More".to_string()),
                    icon: Some("dots".to_string()),
                    children: Some(self.project_menu(group)),
                    ..MenuItem::default()
                },
            );
        }
        actions
    }

    /// The project header's buttons other than the leading ⋯ ("More") menu, plus whether that
    /// button should be prepended with [`Self::project_menu`] as its `children`. Lets snapshot
    /// builders serialize `project_menu(group)` once and reuse its JSON for both the project
    /// context menu and the header ⋯ button.
    pub fn header_actions_without_more(&self, group: &GroupView) -> (bool, Vec<MenuItem>) {
        if group.core.lane.is_some() {
            return (false, Vec::new());
        }
        let menu_group = self.action_menu_group(group);
        let actions = header::project_header_actions(&menu_group, &self.inputs.settings, self.host);
        let has_more =
            !header::project_header_menu_rows(&menu_group, &self.inputs.settings, self.host)
                .is_empty();
        (has_more, actions)
    }

    /// A collection's context menu.
    pub fn collection_menu(&self, collection: &CollectionView) -> Vec<MenuItem> {
        let own_spaces = self.spaces_of_workspace(None);
        let sessions: Vec<&SessionView> =
            crate::sidebar_view::collection_groups(&self.view.groups, &collection.group_ids)
                .flat_map(|group| group.core.sessions.iter())
                .collect();
        collection::collection_menu(&collection::CollectionMenuInput {
            collection_id: collection.collection_id.as_str(),
            color: collection.color.as_str(),
            sessions: &sessions,
            hidden: self
                .inputs
                .ui
                .hidden_items
                .hides_collection(&collection.storage_id),
            tag_list_items: &self.inputs.settings.tag_list_items,
            session_tags_enabled: self.inputs.settings.session_tags_enabled,
            catalog: &self.catalog,
            spaces: own_spaces.as_deref(),
        })
    }

    /// The Spaces a project or group may move into: those of its own workspace (`workspace_id`,
    /// `None` = the window's), never another workspace's Spaces the row shows too
    /// (CDXC:Workspaces 2026-11-26 in gx-protocol side_state.rs). Every Space while nothing is
    /// joined or this machine has no workspaces.
    fn spaces_of_workspace(
        &self,
        workspace_id: Option<&str>,
    ) -> Option<std::borrow::Cow<'_, SpacesState>> {
        let spaces = self.spaces.as_ref()?;
        let (Some(state), Some(window)) = (&self.workspaces, self.window_workspace_id.as_deref())
        else {
            return Some(std::borrow::Cow::Borrowed(spaces));
        };
        let wanted = workspace_id.map_or(window, |id| state.resolve(Some(id)));
        if spaces
            .spaces
            .values()
            .all(|space| state.resolve(space.workspace_id.as_deref()) == wanted)
        {
            return Some(std::borrow::Cow::Borrowed(spaces));
        }
        let mut kept = spaces.clone();
        kept.spaces
            .retain(|_, space| state.resolve(space.workspace_id.as_deref()) == wanted);
        kept.order.retain(|id| kept.spaces.contains_key(id));
        Some(std::borrow::Cow::Owned(kept))
    }

    /// The sidebar's own "more" menu.
    pub fn more_menu(&self) -> Vec<MenuItem> {
        self.more_menu_over(false)
    }

    /// That menu while the sidebar lists Ghostex Flow's lanes.
    pub fn lanes_more_menu(&self) -> Vec<MenuItem> {
        self.more_menu_over(true)
    }

    fn more_menu_over(&self, lanes: bool) -> Vec<MenuItem> {
        let drawn = crate::sidebar_view::foldable_project_ids(self.view.groups.iter());
        navigation::more_menu(&navigation::MoreMenuInput {
            ui: &self.inputs.ui,
            settings: &self.inputs.settings,
            catalog: &self.label_catalog,
            filter_catalog: &self.filter_catalog,
            host: self.host,
            drawn_project_group_ids: &drawn,
            // Asked of the registry, not the drawn rows: another ticked filter may be hiding them.
            cloud_box_rows: self.has_cloud_boxes,
            computers: &self.view.computers,
            lanes,
        })
    }

    fn session_input<'b>(
        &'b self,
        group: &'b MenuGroup<'b>,
        row: &'b SessionRow,
        below: &'b [&'b SessionRow],
        group_moves: Option<&'b session::SessionGroupMoves>,
    ) -> session::SessionMenuInput<'b> {
        session::SessionMenuInput {
            row,
            group,
            settings: &self.inputs.settings,
            catalog: &self.catalog,
            below,
            has_inactive_threads: row.is_coordinator
                && row
                    .key
                    .as_ref()
                    .is_some_and(|key| self.coordinators_with_inactive_threads.contains(key)),
            has_other_computers: self.inputs.host.machines.iter().any(|tab| {
                tab.machine_id != crate::LOCAL_MACHINE_ID && tab.fed && !tab.this_computer
            }),
            grok_accounts: self.host.grok_accounts(group.group_id),
            now_ms: self.now_ms,
            group_moves,
            delete: None,
        }
    }

    /// Where Move to Group can send this row: the user-made groups of its project that the list
    /// draws, and the project's own list. `None` for a row outside a project and its user-made
    /// groups (a bot's sessions).
    fn group_moves(
        &self,
        current: &GroupView,
        row: &SessionRow,
    ) -> Option<session::SessionGroupMoves> {
        // Move to project's list stands on its own: a row offers it even where Move to Group has
        // nothing to offer.
        let projects = self.project_moves(row);
        let from_no_project = row.key.as_ref().is_some_and(|key| {
            let loaded = self.core.presentation().loaded(&key.machine);
            let from = loaded.and_then(|loaded| loaded.project(&key.project_id));
            from.is_some_and(|project| project.is_no_project)
        });
        let only_projects = |projects: Vec<session::SessionProjectTarget>| {
            (!projects.is_empty()).then(|| session::SessionGroupMoves {
                project_list_id: current.core.group_id.clone(),
                groups: Vec::new(),
                projects,
                from_no_project,
            })
        };
        let Some(project) = row.key.as_ref().map(|key| key.project_key()) else {
            return only_projects(projects);
        };
        let project_list_id = project.to_sidebar_group_id();
        let current_id = current.core.group_id.as_str();
        let of_project = |group_id: &str| {
            parse_workspace_subgroup_id(group_id).is_some_and(|(owner, _)| owner == project)
        };
        if current_id != project_list_id && !of_project(current_id) {
            return only_projects(projects);
        }
        let groups = self
            .view
            .groups
            .iter()
            .filter(|group| of_project(&group.core.group_id))
            .map(|group| session::SessionGroupTarget {
                group_id: group.core.group_id.clone(),
                title: group.core.title.clone(),
                is_current: group.core.group_id == current_id,
            })
            .collect();
        Some(session::SessionGroupMoves {
            project_list_id,
            groups,
            projects,
            from_no_project,
        })
    }

    /// Where Move to project can take this chat: the projects of its own computer, whichever Space
    /// they are in, without the one it is in, No project, Ghostex AI (the home), bots, GBots,
    /// worktrees and hidden ones, as that computer's own project ids. A session without a
    /// conversation to carry has none, and a coordinator and its threads belong to their tree.
    ///
    /// CDXC:Projects 2026-12-01 WHY: the one No project group (merged.rs `is_one_no_project_entry`)
    /// lists every computer's chats under this computer's group, so the computer is the row's, not
    /// the group's.
    /// CDXC:Projects 2026-12-24 WHY: they are read from the store and not from the drawn list, which holds the picked Space alone, and at Home that is no project at all.
    fn project_moves(&self, row: &SessionRow) -> Vec<session::SessionProjectTarget> {
        let targets = || {
            let key = row.key.as_ref()?;
            let store = self.core.presentation();
            let loaded = store.loaded(&key.machine)?;
            let from = loaded.project(&key.project_id)?;
            let takes_part = |project: &PresentationProject| {
                !project.is_home
                    && !project.is_help_home
                    && !project.autopilot_supervisor_project
                    && project.bot_profile.is_none()
                    && project.gbots_bot.is_none()
                    && project.project_id != QUICK_AUTOMATIONS_PROJECT_ID
            };
            if !from.is_no_project {
                let session = store.session(key)?;
                let is_chat = session.agent_id.as_deref();
                let is_chat = is_chat.is_some_and(|agent| !agent.trim().is_empty());
                let in_a_tree = session.coordinator_role.as_deref() == Some("coordinator")
                    || session.coordinator_session_id.is_some();
                if !takes_part(from) || !is_chat || session.is_draft || in_a_tree {
                    return None;
                }
            }
            let workspace = self.window_workspace_id.as_ref();
            let workspace = workspace.filter(|_| key.machine.is_local());
            let listed = |project: &&PresentationProject| {
                let own = ProjectKey {
                    machine: key.machine.clone(),
                    project_id: project.project_id.clone(),
                };
                let of_workspace = self.project_workspaces.get(&project.project_id);
                takes_part(project)
                    && !project.is_no_project
                    && project.worktree.is_none()
                    && project.project_id != key.project_id
                    && workspace.is_none_or(|open| of_workspace.is_none_or(|own| own == open))
                    && !(self.inputs.ui.hidden_items).hides_group(&own.to_sidebar_group_id())
            };
            let projects = loaded.projects().iter().filter(listed);
            Some(
                projects
                    .map(|project| session::SessionProjectTarget {
                        project_id: project.project_id.clone(),
                        name: project.title.clone(),
                        path: project.path.clone().unwrap_or_default(),
                    })
                    .collect(),
            )
        };
        targets().unwrap_or_default()
    }

    fn find_row(&self, sidebar_session_id: &str) -> Option<(&'a GroupView, &'a SessionView)> {
        self.view.groups.iter().find_map(|group| {
            // A chat's own line has that chat in its header.
            let lead = group.core.lane.iter().flat_map(|lane| &lane.lead);
            (group.core.sessions.iter())
                .chain(lead)
                .find(|session| session.row.sidebar_session_id == sidebar_session_id)
                .map(|session| (group, session))
        })
    }

    /// [`Self::rows_below`] for a menu that another list builds (`with_rows_below`).
    pub fn rows_drawn_below(&self, sidebar_session_id: &str) -> Option<Vec<Arc<SessionRow>>> {
        let (group, session) = self.find_row(sidebar_session_id)?;
        let below = self.rows_below(group, &session.row).into_iter();
        Some(below.map(|session| session.row.clone()).collect())
    }

    /// The rows drawn under this one in its group, which is what Sleep Below and Close Below
    /// target. A row inside a collapsed section is not drawn and is not below anything.
    fn rows_below(&self, group: &'a GroupView, row: &SessionRow) -> Vec<&'a SessionView> {
        let visible: BTreeSet<&str> = group
            .core
            .sections
            .iter()
            .filter(|section| !section.collapsed)
            .flat_map(|section| section.session_ids.iter().map(String::as_str))
            .collect();
        let drawn: Vec<&SessionView> = group
            .core
            .sessions
            .iter()
            .filter(|session| visible.contains(session.row.sidebar_session_id.as_str()))
            .collect();
        match drawn
            .iter()
            .position(|session| session.row.sidebar_session_id == row.sidebar_session_id)
        {
            Some(index) => drawn[index + 1..].to_vec(),
            None => Vec::new(),
        }
    }
}

/// Whether a sidebar group id is a user-made session group, which has no project row of its own
/// and can still take a session into a new group.
fn is_user_made_group(group_id: &str) -> bool {
    group_id.starts_with("gpui-wsg:")
}

/// A project's own group id, or its shown copy's while the computer it is drawn as is hidden.
fn shown_copy_group_id(group: &GroupView) -> &str {
    let core = &group.core;
    let own = (core.remote_machine.as_ref())
        .map_or(crate::LOCAL_MACHINE_ID, |remote| remote.machine_id.as_str());
    let hidden = (core.machine_names.iter())
        .any(|chip| chip.machine_id == own && (chip.hidden || chip.left_out));
    (core.action_target.as_ref())
        .filter(|_| hidden)
        .map_or(core.group_id.as_str(), |target| target.group_id.as_str())
}
