//! The machine tabs: which projects a machine would draw, and the counts its badge shows.
//!
//! The selected machine's list is built in full, so its counts come out of the built groups
//! (`assemble`). Every OTHER machine still has a tab with a badge, and building its whole list to
//! read its counts would be the expensive way to ask a cheap question. The counts here walk the
//! store directly, over exactly the sessions the list would draw, and share the row build's
//! side-chat rollup so each visible parent carries its side chats' questions and approvals.
//!
//! SEE-ALSO: the deleted sidebar page's `model.ts`, which counted
//! `state.groupOrder.filter(machine).flatMap(sessionIdsByGroup)` through `getGroupSessionSummary`.
//! Browser tabs are in that list too and always count zero (an idle row with no pending question),
//! so they are left out here rather than mirrored.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::Arc;

use ghostex_gx_protocol::PresentationSession;

use crate::keys::{MachineId, ProjectKey, SessionKey};
use crate::presentation_store::{MachinePresentation, PresentationStore};

use super::collections::CollectionsState;
use super::groups::GroupPlan;
use super::inputs::{SidebarHostInputs, SidebarUiState, LOCAL_MACHINE_ID};
use super::membership::project_members;
use super::rows::side_chat_needs;
use super::threads::with_ancestors;
use super::view::{tile_status, with_crew, MachineSummary, TileStatus};

/// Whether `machine`'s rows are held while its stream is not live, so they draw faded. Never this
/// computer.
pub(super) fn is_out_of_reach(store: &PresentationStore, machine: &MachineId) -> bool {
    !machine.is_local()
        && store.machine(machine).is_some_and(|entry| {
            entry.loaded().is_some() && entry.connection().phase != crate::ConnectionPhase::Live
        })
}

/// What `machine`'s Ghostex AI wants the user for: an approval (or it failed), a question, or a
/// finished answer nobody has seen. `None` while it wants nothing, works, is muted, or its computer
/// is not connected, so an old dot never stays.
///
/// CDXC:Chief 2026-12-29 DECISION:
/// User (Q3581, picked "Also when it's finished", issue #3225): Ghostex AI's one row shows the most urgent dot of the Ghostex AIs on the other computers: red, pink, and blue when it has finished. The pill above the chat box and that computer in its list show the same dot, and opening the chat clears it. It keeps the one row of 2026-12-28 (`one_ghostex_ai_row` in chief.rs), which had dropped the other computers' status with their rows.
/// SEE-ALSO: apps/desktop/src/app/native_chat/where_pill.rs (the pill), apps/mobile/app/src/contract/chief.ts (the phone's twin).
pub fn ghostex_ai_status(store: &PresentationStore, machine: &MachineId) -> Option<TileStatus> {
    ghostex_ai_activity(store, machine).filter(|status| *status != TileStatus::Working)
}

/// [`ghostex_ai_status`] with its work: `Working` while it works, also while its finished turn waits
/// for its workers. What the pill's list says beside each computer.
pub fn ghostex_ai_activity(store: &PresentationStore, machine: &MachineId) -> Option<TileStatus> {
    if is_out_of_reach(store, machine) {
        return None;
    }
    let entry = store.machine(machine)?;
    let loaded = entry.loaded()?;
    let chief = loaded.server_sessions().find(|session| session.is_chief)?;
    if entry.project_is_muted(&chief.project_id) {
        return None;
    }
    let session = entry.effective_session(&chief.project_id, &chief.session_id)?;
    let session = session.quieted();
    // What its side chats wait on counts as its own, as on a row (`side_chat_needs`).
    let (mut approval, mut question) = (session.awaiting_approval, session.has_question());
    for side in loaded.server_sessions().filter(|side| {
        side.project_id == chief.project_id
            && side.side_chat_parent_session_id.as_deref() == Some(chief.session_id.as_str())
    }) {
        let side = side.quieted();
        approval |= side.awaiting_approval;
        question |= side.has_question();
    }
    tile_status(
        approval,
        super::rows::session_failed(&session),
        question,
        session.activity.as_str(),
        false,
    )
    // Its finished turn waits for its workers here too, as on its own row (`hold_finished_turn`).
    .map(|status| {
        let key = SessionKey {
            machine: machine.clone(),
            project_id: session.project_id.clone(),
            session_id: session.session_id.clone(),
        };
        if status == TileStatus::Attention && finished_turn_waits_for_crew(store, &key, &session) {
            TileStatus::Working
        } else {
            status
        }
    })
}

