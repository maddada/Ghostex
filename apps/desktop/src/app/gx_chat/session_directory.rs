//! The session list the chat core names the other session from on a message between agents
//! (`Event::SessionDirectoryChanged`): every session the sidebar store knows, on every machine.
//!
//! The store lives on the UI thread and the chat host on its own (the web build runs both on the
//! page's thread), so the store publishes the list here after each pump and the host hands it to
//! every chat whose copy is older (`world.rs`). The phone builds the same list from its inventory
//! (`apps/mobile/app/src/chat/rust/sessionDirectory.ts`).

use std::sync::{Arc, Mutex};
use std::time::Duration;

use crate::app::window::native_modal_kit::ComputerGlyph;
use ghostex_gx_chat_core::KnownSession;
use ghostex_gx_core::{MachineId, MachineTabInput, PresentationStore, SessionKey, TileStatus};
use web_time::Instant;

/// The published list, its revision, and what it was built from.
#[derive(Default)]
struct Published {
    revision: u64,
    /// Moves only when a session's name did (`KnownSession::same_names`): what a transcript
    /// reads. The other fields are the composer's `+` picker's, live and always moving.
    names_revision: u64,
    sessions: Arc<Vec<KnownSession>>,
    /// This computer's gxserver id, which a session pill counts as home: one whose ref names
    /// another draws that computer's icon (`mention_card` in gx-chat-core).
    home_server: String,
    /// Each machine's gxserver id, by that id: which machine a session pill's computer icon is
    /// read for (`computer_icon`).
    machines_by_server: std::collections::HashMap<String, String>,
    /// The computers that have a Ghostex AI, by machine id, what each one's does and whether the
    /// computer is offline ([`ghostex_ai_computers`]).
    ghostex_ai: Vec<(String, Option<TileStatus>, bool)>,
    /// `ghostex_ai` moved since [`take_ghostex_ai_moved`] was last asked.
    ghostex_ai_moved: bool,
    /// Each machine's daemon revision, row count, name, whether it is connected and its gxserver id
    /// when the list was built, so a pump that moved none of them builds nothing. The id is part of
    /// it: a stream names the gxserver after a read of the cache did, at the same revision, and the
    /// home computer and the rows' refs must follow it then.
    built_from: Vec<(MachineId, i64, usize, String, bool, String)>,
    built_at: Option<Instant>,
}

/// How long a change that names no session anew waits, so that several share one rebuild.
///
/// CDXC:SessionChat 2026-12-28 WHY:
/// The list was built anew for every state change of any session, all of them each time (3,000 sessions: a sixth of what one change cost the UI thread, which dropped frames while the user dragged a row). The chats take those fields every two seconds at most (`LIVE_DIRECTORY_EVERY` in world.rs); a session's name, and one that comes or goes, still goes out at once.
const LIVE_FIELDS_WAIT: Duration = Duration::from_secs(1);

/// Each computer's icon and full name, by machine id, as the sidebar draws them
/// (`gx_store_computer_marks`, gx-core computer_icons.rs); empty with only this computer, and in
/// the web build.
type ComputerIcons = std::collections::HashMap<String, (ComputerGlyph, String)>;
static COMPUTER_ICONS: Mutex<Option<ComputerIcons>> = Mutex::new(None);

/// Keeps every computer's icon drawing for the session pills, from the sidebar's marks. The web
/// build has no computer marks and never calls it.
#[cfg_attr(ghostex_web, allow(dead_code))]
pub(crate) fn set_computer_icons(icons: ComputerIcons) {
    *COMPUTER_ICONS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(icons);
}

/// Whether the computer you're on wears its dot (native_sidebar/computer_mark.rs `with_here_dot`):
/// another computer in the sidebar is connected and Mark the computer you're on is on. Set where
/// the machine tabs are rebuilt (gx_store/remote_clients.rs); never in the web build, which has
/// one computer.
static MARK_THIS_COMPUTER: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

#[cfg_attr(ghostex_web, allow(dead_code))]
pub(crate) fn set_mark_this_computer(mark: bool) {
    MARK_THIS_COMPUTER.store(mark, std::sync::atomic::Ordering::Relaxed);
}

pub(crate) fn mark_this_computer() -> bool {
    MARK_THIS_COMPUTER.load(std::sync::atomic::Ordering::Relaxed)
}

