//! The Inbox of every project, across computers: each gxserver lists its own
//! (server/src/inbox_list), and this joins them into the one list the sidebar's Inbox row counts
//! and opens, grouped by project in the sidebar's order.
//!
//! CDXC:Inbox 2026-12-23 DECISION:
//! User's picks on the options page: an Inbox row in the sidebar under New session, "Count only
//! pings", "Mute a project" and "Remember projects". The number on the row is the pings of the
//! projects the list shows, so it never counts something the reader cannot find there; finished
//! work never adds to it.
//! SEE-ALSO: apps/desktop/src/app/gx_store/inbox/ (reads each computer),
//! apps/mobile/app/src/inbox/list.ts (the phone's copy of these rules).

use serde_json::Value;

use crate::keys::{MachineId, SessionKey};

pub const INBOX_READ_ENDPOINT: &str = "/api/readInbox";
pub const INBOX_UPDATE_ENDPOINT: &str = "/api/updateInbox";

/// One computer's list as the host holds it.
pub struct MachineInbox<'a> {
    pub machine: &'a MachineId,
    /// The computer's name as the sidebar shows it. Unused for this computer.
    pub machine_name: &'a str,
    /// Whether the computer can be reached now. This computer always can.
    pub online: bool,
    /// Its last answer; `None` before its first read, or from a gxserver without an Inbox.
    pub list: Option<&'a Value>,
    /// Its project ids in the sidebar's order.
    pub order: &'a [String],
}

#[derive(Clone, Debug, PartialEq)]
pub struct InboxProject {
    pub machine: MachineId,
    /// The computer's name, for a project of another computer.
    pub computer: Option<String>,
    pub project_id: String,
    pub name: String,
    pub muted: bool,
    pub left_out: bool,
    /// The pings the reader has not marked read.
    pub unread: usize,
    pub pings: Vec<Value>,
    /// The finished items the user should look at (gx-chat-core `inbox_review`), under their own
    /// words between the pings and the rest of what is finished.
    pub review: Vec<Value>,
    pub finished: Vec<Value>,
    pub snoozed: Vec<Value>,
}

impl InboxProject {
    /// Its place in lists and menus that hold several computers' projects.
    pub fn key(&self) -> String {
        format!(
            "{}:{}",
            self.machine.remote_id().unwrap_or("local"),
            self.project_id
        )
    }

    pub fn open(&self) -> usize {
        self.pings.len() + self.review.len() + self.finished.len()
    }

    /// Everything open in it, in the order the list shows it.
    pub fn rows(&self) -> impl Iterator<Item = &Value> {
        self.pings.iter().chain(&self.review).chain(&self.finished)
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct InboxList {
    /// Every project with something in it, or that is muted or left out, in the sidebar's order.
    pub projects: Vec<InboxProject>,
    /// The offline computers that had something waiting when last read.
    pub offline: Vec<String>,
    /// Whether any computer has answered yet.
    pub loaded: bool,
}

/// One chat a Catch up through every project opens.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InboxStop {
    pub session: SessionKey,
    pub project: String,
    /// The chat's name, for a project with more than one.
    pub chat: String,
    pub pings: usize,
    pub review: usize,
    pub finished: usize,
}

/// The number of a list's kind, in the order the list shows them.
#[derive(Clone, Copy)]
enum Waits {
    Ping,
    Review,
    Finished,
}

impl InboxStop {
    /// "1 ping, 1 to review, 2 finished".
    pub fn waits(&self) -> String {
        let pings = match self.pings {
            0 => None,
            1 => Some("1 ping".to_string()),
            count => Some(format!("{count} pings")),
        };
        let review = (self.review > 0).then(|| format!("{} to review", self.review));
        let finished = (self.finished > 0).then(|| format!("{} finished", self.finished));
        pings
            .into_iter()
            .chain(review)
            .chain(finished)
            .collect::<Vec<_>>()
            .join(", ")
    }

    /// The stop as the run before it names it (gx-chat-core `inbox_catch_up/tour.rs`).
    pub fn next_value(&self, after: &InboxStop) -> Value {
        let same = self.session.machine == after.session.machine
            && self.session.project_id == after.session.project_id;
        serde_json::json!({
            "name": if same && !self.chat.is_empty() { &self.chat } else { &self.project },
            "waits": self.waits(),
            "sameProject": same,
        })
    }
}

impl InboxList {
    /// The chats a Catch up goes through: project by project as the list shows them, and in each
    /// the chats with pings, then those with something to review, then the rest.
    pub fn stops(&self) -> Vec<InboxStop> {
        let mut stops: Vec<InboxStop> = Vec::new();
        for project in self.shown() {
            let first = stops.len();
            let rows = (project.pings.iter().map(|row| (row, Waits::Ping)))
                .chain(project.review.iter().map(|row| (row, Waits::Review)))
                .chain(project.finished.iter().map(|row| (row, Waits::Finished)));
            for (row, waits) in rows {
                let id = row["sessionId"].as_str().unwrap_or_default();
                if id.is_empty() {
                    continue;
                }
                let at = stops[first..]
                    .iter()
                    .position(|stop| stop.session.session_id == id)
                    .map(|at| first + at)
                    .unwrap_or_else(|| {
                        stops.push(InboxStop {
                            session: SessionKey {
                                machine: project.machine.clone(),
                                project_id: project.project_id.clone(),
                                session_id: id.to_string(),
                            },
                            project: project.name.clone(),
                            chat: row["chat"].as_str().unwrap_or_default().to_string(),
                            pings: 0,
                            review: 0,
                            finished: 0,
                        });
                        stops.len() - 1
                    });
                match waits {
                    Waits::Ping => stops[at].pings += 1,
                    Waits::Review => stops[at].review += 1,
                    Waits::Finished => stops[at].finished += 1,
                }
            }
        }
        stops
    }

