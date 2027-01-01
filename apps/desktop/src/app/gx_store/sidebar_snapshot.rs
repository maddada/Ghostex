//! The Rust sidebar list in the shape the renderer draws.
//!
//! CDXC:Sidebar 2026-09-20 WHY:
//! The renderer reads one list, and this milestone moves where that list comes from without
//! rewriting the thirty files that draw it. Every value the list itself decides (which groups,
//! which rows, their order, sections, titles, tooltips, labels, counts, collapse and focus flags)
//! is the store's view model, and since M4c so are the menus, the hover buttons, the header
//! buttons, the more menu and the agent artwork (`sidebar_menus.rs`).
//!
//! CDXC:Sidebar 2026-09-21 WHY:
//! Nothing here is taken from the old projection's publish any more (M4d part 2 step 3). What the
//! view model does not decide now has a Rust owner named at the call site
//! (`gx_store_install_sidebar_list`): the HUD is the runtime facts holder's (composed in
//! gx_store/hud/), the reveal is the newest request held there or from the titlebar, the rename is the store's pending
//! collection rename, the two hotkey labels are the hotkey settings formatted here, and a machine
//! tab's sanitized failure message is this app's own connect state. The daemon revision and the
//! project facts the publish carried beside the store's (`canRemoveProject`, the editor identity,
//! the theme) are gone rather than carried: no renderer file reads one.
//!
//! M4d moved the machine tabs, their connection state and their counts, a group's `isStale` and
//! its remote machine context into the view model, so a remote machine's list is drawn from the
//! store exactly as this computer's is. Since remote focus part 2 step 2 that includes the two
//! marks a remote row draws from focus: the store's core focus owns the remote row, so the carry
//! from the publish (`remote_row_focus`) is gone.

use std::collections::HashMap;
use std::sync::Arc;

use ghostex_gx_core::{
    CollectionView, GroupCore, GroupView, LOCAL_MACHINE_ID, MachineLauncher, MenuHost, SessionView,
    SidebarHiddenItems, SidebarMenus, SidebarSettings, SidebarView, TagPresentation,
    colored_agent_logo, menu_to_json,
};
use serde_json::{Map, Value, json};

use crate::app::native_sidebar::model::{
    NativeSidebarCollection, NativeSidebarGroup, NativeSidebarMachine, NativeSidebarOrderItem,
    NativeSidebarRenameRequest, NativeSidebarRevealRequest, NativeSidebarSection,
    NativeSidebarSession, NativeSidebarSnapshot,
};

/// What a cached session element was built from, so a focus change rebuilds two rows rather than
/// two hundred.
///
/// CDXC:Sidebar 2026-09-20 WHY:
/// The two sources are held rather than compared by address. This cache is kept between installs,
/// so an entry can outlive the row it was built from, and a freed allocation whose address is
/// handed to the next row would make a stale element compare equal. Holding the two `Arc`s is what
/// makes `Arc::ptr_eq` a real answer: the allocation cannot be freed while the cache holds it, so
/// no other row can ever be given its address.
struct CachedRow {
    row: Arc<ghostex_gx_core::SessionRow>,
    /// Whether the containing group belongs to a remote machine (`MenuGroup::is_remote`).
    is_remote: bool,
    is_focused: bool,
    is_visible: bool,
    is_multi_selected: bool,
    /// The one menu input that moves on its own: a snooze ends without the row changing, and the
    /// hover button turns from Unsnooze back into Snooze.
    is_snoozed: bool,
    timer_label: Option<String>,
    last_interaction_label: Option<String>,
    /// The coordinator tree moves without the row changing: a thread of it starts working, or the
    /// user folds it.
    nesting: ghostex_gx_core::RowNesting,
    /// A thread drawn apart from its coordinator's tree names that coordinator, which can be
    /// renamed without the row changing.
    thread_of: Option<String>,
    /// Main Hub per-computer fold chip (`MachineFold::Lead` / `Child`).
    machine_fold: Option<ghostex_gx_core::MachineFold>,
    element: Arc<NativeSidebarSession>,
}

impl CachedRow {
    fn matches(
        &self,
        group: &GroupView,
        session: &SessionView,
        focus: (bool, bool),
        is_snoozed: bool,
        timer_label: &Option<String>,
        last_interaction_label: &Option<String>,
    ) -> bool {
        Arc::ptr_eq(&self.row, &session.row)
            && self.is_remote == group.core.remote_machine.is_some()
            && self.is_snoozed == is_snoozed
            && (self.is_focused, self.is_visible) == focus
            && self.is_multi_selected == session.is_multi_selected
            && self.timer_label == *timer_label
            && self.last_interaction_label == *last_interaction_label
            && self.nesting == session.nesting
            && self.thread_of == session.thread_of
            && self.machine_fold == session.machine_fold
    }
}

/// A group's menu and header buttons, kept until one of their inputs moves.
///
/// CDXC:Sidebar 2026-09-20 WHY:
/// A project menu is about fifteen rows and its header buttons carry the agent launcher, whose
/// items each hold a logo data URL of up to eight kilobytes. Rebuilding both for thirty-five
/// groups on every install was more than half the install's time and a few hundred kilobytes of
/// JSON, for groups whose inputs had not moved. The `GroupCore` is held rather than compared by
/// address, for the same reason `CachedRow` holds its row: an entry outlives the group it was
/// built from, and a freed allocation's address handed to the next group would compare equal.
struct CachedGroupMenus {
    core: Arc<GroupCore>,
    /// The collection a project belongs to decides its Add to Group ticks, and it is not part of
    /// `GroupCore`.
    collection_id: Option<String>,
    /// The resolved project id from `GroupView::space_project` read by
    /// `AgentChoicePlace::for_group`, which sits outside `GroupCore`.
    space_project_key: Option<String>,
    /// Whether this project group is currently hidden (`hidden_items.hides_group`).
    hidden_group: bool,
    /// Whether this group's computer supports muting (`SidebarMenus::project_can_be_muted`).
    mutes: bool,
    /// `SidebarMenus::own_computer_is_away`, which a project on several computers can change without
    /// its core moving.
    own_computer_is_away: bool,
    /// Per-group `(sleeps_nothing, closes_nothing)` from `SidebarMenus::group_takes_nothing`, so
    /// an idle/working flip in one project only rebuilds that project's menu.
    takes_nothing: (bool, bool),
    /// The remote computer's launcher HUD for this group's action target (when remote), so a
    /// remote HUD arrival only rebuilds that computer's groups.
    remote_launcher: Option<MachineLauncher>,
    menu: Arc<Value>,
    header_actions: Arc<Vec<Value>>,
}

/// A collection's menu, kept until the collection or one of its groups moves.
///
/// CDXC:Sidebar 2026-09-20 WHY:
/// The Tag Sessions page builds one batch command per enabled tag over every agent session of the
/// collection, so a collection of sixty sessions and fourteen tags is over eight hundred command
/// objects, and Close All Sessions is a list of every id. Rebuilding that per install was the
/// most expensive thing in the build after the group menus.
struct CachedCollectionMenu {
    /// The groups the collection draws, held so `Arc::ptr_eq` stays a real answer.
    cores: Vec<Arc<GroupCore>>,
    /// Everything of the collection itself the menu reads.
    identity: (String, String, Vec<String>, bool),
    menu: Arc<Value>,
}

