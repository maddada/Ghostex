//! Chief's rows: the session each computer flags `isChief` (server/src/chief/), drawn under the
//! Spaces bar instead of in its project's list (`PresentationSession::listed_in_sidebar`).
//!
//! CDXC:Chief 2026-11-08 DECISION:
//! User (Q1734, Q1741, Q1747): Chief is "its own row but under spaces bar (stays static while switching space)", one per computer. With computers combined the row shows this computer's Chief with a "+N" that unfolds the other computers' Chief rows under it, the way a coordinator's threads fold; with Separate by machine on, each computer's tab shows its own computer's Chief.
//! CDXC:Chief 2026-11-08 DECISION:
//! User (Q1911, Q1993): Main Hub's row is the header of the home project (the project at the home folder, server/src/chief/home.rs), with the home's loose sessions under it like a project's. With computers combined it is "one list with a small computer chip on each chat instead of one header per computer (keep the Main Hub row as the header)": every computer's home is merged into this computer's entry (merged.rs, `identity_of`), each other computer's chat carrying its chip and its own Main Hub chat listed there too. Separate by machine keeps one computer's home per tab. A computer with a Chief but no home project (an older gxserver) still gets the plain row under the Spaces bar. Supersedes one header per computer (Q1913).
//! SEE-ALSO: apps/desktop/src/app/native_sidebar/chief.rs (the renderer), apps/mobile/app (the phone's row).

use crate::keys::{MachineId, SessionKey};
use crate::presentation_store::PresentationStore;
use crate::LOCAL_MACHINE_ID;

use super::groups::FocusKey;
use super::inputs::{SectionId, SidebarInputs};
use super::rows::{session_row, RowContext};
use super::view::{GroupView, SessionRow, SessionView, TileStatus};

/// One computer's Chief.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChiefRowView {
    /// The machine tab id (`local` for this computer).
    pub machine_id: String,
    /// The computer's name, for the folded rows ("Chief · Hetzner").
    pub machine_label: String,
    pub is_local: bool,
    /// Its chat is the one open in the work area.
    pub is_focused: bool,
    pub row: SessionRow,
}

/// The Chief rows to draw: the selected machine's, or with `merging` every fed machine's, this
/// computer first. A machine whose Chief was never opened has none.
pub(crate) fn chief_rows(
    store: &PresentationStore,
    inputs: &SidebarInputs,
    selected: &MachineId,
    merging: bool,
    focus: &FocusKey,
    context: &RowContext<'_>,
) -> Vec<ChiefRowView> {
    let mut machines: Vec<MachineId> = vec![selected.clone()];
    if merging {
        machines = std::iter::once(MachineId::Local)
            .chain(
                inputs
                    .host
                    .machines
                    .iter()
                    .filter(|tab| !tab.is_local() && tab.fed && !tab.this_computer)
                    .map(|tab| MachineId::Remote(tab.machine_id.clone())),
            )
            .collect();
    }
    machines
        .into_iter()
        .filter_map(|machine| chief_row_for(store, inputs, &machine, focus, context))
        .collect()
}

/// One home group's header: the computer it is on and that computer's Chief.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HomeHeaderView {
    /// The home project's group.
    pub group_id: String,
    /// The machine tab id (`local` for this computer).
    pub machine_id: String,
    /// The computer's name, which the header shows with the computers combined.
    pub machine_label: String,
    /// Its short name (computer_short_names.rs), which its "Ask anything" row reads before the
    /// Chief's first open, the full name in the tooltip.
    pub machine_short_label: String,
    pub is_local: bool,
    /// That computer's Chief; `None` before its first open.
    pub chief: Option<ChiefRowView>,
    /// While `chief` is `None`: the most urgent of what the other computers' Ghostex AI want, for
    /// the "Ask anything" row (a row of its own carries it in `SessionRow::ghostex_ai_elsewhere`).
    pub elsewhere_dot: Option<TileStatus>,
}