/// This computer's icon drawing (picked for it, else its system's), once its gxserver answered
/// (`note_computer_icon` in gx_store/computer_icons.rs). Kept apart from [`COMPUTER_ICONS`], which
/// is empty while this is the only computer.
static THIS_COMPUTER_ICON: Mutex<Option<ComputerGlyph>> = Mutex::new(None);

pub(crate) fn set_this_computer_icon(icon: ComputerGlyph) {
    *THIS_COMPUTER_ICON
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(icon);
}

/// This computer's icon drawing, `None` until its gxserver answered.
pub(crate) fn this_computer_icon() -> Option<ComputerGlyph> {
    *THIS_COMPUTER_ICON
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// The icon of the computer whose gxserver is `server_id`: the one picked for it (the sidebar's
/// mark), else the plain computer.
///
/// CDXC:SessionChat 2026-11-14 DECISION:
/// User, of a "Message to" card's pill for a session on their Linux computer: "i believe we agreed to show the logo of the machine here? it's not showing pls fix". A session pill for a session on another computer ends with that computer's own icon, the one the sidebar's rows and computer tile draw for it (picked in Settings > Devices, else its kind's or its system's), not one plain computer icon for every computer. A computer the sidebar has no mark for keeps the plain computer icon.
pub(crate) fn computer_icon(server_id: &str) -> ComputerGlyph {
    server_machine(server_id)
        .and_then(|machine| listed_computer(&machine))
        .map_or(ComputerGlyph::PLAIN, |(icon, _)| icon)
}

/// Which machine that gxserver runs on: the one connected now, else the saved one that last said
/// so, so a worker on a computer that is away keeps its icon.
fn server_machine(server_id: &str) -> Option<String> {
    if server_id.is_empty() {
        return None;
    }
    let connected = PUBLISHED
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|published| published.machines_by_server.get(server_id).cloned());
    #[cfg(not(ghostex_web))]
    let connected = connected.or_else(|| crate::app::gx_store::saved_machine_of_server(server_id));
    connected
}

/// The icon and full name of a computer in the sidebar, while it lists more than one.
fn listed_computer(machine_id: &str) -> Option<(ComputerGlyph, String)> {
    COMPUTER_ICONS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|icons| icons.get(machine_id).cloned())
}

/// The icon and full name of the computer a Workers row runs on, while there is more than one:
/// `server_id` names it, and is empty for the computer the coordinator's own chat runs on
/// (`machine_id`). `None` with a single computer.
///
/// CDXC:Coordinators 2026-12-24 DECISION:
/// User, of a Workers list where only the worker on another computer had an icon: "weird we dont show the machine icon for each of these". Every row shows the icon of the computer it runs on, the coordinator's own included, while more than one computer is in the sidebar.
pub(crate) fn worker_computer(
    server_id: &str,
    machine_id: &str,
) -> Option<(ComputerGlyph, String)> {
    if server_id.is_empty() {
        listed_computer(machine_id)
    } else {
        server_machine(server_id).and_then(|machine| listed_computer(&machine))
    }
}

/// A computer that has a Ghostex AI.
#[derive(Clone, Debug)]
pub(crate) struct GhostexAiComputer {
    pub(crate) machine_id: String,
    pub(crate) name: String,
    /// What it does (gx-core `ghostex_ai_activity`).
    pub(crate) activity: Option<TileStatus>,
    /// Its computer is not connected, so its Ghostex AI can't be opened now.
    pub(crate) offline: bool,
}

impl GhostexAiComputer {
    /// What it wants the user for, never its work (gx-core `ghostex_ai_status`).
    pub(crate) fn status(&self) -> Option<TileStatus> {
        self.activity
            .filter(|status| *status != TileStatus::Working)
    }
}

/// Whether what [`ghostex_ai_computers`] reads moved since this was last asked: the pills that draw
/// it are drawn again (`gx_store_publish_session_directory`).
#[cfg_attr(ghostex_web, allow(dead_code))]
pub(crate) fn take_ghostex_ai_moved() -> bool {
    PUBLISHED
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_mut()
        .is_some_and(|published| std::mem::take(&mut published.ghostex_ai_moved))
}