    /// The projects the list shows: neither muted nor left out, with something open.
    pub fn shown(&self) -> impl Iterator<Item = &InboxProject> {
        self.projects
            .iter()
            .filter(|project| !project.muted && !project.left_out && project.open() > 0)
    }

    /// The rows an agent has stopped for, with their project, for the Urgent group on top of the
    /// list. One thing in the whole Inbox needs no group.
    pub fn urgent(&self) -> Vec<(&InboxProject, &Value)> {
        if self.shown().map(InboxProject::open).sum::<usize>() < 2 {
            return Vec::new();
        }
        self.shown()
            .flat_map(|project| project.pings.iter().map(move |row| (project, row)))
            .filter(|(_, row)| row["urgent"] == true)
            .collect()
    }

    /// The number on the sidebar's Inbox row.
    pub fn count(&self) -> usize {
        self.shown().map(|project| project.unread).sum()
    }

    pub fn pings(&self) -> usize {
        self.shown().map(|project| project.pings.len()).sum()
    }

    pub fn review(&self) -> usize {
        self.shown().map(|project| project.review.len()).sum()
    }

    pub fn finished(&self) -> usize {
        self.shown().map(|project| project.finished.len()).sum()
    }

    /// The projects the Projects menu can tick: all but the muted ones.
    pub fn choices(&self) -> impl Iterator<Item = &InboxProject> {
        self.projects.iter().filter(|project| !project.muted)
    }

    pub fn muted(&self) -> impl Iterator<Item = &InboxProject> {
        self.projects.iter().filter(|project| project.muted)
    }

    /// The snoozed rows of the projects shown, with their project.
    pub fn snoozed(&self) -> impl Iterator<Item = (&InboxProject, &Value)> {
        self.choices()
            .filter(|project| !project.left_out)
            .flat_map(|project| project.snoozed.iter().map(move |row| (project, row)))
    }

    /// "8 need you, 2 to review, 5 finished".
    pub fn summary(&self) -> String {
        let (pings, review, finished) = (self.pings(), self.review(), self.finished());
        let mut parts = Vec::new();
        match pings {
            0 => {}
            1 => parts.push("1 needs you".to_string()),
            _ => parts.push(format!("{pings} need you")),
        }
        if review > 0 {
            parts.push(format!("{review} to review"));
        }
        if finished > 0 {
            parts.push(format!("{finished} finished"));
        }
        parts.join(", ")
    }

    /// The Projects button: "All projects", or "3 of 4 projects" while some are left out.
    pub fn projects_label(&self) -> String {
        let all = self.choices().count();
        let on = self.choices().filter(|project| !project.left_out).count();
        if on == all {
            "All projects".to_string()
        } else {
            format!("{on} of {all} projects")
        }
    }

    /// "Studio is offline. What waits there shows up here when it is back."
    pub fn offline_line(&self) -> Option<String> {
        let (last, rest) = self.offline.split_last()?;
        Some(if rest.is_empty() {
            format!("{last} is offline. What waits there shows up here when it is back.")
        } else {
            format!(
                "{} and {last} are offline. What waits there shows up here when they are back.",
                rest.join(", ")
            )
        })
    }
}

fn rows(project: &Value, field: &str) -> Vec<Value> {
    project[field].as_array().cloned().unwrap_or_default()
}

/// Joins every computer's list: this computer first, then the others as given, each in the
/// sidebar's order. An offline computer's rows leave until it is back.
pub fn joined_inbox(machines: &[MachineInbox<'_>]) -> InboxList {
    let mut joined = InboxList::default();
    for computer in machines {
        let Some(list) = computer.list else { continue };
        let mut projects: Vec<InboxProject> = list["projects"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|project| {
                let (review, finished) = rows(project, "finished")
                    .into_iter()
                    .partition(|row| row["review"].is_object());
                InboxProject {
                    machine: computer.machine.clone(),
                    computer: (!computer.machine.is_local())
                        .then(|| computer.machine_name.to_string()),
                    project_id: project["projectId"]
                        .as_str()
                        .unwrap_or_default()
                        .to_string(),
                    name: project["name"].as_str().unwrap_or_default().to_string(),
                    muted: project["muted"] == true,
                    left_out: project["leftOut"] == true,
                    unread: project["unread"].as_u64().unwrap_or(0) as usize,
                    pings: rows(project, "pings"),
                    review,
                    finished,
                    snoozed: rows(project, "snoozed"),
                }
            })
            .collect();
        if !computer.online {
            let waits = projects
                .iter()
                .any(|project| !project.muted && !project.left_out && project.open() > 0);
            if waits {
                joined.offline.push(computer.machine_name.to_string());
            }
            continue;
        }
        joined.loaded = true;
        projects.sort_by_key(|project| {
            computer
                .order
                .iter()
                .position(|id| *id == project.project_id)
                .unwrap_or(usize::MAX)
        });
        joined.projects.append(&mut projects);
    }
    joined
}