/// The headers of the home groups the list draws, in list order.
pub(crate) fn home_headers(
    store: &PresentationStore,
    inputs: &SidebarInputs,
    groups: &[GroupView],
    focus: &FocusKey,
    context: &RowContext<'_>,
) -> Vec<HomeHeaderView> {
    groups
        .iter()
        .filter(|group| {
            group
                .core
                .project_context
                .as_ref()
                .is_some_and(|project| project.is_home)
                && super::assemble::owner_project_group_id(&group.core.group_id).is_none()
        })
        .map(|group| {
            let machine = group
                .core
                .remote_machine
                .as_ref()
                .map(|remote| MachineId::Remote(remote.machine_id.clone()))
                .unwrap_or(MachineId::Local);
            // With computers combined the one row is the main computer's.
            let machine = ghostex_ai_machine(store, inputs, focus, &machine);
            let machine_id = machine.remote_id().unwrap_or(LOCAL_MACHINE_ID).to_string();
            let machine_label = machine_label(inputs, &machine_id);
            let chief = chief_row_for(store, inputs, &machine, focus, context);
            let combined = inputs.host.merge_machines && !inputs.settings.separate_by_machine;
            let elsewhere_dot = (combined && chief.is_none())
                .then(|| {
                    let tabs = inputs.host.machines.iter();
                    tabs.filter(|tab| tab.is_local() || (tab.fed && !tab.this_computer))
                        .map(|tab| match tab.is_local() {
                            true => MachineId::Local,
                            false => MachineId::Remote(tab.machine_id.clone()),
                        })
                        .filter(|other| *other != machine)
                        .filter_map(|other| super::machines::ghostex_ai_status(store, &other))
                        .min()
                })
                .flatten();
            HomeHeaderView {
                group_id: group.core.group_id.clone(),
                machine_short_label: machine_short_label(inputs, &machine_id, &machine_label),
                machine_label,
                is_local: machine.is_local(),
                chief,
                elsewhere_dot,
                machine_id,
            }
        })
        .collect()
}

/// The machines that have a home project, drawn or not: their Chief is a home header, never the
/// row under the Spaces bar. Every machine the sidebar is fed counts, not only those whose Chief
/// was opened.
///
/// CDXC:Chief 2026-11-27 DECISION:
/// User (Q5286, answering the web build's extra "Ask Ghostex AI · Start here" row above the
/// Ghostex AI header): every computer's agent is a row under Ghostex AI, named by the computer.
/// This list was read from `chiefs`, which has no entry for a computer whose Chief was never
/// opened, so before the first open that computer drew the old row under the Spaces bar as well
/// as the "Ask anything" row under its home header.
pub(crate) fn machines_with_home(
    store: &PresentationStore,
    inputs: &SidebarInputs,
    chiefs: &[ChiefRowView],
) -> Vec<String> {
    let mut machines: Vec<(MachineId, String)> =
        vec![(MachineId::Local, LOCAL_MACHINE_ID.to_string())];
    machines.extend(
        inputs
            .host
            .machines
            .iter()
            .filter(|tab| !tab.is_local() && tab.fed && !tab.this_computer)
            .map(|tab| {
                (
                    MachineId::Remote(tab.machine_id.clone()),
                    tab.machine_id.clone(),
                )
            }),
    );
    for chief in chiefs.iter().filter(|chief| !chief.is_local) {
        if !machines.iter().any(|(_, id)| *id == chief.machine_id) {
            machines.push((
                MachineId::Remote(chief.machine_id.clone()),
                chief.machine_id.clone(),
            ));
        }
    }
    machines
        .into_iter()
        .filter(|(machine, _)| {
            store
                .machine(machine)
                .and_then(|entry| entry.loaded())
                .is_some_and(|loaded| loaded.projects().iter().any(|project| project.is_home))
        })
        .map(|(_, machine_id)| machine_id)
        .collect()
}

fn machine_label(inputs: &SidebarInputs, machine_id: &str) -> String {
    inputs
        .host
        .machine(machine_id)
        .map(|tab| tab.label.trim().to_string())
        .filter(|label| !label.is_empty())
        .unwrap_or_else(|| "Local".to_string())
}

