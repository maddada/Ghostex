use crate::data::*;
use crate::rows::{row, section, Page, Section};

/// Settings > Coordinators. The setup rows are gxserver's (`/api/readCoordinatorSettings`,
/// `ghostex coordinator setup show`), not keys of the settings file; the Playbook rows are, and
/// moved here from the Chat page.
///
/// CDXC:Coordinators 2026-12-04 DECISION:
/// User (Q401, Q402): a Coordinators page under Agents and accounts, with the playbook, effort level, board and Quiet View rows moved here from the Chat page (moved, not copied, so each shows once).
///
/// CDXC:Coordinators 2026-12-12 DECISION (Q1108-Q1111):
/// Consolidated Playbook overrides, View playbook, and the Power User Flags > Checks per project
/// section into one "Customize coordinator" row opening the Two-Mode Customize Coordinator modal
/// (Ghostex Coordinator vs Custom Coordinator, per-project or All projects, worker rules, opt-in
/// features, reply-length/reminder/subagent guards, and Edit as files). The `coordinatorChecksByProject`
/// default stays in `data/defaults.rs` for backwards compatibility with older phones (11.2.1+) and CLI.
pub(crate) fn page() -> Page {
    Page {
        id: "coordinators",
        title: "Coordinators",
        sections: vec![models(), low_usage(), computers(), playbook()],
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
            row("coordinatorComputers", "When agents may start work on each computer", "Always, Only when I'm away or Never, for this computer and every connected one whose agents are shared. While you use a computer set to Only when I'm away, only reading and writing may start there, and work already running slows down."),
            row("coordinatorAwayAfter", "I'm away after", "How long without mouse or keyboard input counts as away, 15 minutes unless you change it. A locked or sleeping screen counts at once."),
            row("coordinatorKeepMemoryFree", "Keep memory free", "No thread starts on a computer with less memory than this left."),
            row("coordinatorKeepStorageFree", "Keep storage free", "No thread starts on a computer with less storage than this left."),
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
            row("coordinatorContinueWorkersAfterRestart", "Continue worker threads after Ghostex closes", "Worker threads that were working when Ghostex or the computer closed continue by themselves when it starts again, compacting long ones first. Off, their coordinator asks you first with Continue and Not now."),
            row("closeFinishedWorkers", "Close finished workers", "A worker's chat closes by itself two hours after it finishes. Anything it still needs from you goes to your Inbox first. Pinned chats and chats with unmerged work stay open, and a closed chat opens again with its history."),
            row("orchestratorPlaybook", "Customize coordinator", "Switch between Ghostex Coordinator v2 and a Custom Coordinator, edit playbook sections, extra and worker rules, reply-length and reminder guards, per project or for all projects, or edit as markdown files."),
            row("coordinatorFlowPage", "How coordinators work", "A short page on what a coordinator does for you, in your browser."),
            row("coordinatorBoardView", "Coordinator board opens as", "What the Work button at the top of the window opens for a coordinator: its lines of work as a list beside the chat, or as columns over the chat, one per group. The switch at the top of either view changes this too.").options(COORDINATOR_BOARD_VIEW_OPTIONS),
            row("chatQuietViewCoordinators", "Coordinators open in Quiet View", "A coordinator's chat shows your messages, its replies, pages and questions, and folds everything between two replies (reports from threads, messages it sent, tool calls) into one line you can click open. A chat's own choice in More actions > View comes first."),
        ],
    )
}
