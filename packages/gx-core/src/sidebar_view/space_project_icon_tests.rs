//! A Space whose tile shows its first project's icon: which project, and what it falls back to.

use std::collections::BTreeMap;
use std::sync::Arc;

use super::assemble::{assemble, AssembleInput};
use super::collections::{Collection, CollectionsState};
use super::groups::{GroupBuild, GroupPlan, ProjectContextInput};
use super::hide_empty_tests::{build, plan};
use super::inputs::{MachineTabInput, SidebarHostInputs, SidebarSettings, SidebarUiState};
use super::projects::ProjectMeta;
use super::spaces::{Space, SpacesState};
use super::view::{OrderKind, RemoteMachineView, SidebarView, SpaceView};

const LOGO: &str = "data:image/png;base64,iVBORw0KGgo";

/// A project, its icon, and the computer it is on when that is not this one.
type Project = (&'static str, Option<&'static str>, Option<&'static str>);

struct List {
    projects: Vec<Project>,
    source: Option<&'static str>,
    logo: Option<&'static str>,
    groups: Vec<(&'static str, Vec<&'static str>)>,
    settings: SidebarSettings,
    ui: SidebarUiState,
    host: SidebarHostInputs,
    previous: Vec<SpaceView>,
}

impl List {
    fn of(projects: &[Project]) -> Self {
        let mut ui = SidebarUiState::default();
        ui.collapse
            .selected_space_by_section
            .insert(ui.section_key(), "work".to_string());
        Self {
            projects: projects.to_vec(),
            source: Some("firstProject"),
            logo: None,
            groups: Vec::new(),
            settings: SidebarSettings::default(),
            ui,
            host: SidebarHostInputs::default(),
            previous: Vec::new(),
        }
    }

    fn view(&self) -> SidebarView {
        let plans: Vec<GroupPlan> = self
            .projects
            .iter()
            .map(|(project, icon, machine)| GroupPlan {
                project: Some(Arc::new(ProjectContextInput {
                    project_id: project.to_string(),
                    discovered_icon_data_url: icon.map(Arc::from),
                    ..ProjectContextInput::default()
                })),
                remote_machine: machine.map(|machine| RemoteMachineView {
                    machine_id: machine.to_string(),
                    machine_name: machine.to_string(),
                    project_id: None,
                }),
                ..plan(project)
            })
            .collect();
        let builds: BTreeMap<String, GroupBuild> = self
            .projects
            .iter()
            .map(|(project, ..)| {
                (
                    format!("project:{project}"),
                    build(project, 0, false, false),
                )
            })
            .collect();
        let space = |id: &str, source: Option<&str>, members: Vec<String>| Space {
            space_id: id.to_string(),
            name: id.to_string(),
            icon: "rocket".to_string(),
            color: "#3f8fc7".to_string(),
            member_project_ids: members,
            logo: self.logo.map(str::to_string),
            icon_source: source.map(str::to_string),
            ..Space::default()
        };
        // Projects named `x-…` are in the other Space.
        let (other, work): (Vec<String>, Vec<String>) = self
            .projects
            .iter()
            .map(|(project, ..)| project.to_string())
            .partition(|project| project.starts_with("x-"));
        let mut work_space = space("work", self.source, work);
        // The groups are Work's.
        work_space.member_collection_ids = self
            .groups
            .iter()
            .map(|group| group.0.to_string())
            .collect();
        let spaces = SpacesState {
            order: vec!["work".to_string(), "play".to_string()],
            spaces: [
                ("work".to_string(), work_space),
                ("play".to_string(), space("play", None, other)),
            ]
            .into(),
        };
        let meta = ProjectMeta {
            project_order: self.projects.iter().map(|row| row.0.to_string()).collect(),
            project_settings_count: self.projects.len(),
            ..ProjectMeta::default()
        };
        let summaries = BTreeMap::new();
        let any = || true;
        assemble(AssembleInput {
            placed: &Default::default(),
            listed_in: &Default::default(),
            active_facts: &Default::default(),
            ghostex_ai_not_drawn: &[],
            left_out_groups: &Default::default(),
            computers: Vec::new(),
            plans: &plans,
            builds: &builds,
            meta: &meta,
            ui: &self.ui,
            settings: &self.settings,
            host: &self.host,
            joined_spaces: Default::default(),
            spaces: Some(spaces),
            spaces_enabled: true,
            previous_spaces: &self.previous,
            autopilot: Default::default(),
            collections: CollectionsState {
                collections: self
                    .groups
                    .iter()
                    .map(|(id, projects)| Collection {
                        collection_id: id.to_string(),
                        title: id.to_string(),
                        color: "#3f8fc7".to_string(),
                        project_ids: projects.iter().map(|id| id.to_string()).collect(),
                    })
                    .collect(),
            },
            local_machine_loaded: true,
            tag_filter_labels: Vec::new(),
            machine_summaries: &summaries,
            any_machine_draws_a_project: &any,
            now_ms: 1,
        })
        .0
    }

    /// The Work Space's tile: the picture drawn, else the icon id.
    fn tile(&self) -> String {
        let view = self.view();
        let space = view.spaces.iter().find(|space| space.id == "work");
        let space = space.expect("the Work space");
        space.logo.clone().unwrap_or_else(|| space.icon.clone())
    }
}

#[test]
fn the_tile_is_the_first_projects_icon_and_follows_a_reorder() {
    let list = List::of(&[
        ("x-a", Some("X"), None),
        ("a", Some("A"), None),
        ("b", Some("B"), None),
    ]);
    assert_eq!(list.tile(), "A", "another Space's project does not count");
    let moved = List::of(&[("b", Some("B"), None), ("a", Some("A"), None)]);
    assert_eq!(moved.tile(), "B");
    let changed = List::of(&[("b", Some("B2"), None), ("a", Some("A"), None)]);
    assert_eq!(changed.tile(), "B2");
}

#[test]
fn the_first_drawn_project_counts_groups_included() {
    let mut list = List::of(&[
        ("a", Some("A"), None),
        ("b", Some("B"), None),
        ("c", Some("C"), None),
    ]);
    // The group sits where its first project is, and lists C before A.
    list.groups = vec![("team", vec!["c", "a"])];
    let view = list.view();
    assert_eq!(view.order[0].kind, OrderKind::Collection);
    let expected = view.collections.first().map(|group| &group.group_ids[0]);
    let space = view.spaces.iter().find(|space| space.id == "work");
    let first = space.and_then(|space| space.first_project.as_ref());
    assert_eq!(first.map(|first| &first.group_id), expected);
    // A hidden group's projects are skipped.
    list.ui.hidden_items.collection_keys = vec![format!("{}:team", list.ui.section_key())];
    assert_eq!(list.tile(), "B");
}

#[test]
fn a_hidden_project_never_counts_even_while_show_hidden_draws_it() {
    let mut list = List::of(&[("a", Some("A"), None), ("b", Some("B"), None)]);
    list.ui.hidden_items.group_ids = vec!["project:a".to_string()];
    assert_eq!(list.tile(), "B");
    list.ui.show_hidden = true;
    assert_eq!(list.tile(), "B");
}

#[test]
fn a_project_left_out_for_having_no_sessions_still_counts() {
    let mut list = List::of(&[("a", Some("A"), None), ("b", Some("B"), None)]);
    list.settings.hide_projects_without_sessions = true;
    assert_eq!(list.tile(), "A");
}

#[test]
fn a_first_project_without_an_icon_falls_back_to_the_spaces_own_look_not_the_next_project() {
    let mut list = List::of(&[("a", None, None), ("b", Some("B"), None)]);
    assert_eq!(list.tile(), "rocket");
    assert!(
        list.view().hide_project_icons,
        "the list still draws no icons"
    );
    list.logo = Some(LOGO);
    assert_eq!(list.tile(), LOGO);
    list.source = Some("firstProject:icon");
    assert_eq!(list.tile(), "rocket");
    list.source = Some("firstProject:color");
    assert_eq!(list.tile(), ghostex_gx_protocol::SPACE_COLOR_TILE_ICON);
    assert_eq!(List::of(&[]).tile(), "rocket", "an empty Space too");
}

#[test]
fn only_the_open_space_that_follows_its_first_project_hides_icons() {
    let mut list = List::of(&[("a", Some("A"), None), ("x-b", Some("B"), None)]);
    assert!(list.view().hide_project_icons);
    let section = list.ui.section_key();
    list.ui
        .collapse
        .selected_space_by_section
        .insert(section, "play".to_string());
    assert!(!list.view().hide_project_icons);
    let mut own = List::of(&[("a", Some("A"), None)]);
    own.source = None;
    assert!(!own.view().hide_project_icons);
    assert_eq!(own.tile(), "rocket");
}

#[test]
fn the_editor_opens_with_the_saved_icon_not_the_drawn_one() {
    let view = List::of(&[("a", Some("A"), None)]).view();
    let space = view.spaces.iter().find(|space| space.id == "work").unwrap();
    assert_eq!(space.saved_icon.icon, "rocket");
    assert_eq!(space.saved_icon.logo, None);
    assert_eq!(
        space.saved_icon.icon_source.as_deref(),
        Some("firstProject")
    );
}

#[test]
fn an_offline_computers_first_project_keeps_the_tile_while_its_projects_are_left_out() {
    let mut list = List::of(&[("r", Some("R"), Some("hp")), ("a", Some("A"), None)]);
    assert_eq!(list.tile(), "R");
    list.previous = list.view().spaces;
    // It goes offline: with its projects listed (the default) nothing changes, and without them
    // the tile stays on the icon it had.
    let hp = |state: &str| MachineTabInput {
        machine_id: "hp".to_string(),
        state: state.to_string(),
        ..MachineTabInput::default()
    };
    list.host.machines = vec![hp("disconnected")];
    assert_eq!(list.tile(), "R");
    list.settings.hide_disconnected_machines = true;
    list.projects.remove(0);
    assert_eq!(list.tile(), "R");
    // Hidden while its computer is away: the next project counts.
    list.ui.hidden_items.group_ids.push("project:r".to_string());
    assert_eq!(list.tile(), "A");
    list.ui.hidden_items.group_ids.clear();
    // Back online without that project: it was removed there.
    list.host.machines = vec![hp("connected")];
    assert_eq!(list.tile(), "A");
}