/// The short name picked for that computer, else one made from its name
/// (CDXC:RemoteMachines 2026-12-05 in computer_short_names.rs).
fn machine_short_label(inputs: &SidebarInputs, machine_id: &str, full_name: &str) -> String {
    crate::computer_short_names::computer_short_name(
        full_name,
        inputs
            .host
            .machine(machine_id)
            .and_then(|tab| tab.picked_short_name.as_deref()),
    )
}

/// `machine`'s Chief, when it has one.
fn chief_row_for(
    store: &PresentationStore,
    inputs: &SidebarInputs,
    machine: &MachineId,
    focus: &FocusKey,
    context: &RowContext<'_>,
) -> Option<ChiefRowView> {
    let entry = store.machine(machine)?;
    let loaded = entry.loaded()?;
    let session = loaded.server_sessions().find(|session| session.is_chief)?;
    // The local patch (a rename, a read mark) applies to it like to any row; a session
    // hidden locally is not drawn.
    let session = entry.effective_session(&session.project_id, &session.session_id)?;
    let key = SessionKey {
        machine: machine.clone(),
        project_id: session.project_id.clone(),
        session_id: session.session_id.clone(),
    };
    let machine_id = machine.remote_id().unwrap_or(LOCAL_MACHINE_ID).to_string();
    let machine_label = machine_label(inputs, &machine_id);
    let is_focused = focus.focused_session_id.as_deref() == Some(session.session_id.as_str())
        && focus.active_project_id.as_deref() == Some(session.project_id.as_str());
    Some(ChiefRowView {
        is_local: machine.is_local(),
        is_focused,
        row: session_row(key, &session, None, None, context),
        machine_id,
        machine_label,
    })
}

/// Moves the Chief of Staff row into the home project's group when its session lives in another
/// project: a Chief started before the home existed runs in the Ghostex config folder's project
/// until its next New Chat, and its row still belongs at the top of Main Hub. Ask Ghostex AI's
/// chats, which live in that same project (`is_help_home`), join the home group of their computer
/// too while Main Hub is on, so turning it on moves nothing (CDXC:Chief 2026-11-19 in
/// server/src/chief/home.rs); while it is off that project is the home itself. Autopilot's
/// supervisor sessions (`is_autopilot`) join their computer's real Main Hub (`is_home &&
/// !is_help_home`) under the Autopilot section; while Main Hub is off they stay hidden from the
/// sidebar rather than keeping a Main Hub header open.
pub(crate) fn lift_into_home(plans: &mut [super::groups::GroupPlan], focus: &mut FocusKey) {
    let is_home_plan = |plan: &super::groups::GroupPlan| {
        plan.kind == super::groups::GroupKind::Project
            && plan.project.as_ref().is_some_and(|project| project.is_home)
    };
    let is_real_home_plan = |plan: &super::groups::GroupPlan| {
        plan.kind == super::groups::GroupKind::Project
            && plan
                .project
                .as_ref()
                .is_some_and(|project| project.is_home && !project.is_help_home)
    };
    if let Some(home) = plans.iter().position(is_home_plan) {
        for index in 0..plans.len() {
            if index == home {
                continue;
            }
            if let Some(at) = plans[index].rows.iter().position(|row| row.row.is_chief) {
                let source_group_id = plans[index].group_id.clone();
                let row = plans[index].rows.remove(at);
                if focus.active_group_id.as_deref() == Some(source_group_id.as_str())
                    && focus.focused_session_id.as_deref()
                        == row.row.key.as_ref().map(|key| key.session_id.as_str())
                {
                    focus.active_group_id = Some(plans[home].group_id.clone());
                }
                plans[home].rows.insert(0, row);
                break;
            }
        }
    }
    for index in 0..plans.len() {
        let plan = &plans[index];
        if plan.kind != super::groups::GroupKind::Project || plan.rows.is_empty() {
            continue;
        }
        let Some(project) = plan.project.as_ref() else {
            continue;
        };
        let lifts_help = project.is_help_home && !project.is_home;
        let lifts_autopilot = project.is_autopilot;
        if !lifts_help && !lifts_autopilot {
            continue;
        }
        let machine = plan
            .remote_machine
            .as_ref()
            .map(|remote| remote.machine_id.clone());
        let Some(target) = plans.iter().position(|candidate| {
            let matches_home = if lifts_autopilot {
                is_real_home_plan(candidate)
            } else {
                is_home_plan(candidate)
            };
            matches_home
                && candidate
                    .remote_machine
                    .as_ref()
                    .map(|remote| remote.machine_id.clone())
                    == machine
        }) else {
            continue;
        };
        let source_group_id = plans[index].group_id.clone();
        let target_group_id = plans[target].group_id.clone();
        if focus.active_group_id.as_deref() == Some(source_group_id.as_str()) {
            focus.active_group_id = Some(target_group_id);
        }
        let rows = std::mem::take(&mut plans[index].rows);
        plans[target].rows.extend(rows);
    }
}