/// The more menu, kept until what it reads moves. It is one panel, but it walks the tag list and
/// every drawn group.
struct CachedMoreMenu {
    /// The drawn project group ids, whether any of them is expanded, Show Hidden, local-tab flag,
    /// ticked filters, and the More-menu store context fingerprint.
    identity: (u64, bool, bool, bool, Vec<String>, u64),
    settings: SidebarSettings,
    host: MenuHost,
    menu: Value,
}

/// Shared key for cached session rows (`cache.rows`): only `SidebarSettings` and this machine's
/// custom tag catalog (`row_context_fingerprint`). Keeping this separate from [`GroupMenuKey`]
/// prevents HUD/host, Spaces, collections, workspaces, hidden-items, server-id and `takes_nothing`
/// updates from evicting thousands of unchanged session rows.
///
/// CDXC:Sidebar 2026-12-28 WHY: Previously a single `MenuKey` controlled rows, groups, collections and the more menu together, so every startup wave (`lastSeen` -> `live`, remote HUD `remote_launchers`, `server_ids`) and every live idle/working session flip (`takes_nothing`) flushed and rebuilt every cached row and group menu on the UI thread. Splitting row, group, collection and more-menu keys keeps unchanged rows and unrelated groups cached across those updates while preserving exact output.
#[derive(Clone, PartialEq)]
struct RowCacheKey {
    settings: SidebarSettings,
    row_context: u64,
}

/// Shared key for cached project/group menus (`cache.groups`). Per-group inputs (`hidden_group`,
/// `takes_nothing`, and `remote_launcher`) are checked directly on [`CachedGroupMenus`].
#[derive(Clone)]
struct GroupMenuKey {
    settings: SidebarSettings,
    host: MenuHost,
    context: u64,
}

impl GroupMenuKey {
    fn matches(&self, settings: &SidebarSettings, host: &MenuHost, context: u64) -> bool {
        self.context == context && self.settings == *settings && self.host.eq_group_shared(host)
    }
}

/// Shared key for cached collection menus (`cache.collections`), which depend on neither
/// `MenuHost` nor `takes_nothing`.
#[derive(Clone, PartialEq)]
struct CollectionMenuKey {
    settings: SidebarSettings,
    context: u64,
}

/// Retired snapshot cache entries (`CachedRow` / `CachedGroupMenus` holding `Arc<GroupCore>` and
/// menu JSON) returned directly from snapshot builders so desktop callers can drop them on a
/// background thread without any retained queue that a caller could forget to drain.
#[derive(Default)]
pub(super) struct RetiredSnapshotCache {
    #[allow(dead_code)]
    rows: HashMap<String, CachedRow>,
    #[allow(dead_code)]
    groups: HashMap<String, CachedGroupMenus>,
    #[allow(dead_code)]
    collections: HashMap<String, CachedCollectionMenu>,
    #[allow(dead_code)]
    more_menu: Option<CachedMoreMenu>,
}

const _: fn() = || {
    fn assert_send_static<T: Send + 'static>() {}
    assert_send_static::<RetiredSnapshotCache>();
};

/// Keeps the built rows and menus between publishes.
#[derive(Default)]
pub(super) struct SnapshotCache {
    rows: HashMap<String, CachedRow>,
    groups: HashMap<String, CachedGroupMenus>,
    collections: HashMap<String, CachedCollectionMenu>,
    more_menu: Option<CachedMoreMenu>,
    row_key: Option<RowCacheKey>,
    group_key: Option<GroupMenuKey>,
    collection_key: Option<CollectionMenuKey>,
    /// Where the newest install's time went, and how much of it the caches saved.
    pub(super) phases: InstallPhases,
}

/// Per-phase microseconds and cache hits of one install, so a rise in `installUs` says which part
/// of the build it came from rather than inviting a guess.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct InstallPhases {
    /// Reading the two client-storage values the menus need, behind its own one-second cache.
    /// Measured and written by the caller, because it runs before the build and the build resets
    /// these.
    pub(super) host_us: u64,
    pub(super) key_us: u64,
    /// The rows of every group, summed.
    ///
    /// CDXC:Sidebar 2026-09-20 WHY:
    /// Assigned here rather than left at zero, which is what it was: nothing ever wrote it, and
    /// `groups_us` is computed by subtracting it, so every install this milestone measured
    /// reported the whole rows-and-groups phase as the GROUP phase and the row phase as free. A
    /// rise in `groupsUs` then read as "a group menu was rebuilt" when the rows underneath it were
    /// the cost. That is the fourth diagnostic in this port to be wrong in the direction of
    /// looking fine.
    pub(super) rows_us: u64,
    pub(super) groups_us: u64,
    pub(super) collections_us: u64,
    pub(super) more_menu_us: u64,
    pub(super) tail_us: u64,
    pub(super) rows_built: u64,
    pub(super) rows_reused: u64,
    pub(super) groups_built: u64,
    pub(super) groups_reused: u64,
    pub(super) collections_built: u64,
    pub(super) collections_reused: u64,
    pub(super) more_menu_built: bool,
    /// The shared key every cached menu hangs off was unchanged, so nothing was dropped wholesale.
    /// False is the expensive case: every row, group and collection menu is rebuilt.
    pub(super) key_reused: bool,
    /// Why a group menu was rebuilt: it had no entry, its `GroupCore` moved (the view model
    /// rebuilt the group), or only the collection it is drawn in moved.
    pub(super) groups_missing: u64,
    pub(super) groups_core_moved: u64,
    pub(super) groups_collection_moved: u64,
}

impl SnapshotCache {
    /// Rebuilds the rows whose drawn time reads differently now, keeping everything else.
    ///
    /// CDXC:Sidebar 2026-09-20 WHY:
    /// A clock wake changes at most a handful of label strings on rows the installed list already
    /// holds; it changes no order, no section, no menu and no group. Servicing one through
    /// `snapshot_from_view` rebuilt the whole list, and the live run measured ninety-three of a
    /// hundred and twenty-eight installs coming from a wake, which is a fifth of a second of main
    /// thread per minute spent on relative times on an idle sidebar. A row is a copy of its
    /// element with two strings replaced, and the list it sits in is otherwise shared.
    ///
    /// Returns nothing when no drawn time moved, which is what tells the caller to install
    /// nothing at all.
    pub(super) fn relabelled_rows(
        &mut self,
        view: &SidebarView,
        now_ms: u64,
    ) -> Vec<(String, Arc<NativeSidebarSession>)> {
        let mut moved: Vec<(String, Arc<NativeSidebarSession>)> = Vec::new();
        for session in view
            .groups
            .iter()
            .flat_map(|group| group.core.sessions.iter())
        {
            let row = &session.row;
            let timer_label = row.timer_label(now_ms);
            let last_interaction_label = row.last_interaction_label(now_ms);
            let Some(cached) = self.rows.get_mut(&row.sidebar_session_id) else {
                continue;
            };
            if cached.timer_label == timer_label
                && cached.last_interaction_label == last_interaction_label
            {
                continue;
            }
            let mut next = (*cached.element).clone();
            insert_optional(&mut next.details, "timerLabel", timer_label.clone());
            insert_optional(
                &mut next.details,
                "lastInteractionLabel",
                last_interaction_label.clone(),
            );
            let next = Arc::new(next);
            cached.timer_label = timer_label;
            cached.last_interaction_label = last_interaction_label;
            cached.element = next.clone();
            moved.push((row.sidebar_session_id.clone(), next));
        }
        moved
    }
}

