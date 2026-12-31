//! Starting with Spaces: when the sidebar suggests them to someone who has none, and what that
//! person can put into a Space they make in the sidebar.
//!
//! CDXC:Spaces 2026-12-30 DECISION:
//! User, of a new user's sidebar with a row holding only "+ Create space": "let's revamp the spaces area on a fully new main window sidebar + create space in the sidebar is bad". On the page "Spaces for a new user" they picked "One suggestion, at the right time" and wrote: "spaces disabled by default but we show that message at 6 projects and at 10 please telling user he can organize related projects into different profiles and swipe between them in the sidebar". So without a Space the sidebar shows nothing of Spaces but that card, once at each step, and New Space in its menu; nothing changes for people who have a Space.
//!
//! SEE-ALSO: apps/desktop/src/app/native_sidebar/space_start/ (the card, and making a Space in the
//! sidebar's own place), packages/settings-catalog/src/spaces.rs (`NEW_PROFILE_ENABLED`).

use std::collections::{BTreeMap, BTreeSet};

use super::collections::CollectionsState;
use super::inputs::SidebarInputs;
use super::machines::drawn_project_ids;
use super::projects::is_ghostex_own_project;
use super::spaces::SpacesState;
use super::workspaces::window_workspace;
use crate::keys::MachineId;
use crate::presentation_store::PresentationStore;
use crate::project_docs::SpaceMemberKind;

/// How many projects bring the card.
pub const SPACE_SUGGESTION_STEPS: [usize; 2] = [6, 10];

/// The step the card shows for, `None` when there is nothing to say. `answered_at` is the last step
/// it was answered at, 0 for never: someone who already has ten projects is asked once, not twice.
pub fn space_suggestion_step(projects: usize, answered_at: usize) -> Option<usize> {
    SPACE_SUGGESTION_STEPS
        .into_iter()
        .rev()
        .find(|step| projects >= *step)
        .filter(|step| *step > answered_at)
}

/// Whether any computer in the sidebar has a Space, `None` before this computer's are known, so
/// nothing is decided while the app loads.
pub fn has_any_space(store: &PresentationStore) -> Option<bool> {
    store
        .machine(&MachineId::Local)?
        .side_state()
        .spaces
        .as_ref()?;
    Some(store.machines().any(|(_, machine)| {
        machine
            .side_state()
            .spaces
            .as_ref()
            .is_some_and(|spaces| !spaces.spaces.is_empty())
    }))
}

/// One thing to tick for a Space: a project, or a Project Group, whose projects always share one
/// Space.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SpaceStartRow {
    pub kind: SpaceMemberKind,
    pub id: String,
    pub title: String,
    /// The projects it brings: 1 for a project.
    pub projects: usize,
    /// The Space it is in now, which it leaves when it is ticked.
    pub in_space: Option<String>,
}

/// This computer's own projects of this window, in the sidebar's order. Worktrees go with their
/// project, Ghostex's own projects stay in Home, and a folder that is a project only because an
/// agent's worker started there is none of the user's.
pub fn space_start_rows(store: &PresentationStore, inputs: &SidebarInputs) -> Vec<SpaceStartRow> {
    let local = MachineId::Local;
    let Some(machine) = store.machine(&local) else {
        return Vec::new();
    };
    let Some(loaded) = machine.loaded() else {
        return Vec::new();
    };
    let workspace = window_workspace(store, inputs, &local);
    let drawn: BTreeSet<&str> = drawn_project_ids(machine, inputs.host.parked_project_ids(&local))
        .into_iter()
        .collect();
    let side = machine.side_state();
    let collections = side
        .project_collections
        .as_ref()
        .map(CollectionsState::from_wire)
        .unwrap_or_default();
    let spaces = side
        .spaces
        .as_ref()
        .map(SpacesState::from_wire)
        .unwrap_or_default();
    let collection_of: BTreeMap<&str, usize> = collections
        .collections
        .iter()
        .enumerate()
        .flat_map(|(index, collection)| {
            let ids = collection.project_ids.iter();
            ids.map(move |id| (id.as_str(), index))
        })
        .collect();
    let mut rows: Vec<SpaceStartRow> = Vec::new();
    for project in loaded.projects() {
        let id = project.project_id.as_str();
        if !drawn.contains(id)
            || project.worktree.is_some()
            || project.bot_profile.is_some()
            || is_ghostex_own_project(project)
            || project.added_by_agent
            || workspace
                .as_ref()
                .is_some_and(|workspace| !workspace.shows_project(loaded, id))
        {
            continue;
        }
        let Some(index) = collection_of.get(id) else {
            rows.push(SpaceStartRow {
                kind: SpaceMemberKind::Project,
                id: id.to_string(),
                title: project.title.clone(),
                projects: 1,
                in_space: space_name_of(&spaces, SpaceMemberKind::Project, id),
            });
            continue;
        };
        let collection = &collections.collections[*index];
        let held = rows.iter_mut().find(|row| {
            row.kind == SpaceMemberKind::Collection && row.id == collection.collection_id
        });
        match held {
            Some(row) => row.projects += 1,
            None => rows.push(SpaceStartRow {
                kind: SpaceMemberKind::Collection,
                id: collection.collection_id.clone(),
                title: collection.title.clone(),
                projects: 1,
                in_space: space_name_of(
                    &spaces,
                    SpaceMemberKind::Collection,
                    &collection.collection_id,
                ),
            }),
        }
    }
    rows
}