/// Orders Main Hub's per-computer rows: every computer's Ask Ghostex AI row (Pinned) and every
/// computer's Autopilot supervisor row (Autopilot) shows as its own row, this computer's first and
/// the others after it in their order ([`name_home_chief_rows`] names them by computer).
///
/// CDXC:Chief 2026-11-27 DECISION:
/// User (Q5286 note, Q5287 B): "main hub needs to be renamed to Ghostex AI and it should show
/// each machine's agent separate in a row", each row reading the computer's name only. So the
/// Ghostex AI rows are no longer folded under a "+N": every computer's row shows, this
/// computer's first. Supersedes the 2026-11-24 Part 1 option A fold for these rows. Superseded for
/// Ghostex AI by [`one_ghostex_ai_row`] (2026-12-28); the Unified sidebar's list still orders them.
///
/// CDXC:Chief 2026-11-29 DECISION:
/// User (from the phone, approved on a Live page): "Pls make auto pilot sessions show like
/// ghostex ai sessions for each machine". The Autopilot section lists one row per computer, named
/// and iconed by its computer, this computer's first, exactly like the Ghostex AI rows; the
/// "Autopilot supervisor" lead row with its "+N" fold is gone, on the desktop and the phone.
/// Supersedes the 2026-11-24 fold Autopilot kept after the Ghostex AI rows lost theirs.
pub(crate) fn order_home_machine_rows(
    sessions: &mut Vec<SessionView>,
    section_by_session: &mut Vec<SectionId>,
    is_home: bool,
) {
    if !is_home {
        return;
    }
    order_machine_kind(sessions, section_by_session, SectionId::Pinned, |row| {
        row.is_chief
    });
    order_machine_kind(sessions, section_by_session, SectionId::Autopilot, |row| {
        row.is_autopilot_supervisor
    });
}

fn subtree_end(sessions: &[SessionView], root_idx: usize) -> usize {
    let mut end = root_idx + 1;
    while end < sessions.len() && sessions[end].nesting.depth > 0 {
        end += 1;
    }
    end
}

/// The computer a row runs on (`local` for this one).
fn row_machine_id(row: &SessionRow) -> String {
    row.key
        .as_ref()
        .and_then(|key| key.machine.remote_id())
        .unwrap_or(LOCAL_MACHINE_ID)
        .to_string()
}

/// Which of a computer's rows of one kind takes the computer's name: the awake one, else the
/// newest. After a usage-limit switch Autopilot starts a new supervisor and keeps the old one
/// asleep in the same project (server/src/server/autopilot_judge.rs), so a computer can have two;
/// the other keeps its own title.
fn naming_rank(row: &SessionRow) -> (bool, i64) {
    (
        row.lifecycle_state != "sleeping",
        row.timing.created_ms.unwrap_or(0),
    )
}

/// The position among `positions` of the row that takes its computer's name ([`naming_rank`];
/// the first on a tie).
fn named_position<'a>(
    positions: impl IntoIterator<Item = usize>,
    row_at: impl Fn(usize) -> &'a SessionRow,
) -> Option<usize> {
    positions
        .into_iter()
        .fold(None, |best, position| match best {
            Some(best) if naming_rank(row_at(position)) <= naming_rank(row_at(best)) => Some(best),
            _ => Some(position),
        })
}