/// Everything one install needs besides the view and the cache.
pub(super) struct SnapshotInput<'a> {
    pub(super) menus: &'a SidebarMenus<'a>,
    /// The sidebar HUD, from the runtime facts holder (composed in gx_store/hud/).
    pub(super) hud: &'a std::sync::Arc<Value>,
    /// The collection whose inline rename the renderer opens next, and the row it scrolls to.
    pub(super) rename_request: Option<NativeSidebarRenameRequest>,
    pub(super) reveal_request: Option<NativeSidebarRevealRequest>,
    /// The two hotkey labels the empty state and the Commands row draw.
    pub(super) search_shortcut: Option<String>,
    pub(super) commands_shortcut: Option<String>,
    pub(super) settings: &'a SidebarSettings,
    pub(super) hidden_items: &'a SidebarHiddenItems,
    pub(super) host: &'a MenuHost,
    /// What the more menu reads beyond the shared key.
    pub(super) collapsed_groups: &'a std::collections::BTreeSet<String>,
    pub(super) show_hidden: bool,
    pub(super) selected_tag_filters: &'a [String],
    /// The clock the time labels are formatted against.
    pub(super) now_ms: u64,
}

/// Builds only the `groups` (and their rows) from a view and cache, skipping collections,
/// more-menu, spaces, machines and chiefs. Used by Unified sidebar lanes, which discard everything
/// outside `groups`.
pub(super) fn snapshot_groups_from_view(
    view: &SidebarView,
    input: &SnapshotInput<'_>,
    cache: &mut SnapshotCache,
) -> (Vec<NativeSidebarGroup>, Option<RetiredSnapshotCache>) {
    let SnapshotInput { menus, now_ms, .. } = *input;

    let started = web_time::Instant::now();
    cache.phases = InstallPhases::default();
    let row_context = menus.row_context_fingerprint();
    let same_row_key = cache
        .row_key
        .as_ref()
        .is_some_and(|key| key.row_context == row_context && key.settings == *input.settings);
    let group_context = menus.context_fingerprint();
    let same_group_key = cache
        .group_key
        .as_ref()
        .is_some_and(|key| key.matches(input.settings, input.host, group_context));
    cache.phases.key_reused = same_row_key && same_group_key;
    let mut retired = RetiredSnapshotCache::default();
    if !same_row_key {
        cache.row_key = Some(RowCacheKey {
            settings: input.settings.clone(),
            row_context,
        });
        #[cfg(not(ghostex_web))]
        {
            retired.rows = std::mem::take(&mut cache.rows);
        }
        #[cfg(ghostex_web)]
        cache.rows.clear();
    }
    if !same_group_key {
        cache.group_key = Some(GroupMenuKey {
            settings: input.settings.clone(),
            host: input.host.clone(),
            context: group_context,
        });
        #[cfg(not(ghostex_web))]
        {
            retired.groups = std::mem::take(&mut cache.groups);
        }
        #[cfg(ghostex_web)]
        cache.groups.clear();
    }
    let retired = (!retired.rows.is_empty()
        || !retired.groups.is_empty()
        || !retired.collections.is_empty()
        || retired.more_menu.is_some())
    .then_some(retired);
    cache.phases.key_us = started.elapsed().as_micros() as u64;
    let phase = web_time::Instant::now();
    let mut used: std::collections::HashSet<String> = std::collections::HashSet::new();
    let groups: Vec<NativeSidebarGroup> = view
        .groups
        .iter()
        .map(|group| {
            let rows_started = web_time::Instant::now();
            let sessions = group
                .core
                .sessions
                .iter()
                .map(|session| {
                    used.insert(session.row.sidebar_session_id.clone());
                    let focus = (session.is_focused, session.is_visible);
                    session_element(group, session, focus, menus, cache, now_ms)
                })
                .collect();
            let rows_us = rows_started.elapsed().as_micros() as u64;
            let built = native_group(group, input, menus, sessions, cache);
            cache.phases.rows_us += rows_us;
            built
        })
        .collect();
    cache
        .rows
        .retain(|session_id, _| used.contains(session_id.as_str()));
    let drawn: std::collections::HashSet<&str> = view
        .groups
        .iter()
        .map(|group| group.core.group_id.as_str())
        .collect();
    cache
        .groups
        .retain(|group_id, _| drawn.contains(group_id.as_str()));
    cache.phases.groups_us =
        (phase.elapsed().as_micros() as u64).saturating_sub(cache.phases.rows_us);
    (groups, retired)
}