/// The computers that have a Ghostex AI, offline ones included: what the where pill of a Ghostex AI
/// chat switches between (native_chat/where_pill.rs). Empty with a single one.
pub(crate) fn ghostex_ai_computers() -> Vec<GhostexAiComputer> {
    let machines = PUBLISHED
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .map(|published| published.ghostex_ai.clone())
        .unwrap_or_default();
    let named: Vec<GhostexAiComputer> = machines
        .into_iter()
        .filter_map(|(machine_id, activity, offline)| {
            listed_computer(&machine_id).map(|(_, name)| GhostexAiComputer {
                machine_id,
                name,
                activity,
                offline,
            })
        })
        .collect();
    if named.len() > 1 { named } else { Vec::new() }
}

/// The icon of the computer a chat on `machine_id` runs on (this computer's for
/// [`ghostex_gx_core::LOCAL_MACHINE_ID`]), the one its computer tab draws, else the plain computer.
pub(crate) fn machine_icon(machine_id: &str) -> ComputerGlyph {
    if machine_id == ghostex_gx_core::LOCAL_MACHINE_ID {
        return this_computer_icon().unwrap_or(ComputerGlyph::PLAIN);
    }
    listed_computer(machine_id).map_or(ComputerGlyph::PLAIN, |(icon, _)| icon)
}

/// [`machine_icon`], with a server for another computer whose icon is not known, so it never reads
/// as this one.
pub(crate) fn place_icon(machine_id: &str) -> ComputerGlyph {
    let icon = machine_icon(machine_id);
    if icon == ComputerGlyph::PLAIN && machine_id != ghostex_gx_core::LOCAL_MACHINE_ID {
        ComputerGlyph::bare("titlebar/computers/server.svg")
    } else {
        icon
    }
}

/// The id the computer tabs and marks key a machine by.
fn machine_key(machine: &MachineId) -> &str {
    match machine {
        MachineId::Local => ghostex_gx_core::LOCAL_MACHINE_ID,
        MachineId::Remote(id) => id.as_str(),
    }
}

static PUBLISHED: Mutex<Option<Published>> = Mutex::new(None);

/// The title a session's sidebar row shows, as `tab_title` in gx-core's selectors reads it but
/// without its terminal-title fallback; empty when it has none.
fn row_title(session: &ghostex_gx_core::protocol::PresentationSession) -> String {
    let primary = session
        .primary_title
        .as_deref()
        .unwrap_or(session.title.as_str());
    // CDXC:SessionChat 2026-11-06 WHY: never the live terminal title. Claude and other agents
    // animate it while they work, and any change to a session's name settles every open chat's
    // transcript again (`session_directory_revision`, packages/gx-chat-core/src/dispatch/events.rs).
    // Measured over 90 s with two agents working, the names below never moved; the current
    // gxserver no longer streams `terminalTitle` (server/src/presentation/session_attributes.rs),
    // so only an older remote gxserver could have reached the raw title here. The phone names
    // sessions the same way (`displayTitle || title`, apps/mobile/app/src/chat/rust/sessionDirectory.ts).
    [
        session.display_title.as_deref(),
        Some(primary),
        Some(session.title.as_str()),
    ]
    .into_iter()
    .flatten()
    .map(str::trim)
    .find(|title| !title.is_empty())
    .unwrap_or_default()
    .to_string()
}

/// The name a machine's tab carries (`tabs`, the host's machine tabs; the web build has none).
fn machine_label_str<'a>(machine: &MachineId, tabs: &'a [MachineTabInput]) -> &'a str {
    let id = machine_key(machine);
    tabs.iter()
        .find(|tab| tab.machine_id == id)
        .map(|tab| tab.label.trim())
        .unwrap_or("")
}

fn machine_label(machine: &MachineId, tabs: &[MachineTabInput]) -> String {
    machine_label_str(machine, tabs).to_string()
}