/// Orders the matching rows of `section`: this computer's first, then each other computer's in
/// their order, each computer's named row ([`naming_rank`]) ahead of its others, each row with
/// its threads under it.
fn order_machine_kind(
    sessions: &mut Vec<SessionView>,
    section_by_session: &mut Vec<SectionId>,
    section: SectionId,
    matches: impl Fn(&SessionRow) -> bool,
) {
    let indices: Vec<usize> = sessions
        .iter()
        .enumerate()
        .filter(|(index, session)| {
            section_by_session[*index] == section
                && session.nesting.depth == 0
                && matches(&session.row)
        })
        .map(|(index, _)| index)
        .collect();
    if indices.len() < 2 {
        return;
    }
    let mut machines: Vec<String> = Vec::new();
    for &index in &indices {
        let machine = row_machine_id(&sessions[index].row);
        if !machines.contains(&machine) {
            machines.push(machine);
        }
    }
    if let Some(local) = machines
        .iter()
        .position(|machine| machine == LOCAL_MACHINE_ID)
    {
        let machine = machines.remove(local);
        machines.insert(0, machine);
    }
    let mut ordered: Vec<usize> = Vec::with_capacity(indices.len());
    for machine in &machines {
        let own: Vec<usize> = indices
            .iter()
            .copied()
            .filter(|&index| row_machine_id(&sessions[index].row) == *machine)
            .collect();
        let Some(named) = named_position(own.iter().copied(), |index| &sessions[index].row) else {
            continue;
        };
        ordered.push(named);
        ordered.extend(own.into_iter().filter(|&index| index != named));
    }
    if ordered == indices {
        return;
    }
    let anchor = indices[0];
    let mut moved = vec![false; sessions.len()];
    let mut order: Vec<usize> = (0..anchor).collect();
    for &root in &ordered {
        for index in root..subtree_end(sessions, root) {
            moved[index] = true;
            order.push(index);
        }
    }
    order.extend((anchor..sessions.len()).filter(|&index| !moved[index]));
    let mut old_sessions: Vec<Option<SessionView>> = sessions.drain(..).map(Some).collect();
    let old_sections: Vec<SectionId> = std::mem::take(section_by_session);
    for index in order {
        if let Some(session) = old_sessions[index].take() {
            sessions.push(session);
            section_by_session.push(old_sections[index]);
        }
    }
}

/// Each computer's Autopilot supervisor row reads that computer's name (the 2026-11-29 decision at
/// [`order_home_machine_rows`]), and Ghostex AI's row "Ghostex AI" whatever its chat is called. The
/// tooltip says what the row is and on which computer.
pub(crate) fn name_home_chief_rows(plans: &mut [super::groups::GroupPlan], inputs: &SidebarInputs) {
    for plan in plans.iter_mut().filter(|plan| {
        plan.kind == super::groups::GroupKind::Project
            && plan.project.as_ref().is_some_and(|project| project.is_home)
    }) {
        // One named row per computer and kind (`naming_rank`); any other keeps its own title.
        let mut named: Vec<usize> = Vec::new();
        let mut kinds: Vec<(bool, String)> = Vec::new();
        for row in &plan.rows {
            if row.row.is_chief || row.row.is_autopilot_supervisor {
                let kind = (row.row.is_chief, row_machine_id(&row.row));
                if !kinds.contains(&kind) {
                    kinds.push(kind);
                }
            }
        }
        for (is_chief, machine_id) in &kinds {
            let positions = plan.rows.iter().enumerate().filter(|(_, row)| {
                (row.row.is_chief || row.row.is_autopilot_supervisor)
                    && row.row.is_chief == *is_chief
                    && row_machine_id(&row.row) == *machine_id
            });
            if let Some(position) = named_position(positions.map(|(index, _)| index), |index| {
                &plan.rows[index].row
            }) {
                named.push(position);
            }
        }
        for index in named {
            let row = &mut plan.rows[index];
            let machine_id = row_machine_id(&row.row);
            let full_name = machine_label(inputs, &machine_id);
            // Its short name; the full name stays in the tooltip.
            let label = if row.row.is_chief {
                CHIEF_TITLE.to_string()
            } else {
                machine_short_label(inputs, &machine_id, &full_name)
            };
            // Ghostex AI is one row with its own icon; Autopilot's rows read their computers.
            let by_computer = !row.row.is_chief;
            let what = if row.row.is_chief {
                CHIEF_TITLE
            } else {
                AUTOPILOT_SUPERVISOR_TITLE
            };
            let tooltip = format!("{what} on {full_name}");
            if row.row.named_by_computer == by_computer
                && row.row.display_title == label
                && row.row.title_tooltip == tooltip
            {
                continue;
            }
            let mut named = (*row.row).clone();
            named.title_tooltip = tooltip;
            named.display_title = label;
            named.named_by_computer = by_computer;
            row.row = std::sync::Arc::new(named);
        }
    }
}

