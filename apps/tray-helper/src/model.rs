//! What the tray shows, built from gxserver's answer, and the menu every platform draws from it.

use serde::Serialize;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum SessionState {
    Working,
    NeedsYou,
    Done,
}

impl SessionState {
    pub fn words(self) -> &'static str {
        match self {
            SessionState::Working => "working",
            SessionState::NeedsYou => "needs you",
            SessionState::Done => "done",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Session {
    pub project_id: String,
    pub session_id: String,
    pub title: String,
    pub state: SessionState,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Project {
    pub id: String,
    pub name: String,
    pub sessions: Vec<Session>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Snapshot {
    /// False while gxserver does not answer (it is starting again, or stopping).
    pub reachable: bool,
    pub version: String,
    pub working: u32,
    pub needs_you: u32,
    pub projects: Vec<Project>,
    pub start_at_login: Option<bool>,
    /// The newer version an update would install, when there is one.
    pub update: Option<String>,
}

/// Something a menu row does when chosen. Its `id()` is what menus and the Omarchy widget pass
/// back to the helper.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Action {
    Open,
    OpenSession {
        project_id: String,
        session_id: String,
    },
    Update,
    StartAtLogin(bool),
    Restart,
    Stop,
}

impl Action {
    pub fn id(&self) -> String {
        match self {
            Action::Open => "open".into(),
            Action::OpenSession {
                project_id,
                session_id,
            } => format!("session:{project_id}:{session_id}"),
            Action::Update => "update".into(),
            Action::StartAtLogin(true) => "login:on".into(),
            Action::StartAtLogin(false) => "login:off".into(),
            Action::Restart => "restart".into(),
            Action::Stop => "stop".into(),
        }
    }

    pub fn from_id(id: &str) -> Option<Action> {
        Some(match id {
            "open" => Action::Open,
            "update" => Action::Update,
            "login:on" => Action::StartAtLogin(true),
            "login:off" => Action::StartAtLogin(false),
            "restart" => Action::Restart,
            "stop" => Action::Stop,
            other => {
                let rest = other.strip_prefix("session:")?;
                let (project_id, session_id) = rest.split_once(':')?;
                Action::OpenSession {
                    project_id: project_id.to_string(),
                    session_id: session_id.to_string(),
                }
            }
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum Entry {
    /// A line of text that does nothing (the status lines).
    Label {
        text: String,
    },
    Item {
        text: String,
        action: String,
    },
    Check {
        text: String,
        checked: bool,
        action: String,
    },
    Submenu {
        text: String,
        entries: Vec<Entry>,
    },
    Separator,
}

/// "12 working, 1 needs you", the same words the icon's tooltip uses.
pub fn counts_line(snapshot: &Snapshot) -> String {
    match (snapshot.working, snapshot.needs_you) {
        (0, 0) => "Nothing working".into(),
        (working, 0) => format!("{working} working"),
        (0, needs) => format!("{needs} needs you"),
        (working, needs) => format!("{working} working, {needs} needs you"),
    }
}

pub fn tooltip(snapshot: &Snapshot) -> String {
    if snapshot.reachable {
        format!("Ghostex: {}", counts_line(snapshot))
    } else {
        "Ghostex: starting".into()
    }
}

fn project_text(project: &Project) -> String {
    let needs = project
        .sessions
        .iter()
        .filter(|session| session.state == SessionState::NeedsYou)
        .count();
    if needs > 0 {
        format!("{} ({needs} needs you)", project.name)
    } else {
        project.name.clone()
    }
}

/// The menu, in the order the user picked (2026-12-06 tray page): status, Open Ghostex, sessions
/// by project, the update row only when there is one, Start at login, Restart, Stop.
pub fn menu(snapshot: &Snapshot) -> Vec<Entry> {
    let mut entries = Vec::new();
    if snapshot.reachable {
        let version = if snapshot.version.is_empty() {
            "Ghostex is running".to_string()
        } else {
            format!("Ghostex {} is running", snapshot.version)
        };
        entries.push(Entry::Label { text: version });
        entries.push(Entry::Label {
            text: counts_line(snapshot),
        });
    } else {
        entries.push(Entry::Label {
            text: "Ghostex is starting".into(),
        });
    }
    entries.push(Entry::Separator);
    entries.push(Entry::Item {
        text: "Open Ghostex".into(),
        action: Action::Open.id(),
    });
    let projects: Vec<&Project> = snapshot
        .projects
        .iter()
        .filter(|project| !project.sessions.is_empty())
        .collect();
    if !projects.is_empty() {
        entries.push(Entry::Separator);
        for project in projects {
            let sessions = project
                .sessions
                .iter()
                .map(|session| Entry::Item {
                    text: format!("{} ({})", session.title, session.state.words()),
                    action: Action::OpenSession {
                        project_id: session.project_id.clone(),
                        session_id: session.session_id.clone(),
                    }
                    .id(),
                })
                .collect();
            entries.push(Entry::Submenu {
                text: project_text(project),
                entries: sessions,
            });
        }
    }
    if let Some(version) = &snapshot.update {
        entries.push(Entry::Separator);
        entries.push(Entry::Item {
            text: format!("Update to {version}"),
            action: Action::Update.id(),
        });
    }
    entries.push(Entry::Separator);
    if let Some(on) = snapshot.start_at_login {
        entries.push(Entry::Check {
            text: "Start at login".into(),
            checked: on,
            action: Action::StartAtLogin(!on).id(),
        });
    }
    if snapshot.reachable {
        entries.push(Entry::Item {
            text: "Restart server".into(),
            action: Action::Restart.id(),
        });
        entries.push(Entry::Item {
            text: "Stop server".into(),
            action: Action::Stop.id(),
        });
    }
    entries
}