/// Marks each row whose computer can be reached while its group's can't, or the other way round
/// (`SessionRow::is_out_of_reach`), once every row is in the group that draws it.
///
/// A coordinator's thread on another computer is never marked as away: a click on it connects to
/// that computer first (native_sidebar/sessions.rs), and a faded terminal opens only while its
/// computer is connecting (app/row_wait.rs).
pub(super) fn mark_rows_out_of_reach(store: &PresentationStore, plans: &mut [GroupPlan]) {
    let away: HashSet<&MachineId> = store
        .machines()
        .map(|(machine, _)| machine)
        .filter(|machine| is_out_of_reach(store, machine))
        .collect();
    if away.is_empty() {
        return;
    }
    for plan in plans {
        for row in &mut plan.rows {
            let Some(key) = row.row.key.as_ref() else {
                continue;
            };
            let is_away = away.contains(&key.machine);
            if row.row.is_out_of_reach.unwrap_or(plan.is_stale) == is_away
                || (is_away && row.row.is_borrowed_thread())
            {
                continue;
            }
            Arc::make_mut(&mut row.row).is_out_of_reach = Some(is_away);
        }
    }
}

/// The projects a machine draws: everything loaded, minus the ones it parked as Recent Projects
/// and the ones a local close hid. The same filter `build_project_meta` applies before it orders
/// them, without the ordering, which a count does not need.
pub(super) fn drawn_project_ids<'a>(
    machine: &'a MachinePresentation,
    parked: &BTreeSet<String>,
) -> Vec<&'a str> {
    let Some(loaded) = machine.loaded() else {
        return Vec::new();
    };
    loaded
        .projects()
        .iter()
        .map(|project| project.project_id.as_str())
        .filter(|project_id| {
            !parked.contains(*project_id)
                && !machine.is_project_hidden(project_id)
                && machine
                    .domain_project(project_id)
                    .and_then(|project| project.get("isRecentProject"))
                    .and_then(serde_json::Value::as_bool)
                    != Some(true)
        })
        .collect()
}

/// A session's project and id.
type RawKey<'a> = (&'a str, &'a str);

/// The sessions of a machine with a worker under them, at any depth, that works: the store's twin of
/// `ThreadTally::crew_working`, its threads on other computers as their coordinator reports them.
fn sessions_with_working_crew<'a>(
    store: &PresentationStore,
    machine: &'a MachinePresentation,
    machine_id: &MachineId,
) -> HashSet<RawKey<'a>> {
    let Some(loaded) = machine.loaded() else {
        return HashSet::new();
    };
    let mut parents: HashMap<RawKey<'a>, RawKey<'a>> = HashMap::new();
    let mut working: Vec<RawKey<'a>> = Vec::new();
    for session in loaded.server_sessions() {
        let own = (session.project_id.as_str(), session.session_id.as_str());
        let works_elsewhere = session
            .coordinator_remote_threads
            .iter()
            .flatten()
            .filter(|thread| thread.thread_state.as_deref() == Some("working"))
            .any(|thread| {
                store
                    .machine_for_server_session(
                        &thread.server_id,
                        &thread.project_id,
                        &thread.session_id,
                    )
                    .filter(|other| other != machine_id)
                    .and_then(|other| store.machine(&other))
                    .is_some_and(|other| !other.project_is_muted(&thread.project_id))
            });
        if works_elsewhere {
            working.push(own);
        }
        let link = |project: &'a Option<String>, session: &'a Option<String>| {
            Some((project.as_deref()?, session.as_deref()?))
        };
        let Some(parent) = link(
            &session.coordinator_project_id,
            &session.coordinator_session_id,
        )
        .or_else(|| link(&session.lead_project_id, &session.lead_session_id)) else {
            continue;
        };
        let Some(shown) = machine
            .effective_session(own.0, own.1)
            .filter(|shown| shown.listed_in_sidebar())
        else {
            continue;
        };
        parents.insert(own, parent);
        let state = shown.coordinator_thread_state.as_deref();
        if super::rows::session_is_worker(&shown)
            && state != Some("done")
            && (state == Some("working") || shown.activity.as_str() == "working")
            && !machine.project_is_muted(own.0)
        {
            working.push(parent);
        }
    }
    working
        .iter()
        .flat_map(|first| with_ancestors(first, |key| parents.get(key)))
        .copied()
        .collect()
}

/// Whether `session` is a coordinator whose finished turn waits for a worker under it that works
/// (`SessionRow::hold_finished_turn`), for what draws a session's dot off the store.
pub fn finished_turn_waits_for_crew(
    store: &PresentationStore,
    key: &SessionKey,
    session: &PresentationSession,
) -> bool {
    super::rows::session_has_unseen_finished_turn(session)
        && super::rows::session_counts_its_crew(session)
        && store.machine(&key.machine).is_some_and(|machine| {
            sessions_with_working_crew(store, machine, &key.machine)
                .contains(&(key.project_id.as_str(), key.session_id.as_str()))
        })
}

/// Whether ANY machine the store holds draws a project group, which is what the empty state's
/// "have we ever seen a project" test asks.
///
/// `hasKnownSidebarProjectInventory` reads `workspaceGroupIds`, which spans every machine, so a
/// user whose only projects live on a remote machine must not be shown first-run copy.
pub(crate) fn any_machine_draws_a_project(
    store: &PresentationStore,
    host: &SidebarHostInputs,
) -> bool {
    store.machines().any(|(machine_id, machine)| {
        !drawn_project_ids(machine, host.parked_project_ids(machine_id)).is_empty()
    })
}
