use crate::data::*;
use crate::rows::{row, section, Page, Section};

/// Settings > Coordinators. The setup rows are gxserver's (`/api/readCoordinatorSettings`,
/// `ghostex coordinator setup show`), not keys of the settings file; the Playbook rows are, and
/// moved here from the Chat page.
///
/// CDXC:Coordinators 2026-12-04 DECISION:
/// User (Q401, Q402): a Coordinators page under Agents and accounts, with the playbook, effort level, board and Quiet View rows moved here from the Chat page (moved, not copied, so each shows once).
pub(crate) fn page() -> Page {
    Page {
        id: "coordinators",
        title: "Coordinators",
        sections: vec![
            models(),
            low_usage(),
            computers(),
            playbook(),
            project_checks(),
        ],
    }
}

fn models() -> Section {
    section(
        "models",
        "Thread models",
        vec![
            row("coordinatorWork-large", "Large and complex work", "The agent, model and effort a coordinator starts a thread on for large work. Also ghostex coordinator start-thread --work large."),
            row("coordinatorWork-focused", "Hard, focused work", "The agent, model and effort for hard, focused work, the usual kind. Also ghostex coordinator start-thread --work focused."),
            row("coordinatorWork-simple", "Simple work", "The agent, model and effort for simple work. Also ghostex coordinator start-thread --work simple."),
        ],
    )
}

fn low_usage() -> Section {
    section(
        "lowUsage",
        "When usage runs low",
        vec![
            row("coordinatorLowUsage", "When an agent runs low", "Switch agent, Ask me or Wait for reset: what new threads do once every account of the agent they use has little room left."),
            row("coordinatorLowUsageAgent", "Switch to", "With Switch agent: the agent new threads move to, on its model and effort for each kind of work."),
            row("coordinatorWeeklyCap", "Keep every account under", "No cap, or a share of the weekly limit no new thread starts above (85% of weekly and the like). Also ghostex coordinator setup weekly-cap."),
        ],
    )
}

fn computers() -> Section {
    section(
        "computers",
        "Where threads run",
        vec![
            row("coordinatorComputers", "Computers threads may run on", "This computer and every connected computer whose agents are shared, each with a switch."),
            row("coordinatorAccounts", "Accounts threads may use", "Set on each account in Settings > Accounts."),
        ],
    )
}

fn playbook() -> Section {
    section(
        "playbook",
        "Playbook",
        vec![
            row("coordinatorUseV2", "Use Coordinator v2", "New coordinators start on Coordinator v2: work items, an Inbox for what needs you, and Live pages for status. Off, they start on v1. Coordinators you already have keep their version; while this is on, a v1 coordinator shows Coordinator v2 is out! above its chat box."),
            row("orchestratorPlaybook", "Coordinator playbook", "How your coordinators work: Ghostex's playbook, then your overrides, which they follow over it."),
            row("coordinatorFlowPage", "How coordinators work", "A short page on what a coordinator does for you, in your browser."),
            row("orchestratorAllEfforts", "Every effort level in coordinator pickers", "Also lists the levels above XHigh (Max, Ultra and the like) in the coordinator effort pickers, where the agent has them. Coordinators work best on High or XHigh."),
            row("coordinatorBoardView", "Coordinator board opens as", "What the Work items button above a coordinator's chat box opens: its lines of work as a list beside the chat, or as columns over the chat, one per group. The switch at the top of either view changes this too.").options(COORDINATOR_BOARD_VIEW_OPTIONS),
            row("chatQuietViewCoordinators", "Coordinators open in Quiet View", "A coordinator's chat shows your messages, its replies, pages and questions, and folds everything between two replies (reports from threads, messages it sent, tool calls) into one line you can click open. A chat's own choice in More actions > View comes first."),
        ],
    )
}

/// The checks Ghostex adds on top of a project's own rules, per project, in the page's Power User
/// Flags (CDXC:Coordinators 2026-12-10 in server/src/coordinators/project_checks.rs).
fn project_checks() -> Section {
    section(
        "projectChecks",
        "Checks per project",
        vec![
            row("coordinatorChecksByProject", "Project", "The project whose coordinator checks the rows below change. Its worktrees follow it."),
            row("coordinatorReplyLengthCheck", "Reply-length check", "Ghostex asks a coordinator and its threads to shorten a long reply or put it on a Live page. On is recommended; turn it off only when this project's own rules decide how long replies are."),
            row("coordinatorReplyMaxLines", "Most lines", "How many lines a reply may have before the check asks to shorten it."),
            row("coordinatorReplyMaxChars", "Most characters", "How many visible characters a reply may have before the check asks to shorten it."),
            row("coordinatorReminders", "Coordinator reminders", "The reminders Ghostex adds under your messages to a coordinator (open questions to close, pages to link, slips from its playbook) and the R# log of your requests. On is recommended; turn it off only when this project's own rules decide how the coordinator works."),
        ],
    )
}
