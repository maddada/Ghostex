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

use std::collections::BTreeMap;

use ghostex_i18n::{tr, tr_args};
use serde_json::Value;

use crate::keys::{MachineId, ProjectKey};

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
    /// The ids of all of its projects, also those the sidebar doesn't show.
    pub every: &'a [String],
    /// What each project has in common with its copies on other computers (`same_project_keys`).
    pub same: &'a BTreeMap<ProjectKey, String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct InboxProject {
    pub machine: MachineId,
    /// The computer's name, for a project of another computer.
    pub computer: Option<String>,
    pub project_id: String,
    /// The same text for the same project on several computers; `None` for one that is only itself.
    pub same: Option<String>,
    pub name: String,
    pub muted: bool,
    /// Muted with its Space, not by itself.
    pub muted_by_space: bool,
    pub left_out: bool,
    /// The pings the reader has not marked read.
    pub unread: usize,
    pub pings: Vec<Value>,
    /// The finished items the user should look at (gx-chat-core `inbox_review`), under their own
    /// words between the pings and the rest of what is finished.
    pub review: Vec<Value>,
    pub finished: Vec<Value>,
    /// What its agents suggest. A gxserver from before 2026-12-26 lists none.
    pub suggestions: Vec<Value>,
    pub snoozed: Vec<Value>,
    /// Whether its gxserver can mark its pings read.
    pub marks_pings_read: bool,
}

/// A suggestion's place among all of them (gx-protocol `suggestion_ratings`, with the user's words).
pub(crate) fn suggestion_order(row: &Value) -> (u8, std::cmp::Reverse<i64>) {
    let rating = row["priority"].as_str().unwrap_or_default();
    (
        ghostex_gx_protocol::suggestion_ratings::rank(rating),
        std::cmp::Reverse(row["at"].as_i64().unwrap_or(0)),
    )
}