/// Rebuilds the list from the store when a machine's rows moved, for the chat host to pick up.
/// `tabs` names each machine for the composer's `+` picker, which offers sessions on the other
/// connected computers (`session_mentions.rs` in gx-chat-core). `changed` are the sessions that
/// moved since the last call, `None` where the host can't say. Returns how long to wait before
/// calling again, when what moved can wait for more (`LIVE_FIELDS_WAIT`).
pub(crate) fn publish(
    store: &PresentationStore,
    tabs: &[MachineTabInput],
    changed: Option<&[SessionKey]>,
) -> Option<Duration> {
    let mut published = PUBLISHED
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let current = published.get_or_insert_with(Published::default);
    if current.revision > 0 {
        let mut iter = current.built_from.iter();
        let mut unchanged = true;
        let mut only_rows = true;
        for (machine, _) in store.machines() {
            let Some(loaded) = store.loaded(machine) else {
                continue;
            };
            let Some((prev_machine, prev_rev, prev_count, prev_label, prev_shown, prev_server)) =
                iter.next()
            else {
                only_rows = false;
                break;
            };
            if prev_machine != machine
                || *prev_count != loaded.session_count()
                || prev_label.as_str() != machine_label_str(machine, tabs)
                || *prev_shown
                    != ghostex_gx_core::unified_sidebar::unified_shows_machine(store, machine)
                || prev_server.as_str() != loaded.server_id.as_str()
            {
                only_rows = false;
                break;
            }
            unchanged &= *prev_rev == loaded.revision;
        }
        only_rows &= iter.next().is_none();
        if only_rows && unchanged {
            return None;
        }
        let waits = current
            .built_at
            .and_then(|at| LIVE_FIELDS_WAIT.checked_sub(at.elapsed()));
        if let Some(waits) = waits.filter(|_| only_rows)
            && let Some(changed) = changed
            && changed
                .iter()
                .all(|key| named_as_before(store, tabs, &current.sessions, key))
        {
            return Some(waits);
        }
    }
    drop(published);
    let built_from: Vec<(MachineId, i64, usize, String, bool, String)> = store
        .machines()
        .filter_map(|(machine, _)| {
            let loaded = store.loaded(machine)?;
            Some((
                machine.clone(),
                loaded.revision,
                loaded.session_count(),
                machine_label(machine, tabs),
                ghostex_gx_core::unified_sidebar::unified_shows_machine(store, machine),
                loaded.server_id.clone(),
            ))
        })
        .collect();
    let mut sessions = Vec::new();
    let mut machines_by_server = std::collections::HashMap::new();
    let mut ghostex_ai = Vec::new();
    for (machine, entry) in store.machines() {
        let Some(loaded) = entry.loaded() else {
            continue;
        };
        if !loaded.server_id.is_empty() {
            machines_by_server
                .entry(loaded.server_id.clone())
                .or_insert_with(|| machine_key(machine).to_string());
        }
        let computer = machine_label(machine, tabs);
        // The Unified sidebar's test: a computer whose rows are a kept copy, or whose stream is
        // down, shows no cards, and the `+` picker offers none of its sessions.
        let offline = !ghostex_gx_core::unified_sidebar::unified_shows_machine(store, machine);
        let listed_twice = machine.remote_id().is_some_and(|id| {
            tabs.iter()
                .any(|tab| tab.machine_id == id && tab.this_computer)
        });
        if !listed_twice && loaded.projects().iter().any(|project| project.is_home) {
            ghostex_ai.push((
                machine_key(machine).to_string(),
                ghostex_gx_core::ghostex_ai_activity(store, machine).filter(|_| !offline),
                offline,
            ));
        }
        sessions.extend(loaded.server_sessions().map(|session| {
            let main = entry.is_main_coordinator(session);
            known_session(loaded, session, main, &computer, offline)
        }));
    }
    let mut published = PUBLISHED.lock().unwrap_or_else(|e| e.into_inner());
    let current = published.get_or_insert_with(Published::default);
    current.built_from = built_from;
    current.built_at = Some(Instant::now());
    current.machines_by_server = machines_by_server;
    if current.ghostex_ai != ghostex_ai {
        current.ghostex_ai = ghostex_ai;
        current.ghostex_ai_moved = true;
    }
    current.home_server = store
        .loaded(&MachineId::Local)
        .map(|loaded| loaded.server_id.clone())
        .unwrap_or_default();
    if *current.sessions != sessions || current.revision == 0 {
        if current.revision == 0 || !KnownSession::same_names(&current.sessions, &sessions) {
            current.names_revision += 1;
        }
        current.sessions = Arc::new(sessions);
        current.revision += 1;
    }
    None
}