/// Builds the list the renderer draws from the view model and the menus, returning any retired
/// cache maps evicted by a menu-key rotation so the caller can drop them off the UI main thread.
pub(super) fn snapshot_from_view(
    view: &SidebarView,
    input: &SnapshotInput<'_>,
    cache: &mut SnapshotCache,
) -> (NativeSidebarSnapshot, Option<RetiredSnapshotCache>) {
    let (groups, mut retired) = snapshot_groups_from_view(view, input, cache);
    let menus = input.menus;
    let phase = web_time::Instant::now();
    let collection_context = menus.collection_context_fingerprint();
    let same_collection_key = cache
        .collection_key
        .as_ref()
        .is_some_and(|key| key.context == collection_context && key.settings == *input.settings);
    if !same_collection_key {
        cache.collection_key = Some(CollectionMenuKey {
            settings: input.settings.clone(),
            context: collection_context,
        });
        #[cfg(not(ghostex_web))]
        {
            let old_collections = std::mem::take(&mut cache.collections);
            if !old_collections.is_empty() {
                retired
                    .get_or_insert_with(RetiredSnapshotCache::default)
                    .collections = old_collections;
            }
        }
        #[cfg(ghostex_web)]
        cache.collections.clear();
    }
    let collections: Vec<NativeSidebarCollection> = view
        .collections
        .iter()
        .map(|collection| native_collection(collection, view, input, menus, cache))
        .collect();
    let drawn_collections: std::collections::HashSet<&str> = view
        .collections
        .iter()
        .map(|collection| collection.collection_id.as_str())
        .collect();
    cache
        .collections
        .retain(|collection_id, _| drawn_collections.contains(collection_id.as_str()));
    cache.phases.collections_us = phase.elapsed().as_micros() as u64;
    let phase = web_time::Instant::now();
    let more_menu = more_menu(view, input, menus, cache);
    cache.phases.more_menu_us = phase.elapsed().as_micros() as u64;
    let phase = web_time::Instant::now();

    let snapshot = NativeSidebarSnapshot {
        scroll_scope: view.scroll_scope.clone(),
        rename_request: input.rename_request.clone(),
        reveal_request: input.reveal_request.clone(),
        empty_state: json!({
            "loading": view.empty_state.loading,
            "error": view.empty_state.error,
            "canAddProject": view.empty_state.can_add_project,
            "copy": view.empty_state.copy,
            "detail": view.empty_state.detail,
            "actionLabel": view.empty_state.action_label,
            "clearTagFilters": view.empty_state.clear_tag_filters,
        }),
        machine_notice: view.machine_notice.clone(),
        computers_left_out: computers_left_out(view),
        show_all_projects_row: view.show_all_projects_row,
        hud: std::sync::Arc::clone(input.hud),
        groups,
        selected_machine_id: view.selected_machine_id.clone(),
        machines: view
            .machines
            .iter()
            .map(|machine| NativeSidebarMachine {
                working_count: machine.working_count,
                attention_count: machine.attention_count,
                background_work_count: machine.background_work_count,
                question_count: machine.question_count,
                approval_count: machine.approval_count,
                failed_count: machine.failed_count,
                id: machine.id.clone(),
                label: machine.label.clone(),
                state: machine.state.clone(),
                // The sanitized failure summary the header shows under a machine that could not
                // connect: this app's own, from the connect transition that produced it
                // (os_integration/toast_and_status_dispatch.rs), carried into the tabs by
                // `remote_machine_tabs`.
                message: machine.message.clone(),
            })
            .collect(),
        spaces: view
            .spaces
            .iter()
            .map(
                |space| crate::app::native_sidebar::model::NativeSidebarSpace {
                    id: space.id.clone(),
                    name: space.name.clone(),
                    icon: space.icon.clone(),
                    color: space.color.clone(),
                    selected: space.selected,
                    contains_active_session: space.contains_active_session,
                    working_count: space.working_count,
                    attention_count: space.attention_count,
                    background_work_count: space.background_work_count,
                    question_count: space.question_count,
                    approval_count: space.approval_count,
                    failed_count: space.failed_count,
                    hidden: space.hidden,
                    muted: space.muted,
                    muted_waiting: space.muted_waiting,
                    joined_workspace: space.joined_workspace.clone(),
                    logo: space.logo.clone(),
                    logo_is_project: space
                        .first_project
                        .as_ref()
                        .is_some_and(|project| project.icon_data_url.is_some()),
                },
            )
            .collect(),
        spaces_enabled: view.spaces_enabled,
        hide_project_icons: view.hide_project_icons,
        bots_enabled: view.bots_enabled,
        bots_mode: view.bots_mode,
        autopilot_available: view.autopilot_available,
        autopilot_mode: view.autopilot_mode,
        gbots_mode: view.gbots_mode,
        autopilot_needs_you: view.autopilot_counts.approval_count
            + view.autopilot_counts.question_count
            + view.autopilot_counts.failed_count
            + view.autopilot_counts.attention_count
            > 0,
        automations_row: view.automations_row,
        automations_today: view.automations_today,
        collections,
        order: view
            .order
            .iter()
            .map(|item| NativeSidebarOrderItem {
                kind: match item.kind {
                    ghostex_gx_core::OrderKind::Project => "project".to_string(),
                    ghostex_gx_core::OrderKind::Collection => "collection".to_string(),
                },
                id: item.id.clone(),
            })
            .collect(),
        more_menu,
        chiefs: view
            .chiefs
            .iter()
            .map(crate::app::native_sidebar::chief::native_chief)
            .collect(),
        home_headers: view
            .home_headers
            .iter()
            .map(crate::app::native_sidebar::chief::native_home)
            .collect(),
        machines_with_home: view.machines_with_home.clone(),
        gbots: view.gbots.clone(),
        // The two hotkey labels are the hotkey settings formatted for the current platform, which
        // the list re-reads whenever the settings file's content hash moves.
        search_shortcut: input.search_shortcut.clone(),
        commands_shortcut: input.commands_shortcut.clone(),
    };
    cache.phases.tail_us = phase.elapsed().as_micros() as u64;
    (snapshot, retired)
}

/// The line above the projects, while the whole sidebar leaves computers out.
pub(crate) fn computers_left_out(
    view: &SidebarView,
) -> Option<crate::app::native_sidebar::computers_line::ComputersLeftOut> {
    let computers = &view.computers;
    let hidden = || computers.iter().filter(|computer| computer.hidden);
    let count = hidden().count();
    (count > 0).then(
        || crate::app::native_sidebar::computers_line::ComputersLeftOut {
            shown: computers.len() - count,
            all: computers.len(),
            wait: ghostex_gx_core::most_urgent(hidden().map(|computer| computer.hidden_needs_you))
                .map(|wait| wait.as_str().to_string()),
        },
    )
}

/// The sidebar's own menu, kept until one of the inputs it reads moves.
fn more_menu(
    view: &SidebarView,
    input: &SnapshotInput<'_>,
    menus: &SidebarMenus<'_>,
    cache: &mut SnapshotCache,
) -> Value {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    let mut any_expanded = false;
    for group in &view.groups {
        if ghostex_gx_core::owner_project_group_id(&group.core.group_id).is_some() {
            continue;
        }
        group.core.group_id.hash(&mut hasher);
        group.can_fold().hash(&mut hasher);
        any_expanded |= group.can_fold() && !input.collapsed_groups.contains(&group.core.group_id);
    }
    let identity = (
        hasher.finish(),
        any_expanded,
        input.show_hidden,
        view.selected_machine_id == LOCAL_MACHINE_ID,
        input.selected_tag_filters.to_vec(),
        menus.more_menu_context_fingerprint(),
    );
    if let Some(cached) = &cache.more_menu
        && cached.identity == identity
        && cached.settings == *input.settings
        && cached.host.eq_more_menu(input.host)
    {
        return cached.menu.clone();
    }
    let menu = menu_to_json(&menus.more_menu());
    cache.phases.more_menu_built = true;
    cache.more_menu = Some(CachedMoreMenu {
        identity,
        settings: input.settings.clone(),
        host: input.host.clone(),
        menu: menu.clone(),
    });
    menu
}

fn native_group(
    group: &GroupView,
    input: &SnapshotInput<'_>,
    menus: &SidebarMenus<'_>,
    sessions: Vec<Arc<NativeSidebarSession>>,
    cache: &mut SnapshotCache,
) -> NativeSidebarGroup {
    let buttons = group_menus(group, input, menus, cache);
    group_element(group, menus, sessions, buttons)
}