/// The computer whose Ghostex AI the row of `home`'s group is: with the computers combined the main
/// computer (Settings > Sync, `PresentationProject::main_computer_id`) while it is connected and has
/// a Ghostex AI, else `home` itself; and the one whose Ghostex AI is open while it is.
fn ghostex_ai_machine(
    store: &PresentationStore,
    inputs: &SidebarInputs,
    focus: &FocusKey,
    home: &MachineId,
) -> MachineId {
    if !inputs.host.merge_machines || inputs.settings.separate_by_machine {
        return home.clone();
    }
    // The list has no rows of a computer that dropped out while such computers are hidden
    // (merged.rs), so its Ghostex AI can't be the row, open or not.
    let has_rows = |machine: &MachineId| {
        !inputs.settings.hide_disconnected_machines
            || !super::machines::is_out_of_reach(store, machine)
    };
    // Another computer's Ghostex AI, opened from the pill above the chat box, is the row while it
    // is the open chat, so the open chat always has a row.
    let opened = store.machines().find(|(machine, entry)| {
        let rows = entry.loaded().filter(|_| has_rows(machine));
        rows.is_some_and(|loaded| {
            loaded.server_sessions().any(|session| {
                session.is_chief
                    && focus.focused_session_id.as_deref() == Some(session.session_id.as_str())
            })
        })
    });
    if let Some((machine, _)) = opened {
        return machine.clone();
    }
    let homes = |machine: &MachineId| {
        store
            .machine(machine)
            .and_then(|entry| entry.loaded())
            .and_then(|loaded| loaded.projects().iter().find(|project| project.is_home))
    };
    let Some(main) = homes(&MachineId::Local).and_then(|home| home.main_computer_id.as_deref())
    else {
        return home.clone();
    };
    store
        .machines()
        .filter(|(machine, _)| match machine.remote_id() {
            None => true,
            Some(id) => inputs.host.machine(id).is_some_and(|tab| {
                tab.fed && !tab.this_computer && tab.state == super::MACHINE_STATE_CONNECTED
            }),
        })
        .find(|(machine, entry)| {
            homes(machine).is_some()
                && has_rows(machine)
                && entry
                    .loaded()
                    .is_some_and(|loaded| loaded.server_id == main)
        })
        .map_or_else(|| home.clone(), |(machine, _)| machine.clone())
}

