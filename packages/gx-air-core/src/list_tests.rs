use std::sync::Arc;

use ghostex_gx_core::{
    GroupCore, GroupSummary, MachineId, ProjectContextView, RemoteMachineView, SessionKey,
    SessionRow, SpacePlace, WorktreeView,
};
use ghostex_gx_protocol::presentation::PresentationGbotsBot;

use super::{AirList, AirSource, build};

/// A project of this computer, or of `machine`.
fn group(project: ProjectContextView, machine: Option<&str>) -> GroupCore {
    let on = machine.map(|name| format!("{name}:")).unwrap_or_default();
    GroupCore {
        group_id: format!("project:{on}{}", project.project_id),
        storage_id: project.project_id.clone(),
        title: project.project_id.clone(),
        title_tooltip: None,
        is_active: false,
        project_context: Some(project),
        summary: GroupSummary::default(),
        collapsed: false,
        hover_actions_expanded: false,
        folders_expanded: false,
        sections: Vec::new(),
        sessions: Vec::new(),
        remote_machine: machine.map(|name| RemoteMachineView {
            machine_id: name.to_string(),
            machine_name: name.to_string(),
            project_id: None,
        }),
        is_stale: false,
        machine_names: Vec::new(),
        action_target: None,
        folded_worktrees: Arc::default(),
        lane: None,
        all: Default::default(),
    }
}

fn row(project: &str, id: &str) -> SessionRow {
    SessionRow {
        sidebar_session_id: id.to_string(),
        display_title: id.to_string(),
        key: Some(SessionKey {
            machine: MachineId::Local,
            project_id: project.to_string(),
            session_id: id.to_string(),
        }),
        activity: "idle".to_string(),
        ..SessionRow::default()
    }
}

fn list(groups: &[(GroupCore, Vec<SessionRow>)], gbots: bool) -> AirList {
    let sources: Vec<AirSource<'_>> = groups
        .iter()
        .map(|(group, rows)| AirSource {
            group,
            rows: rows.iter().collect(),
            place: SpacePlace::Other,
        })
        .collect();
    build(&sources, None, gbots, 0, None, None)
}

#[test]
fn another_computers_gbots_show_only_while_gbots_are_on_here() {
    let bot = ProjectContextView {
        project_id: "bot".to_string(),
        gbot: Some(PresentationGbotsBot {
            id: "nora".to_string(),
            name: "Nora".to_string(),
            ..PresentationGbotsBot::default()
        }),
        ..ProjectContextView::default()
    };
    let groups = [(group(bot, Some("studio")), vec![row("bot", "letter")])];

    let on = list(&groups, true);
    assert_eq!(on.bots.len(), 1);
    assert_eq!(on.bots[0].title, "Nora");

    let off = list(&groups, false);
    assert!(off.bots.is_empty());
    assert_eq!(off.all().count(), 0, "a GBot is no project either");
    assert_eq!(off.bots_dot(), None);
}

#[test]
fn ghostex_ai_lists_the_older_chats_of_this_computer_only() {
    let home = |machine| {
        let project = ProjectContextView {
            project_id: "home".to_string(),
            is_home: true,
            ..ProjectContextView::default()
        };
        group(project, machine)
    };
    let chief = SessionRow {
        is_chief: true,
        ..row("home", "chief")
    };
    let groups = [
        (home(None), vec![chief, row("home", "older here")]),
        (home(Some("studio")), vec![row("home", "older there")]),
    ];

    let list = list(&groups, true);
    let chats: Vec<&str> = list.ai_chats().map(|chat| chat.row_id.as_str()).collect();
    assert_eq!(chats, ["chief", "older here"]);
}

#[test]
fn a_hidden_worktree_takes_its_chats_along() {
    let shop = ProjectContextView {
        project_id: "shop".to_string(),
        ..ProjectContextView::default()
    };
    let worktree = ProjectContextView {
        project_id: "shop-fix".to_string(),
        worktree: Some(WorktreeView {
            parent_project_id: "shop".to_string(),
            ..WorktreeView::default()
        }),
        ..ProjectContextView::default()
    };
    let (shop, worktree) = (group(shop, None), group(worktree, None));
    let (own, hidden) = (row("shop", "own"), row("shop-fix", "in the worktree"));
    let chats = |place| {
        let source = |group, row, place| AirSource {
            group,
            rows: vec![row],
            place,
        };
        let sources = [
            source(&shop, &own, SpacePlace::Other),
            source(&worktree, &hidden, place),
        ];
        let list = build(&sources, None, true, 0, None, None);
        let projects: Vec<_> = list.projects().collect();
        assert_eq!(projects.len(), 1);
        projects[0].sessions.len()
    };
    assert_eq!(chats(SpacePlace::Other), 2);
    assert_eq!(chats(SpacePlace::LeftOut), 1);
}
