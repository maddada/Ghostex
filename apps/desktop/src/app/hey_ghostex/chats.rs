//! The chats what was said can go to: every agent's chat on every connected computer that is the
//! user's own, with what a row of the card shows of each.
//!
//! CDXC:HeyGhostex 2026-12-26 DECISION: User: "Only top-level coordinators and sessions", then: "Feature keeps trying to send to workers, it should never do this, okay? Should never target workers with the send. Workers or sub-workers are not communicated by me at all." So a worker is in no list and nothing picks one. Its name still means something: what is said to it goes to the coordinator above it (`Target::workers`). Narrows "can be a thread also" below to chats the user started.
//!
//! CDXC:HeyGhostex 2026-12-24 DECISION: User (Q2764): "can be a thread also doesn't have to be main chat of a coordinator basically? maybe jst show me threads that are running or were most recently running (scroll list of those) so i can pick from that". So the list holds any chat. Its order is `guess::order`.
//!
//! CDXC:HeyGhostex 2026-12-24 DECISION: User (Q2765 and the note on it): a chat's name, under it its place, and "please dont show the machine name on the right side of session just the icon of each machine is enough". Before that the card showed project names only, and two projects are called Ghostex.

use std::collections::{HashMap, HashSet};
use std::time::Duration;

use ghostex_gx_core::{MachineId, SessionKey};
use ghostex_hey_ghostex::guess::{self, Used};
use ghostex_hey_ghostex::words::Target;
use gpui::Context;
use serde_json::json;

use crate::GhostexGpuiApp;
use crate::app::gx_store::gx_rpc_with_timeout;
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

/// The chats, in the order of the list.
#[derive(Default)]
pub(super) struct Chats {
    pub(super) targets: Vec<Target>,
    /// What a row shows of each, by its id.
    pub(super) looks: HashMap<String, Look>,
    /// When each of `targets` was last used.
    pub(super) used: Vec<Used>,
    /// The chat open in Ghostex's window, or the one above it when that is a worker's.
    pub(super) open: Option<String>,
}

/// A computer that takes longer is left out: its chats go by their names.
const ABOUT_WITHIN: Duration = Duration::from_secs(6);

impl GhostexGpuiApp {
    /// Asks every computer what its chats work on, while the user talks (gxserver's
    /// `/api/heyGhostexAbout`).
    pub(super) fn ask_about_hey_ghostex_chats(&mut self, cx: &mut Context<Self>) {
        let Some(talk) = self.hey_ghostex.talk.as_ref() else {
            return;
        };
        let began = talk.began;
        let mut computers: Vec<(MachineId, Vec<(String, SessionKey)>)> = Vec::new();
        for target in &talk.targets {
            let Some(key) = SessionKey::parse_sidebar_session_id(&target.id) else {
                continue;
            };
            let place = computers
                .iter()
                .position(|(machine, _)| *machine == key.machine);
            let place = place.unwrap_or_else(|| {
                computers.push((key.machine.clone(), Vec::new()));
                computers.len() - 1
            });
            computers[place].1.push((target.id.clone(), key));
        }
        for (machine, chats) in computers {
            let remote = match &machine {
                MachineId::Local => None,
                MachineId::Remote(id) => match self.gpui_remote_gxserver_request_target(id) {
                    Some(remote) => Some(remote),
                    None => continue,
                },
            };
            let sessions: Vec<_> = chats
                .iter()
                .map(|(_, key)| json!({"projectId": key.project_id, "sessionId": key.session_id}))
                .collect();
            cx.spawn(async move |this, cx| {
                let asked = json!({ "sessions": sessions });
                let path = "/api/heyGhostexAbout";
                let Ok(answer) = gx_rpc_with_timeout(remote, path, asked, ABOUT_WITHIN).await
                else {
                    return;
                };
                let _ = this.update(cx, |app, _| {
                    let talk = app.hey_ghostex.talk.as_mut();
                    let Some(talk) = talk.filter(|talk| talk.began == began) else {
                        return;
                    };
                    for about in answer["about"].as_array().into_iter().flatten() {
                        let chat = chats.iter().find(|(_, key)| {
                            about["projectId"] == key.project_id.as_str()
                                && about["sessionId"] == key.session_id.as_str()
                        });
                        let lines = about["lines"].as_array().into_iter().flatten();
                        let lines = lines.filter_map(|line| line.as_str()).map(str::to_string);
                        if let Some((id, _)) = chat {
                            talk.about.insert(id.clone(), lines.collect());
                        }
                    }
                });
            })
            .detach();
        }
    }

    pub(super) fn hey_ghostex_chats(&self) -> Chats {
        let now = chrono::Utc::now().timestamp_millis();
        let projects = self.gx_store_capture_targets(now.max(0) as u64);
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
        let mut open = None;
        for session in sessions() {
            let mut id = session.sidebar_session_id.as_str();
            let mine = own.contains(id);
            for _ in 0..DEEPEST {
                match above.get(id) {
                    Some(parent) if !own.contains(id) => id = parent,
                    _ => break,
                }
            }
            if session.focused && own.contains(id) {
                open = Some(id.to_string());
            }
            if !mine && own.contains(id) {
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
                let used = Used {
                    wrote: moment(session.last_user_message_at.as_deref()),
                    active: moment(session.last_interaction_at.as_deref()),
                    running: look.running,
                };
                chats.push((used, target, look));
            }
        }
        chats.sort_by_key(|(used, _, _)| guess::order(used, now));
        let mut all = Chats {
            open,
            ..Default::default()
        };
        for (used, target, look) in chats {
            all.looks.insert(target.id.clone(), look);
            all.used.push(used);
            all.targets.push(target);
        }
        all
    }
}
