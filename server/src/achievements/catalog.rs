//! The table of achievements.

/// How an achievement is counted.
pub(super) enum Count {
    /// A query giving one number, read again at every count.
    Sql(&'static str),
    /// Counted as it happens, through [`super::note`].
    Noted,
    /// The badges of the full set that are earned.
    FullSet,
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

/// Where a badge stands on the Achievements page, in the page's order.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Group {
    FirstSteps,
    BiggerWork,
    GettingAround,
    Talking,
    GoodWork,
    Everywhere,
    /// Not needed for the full set, and shown once the full set is there.
    Extras,
    /// The one for having the full set.
    Full,
}

impl Group {
    pub(super) fn name(self) -> &'static str {
        match self {
            Self::FirstSteps => "First steps",
            Self::BiggerWork => "Bigger work",
            Self::GettingAround => "Getting around",
            Self::Talking => "Talking to agents",
            Self::GoodWork => "Good work",
            Self::Everywhere => "Everywhere",
            Self::Extras => "Extras",
            Self::Full => "",
        }
    }

    pub(super) fn telemetry_name(self) -> &'static str {
        match self {
            Self::FirstSteps => "first_steps",
            Self::BiggerWork => "bigger_work",
            Self::GettingAround => "getting_around",
            Self::Talking => "talking",
            Self::GoodWork => "good_work",
            Self::Everywhere => "everywhere",
            Self::Extras => "extras",
            Self::Full => "full",
        }
    }
}

pub(super) struct Achievement {
    pub(super) id: &'static str,
    pub(super) name: &'static str,
    /// What earns it, in the words the page shows.
    pub(super) how: &'static str,
    pub(super) group: Group,
    pub(super) needed: u32,
    pub(super) count: Count,
    /// `None` starts at zero for everyone.
    pub(super) past: Option<Past>,
    /// Whether an app may report it (`/api/achievements` `note`), for what gxserver can't see.
    pub(super) from_app: bool,
    /// Its `how` stays unsaid until it is earned.
    pub(super) secret: bool,
}

impl Achievement {
    /// Counts towards the full set.
    pub(super) fn is_main(&self) -> bool {
        !matches!(self.group, Group::Extras | Group::Full)
    }

    pub(super) fn telemetry_tier(&self) -> &'static str {
        match self.group {
            Group::Extras => "extra",
            Group::Full => "full",
            _ => "main",
        }
    }

    pub(super) fn is_getting_started_step(&self) -> bool {
        GETTING_STARTED_STEP_IDS.contains(&self.id)
    }
}

const fn badge(
    group: Group,
    id: &'static str,
    name: &'static str,
    how: &'static str,
    count: Count,
) -> Achievement {
    Achievement {
        id,
        name,
        how,
        group,
        needed: 1,
        count,
        past: None,
        from_app: false,
        secret: false,
    }
}

/// One of the Getting started steps: what was done before counts too.
const fn step(
    group: Group,
    id: &'static str,
    name: &'static str,
    how: &'static str,
    count: Count,
    past: Past,
) -> Achievement {
    Achievement {
        past: Some(past),
        ..badge(group, id, name, how, count)
    }
}

/// Only an app sees it happen.
const fn seen_by_app(entry: Achievement) -> Achievement {
    Achievement {
        from_app: true,
        ..entry
    }
}

const fn secret(entry: Achievement) -> Achievement {
    Achievement {
        secret: true,
        ..entry
    }
}

/// How many badges make the full set.
///
/// CDXC:Achievements 2026-12-27 DECISION:
/// User: "let's say they complete 20 they get the call with me the extra are just for bragging
/// rights and they can post on twitter also when all main ones done (extras get shown when he
/// finishes all main ones)". The cloud badge, the voice one and the fun ones are extras too: "no
/// need for out loud to complete the badge, we can call those "extras" and put a bunch there, you
/// pick".
pub(super) const FULL_SET: u32 = 20;
pub(super) const FULL_SET_ID: &str = "admiral";

