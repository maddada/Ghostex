//! A chat on a line of its own among the projects (`placed_chats.rs`): what its header stands for and
//! draws. Its rows go through the same order, tag filter, coordinator trees and headings as a
//! project's (`groups.rs`). The code calls such a line a lane, as Ghostex Flow did up to 14.2.0.

use super::inputs::SectionId;
use super::ordering::is_snoozed;
use super::view::{FoldedStatus, LaneView, SessionView};

/// What the layout of a chat's own line needs beyond its rows.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LanePlan {
    /// The chat its header stands for (a sidebar session id).
    pub lead: Option<String>,
    /// The user hid it, and it is listed because Show Hidden is on.
    pub hidden: bool,
}

impl LanePlan {
    /// Takes the lead and its threads out of the laid out rows: the header is the lead's row, and
    /// its threads come first in the lane, a level up, under a heading of their own. Returns the
    /// lead as it was laid out.
    ///
    /// CDXC:Islands 2026-12-24 DECISION: User, of a lane that listed the pinned chats first with a pin on each row and nothing else to tell them apart: "why did we lose the pinned and sessions separation in my ghostex folder that got converted to a lane basically?" So a lane has the headings a project has in Ghostex Classic, and like there one is left out while it would be the only one.
    ///
    /// CDXC:Islands 2026-12-24 DECISION: User, of a lane whose coordinator had 501 finished or resting threads, all counted as the lane's own chats: "why the f do i see 500+ older chats in the ghostex lane???? this doesn't make sense i had way lower when i was in the classic layout". So the threads of the coordinator a lane's row stands for are not mixed with its chats: they have a fold of their own that starts closed, like a coordinator's in Classic (CDXC:Coordinators 2026-11-20 in inputs.rs).
    pub(super) fn place_rows(
        &self,
        sessions: &mut Vec<SessionView>,
        sections: &mut Vec<SectionId>,
    ) -> Option<SessionView> {
        let lead = self.lead.as_deref()?;
        let at = sessions
            .iter()
            .position(|session| session.row.sidebar_session_id == lead)?;
        let depth = sessions[at].nesting.depth;
        let end = sessions[at + 1..]
            .iter()
            .position(|session| session.nesting.depth <= depth)
            .map_or(sessions.len(), |threads| at + 1 + threads);
        let mut threads: Vec<SessionView> = sessions.drain(at..end).collect();
        sections.drain(at..end);
        let lead = threads.remove(0);
        for thread in &mut threads {
            thread.nesting.lift(depth + 1);
        }
        let count = threads.len();
        sessions.splice(0..0, threads);
        sections.splice(0..0, std::iter::repeat_n(SectionId::Threads, count));
        Some(lead)
    }

    /// What the lane's header shows of `rows`, every chat in it before any filter.
    pub(super) fn view(
        &self,
        lead: Option<SessionView>,
        open: bool,
        rows: &[SessionView],
        is_active: bool,
        now_ms: u64,
    ) -> LaneView {
        // A tag filter can leave the lead out of the rows; it is the header all the same.
        let lead = lead.or_else(|| {
            let id = self.lead.as_deref()?;
            let mut rows = rows.iter();
            rows.find(|row| row.row.sidebar_session_id == id).cloned()
        });
        let lead = lead.map(|mut lead| {
            let nesting = &mut lead.nesting;
            nesting.lift(nesting.depth);
            nesting.contains_active_session = false;
            if nesting.collapsed {
                nesting.folded_status = nesting.team_status;
            }
            lead
        });
        let up = |row: &&SessionView| !(row.row.is_parked || is_snoozed(&row.row, now_ms));
        let own_draft = lead
            .as_ref()
            .is_some_and(|lead| lead.row.has_composer_draft);
        let status = match (&lead, open) {
            (_, false) => status_of(rows.iter().filter(up)),
            (Some(lead), true) if lead.nesting.team_status.any() => lead.nesting.team_status,
            (Some(lead), true) => {
                let mut own = FoldedStatus::default();
                own.add(&lead.row);
                own
            }
            (None, true) => FoldedStatus::default(),
        };
        let on_a_row = rows.iter().any(|row| row.is_focused);
        LaneView {
            status,
            draft: own_draft
                || !open && rows.iter().filter(up).any(|row| row.row.has_composer_draft),
            holds_focus: is_active
                && !(open && on_a_row)
                && !lead.as_ref().is_some_and(|lead| lead.is_focused),
            lead,
            plan: self.clone(),
        }
    }
}

/// The dots of a folded lane, one at most: what waits for the user first, then what runs.
pub(super) fn status_of<'a>(rows: impl Iterator<Item = &'a SessionView>) -> FoldedStatus {
    let mut all = FoldedStatus::default();
    for session in rows {
        let row = &session.row;
        let mut own = FoldedStatus::default();
        if row.is_worker() {
            own.approval = row.worker_needs_you();
            own.working = row.worker_is_working();
        } else {
            own.add(row);
            own.working |= session.counted_working();
        }
        all.approval |= own.approval;
        all.question |= own.question;
        all.attention |= own.attention;
        all.working |= own.working;
        all.background_work |= own.background_work;
    }
    all.most_urgent()
}