/// Whether the published list names this session the way the store does now.
fn named_as_before(
    store: &PresentationStore,
    tabs: &[MachineTabInput],
    published: &[KnownSession],
    key: &SessionKey,
) -> bool {
    let Some(loaded) = store.loaded(&key.machine) else {
        return false;
    };
    let Some(session) = loaded.server_session(&key.project_id, &key.session_id) else {
        return false;
    };
    let main = store
        .machine(&key.machine)
        .is_some_and(|entry| entry.is_main_coordinator(session));
    let now = known_session(
        loaded,
        session,
        main,
        machine_label_str(&key.machine, tabs),
        false,
    );
    published.iter().any(|before| {
        before.session_id == now.session_id
            && before.global_ref == now.global_ref
            && KnownSession::same_names(std::slice::from_ref(before), std::slice::from_ref(&now))
    })
}

fn known_session(
    loaded: &ghostex_gx_core::LoadedPresentation,
    session: &ghostex_gx_core::protocol::PresentationSession,
    main_coordinator: bool,
    computer: &str,
    offline: bool,
) -> KnownSession {
    KnownSession {
        global_ref: if loaded.server_id.is_empty() {
            String::new()
        } else {
            format!(
                "{}:{}:{}",
                loaded.server_id, session.project_id, session.session_id
            )
        },
        project_id: session.project_id.clone(),
        session_id: session.session_id.clone(),
        title: row_title(session),
        agent_id: session.agent_id.clone().unwrap_or_default(),
        agent_name: session.agent_name.clone().unwrap_or_default(),
        agent_icon: session.agent_icon.clone().unwrap_or_default(),
        // The same test as the sidebar's crown (`is_coordinator` in gx-core's rows).
        coordinator: session.coordinator_role.as_deref() == Some("coordinator"),
        main_coordinator,
        // The phone's `isCoordinatorWorker`: started or linked by a coordinator, and no
        // coordinator itself (gx-chat-core `extras::agent_message_bubbles`).
        coordinator_worker: session.coordinator_role.as_deref() != Some("coordinator")
            && (session.started_by_coordinator
                || session
                    .coordinator_session_id
                    .as_deref()
                    .is_some_and(|id| !id.trim().is_empty())),
        // The composer's `+` picker shows each session's state, newest first.
        activity: session.activity.as_str().to_string(),
        // A released Native chat reads like any idle chat (CDXC:SessionSleep 2026-11-27 in gx-core selectors.rs).
        lifecycle_state: if session.non_cli_mode
            && session.lifecycle_state == ghostex_gx_protocol::LifecycleState::Sleeping
        {
            "running".to_string()
        } else {
            session.lifecycle_state.as_str().to_string()
        },
        active_at: session
            .meaningful_activity_at
            .clone()
            .or_else(|| session.last_active_at.clone())
            .unwrap_or_default(),
        computer: computer.to_string(),
        project_name: loaded
            .project(&session.project_id)
            .map(|project| project.title.trim().to_string())
            .unwrap_or_default(),
        offline,
    }
}

/// The list and its revision; revision 0 while the store has published nothing.
pub(crate) fn current() -> (u64, Arc<Vec<KnownSession>>) {
    let (revision, _, sessions) = current_named();
    (revision, sessions)
}

/// [`current`] with the revision of the names alone between the two.
pub(super) fn current_named() -> (u64, u64, Arc<Vec<KnownSession>>) {
    let published = PUBLISHED
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    published
        .as_ref()
        .map(|published| {
            (
                published.revision,
                published.names_revision,
                published.sessions.clone(),
            )
        })
        .unwrap_or_default()
}

/// This computer's gxserver id, empty before the store has loaded it.
pub(crate) fn home_server() -> String {
    PUBLISHED
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .map(|published| published.home_server.clone())
        .unwrap_or_default()
}

/// The session a composer mention names (`[<title>](<Global Ref>)`), for its chip's agent logo.
pub(crate) fn find(global_ref: &str) -> Option<KnownSession> {
    let target = ghostex_gx_chat_core::protocol::parse_global_session_ref(global_ref.trim())?;
    current()
        .1
        .iter()
        .find(|session| {
            session.project_id == target.project_id && session.session_id == target.session_id
        })
        .cloned()
}
