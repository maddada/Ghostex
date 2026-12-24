//! The chats what was said can go to: every agent's chat on every connected computer, with what a row
//! of the card shows of each.
//!
//! CDXC:HeyGhostex 2026-12-24 DECISION: User (Q2764): "can be a thread also doesn't have to be main chat of a coordinator basically? maybe jst show me threads that are running or were most recently running (scroll list of those) so i can pick from that". So the list holds any chat, the running ones first and then the one last active first.
//!
//! CDXC:HeyGhostex 2026-12-24 DECISION: User (Q2765 and the note on it): a chat's name, under it its place, and "please dont show the machine name on the right side of session just the icon of each machine is enough". Before that the card showed project names only, and two projects are called Ghostex.

use std::collections::HashMap;

use ghostex_hey_ghostex::words::Target;

use crate::GhostexGpuiApp;
use crate::app::window::native_modal_kit::ComputerGlyph;

/// The most rows of the list.
pub(super) const MOST_LISTED: usize = 40;

/// What a row shows beside the chat's name.
#[derive(Clone)]
pub(super) struct Look {
    /// Where the chat is, or whose thread it is.
    pub(super) place: String,
    pub(super) mark: Mark,
    /// `None` with one computer only.
    pub(super) computer: Option<ComputerGlyph>,
    pub(super) running: bool,
}

#[derive(Clone)]
pub(super) enum Mark {
    /// A coordinator's crown, gold for the one that leads its lane or project.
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
        let lanes = self.gx_store_flow_lane_names();
        let projects = self.gx_store_capture_targets(now);
        let titles: HashMap<String, String> = projects
            .iter()
            .flat_map(|project| &project.sessions)
            .map(|session| (session.sidebar_session_id.clone(), session.title.clone()))
            .collect();
        let mut chats = Vec::new();
        for project in projects {
            for session in project.sessions {
                let Some(agent) = session.agent_icon.filter(|_| !session.draft) else {
                    continue;
                };
                let id = session.sidebar_session_id;
                let (lane, leads) = match lanes.get(&id) {
                    Some((lane, leads)) => (Some(lane.clone()), *leads),
                    None => (None, false),
                };
                let parent = session.parent.and_then(|parent| titles.get(&parent));
                let place = match (&lane, parent) {
                    (Some(lane), _) if leads => format!("Leads the {lane} lane"),
                    (Some(lane), _) if session.coordinator => {
                        format!("Coordinator in the {lane} lane")
                    }
                    (None, _) if session.main_coordinator => format!("Leads {}", project.title),
                    (None, _) if session.coordinator => format!("Coordinator in {}", project.title),
                    (_, Some(parent)) => format!("Worker of {parent}"),
                    (Some(lane), None) => format!("In the {lane} lane"),
                    (None, None) => format!("In {}", project.title),
                };
                let look = Look {
                    place,
                    mark: if session.coordinator || leads {
                        Mark::Crown {
                            leads: leads || (lane.is_none() && session.main_coordinator),
                        }
                    } else {
                        Mark::Agent(agent)
                    },
                    computer: self.computer_mark_told_apart(&id),
                    running: session.activity == "working",
                };
                let target = Target {
                    id,
                    title: session.title,
                    project: project.title.clone(),
                    computer: project.machine.clone(),
                    coordinator: session.coordinator,
                    main: session.main_coordinator,
                    lane,
                    leads,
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