fn space_name_of(spaces: &SpacesState, kind: SpaceMemberKind, id: &str) -> Option<String> {
    spaces
        .spaces
        .values()
        .find(|space| {
            let members = match kind {
                SpaceMemberKind::Collection => &space.member_collection_ids,
                SpaceMemberKind::Project => &space.member_project_ids,
            };
            members.iter().any(|member| member == id)
        })
        .map(|space| space.name.clone())
}

/// The icon and colour of a Space made without picking them, so that no two look alike while there
/// are looks left.
pub fn next_space_look(spaces: &SpacesState) -> (&'static str, &'static str) {
    const LOOKS: [(&str, &str); 8] = [
        ("rocket", "#3f8fc7"),
        ("book", "#3aa675"),
        ("flask", "#d6873f"),
        ("bolt", "#b36ad4"),
        ("package", "#d75b72"),
        ("cloud", "#2f9b95"),
        ("code", "#c4a23d"),
        ("stack", "#7c6df2"),
    ];
    let taken = |icon: &str, color: &str| {
        spaces
            .spaces
            .values()
            .any(|space| space.icon == icon || space.color == color)
    };
    LOOKS
        .into_iter()
        .find(|(icon, color)| !taken(icon, color))
        .unwrap_or(LOOKS[spaces.order.len() % LOOKS.len()])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Core;
    use serde_json::{json, Value};

    #[test]
    fn the_card_comes_at_six_projects_and_once_more_at_ten() {
        assert_eq!(space_suggestion_step(5, 0), None);
        assert_eq!(space_suggestion_step(6, 0), Some(6));
        assert_eq!(space_suggestion_step(9, 6), None);
        assert_eq!(space_suggestion_step(10, 6), Some(10));
        assert_eq!(space_suggestion_step(40, 10), None);
        // Ten projects from the start: one card, and none for the step passed over.
        assert_eq!(space_suggestion_step(12, 0), Some(10));
        // Projects taken away again bring nothing back.
        assert_eq!(space_suggestion_step(6, 10), None);
    }

    fn project(id: &str, extra: Value) -> Value {
        let mut row = json!({
            "projectId": id, "title": id, "path": format!("/w/{id}"), "pathState": "available",
            "groupIds": [], "sortKey": id,
            "createdAt": "2026-10-01T00:00:00.000Z", "updatedAt": "2026-10-01T00:00:00.000Z",
        });
        for (key, value) in extra.as_object().expect("fields") {
            row[key] = value.clone();
        }
        row
    }

    fn core_with(projects: Vec<Value>, side: Value) -> Core {
        let mut core = Core::new();
        read(&mut core, MachineId::Local, projects, side);
        core
    }

    /// `machine` sends its projects and side state.
    fn read(core: &mut Core, machine: MachineId, projects: Vec<Value>, side: Value) {
        let mut snapshot = json!({
            "revision": 1, "generatedAt": "2026-10-01T00:00:00.000Z",
            "projects": projects, "groups": [], "sessions": [],
        });
        for (key, value) in side.as_object().expect("side state") {
            snapshot[key] = value.clone();
        }
        let frame = json!({
            "type": "presentationSnapshot",
            "protocolVersion": crate::protocol::GXSERVER_PROTOCOL_VERSION,
            "serverId": "S9t", "revision": 1, "snapshot": snapshot,
        });
        core.handle_raw_frame(machine, &frame.to_string(), 1_790_000_000_000)
            .expect("the frame parses");
    }

    fn space(id: &str, name: &str, projects: &[&str]) -> Value {
        json!({ "spaceId": id, "name": name, "icon": "rocket", "color": "#3f8fc7",
            "memberCollectionIds": [], "memberProjectIds": projects })
    }

    #[test]
    fn only_the_users_own_projects_can_be_ticked_and_a_group_goes_as_one() {
        let core = core_with(
            vec![
                project("a", json!({})),
                project("b", json!({})),
                project("c", json!({})),
                project("d", json!({})),
                project("home", json!({ "isHome": true })),
                project("none", json!({ "isNoProject": true })),
                project("bot", json!({ "botProfile": "helper" })),
                project("a-tree", json!({ "worktree": { "parentProjectId": "a" } })),
                project("worker", json!({ "addedByAgent": true })),
                project("grouped-worker", json!({ "addedByAgent": true })),
            ],
            json!({
                "sidebarProjectCollections": {
                    "order": ["g"],
                    "collections": { "g": { "collectionId": "g", "title": "Client",
                        "color": "#3aa675", "projectIds": ["b", "grouped-worker", "d"] } },
                },
                "sidebarSpaces": { "order": ["s"], "spaces": { "s": space("s", "Work", &["c"]) } },
            }),
        );
        let rows = space_start_rows(core.presentation(), &SidebarInputs::default());
        let seen: Vec<_> = rows
            .iter()
            .map(|row| (row.id.as_str(), row.projects, row.in_space.as_deref()))
            .collect();
        assert_eq!(
            seen,
            [("a", 1, None), ("g", 2, None), ("c", 1, Some("Work"))]
        );
        assert_eq!(rows[1].title, "Client");
    }

    #[test]
    fn nothing_is_known_about_spaces_before_they_are_read() {
        assert_eq!(has_any_space(Core::new().presentation()), None);
        let with = |spaces: Value| {
            has_any_space(
                core_with(
                    vec![project("a", json!({}))],
                    json!({ "sidebarSpaces": spaces }),
                )
                .presentation(),
            )
        };
        assert_eq!(with(json!({ "order": [], "spaces": {} })), Some(false));
        assert_eq!(
            with(json!({ "order": ["s"], "spaces": { "s": space("s", "Work", &[]) } })),
            Some(true)
        );
    }

    #[test]
    fn a_space_on_another_computer_counts_too() {
        let none = json!({ "sidebarSpaces": { "order": [], "spaces": {} } });
        let one = json!({ "sidebarSpaces": {
            "order": ["s"], "spaces": { "s": space("s", "Work", &[]) } } });
        let mut core = core_with(vec![project("a", json!({}))], none.clone());
        read(
            &mut core,
            MachineId::Remote("other".into()),
            Vec::new(),
            none,
        );
        assert_eq!(has_any_space(core.presentation()), Some(false));
        read(
            &mut core,
            MachineId::Remote("third".into()),
            Vec::new(),
            one,
        );
        assert_eq!(has_any_space(core.presentation()), Some(true));
    }

    #[test]
    fn two_spaces_made_in_a_row_never_look_alike() {
        let mut document = crate::project_docs::SpacesDocument::default();
        let mut looks = BTreeSet::new();
        for turn in 0..8 {
            let look = next_space_look(&document.state);
            assert!(looks.insert(look), "{look:?} came twice");
            let made = crate::project_docs::plan_space_with_members(
                &document,
                &format!("Space {turn}"),
                look,
                None,
                &[],
                turn,
            );
            document = made.expect("a Space").1;
        }
        // Past the last look it still answers.
        next_space_look(&document.state);
    }
}