/// Leaves Ghostex AI's group its one row and puts every other chat of it in Chats, the group of the
/// chats without a project.
///
/// CDXC:Chief 2026-12-28 DECISION:
/// User (Q3448, picked "B. Ghostex AI is one row, and there is one list"): "Ghostex AI becomes a single row you click to talk to it. It has no list under it. All chats without a project are in Chats." It keeps two answers of 2026-12-24: "Ghostex AI is always exactly one row" with its workers "in the project they work in" (Q84), and the other computers' chats under Earlier Chats (Q83). So with computers combined the row is the main computer's ([`ghostex_ai_machine`]); the other computers' Ghostex AI open from the pill above the chat box (Q3465, apps/desktop native_chat/where_pill.rs) and are the row while they are open; sleeping earlier chats are in the row's Earlier Chats (apps/desktop native_sidebar/chief.rs); an earlier chat that is awake or open is in Chats, so nothing that runs is out of sight. Supersedes a row per computer (Q5287 B, 2026-11-27), the "Sessions" of Ghostex Help under Ghostex AI, and Ghostex AI's threads under its row (2026-12-01 in thread_fold.rs). The Unified sidebar and Autopilot's own list are as before. A computer from before No project has no Chats, so its chats stay under the row.
/// SEE-ALSO: apps/mobile/app/src/components/sessions/drawerModel.ts (the phone's twin).
///
/// Returns the Ghostex AI chats no list draws after this, each with the group of the row that
/// stands for it, which Active projects reads too (active_projects.rs).
pub(crate) fn one_ghostex_ai_row(
    plans: &mut [super::groups::GroupPlan],
    focus: &mut FocusKey,
    store: &PresentationStore,
    inputs: &SidebarInputs,
) -> Vec<(String, std::sync::Arc<SessionRow>)> {
    let mut not_drawn = Vec::new();
    let is_project =
        |plan: &super::groups::GroupPlan| plan.kind == super::groups::GroupKind::Project;
    let machine_of = |plan: &super::groups::GroupPlan| {
        plan.remote_machine
            .as_ref()
            .map_or(MachineId::Local, |remote| {
                MachineId::Remote(remote.machine_id.clone())
            })
    };
    let is_chats = |plan: &super::groups::GroupPlan| {
        is_project(plan)
            && plan
                .project
                .as_ref()
                .is_some_and(|project| project.is_no_project)
    };
    for plan in plans.iter_mut().filter(|plan| is_chats(plan)) {
        plan.title = crate::CHATS_NAME.to_string();
    }
    for home in 0..plans.len() {
        if !is_project(&plans[home])
            || !plans[home]
                .project
                .as_ref()
                .is_some_and(|project| project.is_home)
        {
            continue;
        }
        let own = machine_of(&plans[home]);
        let shown = ghostex_ai_machine(store, inputs, focus, &own);
        let combined = inputs.host.merge_machines && !inputs.settings.separate_by_machine;
        let chats = plans
            .iter()
            .position(|plan| is_chats(plan) && machine_of(plan) == own)
            .or_else(|| combined.then(|| plans.iter().position(is_chats)).flatten());
        let shown_id = shown.remote_id().unwrap_or(LOCAL_MACHINE_ID);
        let mut kept = Vec::new();
        let mut moved = Vec::new();
        let mut rows = std::mem::take(&mut plans[home].rows);
        let mut left_groups = vec![plans[home].group_id.clone()];
        // `lift_into_home` brings only this computer's help chats; another computer's stood in a
        // group of their own.
        for index in 0..plans.len() {
            let helps = combined
                && chats.is_some()
                && index != home
                && is_project(&plans[index])
                && plans[index]
                    .project
                    .as_ref()
                    .is_some_and(|project| project.is_help_home && !project.is_home);
            if helps && !plans[index].rows.is_empty() {
                left_groups.push(plans[index].group_id.clone());
                rows.extend(std::mem::take(&mut plans[index].rows));
            }
        }
        // What the rows left out here want shows on the one that stays.
        let mut elsewhere = Vec::new();
        for row in rows {
            if row.row.is_chief {
                if row_machine_id(&row.row) == shown_id {
                    kept.push(row);
                } else if let Some(key) = &row.row.key {
                    elsewhere.extend(super::machines::ghostex_ai_status(store, &key.machine));
                    not_drawn.push((plans[home].group_id.clone(), row.row));
                }
            } else if row.row.is_earlier_chief
                && row.row.lifecycle_state == "sleeping"
                && row.row.key.as_ref().map(|key| key.session_id.as_str())
                    != focus.focused_session_id.as_deref()
            {
                not_drawn.push((plans[home].group_id.clone(), row.row));
            } else if chats.is_some() {
                moved.push(row);
            } else {
                kept.push(row);
            }
        }
        if let Some(row) = kept.iter_mut().find(|row| row.row.is_chief) {
            elsewhere.sort();
            if row.row.ghostex_ai_elsewhere != elsewhere {
                std::sync::Arc::make_mut(&mut row.row).ghostex_ai_elsewhere = elsewhere;
            }
        }
        plans[home].rows = kept;
        let Some(chats) = chats else { continue };
        let focus_moves = focus
            .active_group_id
            .as_ref()
            .is_some_and(|active| left_groups.contains(active))
            && moved.iter().any(|row| {
                row.row.key.as_ref().map(|key| key.session_id.as_str())
                    == focus.focused_session_id.as_deref()
            });
        if focus_moves {
            focus.active_group_id = Some(plans[chats].group_id.clone());
        }
        plans[chats].rows.extend(moved);
    }
    not_drawn
}