/// A group as the renderer draws it, with its menu and its header's buttons.
pub(super) fn group_element(
    group: &GroupView,
    menus: &SidebarMenus<'_>,
    sessions: Vec<Arc<NativeSidebarSession>>,
    (menu, header_actions): (Arc<Value>, Arc<Vec<Value>>),
) -> NativeSidebarGroup {
    let core = &group.core;
    NativeSidebarGroup {
        lane: core.lane.clone().map(Arc::new),
        title_tooltip: core.title_tooltip.clone(),
        group_id: core.group_id.clone(),
        storage_id: core.storage_id.clone(),
        summary: json!({
            "workingCount": core.summary.working_count,
            "attentionCount": core.summary.attention_count,
            "backgroundWorkCount": core.summary.background_work_count,
            "questionCount": core.summary.question_count,
            "approvalCount": core.summary.approval_count,
            "awakeCount": core.summary.awake_count,
            "inactive": core.summary.inactive,
            "muted": core.project_context.as_ref().is_some_and(|project| project.muted || project.muted_by_space),
        }),
        collapsed: group.is_folded(),
        hover_actions_expanded: core.hover_actions_expanded,
        menu,
        header_actions,
        sections: core
            .sections
            .iter()
            .map(|section| NativeSidebarSection {
                id: section.id.as_str().to_string(),
                collapsed: section.collapsed,
                count: section.count,
                contains_active_session: section.contains_active_session,
                working_count: section.working_count,
                attention_count: section.attention_count,
                background_work_count: section.background_work_count,
                question_count: section.question_count,
                approval_count: section.approval_count,
                session_ids: section.session_ids.clone(),
                menu: menus
                    .section_menu(group, section)
                    .map(|items| Arc::new(menu_to_json(&items))),
            })
            .collect(),
        title: core.title.clone(),
        is_active: core.is_active,
        is_home: core
            .project_context
            .as_ref()
            .is_some_and(|project| project.is_home),
        is_no_project: core
            .project_context
            .as_ref()
            .is_some_and(|project| project.is_no_project),
        is_stale: core.is_stale,
        owner_group_id: ghostex_gx_core::owner_project_group_id(&core.group_id),
        machine_names: core
            .machine_names
            .iter()
            // One left out of the whole sidebar isn't part of this project's choice.
            .filter(|chip| !chip.left_out)
            .map(
                |chip| crate::app::native_sidebar::model::SidebarMachineChip {
                    name: chip.name.clone(),
                    machine_id: chip.machine_id.clone(),
                    hidden: chip.hidden,
                    hidden_needs_you: chip.hidden_needs_you.map(|wait| wait.as_str().to_string()),
                },
            )
            .collect(),
        holds_active_session_group: group.holds_active_session_group,
        only_coordinator: group.only_coordinator.clone(),
        nothing_to_unfold: group.nothing_to_unfold,
        folder_problem: core
            .project_context
            .as_ref()
            .and_then(|project| project.folder_problem.clone()),
        folders: core.project_context.as_ref().and_then(|project| {
            crate::app::native_sidebar::project_folders::NativeProjectFolders::from_project(
                &core.group_id,
                project,
                core.remote_machine
                    .as_ref()
                    .map(|remote| remote.machine_name.as_str()),
            )
        }),
        folders_expanded: core.folders_expanded,
        project_context: project_context(group),
        remote_machine_context: core.remote_machine.as_ref().map(|remote| {
            let mut context = json!({
                "machineId": remote.machine_id,
                "machineName": remote.machine_name,
            });
            if let Some(project_id) = &remote.project_id {
                context["projectId"] = Value::String(project_id.clone());
            }
            context
        }),
        sessions,
    }
}

/// One group's menu and header buttons, kept until the group or one of its per-group menu inputs
/// moves. Builds `project_menu` and serializes it to JSON once, reusing the JSON for the header
/// ⋯ ("More") button's `children`.
fn group_menus(
    group: &GroupView,
    input: &SnapshotInput<'_>,
    menus: &SidebarMenus<'_>,
    cache: &mut SnapshotCache,
) -> (Arc<Value>, Arc<Vec<Value>>) {
    let core = &group.core;
    let hidden_group = input.hidden_items.hides_group(&core.group_id);
    let mutes = menus.project_can_be_muted(&core.group_id);
    let own_computer_is_away = menus.own_computer_is_away(group);
    let takes_nothing = menus.group_takes_nothing(&core.group_id);
    let space_project_key = group.space_project.as_ref().map(|project| {
        project
            .parent_project_id
            .as_deref()
            .unwrap_or(&project.project_id)
    });
    let action_group_id = core
        .action_target
        .as_ref()
        .map_or(core.group_id.as_str(), |target| target.group_id.as_str());
    let remote_launcher = input.host.remote_launcher_for_group(action_group_id);
    match cache.groups.get(&core.group_id) {
        None => cache.phases.groups_missing += 1,
        Some(cached) => {
            if Arc::ptr_eq(&cached.core, core)
                && cached.collection_id == group.collection_id
                && cached.space_project_key.as_deref() == space_project_key
                && cached.hidden_group == hidden_group
                && cached.mutes == mutes
                && cached.own_computer_is_away == own_computer_is_away
                && cached.takes_nothing == takes_nothing
                && cached.remote_launcher.as_ref() == remote_launcher
            {
                cache.phases.groups_reused += 1;
                return (cached.menu.clone(), cached.header_actions.clone());
            }
            if Arc::ptr_eq(&cached.core, core) {
                cache.phases.groups_collection_moved += 1;
            } else {
                cache.phases.groups_core_moved += 1;
            }
        }
    }
    cache.phases.groups_built += 1;
    let menu = Arc::new(menu_to_json(&menus.project_menu(group)));
    let (has_more, actions) = menus.header_actions_without_more(group);
    let mut header_actions_vec = Vec::with_capacity(actions.len() + usize::from(has_more));
    if has_more {
        let mut more_item = ghostex_gx_core::MenuItem {
            label: Some("More".to_string()),
            icon: Some("dots".to_string()),
            ..ghostex_gx_core::MenuItem::default()
        }
        .to_json();
        if let Value::Object(ref mut object) = more_item {
            object.insert("children".to_string(), menu.as_ref().clone());
        }
        header_actions_vec.push(more_item);
    }
    header_actions_vec.extend(actions.iter().map(ghostex_gx_core::MenuItem::to_json));
    let header_actions = Arc::new(header_actions_vec);
    cache.groups.insert(
        core.group_id.clone(),
        CachedGroupMenus {
            core: core.clone(),
            collection_id: group.collection_id.clone(),
            space_project_key: space_project_key.map(str::to_string),
            hidden_group,
            mutes,
            own_computer_is_away,
            takes_nothing,
            remote_launcher: remote_launcher.cloned(),
            menu: menu.clone(),
            header_actions: header_actions.clone(),
        },
    );
    (menu, header_actions)
}