/// A ping's place among the others, in a project and in Urgent over all of them: the newest first
/// (CDXC:Inbox 2027-01-01 in gx-chat-core `extras/work_cards/dock.rs`). Secret requests still lead
/// (CDXC:Secrets 2026-12-25 there in `extras/secret_requests.rs`), then the other notices:
/// what gxserver itself is asked for, and a chat's or thread's approval, sign-in or usage limit
/// (CDXC:Inbox 2026-12-26 there in `extras/notice_rows.rs`), the newest first in both. An
/// approval that names no time waits now, so it is the newest.
pub fn ping_order(row: &Value) -> (u8, std::cmp::Reverse<i64>) {
    let rank = if row["kind"] == "secret" {
        0
    } else if row["approvalRequest"].is_object()
        || row["kind"] == "approval"
        || row["kind"] == "wait"
    {
        1
    } else {
        2
    };
    (
        rank,
        std::cmp::Reverse(row["at"].as_i64().unwrap_or(i64::MAX)),
    )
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

    /// A saved answer stays in the Inbox to copy. No chat is waiting for it.
    pub fn pending_pings(&self) -> usize {
        self.pings
            .iter()
            .filter(|row| row["kind"] != "savedAnswer")
            .count()
    }

    pub fn is_shown(&self) -> bool {
        !self.muted && !self.left_out && self.open() > 0
    }

    pub fn open(&self) -> usize {
        self.pings.len() + self.review.len() + self.finished.len() + self.suggestions.len()
    }

    /// Everything open in it, in the order the list shows it.
    pub fn rows(&self) -> impl Iterator<Item = &Value> {
        (self.pings.iter())
            .chain(&self.review)
            .chain(&self.finished)
            .chain(&self.suggestions)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct MutedSpace {
    /// The first computer that names it.
    pub machine: MachineId,
    pub space_id: String,
    pub name: String,
    /// Its projects, each with its computer: ids are unique on one computer only.
    pub projects: Vec<(MachineId, String)>,
}

impl MutedSpace {
    /// How many pings wait in its projects.
    pub fn pending_pings(&self, list: &InboxList) -> usize {
        (list.projects.iter())
            .filter(|project| {
                (self.projects.iter())
                    .any(|(machine, id)| *machine == project.machine && *id == project.project_id)
            })
            .map(InboxProject::pending_pings)
            .sum()
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct InboxList {
    /// Every project with something in it, or that is muted or left out, in the sidebar's order.
    pub projects: Vec<InboxProject>,
    /// The muted Spaces, one entry for a Space that several computers have.
    pub muted_spaces: Vec<MutedSpace>,
    /// The offline computers that had something waiting when last read.
    pub offline: Vec<String>,
    /// Every computer whose rows are left out while it is offline.
    pub away: Vec<MachineId>,
    /// Whether any computer has answered yet.
    pub loaded: bool,
    /// Whether there are projects `projects` doesn't hold: ticked, not muted, with nothing in them.
    pub quiet: bool,
}

impl InboxList {
    /// The projects the list shows: neither muted nor left out, with something open.
    pub fn shown(&self) -> impl Iterator<Item = &InboxProject> {
        self.projects.iter().filter(|project| project.is_shown())
    }

    /// The rows an agent has stopped for, with their project, for the Urgent group on top of the
    /// list, the newest first whichever project it is from. One thing in the whole Inbox needs no
    /// group.
    pub fn urgent(&self) -> Vec<(&InboxProject, &Value)> {
        if self.shown().map(InboxProject::open).sum::<usize>() < 2 {
            return Vec::new();
        }
        let mut rows: Vec<(&InboxProject, &Value)> = self
            .shown()
            .flat_map(|project| project.pings.iter().map(move |row| (project, row)))
            .filter(|(_, row)| row["urgent"] == true)
            .collect();
        rows.sort_by_key(|(_, row)| ping_order(row));
        rows
    }

    /// What the agents of the projects shown suggest, with their project, for the group under them:
    /// by their rating over all projects, and inside each the newest first.
    pub fn suggestions(&self) -> Vec<(&InboxProject, &Value)> {
        let mut rows: Vec<(&InboxProject, &Value)> = self
            .shown()
            .flat_map(|project| project.suggestions.iter().map(move |row| (project, row)))
            .collect();
        rows.sort_by_key(|(_, row)| suggestion_order(row));
        rows
    }

    /// The number on the sidebar's Inbox row.
    pub fn count(&self) -> usize {
        self.shown().map(|project| project.unread).sum()
    }

    /// How much the main Catch up goes through: everything but what is finished, which has one of
    /// its own.
    pub fn to_catch_up(&self) -> usize {
        self.pings() + self.review() + self.suggestions().len()
    }

    pub fn pings(&self) -> usize {
        self.shown().map(InboxProject::pending_pings).sum()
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

    /// The lines of the Projects menu for `projects`: the copies of one project on several computers
    /// are one line, where its first copy stands.
    ///
    /// CDXC:Inbox 2027-01-01 DECISION:
    /// User: "in the filters if the same project is there mutliple times please group them like i see 5 "madda" home projects at least we should show the machine icon of each one next to its name but i prefer if we just merge them into 1 where makes sense more than showing each with machine icon". The same project is the same repository and folder, or every computer's Ghostex AI or Chats, never only the same name: those stay apart with their computer's icon. A line acts on all of its copies, and what each computer keeps changes only by a click.
    pub fn lines<'a>(projects: Vec<&'a InboxProject>) -> Vec<Vec<&'a InboxProject>> {
        let mut lines: Vec<Vec<&InboxProject>> = Vec::new();
        for project in projects {
            let line = project.same.as_ref().and_then(|same| {
                (lines.iter_mut()).find(|line| line[0].same.as_ref() == Some(same))
            });
            match line {
                Some(line) => line.push(project),
                None => lines.push(vec![project]),
            }
        }
        lines
    }

    pub fn muted(&self) -> impl Iterator<Item = &InboxProject> {
        (self.projects.iter()).filter(|project| project.muted && !project.muted_by_space)
    }

    /// The snoozed rows of the projects shown, with their project.
    pub fn snoozed(&self) -> impl Iterator<Item = (&InboxProject, &Value)> {
        self.choices()
            .filter(|project| !project.left_out)
            .flat_map(|project| project.snoozed.iter().map(move |row| (project, row)))
    }

    /// "8 need you, 2 to review, 1 suggestion, 5 finished".
    pub fn summary(&self) -> String {
        let (pings, review, finished) = (self.pings(), self.review(), self.finished());
        let suggestions = self.suggestions().len();
        let mut parts = Vec::new();
        match pings {
            0 => {}
            1 => parts.push("1 needs you".to_string()),
            _ => parts.push(format!("{pings} need you")),
        }
        if review > 0 {
            parts.push(format!("{review} to review"));
        }
        match suggestions {
            0 => {}
            1 => parts.push("1 suggestion".to_string()),
            _ => parts.push(format!("{suggestions} suggestions")),
        }
        if finished > 0 {
            parts.push(format!("{finished} finished"));
        }
        parts.join(", ")
    }

    /// The Projects button: "All projects", "3 of 4 projects" while some are left out, or "No
    /// projects" when there is none that is ticked.
    pub fn projects_label(&self) -> String {
        let lines = Self::lines(self.choices().collect());
        let all = lines.len();
        let on = (lines.iter())
            .filter(|line| line.iter().all(|project| !project.left_out))
            .count();
        if self.nothing_picked() {
            tr("No projects").to_string()
        } else if on == all {
            tr("All projects").to_string()
        } else {
            tr_args(
                "{on} of {all} projects",
                &[("on", &on.to_string()), ("all", &all.to_string())],
            )
        }
    }

    /// Whether no project at all is ticked, so the list is empty whatever comes. One that is ticked
    /// with nothing in it is not in `projects` (`quiet`).
    pub fn nothing_picked(&self) -> bool {
        !self.projects.is_empty() && !self.quiet && self.choices().all(|project| project.left_out)
    }

    /// Whether something waits in a project that is not ticked in the Projects menu.
    pub fn waits_unticked(&self) -> bool {
        self.choices()
            .any(|project| project.left_out && project.open() > 0)
    }

    /// The muted Space `project` is in. It can't be unmuted without the Space, whether or not it is
    /// muted by itself as well.
    pub fn muted_space_of(&self, machine: &MachineId, project_id: &str) -> Option<&MutedSpace> {
        (self.muted_spaces.iter())
            .find(|space| (space.projects.iter()).any(|(on, id)| on == machine && id == project_id))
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
                let key = ProjectKey {
                    machine: computer.machine.clone(),
                    project_id: project["projectId"]
                        .as_str()
                        .unwrap_or_default()
                        .to_string(),
                };
                InboxProject {
                    same: computer.same.get(&key).cloned(),
                    machine: key.machine,
                    computer: (!computer.machine.is_local())
                        .then(|| computer.machine_name.to_string()),
                    project_id: key.project_id,
                    name: project["name"].as_str().unwrap_or_default().to_string(),
                    muted: project["muted"] == true,
                    muted_by_space: project["mutedBySpace"] == true,
                    left_out: project["leftOut"] == true,
                    unread: project["unread"].as_u64().unwrap_or(0) as usize,
                    pings: rows(project, "pings"),
                    review,
                    finished,
                    suggestions: rows(project, "suggestions"),
                    snoozed: rows(project, "snoozed"),
                    marks_pings_read: project["marksPingsRead"] == true,
                }
            })
            .collect();
        if !computer.online {
            joined.away.push(computer.machine.clone());
            let waits = projects
                .iter()
                .any(|project| !project.muted && !project.left_out && project.open() > 0);
            if waits {
                joined.offline.push(computer.machine_name.to_string());
            }
            continue;
        }
        joined.loaded = true;
        joined.quiet |= (computer.every.iter())
            .any(|id| !projects.iter().any(|project| project.project_id == *id));
        for space in list["mutedSpaces"].as_array().into_iter().flatten() {
            let members = (space["projectIds"].as_array().into_iter().flatten())
                .filter_map(|id| Some((computer.machine.clone(), id.as_str()?.to_string())));
            let id = space["spaceId"].as_str().unwrap_or_default();
            match (joined.muted_spaces.iter_mut()).find(|other| other.space_id == id) {
                Some(other) => other.projects.extend(members),
                None => joined.muted_spaces.push(MutedSpace {
                    machine: computer.machine.clone(),
                    space_id: id.to_string(),
                    name: space["name"].as_str().unwrap_or_default().to_string(),
                    projects: members.collect(),
                }),
            }
        }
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

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn joined(projects: Value, every: &[&str]) -> InboxList {
        let list = json!({ "projects": projects });
        let every: Vec<String> = every.iter().map(|id| id.to_string()).collect();
        joined_inbox(&[MachineInbox {
            machine: &MachineId::Local,
            machine_name: "Computer",
            online: true,
            list: Some(&list),
            order: &[],
            every: &every,
            same: &BTreeMap::new(),
        }])
    }

    #[test]
    fn one_muted_project_among_quiet_ones_is_not_all_of_them() {
        let muted = json!([{ "projectId": "a", "name": "a", "muted": true }]);
        let list = joined(muted.clone(), &["a", "b"]);
        assert!(!list.nothing_picked());
        assert_eq!(list.projects_label(), "All projects");
        let list = joined(muted, &["a"]);
        assert!(list.nothing_picked());
        assert_eq!(list.projects_label(), "No projects");
    }

    #[test]
    fn one_unticked_project_among_quiet_ones_is_not_all_of_them() {
        let unticked = json!([{
            "projectId": "a", "name": "a", "leftOut": true, "pings": [{ "id": "p" }],
        }]);
        let list = joined(unticked.clone(), &["a", "b"]);
        assert!(!list.nothing_picked());
        assert_eq!(list.projects_label(), "0 of 1 projects");
        assert!(list.waits_unticked());
        assert!(joined(unticked, &["a"]).nothing_picked());
    }

    #[test]
    fn urgent_is_newest_first_over_all_projects() {
        let list = joined(
            json!([
                { "projectId": "a", "name": "a", "pings": [
                    { "id": "secret-old", "kind": "secret", "urgent": true, "at": 10 },
                    { "id": "a-new", "urgent": true, "at": 50 },
                    { "id": "a-old", "urgent": true, "at": 20 },
                    { "id": "approval-old", "kind": "approval", "urgent": true, "at": 12 },
                ] },
                { "projectId": "b", "name": "b", "pings": [
                    { "id": "secret-new", "kind": "secret", "urgent": true, "at": 15 },
                    { "id": "b-now", "kind": "approval", "urgent": true, "at": null },
                    { "id": "b-newest", "urgent": true, "at": 60 },
                    { "id": "b-middle", "urgent": true, "at": 30 },
                ] },
            ]),
            &["a", "b"],
        );
        let ids: Vec<&str> = (list.urgent().iter())
            .filter_map(|(_, row)| row["id"].as_str())
            .collect();
        assert_eq!(
            ids,
            [
                "secret-new",
                "secret-old",
                "b-now",
                "approval-old",
                "b-newest",
                "a-new",
                "b-middle",
                "a-old"
            ]
        );
    }
}