/// Every achievement, in the Achievements page's order.
///
/// CDXC:Achievements 2026-12-27 DECISION:
/// User: "i want mainly to teach about ghostex to begin with so lets do 20 focused ones", at most
/// three funny ones, and "please also add 1 about getting a "sub worker" ... coordiantor -> worker
/// -> sub worker". Each one is a thing to have done once, so none pays for using more or for
/// coming every day.
/// SEE-ALSO: the words in every language (packages/i18n/src/sent.rs, and the phone's
/// src/i18n/core-strings.json), `ACHIEVEMENT_IDS` below, the drawings in apps/desktop/assets/achievements/,
/// apps/desktop/src/app/native_sidebar/getting_started/steps.rs (the nine steps).
pub(super) const ACHIEVEMENTS: &[Achievement] = &[
    step(
        Group::FirstSteps,
        "captain-on-deck",
        "Captain on Deck",
        "Start a coordinator, the agent that hands work to other agents.",
        Count::Sql("SELECT COUNT(*) FROM coordinators"),
        Past::Counted,
    ),
    step(
        Group::FirstSteps,
        "show-me",
        "Show Me",
        "Ask a coordinator for a Live page.",
        Count::Noted,
        Past::PagesShown,
    ),
    // The apps say when a page was opened from the Inbox: gxserver serves the same address to
    // checks and previews.
    seen_by_app(step(
        Group::FirstSteps,
        "first-look",
        "First Look",
        "Open a Live page from your Inbox.",
        Count::Noted,
        Past::PagesOpened,
    )),
    step(
        Group::FirstSteps,
        "talking-back",
        "Talking Back",
        "Fill in a Live page and send it.",
        Count::Noted,
        Past::PagesAnswered,
    ),
    step(
        Group::FirstSteps,
        "second-draft",
        "Second Draft",
        "Ask for a change on a Live page.",
        Count::Noted,
        Past::PagesSentBack,
    ),
    step(
        Group::FirstSteps,
        "for-your-eyes",
        "For Your Eyes",
        "Get your first review in the Inbox.",
        Count::Noted,
        Past::Reviews,
    ),
    Achievement {
        needed: 10,
        ..step(
            Group::BiggerWork,
            "full-crew",
            "Full Crew",
            "Have 10 worker threads work for you, all time.",
            Count::Sql(
                "SELECT (SELECT COUNT(*) FROM coordinator_threads) \
                 + (SELECT COUNT(*) FROM coordinator_remote_threads)",
            ),
            Past::Counted,
        )
    },
    // Two agents Ghostex knows by name: a custom launcher's id says nothing about who made it.
    step(
        Group::BiggerWork,
        "mixed-crew",
        "Mixed Crew",
        "Let a coordinator lead a worker from another provider, such as Claude leading Codex.",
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
    badge(
        Group::BiggerWork,
        "chain-of-command",
        "Chain of Command",
        "Let a worker open a subworker: coordinator, then worker, then subworker.",
        Count::Sql(
            "SELECT COUNT(*) FROM subworker_links AS link \
             JOIN coordinator_threads AS thread ON thread.projectId = link.openerProjectId \
               AND thread.sessionId = link.openerSessionId",
        ),
    ),
    seen_by_app(badge(
        Group::GettingAround,
        "side-by-side",
        "Side by Side",
        "Split the screen and see two chats at once.",
        Count::Noted,
    )),
    badge(
        Group::GettingAround,
        "room-to-grow",
        "Room to Grow",
        "Turn on Spaces and make one, to keep your projects apart.",
        Count::Noted,
    ),
    seen_by_app(badge(
        Group::GettingAround,
        "smooth-ride",
        "Smooth Ride",
        "Swipe sideways in the sidebar to go to the next Space. With a mouse, drag its empty part.",
        Count::Noted,
    )),
    seen_by_app(badge(
        Group::GettingAround,
        "found-it",
        "Found It",
        "Find an old chat with Search by something that was said in it.",
        Count::Noted,
    )),
    badge(
        Group::Talking,
        "by-the-way",
        "By the Way",
        "Ask something in a side chat with /btw while the agent keeps working.",
        Count::Noted,
    ),
    badge(
        Group::Talking,
        "next-in-line",
        "Next in Line",
        "Queue a message with Tab, so it goes out when the agent is done.",
        Count::Noted,
    ),
    badge(
        Group::GoodWork,
        "room-of-its-own",
        "A Room of Its Own",
        "Start a chat in a new worktree, so agents don't get in each other's way.",
        Count::Noted,
    ),
    badge(
        Group::GoodWork,
        "prove-it",
        "Prove It",
        "Use the Boost Fix and prove: the agent tests its work and shows you.",
        Count::Noted,
    ),
    badge(
        Group::GoodWork,
        "second-opinion",
        "Second Opinion",
        "Use the Boost Second opinion: another agent checks the work.",
        Count::Noted,
    ),
    seen_by_app(badge(
        Group::GoodWork,
        "eagle-eye",
        "Eagle Eye",
        "Comment on a line in Changes and send it to the agent.",
        Count::Noted,
    )),
    badge(
        Group::Everywhere,
        "pocket-captain",
        "Pocket Captain",
        "Connect your phone.",
        Count::Sql(
            "SELECT COUNT(*) FROM remote_paired_devices WHERE platform IN ('ios', 'android')",
        ),
    ),
    // CDXC:Achievements 2026-12-27 DECISION: User (Q3173, "should the cloud badge count for the
    // full set?"): "no". It costs money at the provider.
    step(
        Group::Extras,
        "head-in-the-clouds",
        "Head in the Clouds",
        "Use a cloud machine, so the hard part runs there. It costs money at the provider.",
        Count::Sql(
            "SELECT (SELECT COUNT(*) FROM cloud_boxes WHERE providerBoxId IS NOT NULL) \
             + (SELECT COUNT(*) FROM cloud_run_boxes)",
        ),
        Past::Counted,
    ),
    badge(
        Group::Extras,
        "out-loud",
        "Out Loud",
        "Say a message instead of typing it.",
        Count::Noted,
    ),
    badge(
        Group::Extras,
        "secret-sauce",
        "Secret Sauce",
        "Write your own Boost.",
        Count::Noted,
    ),
    badge(
        Group::Extras,
        "ship-it",
        "Ship It",
        "Open a pull request from Changes.",
        Count::Noted,
    ),
    badge(
        Group::Extras,
        "fork-in-the-road",
        "Fork in the Road",
        "Fork a chat to try another way without losing the first.",
        Count::Noted,
    ),
    // CDXC:Achievements 2026-12-27 DECISION: User, on "Let an agent use the browser for you": "i
    // want installing opencode browse and then using it would be better".
    badge(
        Group::Extras,
        "look-no-hands",
        "Look, No Hands",
        "Install OpenCode Browse and let an agent use your own browser.",
        Count::Noted,
    ),
    badge(
        Group::Extras,
        "night-shift",
        "Night Shift",
        "Let an automation do a job for you.",
        Count::Sql(
            "SELECT COUNT(*) FROM automation_runs WHERE status IN ('findings', 'no_findings')",
        ),
    ),
    badge(
        Group::Extras,
        "on-the-go",
        "On the Go",
        "Answer an agent from your phone.",
        Count::Noted,
    ),
    badge(
        Group::Extras,
        "two-places-at-once",
        "Two Places at Once",
        "Connect a second computer.",
        Count::Noted,
    ),
    secret(seen_by_app(badge(
        Group::Extras,
        "boo",
        "Boo",
        "Poke a locked ghost on the Achievements page five times.",
        Count::Noted,
    ))),
    secret(badge(
        Group::Extras,
        "dont-panic",
        "Don't Panic",
        "Get piece of work number 42 done.",
        Count::Sql(
            "SELECT COUNT(*) FROM coordinator_work_items \
             WHERE itemNumber = 42 AND finishedAt IS NOT NULL",
        ),
    )),
    secret(badge(
        Group::Extras,
        "enough-said",
        "Enough Said",
        "Answer a whole Live page with one word.",
        Count::Noted,
    )),
    Achievement {
        needed: FULL_SET,
        ..badge(
            Group::Full,
            FULL_SET_ID,
            "Admiral",
            "Earn all 20 badges.",
            Count::FullSet,
        )
    },
];

/// The ids that may leave this computer (telemetry/taxonomy.rs), sorted.
pub const ACHIEVEMENT_IDS: &[&str] = &[
    "admiral",
    "boo",
    "by-the-way",
    "captain-on-deck",
    "chain-of-command",
    "dont-panic",
    "eagle-eye",
    "enough-said",
    "first-look",
    "for-your-eyes",
    "fork-in-the-road",
    "found-it",
    "full-crew",
    "head-in-the-clouds",
    "look-no-hands",
    "mixed-crew",
    "next-in-line",
    "night-shift",
    "on-the-go",
    "out-loud",
    "pocket-captain",
    "prove-it",
    "room-of-its-own",
    "room-to-grow",
    "second-draft",
    "second-opinion",
    "secret-sauce",
    "ship-it",
    "show-me",
    "side-by-side",
    "smooth-ride",
    "talking-back",
    "two-places-at-once",
];

/// Closed badge tier enum for telemetry (`achievement.earned`, `achievement.action`), sorted.
pub const ACHIEVEMENT_TIERS: &[&str] = &["extra", "full", "main"];

/// Closed badge group enum for telemetry (`achievement.earned`), sorted.
pub const ACHIEVEMENT_GROUPS: &[&str] = &[
    "bigger_work",
    "everywhere",
    "extras",
    "first_steps",
    "full",
    "getting_around",
    "good_work",
    "talking",
];

/// Closed user interaction actions on the Achievements UI (`achievement.action`), sorted.
pub const ACHIEVEMENT_ACTIONS: &[&str] = &[
    "badge_action_pressed",
    "badge_viewed",
    "notice_clicked",
    "share_copy_picture",
    "share_post_x",
    "share_save_picture",
];

/// Actions in `ACHIEVEMENT_ACTIONS` that may carry an `achievement` ID property.
pub const BADGE_SCOPED_ACHIEVEMENT_ACTIONS: &[&str] =
    &["badge_action_pressed", "badge_viewed", "notice_clicked"];

/// The 6 initial Getting started steps (before "Going further"), sorted.
pub const GETTING_STARTED_FIRST_STEP_IDS: &[&str] = &[
    "captain-on-deck",
    "first-look",
    "for-your-eyes",
    "second-draft",
    "show-me",
    "talking-back",
];

/// All 9 Getting started + Going further checklist steps, sorted.
pub const GETTING_STARTED_STEP_IDS: &[&str] = &[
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

/// Which stage of the Getting started card the install is on, sorted.
pub const GETTING_STARTED_PARTS: &[&str] = &["getting_started", "going_further"];

/// What can be done with (or completed on) the Getting started card, sorted.
/// `first_steps_completed` and `completed` are server-emitted milestones only.
pub const GETTING_STARTED_ACTIONS: &[&str] = &[
    "completed",
    "first_steps_completed",
    "folded",
    "remove_asked",
    "removed",
    "shown",
    "step_pressed",
    "unfolded",
];

/// Subset of `GETTING_STARTED_ACTIONS` accepted from `/api/achievements` `{"card": ...}`.
pub(super) const CLIENT_GETTING_STARTED_ACTIONS: &[&str] = &[
    "folded",
    "remove_asked",
    "removed",
    "shown",
    "step_pressed",
    "unfolded",
];

/// Resolve a badge ID to its closed telemetry tier (`main`, `extra`, or `full`).
pub fn achievement_tier(id: &str) -> Option<&'static str> {
    find(id).map(Achievement::telemetry_tier)
}

pub(super) fn find(id: &str) -> Option<&'static Achievement> {
    ACHIEVEMENTS.iter().find(|entry| entry.id == id)
}