/// The project facts a header draws, all of them the view model's.
///
/// CDXC:Sidebar 2026-09-21 WHY:
/// This used to start from the old projection's own object for the same group, so the store's
/// values were written OVER the publish's `canRemoveProject`, its editor identity and its theme.
/// Every renderer file that reads a project context reads one of the keys written here
/// (`native_sidebar/rows.rs`, `project_status.rs`, `project_header.rs`,
/// `sidebar_agent_launch_placeholder.rs`), so the merge only kept keys nothing draws alive.
fn project_context(group: &GroupView) -> Option<Value> {
    let context = group.core.project_context.as_ref()?;
    let mut object = Map::new();
    object.insert("path".to_string(), Value::String(context.path.clone()));
    insert_optional(&mut object, "iconDataUrl", context.icon_data_url.as_deref());
    insert_optional(
        &mut object,
        "discoveredIconDataUrl",
        context.discovered_icon_data_url.as_deref(),
    );
    if let Some(tile) = &context.icon_tile {
        object.insert("iconTile".to_string(), tile.to_icon());
    }
    if !context.repos.is_empty() {
        object.insert("repos".to_string(), json!(context.repos));
    }
    if let Some(worktree) = &context.worktree {
        object.insert(
            "worktree".to_string(),
            json!({
                "branch": worktree.branch,
                "name": worktree.name,
                "parentProjectId": worktree.parent_project_id,
                "parentProjectName": worktree.parent_project_name,
                "parentProjectPath": worktree.parent_project_path,
            }),
        );
    }
    object.insert(
        "editor".to_string(),
        json!({
            "projectId": context.project_id,
            "diffStats": {
                "additions": context.diff_stats.additions,
                "deletions": context.diff_stats.deletions,
                "files": context.diff_stats.files,
                "isLoading": context.diff_stats.is_loading,
                "isRepo": context.diff_stats.is_repo,
            },
        }),
    );
    if let Some(profile) = &context.bot_profile {
        object.insert(
            "botGatewayRunning".to_string(),
            Value::Bool(context.bot_gateway_running),
        );
        // New bot's "A copy of" names this bot's profile (new_bot_modal_lifecycle.rs).
        object.insert("botProfile".to_string(), Value::String(profile.clone()));
    }
    // A GBot's look, which the GBots space draws its row from (native_sidebar/gbots_rows.rs).
    if let Some(gbot) = &context.gbot {
        object.insert(
            "gbot".to_string(),
            serde_json::to_value(gbot).unwrap_or(Value::Null),
        );
    }
    // The Work view and the sidebar's briefcase show while any project has Work mode on
    // (native_sidebar/work_chips.rs, app/work_view/).
    if context.work_mode {
        object.insert("workMode".to_string(), Value::Bool(true));
    }
    // New ticket in a Jira workspace opens Jira's Create page (app/work_view/host.rs).
    insert_optional(
        &mut object,
        "workJiraCreateUrl",
        context.work_jira_create_url.clone(),
    );
    Some(Value::Object(object))
}

fn native_collection(
    collection: &CollectionView,
    view: &SidebarView,
    input: &SnapshotInput<'_>,
    menus: &SidebarMenus<'_>,
    cache: &mut SnapshotCache,
) -> NativeSidebarCollection {
    NativeSidebarCollection {
        awake_count: collection.awake_count as u64,
        collection_id: collection.collection_id.clone(),
        title: collection.title.clone(),
        color: collection.color.clone(),
        group_ids: collection.group_ids.clone(),
        collapsed: collection.collapsed,
        contains_active_session: collection.contains_active_session,
        working_count: collection.working_count,
        attention_count: collection.attention_count,
        background_work_count: collection.background_work_count,
        question_count: collection.question_count,
        approval_count: collection.approval_count,
        menu: collection_menu(collection, view, input, menus, cache),
    }
}

/// One collection's menu, kept until the collection itself or any of the groups whose rows it acts
/// on moves.
fn collection_menu(
    collection: &CollectionView,
    view: &SidebarView,
    input: &SnapshotInput<'_>,
    menus: &SidebarMenus<'_>,
    cache: &mut SnapshotCache,
) -> Arc<Value> {
    let cores: Vec<Arc<GroupCore>> = collection
        .group_ids
        .iter()
        .filter_map(|group_id| view.group(group_id))
        .map(|group| group.core.clone())
        .collect();
    let identity = (
        collection.collection_id.clone(),
        collection.color.clone(),
        collection.group_ids.clone(),
        input.hidden_items.hides_collection(&collection.storage_id),
    );
    if let Some(cached) = cache.collections.get(&collection.collection_id)
        && cached.identity == identity
        && cached.cores.len() == cores.len()
        && cached
            .cores
            .iter()
            .zip(&cores)
            .all(|(held, core)| Arc::ptr_eq(held, core))
    {
        cache.phases.collections_reused += 1;
        return cached.menu.clone();
    }
    cache.phases.collections_built += 1;
    let menu = Arc::new(menu_to_json(&menus.collection_menu(collection)));
    cache.collections.insert(
        collection.collection_id.clone(),
        CachedCollectionMenu {
            cores,
            identity,
            menu: menu.clone(),
        },
    );
    menu
}

/// Which row of a remote machine is focused, and which are on screen.
///
/// CDXC:FocusRouting 2026-09-20 WHY:
fn session_element(
    group: &GroupView,
    session: &SessionView,
    focus: (bool, bool),
    menus: &SidebarMenus<'_>,
    cache: &mut SnapshotCache,
    now_ms: u64,
) -> Arc<NativeSidebarSession> {
    let (is_focused, is_visible) = focus;
    let row = &session.row;
    let timer_label = row.timer_label(now_ms);
    let last_interaction_label = row.last_interaction_label(now_ms);
    let is_snoozed = row
        .timing
        .snoozed_until_ms
        .is_some_and(|wake_at| wake_at > now_ms as i64);
    if let Some(cached) = cache.rows.get(&row.sidebar_session_id)
        && cached.matches(
            group,
            session,
            focus,
            is_snoozed,
            &timer_label,
            &last_interaction_label,
        )
    {
        cache.phases.rows_reused += 1;
        return cached.element.clone();
    }
    cache.phases.rows_built += 1;
    let element = Arc::new(build_session(
        group,
        session,
        focus,
        menus,
        timer_label.clone(),
        last_interaction_label.clone(),
    ));
    cache.rows.insert(
        row.sidebar_session_id.clone(),
        CachedRow {
            row: row.clone(),
            is_remote: group.core.remote_machine.is_some(),
            is_focused,
            is_visible,
            is_multi_selected: session.is_multi_selected,
            is_snoozed,
            timer_label,
            last_interaction_label,
            nesting: session.nesting,
            thread_of: session.thread_of.clone(),
            machine_fold: session.machine_fold.clone(),
            element: element.clone(),
        },
    );
    element
}

