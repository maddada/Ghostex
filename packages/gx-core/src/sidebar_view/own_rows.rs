//! The one rule for how many sessions a number in the sidebar names.
//!
//! CDXC:Sidebar 2026-12-27 DECISION:
//! User: "when i have 1 coordinator in parked, then the count shows 3 for parked it should actually show just 1 for the top level coordinator the workers shouldnt count fam". A number beside a heading, a project or a folder counts the rows that stand on their own when it is opened: a coordinator (or a lead) with everything under it is 1, however deep and folded or not. A worker whose coordinator is not in the list is drawn as a row of its own and counts, and so does a forked chat. Status dots and their numbers keep their own rule (`SessionRow::counted_needs_you`), so a hidden worker that needs the user still shows. A question that names what an action will do keeps the true number (`sidebar_actions/close_confirm.rs`).
//! SEE-ALSO: apps/mobile/app/src/contract/coordinatorTree.ts (`ownRowKeys`, the phone's twin), server/src/coordinators/own_rows.rs (the project counts gxserver sends).

use std::collections::{HashMap, HashSet};

use ghostex_gx_protocol::PresentationSession;
use serde_json::Value;

use super::view::SessionView;

/// How many of a list's laid out rows stand on their own.
pub fn own_row_count<'a>(rows: impl IntoIterator<Item = &'a SessionView>) -> usize {
    rows.into_iter()
        .filter(|row| row.nesting.is_own_row())
        .count()
}

/// A session of one computer that no list has laid out yet: its project and session id, and the
/// ids of the row it goes under.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ListedSession<'a> {
    pub key: (&'a str, &'a str),
    pub parent: Option<(&'a str, &'a str)>,
}

impl<'a> ListedSession<'a> {
    /// `opener` is its coordinator, or the chat whose agent opened it. `lead` is the chat it is
    /// linked to, which it goes under only in that chat's own project (`thread_fold.rs`).
    pub fn new(
        key: (&'a str, &'a str),
        opener: Option<(&'a str, &'a str)>,
        lead: Option<(&'a str, &'a str)>,
    ) -> Self {
        let parent = opener
            .or_else(|| lead.filter(|lead| lead.0 == key.0))
            .filter(|parent| *parent != key);
        Self { key, parent }
    }

    pub fn of(row: &'a PresentationSession) -> Self {
        let pair = |project: &'a Option<String>, session: &'a Option<String>| {
            Some((project.as_deref()?, session.as_deref()?))
        };
        let lead = pair(&row.lead_project_id, &row.lead_session_id);
        Self::new(
            (&row.project_id, &row.session_id),
            pair(&row.coordinator_project_id, &row.coordinator_session_id)
                .or(lead.filter(|_| row.is_subworker)),
            lead,
        )
    }

    /// A presentation session as it came over the wire.
    pub fn from_wire(row: &'a Value) -> Option<Self> {
        let pair = |project: &str, session: &str| {
            Some((row.get(project)?.as_str()?, row.get(session)?.as_str()?))
        };
        let lead = pair("leadProjectId", "leadSessionId");
        let is_subworker = row.get("isSubworker") == Some(&Value::Bool(true));
        Some(Self::new(
            pair("projectId", "sessionId")?,
            pair("coordinatorProjectId", "coordinatorSessionId").or(lead.filter(|_| is_subworker)),
            lead,
        ))
    }
}

/// `own_row_count` by project for sessions no list has laid out: a session counts unless the one it
/// goes under is among them.
pub fn own_rows_by_project<'a>(sessions: &[ListedSession<'a>]) -> HashMap<&'a str, usize> {
    let listed: HashSet<(&str, &str)> = sessions.iter().map(|session| session.key).collect();
    let mut counts = HashMap::new();
    for session in sessions {
        if session
            .parent
            .is_none_or(|parent| !listed.contains(&parent))
        {
            *counts.entry(session.key.0).or_default() += 1;
        }
    }
    counts
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_coordinator_with_its_workers_is_one() {
        let coordinator = Some(("P", "main"));
        let rows = [
            ListedSession::new(("P", "main"), None, None),
            ListedSession::new(("P", "worker"), coordinator, None),
            // In another project it still goes under its coordinator.
            ListedSession::new(("Q", "worker"), coordinator, None),
            ListedSession::new(("P", "subworker"), Some(("P", "worker")), None),
            // Its coordinator is not listed, so it stands on its own.
            ListedSession::new(("P", "left"), Some(("P", "closed")), None),
            ListedSession::new(("P", "plain"), None, None),
            // A linked chat stays in its own project.
            ListedSession::new(("P", "linked"), None, Some(("P", "plain"))),
            ListedSession::new(("Q", "linked"), None, Some(("P", "plain"))),
        ];
        assert_eq!(
            own_rows_by_project(&rows),
            HashMap::from([("P", 3), ("Q", 1)])
        );
    }
}
