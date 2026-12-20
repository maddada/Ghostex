//! What the tray shows, built from gxserver's answer, and the menu every platform draws from it.

use serde::Serialize;
use unicode_segmentation::UnicodeSegmentation as _;
use unicode_width::UnicodeWidthStr as _;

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

/// A row about something with a name the user chose. System menus show the row's `text`, where the
/// name is already cut; the Omarchy widget cuts `name` at its own width and keeps `note` in view.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Parts {
    pub name: String,
    /// A count, a state or the project, at the row's far edge.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// Everything the row stands for, shown when the name had to be cut.
    pub full: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum Entry {
    /// A line of text that does nothing (the status lines).
    Label {
        text: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        parts: Option<Parts>,
    },
    Item {
        text: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        parts: Option<Parts>,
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
        #[serde(skip_serializing_if = "Option::is_none")]
        parts: Option<Parts>,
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
/// The widest a title, a name and a project beside a title get in a system menu, in columns: a
/// Chinese character or an emoji takes two.
///
/// CDXC:Tray 2026-12-20 DECISION: the user, on the menu that grew with its titles: "let's please make it narrower if possible it's waay too wide now due to some of the threads titles we should truncate those threads". Names are cut everywhere; counts and states never are. The Omarchy widget has one fixed width and cuts to it (`Parts`).
const TITLE_COLUMNS: usize = 32;
const NAME_COLUMNS: usize = 24;
const PLACE_COLUMNS: usize = 14;
/// What the widget gets of a name: far more than it shows, so one giant title stays bounded.
const FULL_COLUMNS: usize = 240;

/// `text` on one line, at most `columns` wide with its "…". Cuts between what a reader sees as
/// characters, so an emoji or an accented letter is never halved.
fn cut(text: &str, columns: usize) -> String {
    let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if line.width() <= columns {
        return line;
    }
    let mut kept = String::new();
    let mut width = 0;
    for character in line.graphemes(true) {
        width += character.width();
        if width > columns - 1 {
            break;
        }
        kept.push_str(character);
    }
    let kept = kept.trim_end();
    let right_to_left = |c: char| matches!(c, '\u{590}'..='\u{8ff}' | '\u{fb1d}'..='\u{fdff}' | '\u{fe70}'..='\u{fefc}');
    let ends_right_to_left = kept
        .chars()
        .rev()
        .find(|c| c.is_alphabetic())
        .is_some_and(right_to_left);
    // The invisible mark keeps the "…" at the Arabic or Hebrew text's own end.
    let mark = if ends_right_to_left { "\u{200f}" } else { "" };
    format!("{kept}…{mark}")
}

/// A name with its note: the cut text for system menus, and the parts for the widget.
fn named(name: &str, columns: usize, note: Option<String>, full: String) -> (String, Parts) {
    let shown = cut(name, columns);
    let text = match &note {
        Some(note) => format!("{shown} ({note})"),
        None => shown,
    };
    let parts = Parts {
        name: cut(name, FULL_COLUMNS),
        note,
        full: cut(&full, FULL_COLUMNS),
    };
    (text, parts)
}

/// How many sessions under a name need you, or else how many work.
fn counts_note(needs_you: u32, working: u32) -> Option<String> {
    match (needs_you, working) {
        (0, 0) => None,
        (0, working) => Some(format!("{working} working")),
        (needs_you, _) => Some(format!("{needs_you} needs you")),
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
            parts: None,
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
                .map(|session| {
                    let state = session.state.words().to_string();
                    let (text, parts) = named(
                        &session.title,
                        TITLE_COLUMNS,
                        Some(state),
                        session.title.clone(),
                    );
                    Entry::Item {
                        text,
                        parts: Some(parts),
                        action: place.action(session),
                    }
                })
                .collect();
            add_left_out(&mut sessions, project.more_sessions, "session");
            let (text, parts) = named(
                &project.name,
                NAME_COLUMNS,
                counts_note(needs_you as u32, 0),
                project.name.clone(),
            );
            Entry::Submenu {
                key: format!("project:{}", project.id),
                text,
                parts: Some(parts),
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
            let full_place = match place.computer {
                Some(computer) => format!("{}, {}", project.name, computer.name),
                None => project.name.clone(),
            };
            let waiting = project
                .sessions
                .iter()
                .filter(|session| session.state == SessionState::NeedsYou);
            rows.extend(waiting.map(|session| {
                let (text, parts) = named(
                    &session.title,
                    TITLE_COLUMNS,
                    Some(cut(&project.name, PLACE_COLUMNS)),
                    format!("{} ({full_place})", session.title),
                );
                Entry::Item {
                    text,
                    parts: Some(parts),
                    action: place.action(session),
                }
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
        parts: None,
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
            parts: None,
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
    let note = match nothing {
        Some(reason) => Some(reason.to_string()),
        None => counts_note(needs_you, working),
    };
    let (text, parts) = named(name, NAME_COLUMNS, note, name.to_string());
    let parts = Some(parts);
    if nothing.is_some() {
        return Entry::Label { text, parts };
    }
    Entry::Submenu {
        key: format!("computer:{key}"),
        text,
        parts,
        entries: projects,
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
        parts: None,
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
        entries.push(Entry::Label {
            text: version,
            parts: None,
        });
        entries.push(Entry::Label {
            text: counts_line(snapshot),
            parts: None,
        });
    } else {
        entries.push(Entry::Label {
            text: "Ghostex is starting".into(),
            parts: None,
        });
    }
    entries.push(Entry::Separator);
    entries.push(Entry::Item {
        text: "Open Ghostex".into(),
        parts: None,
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
            parts: None,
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
            parts: None,
            action: Action::Restart.id(),
        });
        entries.push(Entry::Item {
            text: "Stop server".into(),
            parts: None,
            action: Action::Stop.id(),
        });
    }
    entries
}
