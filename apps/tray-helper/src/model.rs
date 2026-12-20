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
    /// Open sessions gxserver left out of `sessions`.
    pub more_sessions: u32,
}

/// Another computer this one is connected to, listed below this computer's sessions.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Computer {
    pub server_id: String,
    pub name: String,
    pub working: u32,
    pub needs_you: u32,
    pub projects: Vec<Project>,
    /// Projects with open sessions gxserver left out of `projects`.
    pub more_projects: u32,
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
    pub more_projects: u32,
    pub computers: Vec<Computer>,
    /// Connected computers gxserver left out of `computers`.
    pub more_computers: u32,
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
        /// The same from one update to the next, while `text` changes with its counts: the Omarchy
        /// widget keeps an open submenu open by it.
        key: String,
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

/// Rows of each list in the main menu before the rest goes into a submenu, so the main menu stays
/// short however many computers, projects and sessions there are.
const NEEDS_YOU_ROWS: usize = 5;
const COMPUTER_ROWS: usize = 6;
const PROJECT_ROWS: usize = 8;
/// Rows in the submenu with the rest of what needs you; the app shows any more.
const MORE_NEEDS_YOU_ROWS: usize = 20;
/// Characters of a title or a name in a row, so the words after it stay in view.
const TITLE_CHARS: usize = 40;
const NAME_CHARS: usize = 28;

fn shorten(text: &str, limit: usize) -> String {
    if text.chars().count() <= limit {
        return text.to_string();
    }
    let kept: String = text.chars().take(limit - 1).collect();
    format!("{}…", kept.trim_end())
}

/// "Studio PC (1 needs you, 2 working)", or only the name while neither.
fn name_with_counts(name: &str, needs_you: u32, working: u32) -> String {
    let mut counts = Vec::new();
    if needs_you > 0 {
        counts.push(format!("{needs_you} needs you"));
    }
    if working > 0 {
        counts.push(format!("{working} working"));
    }
    let name = shorten(name, NAME_CHARS);
    if counts.is_empty() {
        name
    } else {
        format!("{name} ({})", counts.join(", "))
    }
}

fn count_more(count: usize, what: &str) -> String {
    let plural = if count == 1 { "" } else { "s" };
    format!("{count} more {what}{plural}")
}

/// Ends a list that leaves rows out with one that says how many and opens the app, which shows
/// everything.
fn add_left_out(entries: &mut Vec<Entry>, left_out: u32, what: &str) {
    if left_out > 0 {
        entries.push(Entry::Item {
            text: format!("{} in Ghostex…", count_more(left_out as usize, what)),
            action: Action::Open.id(),
        });
    }
}

/// Where sessions are: this computer, or a connected one.
#[derive(Clone, Copy)]
struct Place<'a> {
    computer: Option<&'a Computer>,
}

impl Place<'_> {
    fn action(&self, session: &Session) -> String {
        let project_id = session.project_id.clone();
        let session_id = session.session_id.clone();
        match self.computer {
            None => Action::OpenSession {
                project_id,
                session_id,
            },
            Some(computer) => Action::OpenComputerSession {
                server_id: computer.server_id.clone(),
                project_id,
                session_id,
            },
        }
        .id()
    }
}

/// One submenu per project, a row per session.
fn project_entries(projects: &[Project], place: Place) -> Vec<Entry> {
    projects
        .iter()
        .filter(|project| !project.sessions.is_empty())
        .map(|project| {
            let needs_you = project
                .sessions
                .iter()
                .filter(|session| session.state == SessionState::NeedsYou)
                .count();
            let mut sessions: Vec<Entry> = project
                .sessions
                .iter()
                .map(|session| Entry::Item {
                    text: format!(
                        "{} ({})",
                        shorten(&session.title, TITLE_CHARS),
                        session.state.words()
                    ),
                    action: place.action(session),
                })
                .collect();
            add_left_out(&mut sessions, project.more_sessions, "session");
            Entry::Submenu {
                key: format!("project:{}", project.id),
                text: name_with_counts(&project.name, needs_you as u32, 0),
                entries: sessions,
            }
        })
        .collect()
}