/// One drawn row: every key the view model owns, plus the hover buttons and the placeholder menu
/// the store builds for it.
fn build_session(
    group: &GroupView,
    session: &SessionView,
    focus: (bool, bool),
    menus: &SidebarMenus<'_>,
    timer_label: Option<String>,
    last_interaction_label: Option<String>,
) -> NativeSidebarSession {
    let (is_focused, is_visible) = focus;
    let row = &session.row;
    let mut details = Map::new();
    let actions = menus.row_actions(group, session);
    details.insert("menu".to_string(), menu_to_json(&actions.menu));
    details.insert(
        "hoverBefore".to_string(),
        menu_to_json(&actions.hover_before),
    );
    details.insert("hoverAfter".to_string(), menu_to_json(&actions.hover_after));
    details.insert(
        "hoverChevron".to_string(),
        Value::Bool(actions.hover_chevron),
    );
    insert_optional(
        &mut details,
        "agentLogoDataUrl",
        row.agent_icon
            .as_deref()
            .and_then(colored_agent_logo)
            .map(str::to_string),
    );
    details.insert(
        "titleTooltip".to_string(),
        Value::String(row.title_tooltip.clone()),
    );
    details.insert(
        "pendingQuestionCount".to_string(),
        Value::from(row.pending_question_count),
    );
    details.insert("hasQuestion".to_string(), Value::Bool(row.has_question()));
    details.insert(
        "isMultiSelected".to_string(),
        Value::Bool(session.is_multi_selected),
    );
    details.insert("isFavorite".to_string(), Value::Bool(row.is_favorite));
    // Read by the direct-focus path to decide whether a row has a transcript to open.
    insert_optional(
        &mut details,
        "agentSessionId",
        row.menu_facts.agent_session_id.clone(),
    );
    insert_optional(&mut details, "sessionTag", row.session_tag.clone());
    insert_optional(&mut details, "effectiveTag", row.effective_tag.clone());
    details.insert(
        "tagPresentation".to_string(),
        tag_presentation(row.tag_presentation.as_ref()),
    );
    insert_optional(&mut details, "timerLabel", timer_label);
    insert_optional(
        &mut details,
        "workLabel",
        row.work_in_progress.map(|work| work.label().to_string()),
    );
    insert_optional(&mut details, "lastInteractionLabel", last_interaction_label);
    let delayed = row.delayed_send.as_ref();
    insert_optional(
        &mut details,
        "delayedSendDeadlineAt",
        delayed.and_then(|delayed| delayed.deadline_at.clone()),
    );
    insert_optional(
        &mut details,
        "delayedSendRemainingLabel",
        delayed.and_then(|delayed| delayed.remaining_label.clone()),
    );
    insert_optional(
        &mut details,
        "delayedSendRemainingMs",
        delayed
            .and_then(|delayed| delayed.remaining_ms)
            .map(Value::from),
    );
    details.insert(
        "sendWhenAllProjectSessionsStopActive".to_string(),
        Value::Bool(
            delayed.is_some_and(|delayed| delayed.send_when_all_project_sessions_stop_active),
        ),
    );
    details.insert(
        "sendWhenAgentStopsActive".to_string(),
        Value::Bool(delayed.is_some_and(|delayed| delayed.send_when_agent_stops_active)),
    );
    let close = row.close_after_done.as_ref();
    details.insert(
        "closeAfterDone".to_string(),
        Value::Bool(close.is_some_and(|close| close.armed)),
    );
    insert_optional(
        &mut details,
        "closeAfterDoneDeadlineAt",
        close.and_then(|close| close.deadline_at.clone()),
    );
    insert_optional(
        &mut details,
        "closeAfterDoneRemainingLabel",
        close.and_then(|close| close.remaining_label.clone()),
    );
    insert_optional(
        &mut details,
        "closeAfterDoneRemainingMs",
        close.and_then(|close| close.remaining_ms).map(Value::from),
    );
    details.insert(
        "isGeneratingFirstPromptTitle".to_string(),
        Value::Bool(row.is_generating_first_prompt_title),
    );
    // A GBot's chat, and whether Ghostex AI opened it: the row's icon (native_sidebar/icons.rs).
    if row.is_gbots_chat {
        details.insert("isGbotsChat".to_string(), Value::Bool(true));
    }
    if row.opened_by_chief {
        details.insert("openedByChief".to_string(), Value::Bool(true));
    }
    // Its GBot's main chat and what the bot said last (native_sidebar/gbots_rows.rs).
    if row.gbots_main {
        details.insert("gbotsMain".to_string(), Value::Bool(true));
    }
    if row.gbots_opened_by_user {
        let created = row.timing.created_ms.unwrap_or_default();
        details.insert("gbotsUserOpenedMs".to_string(), Value::from(created));
    }
    if let Some((text, at)) = &row.gbots_last_message {
        details.insert("gbotsLastMessage".to_string(), Value::String(text.clone()));
        if let Some(at) = at {
            details.insert("gbotsLastMessageAt".to_string(), Value::from(*at));
        }
    }
    if let Some(at) = row.timing.last_interaction_ms {
        details.insert("lastInteractionMs".to_string(), Value::from(at));
    }
    // The coordinator tree (gx-core `RowNesting`), drawn by native_sidebar/threads.rs.
    if row.is_coordinator {
        details.insert("isCoordinator".to_string(), Value::Bool(true));
    }
    // Its project's main coordinator: the row's "Main" tag (native_sidebar/threads.rs).
    if row.is_main_coordinator {
        details.insert("isMainCoordinator".to_string(), Value::Bool(true));
    }
    insert_coordinator_nesting(&mut details, row, &session.nesting);
    // A thread drawn apart from its coordinator's tree: the coordinator's title, which its thread
    // mark names (gx-core `thread_drawn_apart`, native_sidebar/threads.rs `thread_apart_mark`).
    if let Some(coordinator) = &session.thread_of {
        details.insert("threadOf".to_string(), Value::String(coordinator.clone()));
    }
    if let Some(fold) = &session.machine_fold {
        details.insert(
            "machineFold".to_string(),
            match fold {
                ghostex_gx_core::MachineFold::Lead {
                    key,
                    other_count,
                    expanded,
                    contains_active,
                } => json!({
                    "role": "lead",
                    "key": key,
                    "count": other_count,
                    "expanded": expanded,
                    "containsActive": contains_active,
                }),
                ghostex_gx_core::MachineFold::Child {
                    machine_label,
                    machine_id,
                    ..
                } => json!({
                    "role": "child",
                    "machineLabel": machine_label,
                    "machineId": machine_id,
                }),
            },
        );
    }
    insert_optional(&mut details, "threadState", row.thread_state.clone());
    // The computer a coordinator's thread runs on, drawn by native_sidebar/threads.rs.
    insert_optional(&mut details, "computerName", row.computer_name.clone());
    // The machine a session of a merged project runs on (gx-core `sidebar_view/merged.rs`), drawn
    // by native_sidebar/threads.rs like a thread's computer.
    insert_optional(&mut details, "machineName", row.machine_name.clone());
    insert_optional(
        &mut details,
        "machineShortName",
        row.machine_short_name.clone(),
    );
    // The project of a thread drawn under a coordinator of another project (gx-core
    // `sidebar_view/thread_fold.rs`), drawn by native_sidebar/threads.rs.
    insert_optional(&mut details, "threadProject", row.thread_project.clone());
    // A chat whose computer its group doesn't speak for (gx-core `sidebar_view/machines.rs`).
    if let Some(is_out_of_reach) = row.is_out_of_reach {
        details.insert("stale".to_string(), json!(is_out_of_reach));
    }
    // The worktree of a session its parent project lists (gx-core `sidebar_view/worktree_fold.rs`),
    // drawn by native_sidebar/threads.rs.
    if let Some(worktree) = &row.worktree {
        details.insert(
            "worktree".to_string(),
            json!({
                "groupId": worktree.group_id,
                "name": worktree.name,
                "branch": worktree.branch,
                // A session folder's line names its repos too (`add-order-refunds · api, web`).
                "label": worktree.line(),
            }),
        );
    }
    // The box an agentbox session runs in, drawn by native_sidebar/agentbox.rs.
    if let Some(agentbox) = &row.agentbox {
        details.insert(
            "agentbox".to_string(),
            json!({
                "provider": agentbox.provider,
                "boxName": agentbox.box_name,
                "providerLabel": agentbox.badge_label(),
            }),
        );
    }
    // A Cloud Box session's badge, drawn by native_sidebar/cloud_box.rs.
    if let Some(cloud_box) = &row.cloud_box {
        details.insert(
            "cloudBox".to_string(),
            json!({
                "boxId": cloud_box.box_id,
                "boxName": cloud_box.box_name,
                "provider": cloud_box.provider,
                "state": cloud_box.state,
                "tooltip": cloud_box.tooltip(),
            }),
        );
    }
    // A Claude cloud session, drawn by native_sidebar/claude_cloud.rs.
    if let Some(cloud) = &row.claude_cloud {
        details.insert(
            "claudeCloud".to_string(),
            serde_json::to_value(cloud).unwrap_or_default(),
        );
    }
    NativeSidebarSession {
        session_id: row.sidebar_session_id.clone(),
        is_chief: row.is_chief,
        named_by_computer: row.named_by_computer,
        is_coordinator_thread: row.coordinator_parent.is_some() && !row.lead_linked,
        hides_status: !row.shows_status_dot(),
        elsewhere_dot: row.elsewhere_dot(session.nesting.team_status),
        worker_working_dot: row.shows_worker_working_dot(),
        display_title: Some(row.display_title.clone()),
        alias: row.alias.clone(),
        activity: row.activity.clone(),
        has_background_work: row.has_background_work,
        has_unseen_news: row.has_unseen_news,
        model_selection_failed: row.model_selection_failed,
        program_status_failed: row.program_status_failed,
        awaiting_approval: row.awaiting_approval,
        stuck: row.stuck,
        quota_resets_at: row.quota_resets_at.clone(),
        quota_wait_state: row.quota_wait_state.clone(),
        agent_icon: row.agent_icon.clone(),
        kind: row.is_browser.then(|| "browser".to_string()),
        session_kind: row.session_kind.clone(),
        is_focused,
        is_visible,
        is_pinned: row.is_pinned,
        is_draft: row.is_draft,
        last_interaction_at: row.last_interaction_at.clone(),
        // CDXC:SessionSleep 2026-11-27 DECISION: User: "I really want users to not worry about "sleeping"". A Native chat whose idle agent Ghostex stopped is drawn like any idle chat: no dimming, no sleeping icon or time colour (gx-core `SessionRow::is_native_chat`).
        lifecycle_state: Some(if row.is_native_chat && row.lifecycle_state == "sleeping" {
            "running".to_string()
        } else {
            row.lifecycle_state.clone()
        }),
        session_note: row.session_note.clone(),
        favicon_data_url: row.favicon_data_url.clone(),
        has_composer_draft: row.has_composer_draft,
        queued_prompt_count: row.queued_prompt_count.unwrap_or(0),
        rename_failed_at: row.rename_failed_at.clone(),
        work: row
            .work
            .as_ref()
            .filter(|work| work.has_links())
            .map(|work| Arc::new(work.clone())),
        // A session with only suggestions keeps them: its row shows a quiet badge for them
        // (gx-core `SessionLinks::row`).
        links: row
            .links
            .as_ref()
            .filter(|links| !links.is_empty())
            .map(|links| Arc::new(links.clone())),
        details,
    }
}

