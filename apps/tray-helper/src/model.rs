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

/// Another computer this one is connected to, listed below this computer's sessions.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Computer {
    pub server_id: String,
    pub name: String,
    pub projects: Vec<Project>,
    /// Why its sessions could not be read, when they could not.
    pub unavailable: Option<String>,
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
    pub computers: Vec<Computer>,
    pub start_at_login: Option<bool>,
    /// Broadcast mode is on: the menu's row is checked and the icon carries its red dot.
    pub broadcast_mode: bool,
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
    /// A session on a connected computer, by that computer's server id.
    OpenComputerSession {
        server_id: String,
        project_id: String,
        session_id: String,
    },
    Update,
    StartAtLogin(bool),
    /// Turns Broadcast mode on (`true`) or off.
    Broadcast(bool),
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
            Action::OpenComputerSession {
                server_id,
                project_id,
                session_id,
            } => format!("computer:{server_id}:{project_id}:{session_id}"),
            Action::Update => "update".into(),
            Action::StartAtLogin(true) => "login:on".into(),
            Action::StartAtLogin(false) => "login:off".into(),
            Action::Broadcast(true) => "broadcast:on".into(),
            Action::Broadcast(false) => "broadcast:off".into(),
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
            "broadcast:on" => Action::Broadcast(true),
            "broadcast:off" => Action::Broadcast(false),
            "restart" => Action::Restart,
            "stop" => Action::Stop,
            other if other.starts_with("computer:") => {
                let mut parts = other["computer:".len()..].splitn(3, ':');
                let (server_id, project_id, session_id) =
                    (parts.next()?, parts.next()?, parts.next()?);
                if server_id.is_empty() || project_id.is_empty() || session_id.is_empty() {
                    return None;
                }
                Action::OpenComputerSession {
                    server_id: server_id.to_string(),
                    project_id: project_id.to_string(),
                    session_id: session_id.to_string(),
                }
            }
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

fn open_projects(projects: &[Project]) -> Vec<&Project> {
    projects
        .iter()
        .filter(|project| !project.sessions.is_empty())
        .collect()
}

/// One submenu per project, a row per session that `open` opens.
fn project_entries(projects: &[&Project], open: impl Fn(&Session) -> Action) -> Vec<Entry> {
    projects
        .iter()
        .map(|project| Entry::Submenu {
            text: project_text(project),
            entries: project
                .sessions
                .iter()
                .map(|session| Entry::Item {
                    text: format!("{} ({})", session.title, session.state.words()),
                    action: open(session).id(),
                })
                .collect(),
        })
        .collect()
}

/// The menu, in the order the user picked (2026-12-06 tray page): status, Open Ghostex, sessions
/// by project (then each connected computer's, under its name), the update row only when there is one, Start at login, Restart, Stop.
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
    let projects = open_projects(&snapshot.projects);
    if !projects.is_empty() {
        entries.push(Entry::Separator);
        if !snapshot.computers.is_empty() {
            entries.push(Entry::Label {
                text: "This computer".into(),
            });
        }
        entries.extend(project_entries(&projects, |session| Action::OpenSession {
            project_id: session.project_id.clone(),
            session_id: session.session_id.clone(),
        }));
    }
    for computer in &snapshot.computers {
        entries.push(Entry::Separator);
        entries.push(Entry::Label {
            text: computer.name.clone(),
        });
        let projects = open_projects(&computer.projects);
        if let Some(reason) = &computer.unavailable {
            entries.push(Entry::Label {
                text: reason.clone(),
            });
        } else if projects.is_empty() {
            entries.push(Entry::Label {
                text: "No sessions open".into(),
            });
        } else {
            entries.extend(project_entries(&projects, |session| {
                Action::OpenComputerSession {
                    server_id: computer.server_id.clone(),
                    project_id: session.project_id.clone(),
                    session_id: session.session_id.clone(),
                }
            }));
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
    // CDXC:ScreenshotMode 2026-12-16 WHY: the Broadcast mode plan puts its switch in the tray and
    // menu bar menu too, next to the other switches (server/src/tray/broadcast.rs).
    if snapshot.reachable {
        entries.push(Entry::Check {
            text: "Broadcast mode".into(),
            checked: snapshot.broadcast_mode,
            action: Action::Broadcast(!snapshot.broadcast_mode).id(),
        });
    }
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
