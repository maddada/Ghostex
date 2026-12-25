//! The chats what was said can go to: every agent's chat on every connected computer that is the
//! user's own, with what a row of the card shows of each.
//!
//! CDXC:HeyGhostex 2026-12-26 DECISION: User: "Only top-level coordinators and sessions", then: "Feature keeps trying to send to workers, it should never do this, okay? Should never target workers with the send. Workers or sub-workers are not communicated by me at all." So a worker is in no list and nothing picks one. Its name still means something: what is said to it goes to the coordinator above it (`Target::workers`). Narrows "can be a thread also" below to chats the user started.
//!
//! CDXC:HeyGhostex 2026-12-24 DECISION: User (Q2764): "can be a thread also doesn't have to be main chat of a coordinator basically? maybe jst show me threads that are running or were most recently running (scroll list of those) so i can pick from that". So the list holds any chat, the running ones first and then the one last active first.
//!
//! CDXC:HeyGhostex 2026-12-24 DECISION: User (Q2765 and the note on it): a chat's name, under it its place, and "please dont show the machine name on the right side of session just the icon of each machine is enough". Before that the card showed project names only, and two projects are called Ghostex.

use std::collections::{HashMap, HashSet};

use ghostex_hey_ghostex::words::Target;

use crate::GhostexGpuiApp;
use crate::app::window::native_modal_kit::ComputerGlyph;

/// The most rows of the list.
pub(super) const MOST_LISTED: usize = 40;
/// A worker's worker has a worker: far more than there ever are, and an end if two name each other.
const DEEPEST: usize = 16;

/// What a row shows beside the chat's name.
#[derive(Clone)]
pub(super) struct Look {
    /// Where the chat is.
    pub(super) place: String,
    pub(super) mark: Mark,
    /// `None` with one computer only.
    pub(super) computer: Option<ComputerGlyph>,
    pub(super) running: bool,
}

#[derive(Clone)]
pub(super) enum Mark {
    /// A coordinator's crown, gold for the one that leads its project.
    Crown {
        leads: bool,
    },
    Agent(String),
}

fn moment(at: Option<&str>) -> i64 {
    at.and_then(|at| chrono::DateTime::parse_from_rfc3339(at).ok())
        .map_or(0, |at| at.timestamp_millis())
}

impl GhostexGpuiApp {
    pub(super) fn hey_ghostex_chats(&self) -> (Vec<Target>, HashMap<String, Look>) {
        let now = chrono::Utc::now().timestamp_millis().max(0) as u64;
        let projects = self.gx_store_capture_targets(now);
        let sessions = || projects.iter().flat_map(|project| &project.sessions);
        let own: HashSet<&str> = sessions()
            .filter(|session| session.own)
            .map(|session| session.sidebar_session_id.as_str())
            .collect();
        // A thread on another computer is listed twice, and only under its coordinator it has one.
        let above: HashMap<&str, &str> = sessions()
            .filter_map(|session| {
                Some((
                    session.sidebar_session_id.as_str(),
                    session.parent.as_deref()?,
                ))
            })
            .collect();
        let mut workers: HashMap<String, Vec<String>> = HashMap::new();
        for session in sessions() {
            let mut id = session.sidebar_session_id.as_str();
            if own.contains(id) {
                continue;
            }
            for _ in 0..DEEPEST {
                match above.get(id) {
                    Some(parent) if !own.contains(id) => id = parent,
                    _ => break,
                }
            }
            if own.contains(id) {
                let titles = workers.entry(id.to_string()).or_default();
                if !titles.contains(&session.title) {
                    titles.push(session.title.clone());
                }
            }
        }
        let mut chats = Vec::new();
        for project in projects {
            for session in project.sessions {
                let mine = session.own && !session.draft;
                let Some(agent) = session.agent_icon.filter(|_| mine) else {
                    continue;
                };
                let id = session.sidebar_session_id;
                let place = if session.main_coordinator {
                    format!("Leads {}", project.title)
                } else if session.coordinator {
                    format!("Coordinator in {}", project.title)
                } else {
                    format!("In {}", project.title)
                };
                let look = Look {
                    place,
                    mark: if session.coordinator {
                        Mark::Crown {
                            leads: session.main_coordinator,
                        }
                    } else {
                        Mark::Agent(agent)
                    },
                    computer: self.computer_mark_told_apart(&id),
                    running: session.activity == "working",
                };
                let target = Target {
                    workers: workers.remove(&id).unwrap_or_default(),
                    id,
                    title: session.title,
                    project: project.title.clone(),
                    computer: project.machine.clone(),
                    coordinator: session.coordinator,
                    main: session.main_coordinator,
                    lane: None,
                    leads: false,
                };
                let used = moment(session.last_interaction_at.as_deref());
                chats.push(((!look.running, -used), target, look));
            }
        }
        chats.sort_by_key(|(order, _, _)| *order);
        let looks = chats
            .iter()
            .map(|(_, target, look)| (target.id.clone(), look.clone()))
            .collect();
        let targets = chats.into_iter().map(|(_, target, _)| target).collect();
        (targets, looks)
    }
}