/// The sessions that wait for you, on every computer, each opened with one click.
fn needs_you_entries(snapshot: &Snapshot) -> Vec<Entry> {
    let places = std::iter::once((Place { computer: None }, &snapshot.projects)).chain(
        snapshot.computers.iter().map(|computer| {
            let place = Place {
                computer: Some(computer),
            };
            (place, &computer.projects)
        }),
    );
    let mut rows = Vec::new();
    for (place, projects) in places {
        for project in projects {
            let name = shorten(&project.name, NAME_CHARS);
            let place_text = match place.computer {
                Some(computer) => format!("{name}, {}", shorten(&computer.name, NAME_CHARS)),
                None => name,
            };
            let waiting = project
                .sessions
                .iter()
                .filter(|session| session.state == SessionState::NeedsYou);
            rows.extend(waiting.map(|session| Entry::Item {
                text: format!("{} ({place_text})", shorten(&session.title, TITLE_CHARS)),
                action: place.action(session),
            }));
        }
    }
    let total = rows.len().max(snapshot.needs_you as usize);
    if total == 0 {
        return rows;
    }
    let mut rest = rows.split_off(rows.len().min(NEEDS_YOU_ROWS));
    let shown = rows.len();
    let mut entries = vec![Entry::Label {
        text: "Needs you".into(),
    }];
    entries.extend(rows);
    rest.truncate(MORE_NEEDS_YOU_ROWS);
    let left_out = total - shown - rest.len();
    add_left_out(&mut rest, left_out as u32, "session");
    if !rest.is_empty() {
        let more = total - shown;
        let need = if more == 1 { "needs" } else { "need" };
        entries.push(Entry::Submenu {
            key: "needs-you".into(),
            text: format!("{more} more {need} you"),
            entries: rest,
        });
    }
    entries
}

/// A computer's row: a submenu with its projects, or one line when there is nothing to open.
fn computer_entry(
    key: &str,
    name: &str,
    (needs_you, working): (u32, u32),
    unavailable: Option<&str>,
    projects: Vec<Entry>,
) -> Entry {
    let nothing = unavailable.or(projects.is_empty().then_some("No sessions open"));
    match nothing {
        Some(reason) => Entry::Label {
            text: format!("{}: {reason}", shorten(name, NAME_CHARS)),
        },
        None => Entry::Submenu {
            key: format!("computer:{key}"),
            text: name_with_counts(name, needs_you, working),
            entries: projects,
        },
    }
}

/// Keeps the first `limit` rows and puts the others, with the row for the ones gxserver left out,
/// in a submenu called "N more `what`s".
fn keep_first(mut entries: Vec<Entry>, left_out: u32, limit: usize, what: &str) -> Vec<Entry> {
    // One row too many fits in the place the submenu's own row would take.
    if entries.len() + usize::from(left_out > 0) <= limit + 1 {
        add_left_out(&mut entries, left_out, what);
        return entries;
    }
    let mut rest = entries.split_off(limit.min(entries.len()));
    let count = rest.len() + left_out as usize;
    add_left_out(&mut rest, left_out, what);
    entries.push(Entry::Submenu {
        key: format!("more-{what}"),
        text: count_more(count, what),
        entries: rest,
    });
    entries
}

/// This computer's projects, or with connected computers one row per computer.
fn session_entries(snapshot: &Snapshot) -> Vec<Entry> {
    let mut here = project_entries(&snapshot.projects, Place { computer: None });
    if snapshot.computers.is_empty() && snapshot.more_computers == 0 {
        return keep_first(here, snapshot.more_projects, PROJECT_ROWS, "project");
    }
    add_left_out(&mut here, snapshot.more_projects, "project");
    let elsewhere = |count: fn(&Computer) -> u32| snapshot.computers.iter().map(count).sum();
    let counts_here = (
        snapshot
            .needs_you
            .saturating_sub(elsewhere(|computer| computer.needs_you)),
        snapshot
            .working
            .saturating_sub(elsewhere(|computer| computer.working)),
    );
    let mut computers = vec![computer_entry(
        "here",
        "This computer",
        counts_here,
        None,
        here,
    )];
    computers.extend(snapshot.computers.iter().map(|computer| {
        let place = Place {
            computer: Some(computer),
        };
        let mut projects = project_entries(&computer.projects, place);
        add_left_out(&mut projects, computer.more_projects, "project");
        computer_entry(
            &computer.server_id,
            &computer.name,
            (computer.needs_you, computer.working),
            computer.unavailable.as_deref(),
            projects,
        )
    }));
    keep_first(
        computers,
        snapshot.more_computers,
        COMPUTER_ROWS,
        "computer",
    )
}

/// The menu: status, Open Ghostex, what needs you, the sessions (by project, under their computer
/// when others are connected), the update row only when there is one, Broadcast mode, Start at
/// login, Restart, Stop.
///
/// CDXC:Tray 2026-12-20 DECISION: the user, on the Omarchy menu: "the menu shows cut off from the bottom please fix this should be scrollable or we should move content to show in sub menus instead of the main menu so it doesn't get cut off". Both: the main menu's lists are bounded with the rest in submenus, and the Omarchy widget scrolls. A list that leaves rows out says how many. Replaces the 2026-12-06 order, which listed every computer's projects in the main menu.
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
    for section in [needs_you_entries(snapshot), session_entries(snapshot)] {
        if !section.is_empty() {
            entries.push(Entry::Separator);
            entries.extend(section);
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
