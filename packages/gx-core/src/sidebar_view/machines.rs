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

/// The working and attention counts of one machine's tab.
///
/// CDXC:Sidebar 2026-09-20 WHY:
/// This is the cheap way to ask a cheap question and it is still O(projects x groups): every
/// project calls `project_members`, which scans the machine's whole group list. At thirty-five
/// projects that is about 1.2k group scans per recount, and a recount runs whenever that machine's
/// rows move. It is only ever paid for a machine the list is NOT built for (the selected one's
/// counts come out of its built groups), and it is cached until that machine's rows move, which is
/// what keeps it off a one-machine sidebar entirely. Measure it before optimising it: the first
/// machine anyone enables will say whether a per-machine session index is worth its invalidation.
pub(crate) fn machine_tab_summary(
    store: &PresentationStore,
    machine_id: &MachineId,
    parked: &BTreeSet<String>,
    ui: &SidebarUiState,
    collections: &CollectionsState,
) -> MachineSummary {
    let mut summary = MachineSummary::default();
    let Some(machine) = store.machine(machine_id) else {
        return summary;
    };
    let side_chat_needs = side_chat_needs(store, machine_id);
    let working_crews = sessions_with_working_crew(store, machine, machine_id);
    let drawn = drawn_project_ids(machine, parked);
    let section_key = match machine_id.remote_id() {
        None => LOCAL_MACHINE_ID.to_string(),
        Some(remote) => format!("remote:{remote}"),
    };
    let collection_id_by_project =
        hidden_collection_lookup(machine, parked, ui, collections, &section_key, &drawn);
    let home_project = machine.loaded().and_then(|loaded| {
        loaded
            .projects()
            .iter()
            .find(|project| project.is_home && !project.is_help_home)
            .map(|project| {
                (
                    project.project_id.as_str(),
                    ProjectKey {
                        machine: machine_id.clone(),
                        project_id: project.project_id.clone(),
                    }
                    .to_sidebar_group_id(),
                )
            })
    });
    for project_id in drawn {
        // Autopilot's supervisor project is never drawn on its own; its sessions live in Main Hub
        // while Main Hub is on and stay out of the counts while Main Hub is off.
        let is_autopilot = machine
            .loaded()
            .and_then(|loaded| loaded.project(project_id))
            .is_some_and(|project| project.autopilot_supervisor_project);
        let (counted_project_id, group_id) = if is_autopilot {
            let Some((home_id, home_group_id)) = home_project.as_ref() else {
                continue;
            };
            (*home_id, home_group_id.clone())
        } else {
            (
                project_id,
                ProjectKey {
                    machine: machine_id.clone(),
                    project_id: project_id.to_string(),
                }
                .to_sidebar_group_id(),
            )
        };
        // A project the user hid, or one filed in a collection the user hid, adds nothing to the
        // tab's dots (`assemble::counts_toward_dots`).
        if !super::assemble::counts_toward_dots(
            ui,
            &section_key,
            &group_id,
            collection_id_by_project
                .as_ref()
                .and_then(|lookup| lookup.get(counted_project_id))
                .map(String::as_str),
        ) {
            continue;
        }
        if machine.project_is_muted(project_id) {
            continue;
        }
        let members = project_members(store, machine, machine_id, project_id);
        let session_ids = members.session_ids.iter().chain(
            members
                .subgroups
                .iter()
                .flat_map(|subgroup| subgroup.session_ids.iter()),
        );
        for session_id in session_ids {
            let Some(session) = machine.effective_session(project_id, session_id) else {
                continue;
            };
            let session = session.quieted();
            let side_chats = side_chat_needs
                .get(&(session.project_id.clone(), session.session_id.clone()))
                .copied()
                .unwrap_or_default();
            // A worker counts only its red dot while it waits on the user alone
            // (`SessionRow::counted_tile_status`, CDXC:Coordinators 2026-12-07 in view.rs).
            if super::rows::session_is_worker(&session) {
                if super::rows::needs_user_only(&session, side_chats.approval) {
                    summary.count(Some(if session.awaiting_approval || side_chats.approval {
                        super::view::TileStatus::Approval
                    } else {
                        super::view::TileStatus::Failed
                    }));
                }
                continue;
            }
            // A coordinator counts as working for its workers (`SessionView::counted_tile_status`).
            let crew_working = !is_autopilot
                && super::rows::session_counts_its_crew(&session)
                && working_crews
                    .contains(&(session.project_id.as_str(), session.session_id.as_str()));
            // `SessionRow::tile_status`, after the same side-chat rollup as the row. The Autopilot
            // supervisor counts only its red and pink dots (`SessionRow::mark_autopilot_supervisor`),
            // a coordinator no finished turn while a worker works (`SessionRow::hold_finished_turn`).
            let held = crew_working && super::rows::session_has_unseen_finished_turn(&session);
            let own = tile_status(
                session.awaiting_approval || side_chats.approval,
                super::rows::session_failed(&session),
                ghostex_gx_protocol::session_has_question(
                    session.pending_question_count + side_chats.questions,
                    session.awaiting_answer || side_chats.awaiting_answer,
                ),
                if is_autopilot || held {
                    "idle"
                } else {
                    session.activity.as_str()
                },
                !is_autopilot && session.background_work_detected_at.is_some(),
            );
            summary.count(with_crew(own, crew_working));
        }
    }
    summary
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

/// The collection each of a machine's drawn projects is filed in (a worktree by its parent's), as
/// the list files them (`CollectionsState::collection_id_by_project`). `None` while none of the
/// machine's collections is hidden, or Show hidden is on: then no collection keeps a project out
/// of the counts, and the worktree parents, which take the machine's project facts, are not
/// worked out.
fn hidden_collection_lookup(
    machine: &MachinePresentation,
    parked: &BTreeSet<String>,
    ui: &SidebarUiState,
    collections: &CollectionsState,
    section_key: &str,
    drawn: &[&str],
) -> Option<std::collections::BTreeMap<String, String>> {
    let any_hidden = !ui.show_hidden
        && collections.collections.iter().any(|collection| {
            ui.hidden_items
                .hides_collection(&format!("{section_key}:{}", collection.collection_id))
        });
    if !any_hidden {
        return None;
    }
    let meta = super::projects::build_project_meta(machine, &[], parked);
    let project_ids: Vec<String> = drawn.iter().map(|id| id.to_string()).collect();
    Some(collections.collection_id_by_project(
        &project_ids,
        &|project_id| Some(project_id.to_string()),
        &|project_id| {
            meta.overlay(project_id)
                .and_then(|overlay| overlay.worktree.as_ref())
                .map(|worktree| worktree.parent_project_id.clone())
        },
    ))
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