/// What the Ghostex AI rows are called together (the home entry's header) and in a tooltip.
pub const CHIEF_TITLE: &str = "Ghostex AI";

/// What an Autopilot supervisor row is, in its tooltip once the row reads its computer's name.
const AUTOPILOT_SUPERVISOR_TITLE: &str = "Autopilot supervisor";

/// What [`split_autopilot_rows`] found: whether any computer has an Autopilot row, whether the
/// list is drawn as Autopilot's, and how those rows count for the rail's Autopilot button.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct AutopilotSplit {
    pub(crate) available: bool,
    pub(crate) mode: bool,
    pub(crate) counts: super::view::MachineSummary,
}

/// Whether `row` is Autopilot's: one of its supervisor sessions, or a thread one of them started.
fn is_autopilot_row(row: &SessionRow, autopilot_keys: &[SessionKey]) -> bool {
    row.is_autopilot_supervisor
        || row
            .coordinator_parent
            .as_ref()
            .is_some_and(|parent| autopilot_keys.contains(parent))
}

/// Takes Autopilot's rows out of the Ghostex AI entry, or, while the list is Autopilot's, keeps
/// only them there.
///
/// CDXC:Autopilot 2026-12-05 DECISION:
/// User: "i think we only show the autopilot rows when i click on autopilot new icon in the rail that shows me sidebar of autopilot threads that i can click on and see basically (like we do for hermes bots now where they have their own space". The Ghostex AI entry keeps only the Ghostex AI rows. The rail's Autopilot button (`sidebar_rail.rs`) puts the sidebar in [`SidebarMode::Autopilot`]: the list is then only Autopilot's rows, one per computer named by its computer as before (`order_home_machine_rows`, `name_home_chief_rows`), with no header, Space or project around them, the way the Hermes button shows only the bots. With no Autopilot row on any computer the mode reads as Projects and the button is hidden. The Unified sidebar, which has no such mode, keeps them where they were. Supersedes the Autopilot section under the Ghostex AI header (2026-11-29 at `order_home_machine_rows`).
/// SEE-ALSO: apps/desktop/src/app/sidebar_rail/host.rs (the button), apps/desktop/src/app/native_sidebar/rows.rs (the list), apps/mobile/app (the phone's same place).
pub(crate) fn split_autopilot_rows(
    plans: &mut [super::groups::GroupPlan],
    inputs: &SidebarInputs,
) -> AutopilotSplit {
    let mut split = AutopilotSplit::default();
    if inputs.settings.unified_sidebar {
        return split;
    }
    let is_home = |plan: &super::groups::GroupPlan| {
        plan.kind == super::groups::GroupKind::Project
            && plan.project.as_ref().is_some_and(|project| project.is_home)
    };
    let autopilot_keys: Vec<SessionKey> = plans
        .iter()
        .filter(|plan| is_home(plan))
        .flat_map(|plan| plan.rows.iter())
        .filter(|row| row.row.is_autopilot_supervisor)
        .filter_map(|row| row.row.key.clone())
        .collect();
    split.available = !autopilot_keys.is_empty();
    split.mode =
        split.available && inputs.ui.collapse.sidebar_mode == super::inputs::SidebarMode::Autopilot;
    for plan in plans.iter_mut().filter(|plan| is_home(plan)) {
        for row in plan
            .rows
            .iter()
            .filter(|row| is_autopilot_row(&row.row, &autopilot_keys))
        {
            split.counts.count(row.row.counted_tile_status());
        }
        let keep_autopilot = split.mode;
        plan.rows
            .retain(|row| is_autopilot_row(&row.row, &autopilot_keys) == keep_autopilot);
    }
    split
}
