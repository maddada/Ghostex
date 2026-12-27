//! The table of achievements.

/// How an achievement is counted.
pub(super) enum Count {
    /// A query giving one number, read again at every count.
    Sql(&'static str),
    /// Counted as it happens, through [`super::note`].
    Noted,
}

/// What was done before the first count, for an achievement that takes it in (past.rs).
#[derive(Clone, Copy)]
pub(super) enum Past {
    /// Its own `Sql` query already covers it.
    Counted,
    PagesShown,
    PagesOpened,
    PagesAnswered,
    PagesSentBack,
    Reviews,
}

pub(super) struct Achievement {
    pub(super) id: &'static str,
    pub(super) needed: u32,
    pub(super) count: Count,
    /// `None` starts at zero for everyone.
    pub(super) past: Option<Past>,
    /// Whether an app may report it (`/api/achievements` `note`), for what gxserver can't see.
    pub(super) from_app: bool,
}

const fn step(id: &'static str, needed: u32, count: Count, past: Past) -> Achievement {
    Achievement {
        id,
        needed,
        count,
        past: Some(past),
        from_app: false,
    }
}

/// Every achievement, the nine Getting started steps first and in the card's order.
/// SEE-ALSO: `ACHIEVEMENT_IDS` below, apps/desktop/src/app/native_sidebar/getting_started/steps.rs.
pub(super) const ACHIEVEMENTS: &[Achievement] = &[
    step(
        "captain-on-deck",
        1,
        Count::Sql("SELECT COUNT(*) FROM coordinators"),
        Past::Counted,
    ),
    step("show-me", 1, Count::Noted, Past::PagesShown),
    // The apps say when a page was opened from the Inbox: gxserver serves the same address to
    // checks and previews.
    Achievement {
        from_app: true,
        ..step("first-look", 1, Count::Noted, Past::PagesOpened)
    },
    step("talking-back", 1, Count::Noted, Past::PagesAnswered),
    step("second-draft", 1, Count::Noted, Past::PagesSentBack),
    step("for-your-eyes", 1, Count::Noted, Past::Reviews),
    step(
        "full-crew",
        10,
        Count::Sql(
            "SELECT (SELECT COUNT(*) FROM coordinator_threads) \
             + (SELECT COUNT(*) FROM coordinator_remote_threads)",
        ),
        Past::Counted,
    ),
    step(
        "head-in-the-clouds",
        1,
        Count::Sql(
            "SELECT (SELECT COUNT(*) FROM cloud_boxes WHERE providerBoxId IS NOT NULL) \
             + (SELECT COUNT(*) FROM cloud_run_boxes)",
        ),
        Past::Counted,
    ),
    // Two agents Ghostex knows by name: a custom launcher's id says nothing about who made it.
    step(
        "mixed-crew",
        1,
        Count::Sql(
            "SELECT COUNT(*) FROM coordinator_threads AS thread \
             JOIN sessions AS worker ON worker.projectId = thread.projectId \
               AND worker.sessionId = thread.sessionId \
             JOIN sessions AS lead ON lead.projectId = thread.coordinatorProjectId \
               AND lead.sessionId = thread.coordinatorSessionId \
             WHERE worker.agentId <> lead.agentId \
               AND worker.agentId IN (SELECT value FROM json_each(?1)) \
               AND lead.agentId IN (SELECT value FROM json_each(?1))",
        ),
        Past::Counted,
    ),
];

/// The ids that may leave this computer (telemetry/taxonomy.rs), sorted.
pub const ACHIEVEMENT_IDS: &[&str] = &[
    "captain-on-deck",
    "first-look",
    "for-your-eyes",
    "full-crew",
    "head-in-the-clouds",
    "mixed-crew",
    "second-draft",
    "show-me",
    "talking-back",
];

/// What can be done with the Getting started card, sorted.
pub const GETTING_STARTED_ACTIONS: &[&str] = &[
    "folded",
    "remove_asked",
    "removed",
    "shown",
    "step_pressed",
    "unfolded",
];

pub(super) fn find(id: &str) -> Option<&'static Achievement> {
    ACHIEVEMENTS.iter().find(|entry| entry.id == id)
}