/// A row's place in its coordinator tree (gx-core `RowNesting`), written as the `details` the
/// sidebar row reads (native_sidebar/threads.rs): the Project sidebar's rows and the Unified
/// sidebar's threads and coordinator cards (gx_store/unified_sidebar.rs) both go through here.
pub(crate) fn insert_coordinator_nesting(
    details: &mut Map<String, Value>,
    row: &ghostex_gx_core::SessionRow,
    nesting: &ghostex_gx_core::RowNesting,
) {
    if nesting.depth > 0 {
        details.insert("threadDepth".to_string(), Value::from(nesting.depth));
        details.insert("threadLast".to_string(), Value::Bool(nesting.last_child));
        if nesting.passing_lines != 0 {
            details.insert(
                "threadPassingLines".to_string(),
                Value::from(nesting.passing_lines),
            );
        }
        // Its merged-PR offer is answered in its coordinator's banner (native_sidebar/threads.rs).
        if nesting.cleanup_in_banner {
            details.insert("cleanupInBanner".to_string(), Value::Bool(true));
        }
    }
    // A lead with linked sessions nested under it (or with active linked sessions in another
    // project or worktree) folds and badges like a coordinator (gx-core
    // `SessionRow::folds_threads`); a Unified sidebar card keeps its linked sessions as their own
    // rows (`thread_count == 0` and idle badge) and draws neither.
    let badge = nesting.coordinator_badge();
    if row.is_coordinator
        || (row.folds_threads()
            && (nesting.thread_count > 0
                || badge.tone != ghostex_gx_core::CoordinatorBadgeTone::Idle))
    {
        details.insert(
            "coordinatorThreads".to_string(),
            json!({
                "count": badge.count,
                "tone": match badge.tone {
                    ghostex_gx_core::CoordinatorBadgeTone::Approval => "approval",
                    ghostex_gx_core::CoordinatorBadgeTone::Working => "working",
                    ghostex_gx_core::CoordinatorBadgeTone::Idle => "idle",
                },
                "open": nesting.thread_count,
                "collapsible": nesting.thread_count > 0,
                "collapsed": nesting.collapsed,
                "older": nesting.older_threads,
                "olderShown": nesting.older_threads_shown,
                "finished": nesting.finished_threads,
                "olderAreSubworkers": nesting.older_are_subworkers,
                "cleanupOffers": nesting.cleanup_offers,
                "autoCleaned": nesting.auto_cleaned,
                "autoCleanedUndo": nesting.auto_cleaned_undo,
                "autoKept": nesting.auto_kept,
                "autoKeptReasons": nesting.auto_kept_reasons,
                "passingLinesBelow": nesting.passing_lines_below(),
                "containsActive": nesting.contains_active_session,
                "activeBelow": nesting.holds_active_below,
            }),
        );
        let dots = |status: ghostex_gx_core::FoldedStatus| {
            json!({
                "working": status.working,
                "attention": status.attention,
                "backgroundWork": status.background_work,
                "question": status.question,
                "approval": status.approval,
            })
        };
        if nesting.folded_status.any() {
            details["coordinatorThreads"]["foldedStatus"] = dots(nesting.folded_status);
        }
        // Folded or not, the dots the row draws in place of its own (gx-core
        // `RowNesting::team_status`; threads.rs `folded_status_indicator`).
        if nesting.team_status.any() {
            details["coordinatorThreads"]["teamStatus"] = dots(nesting.team_status);
        }
    }
}

fn tag_presentation(presentation: Option<&TagPresentation>) -> Value {
    match presentation {
        Some(presentation) => json!({
            "icon": presentation.icon,
            "iconColor": presentation.icon_color,
        }),
        None => Value::Null,
    }
}

fn insert_optional(object: &mut Map<String, Value>, key: &str, value: Option<impl Into<Value>>) {
    match value {
        Some(value) => {
            object.insert(key.to_string(), value.into());
        }
        None => {
            object.remove(key);
        }
    }
}

#[cfg(all(test, not(ghostex_web)))]
#[path = "sidebar_snapshot_tests.rs"]
mod tests;
