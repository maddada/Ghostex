use crate::rows::{row, section, Page, Section};

/// Settings > Autopilot. Its choices are gxserver's (`/api/autopilot`, `ghostex autopilot`), not
/// keys of the settings file, so every row here is a search row without a settings key.
pub(crate) fn page() -> Page {
    Page {
        id: "autopilot",
        title: "Autopilot",
        sections: vec![switch(), allowed(), supervisor(), activity()],
    }
}

fn switch() -> Section {
    section(
        "switch",
        "Autopilot",
        vec![
            row("autopilotEnabled", "Autopilot", "Off, Careful, Full or Custom. It keeps sessions going while you are away: carries on a session that stopped mid-task or while its background job finished, interrupts one stuck on a hung command, reloads one that stays frozen, moves one at a usage limit to an account with room, restarts one whose terminal ended. Careful also answers questions after 15 minutes and approves safe steps at once; Full answers questions after 10 minutes and approves anything that is not a hard limit at once. While it looks at a card, the card says so, with Leave it to me to keep that one card for yourself. Stays on until you turn it off. Also from a coordinator's chat (its Autopilot pill) and ghostex autopilot on|off."),
            row("autopilotScope", "Which sessions", "Every session, only the projects you pick (and their worktrees), or only sessions you pick one by one. A session's Autopilot pill in its chat takes it out or puts it back; a project's right-click menu, More > Autopilot, does the same for the project and its worktrees. The projects and sessions left out are listed here, each with a switch to put it back."),
        ],
    )
}

fn allowed() -> Section {
    section(
        "allowed",
        "What it does",
        vec![
            row("autopilotAnswerQuestions", "When it asks a question", "Wait for me, Right away, or after 5, 10 (the default) or 15 minutes without your answer pick each question's recommended choice (a question with none goes to the supervisor)."),
            row("autopilotApprovals", "When it asks permission", "Permission prompts, Connectors cards and folder trust: Wait for me, Safe steps (as soon as one shows, approve reads, builds, tests, edits and local commits inside the project; anything else waits for you) or All but limits (as soon as one shows, approve anything that is not a hard limit). A read-only thread stays in plan mode: its reads are approved, a request to stop planning gets \"No, keep planning\", and its edits and commands are declined."),
            row("autopilotReadOnlyLeavePlan", "Let read-only threads leave plan mode", "Off by default. When on, Autopilot approves a read-only helper's request to stop planning and start changing files, instead of keeping it in plan mode, and then judges its edits and commands like any other session's. Shows while Autopilot answers permission prompts."),
            row("autopilotFlaggedRemovals", "Removals Claude flags as dangerous", "Leave for me (the default) or Approve dangerous commands after checking with supervisor model. Commands like rm -rf . that Claude's own safety check stops are never approved by Autopilot's rules. With the supervisor option, the supervisor checks the whole command, the folder it runs in and Claude's warning, then approves it or declines it and tells the agent to do it another way; if the supervisor can't answer, the card waits for you. Hard limits are still declined first. Only you can turn the supervisor option on, and only you or the supervisor can approve these cards. Shows on All but limits; on Safe steps these always wait for you. Also ghostex autopilot flagged-removals leave|supervisor."),
            row("autopilotUseLimitResets", "Use a limit reset when an account hits its limit", "Off by default. When a session Autopilot covers waits on its Claude account's usage limit and no other account has room, Autopilot uses one of that account's limit resets: the soonest-expiring one that clears the limit, once Anthropic confirms the account is at that limit. It waits if the limit lifts on its own within 30 minutes. Each use is in the security log and the bell. Only you can turn it on (agents are refused). Also ghostex autopilot limit-resets on|off."),
            row("autopilotHardLimits", "Hard limits it may cross", "With All but limits only. Each off until you turn it on: push a branch, finish a release you asked for, push main, merge pull requests, delete outside the project, change files outside the project, post publicly. Sign-ins, 2FA, identity checks and payments are never done."),
            row("autopilotGhCommands", "GitHub commands", "With All but limits only. What Autopilot does with the GitHub CLI (gh) commands that change something on GitHub: Allow all (the default), Check them with the supervisor (the supervisor checks each one, approves it or declines it and tells the agent what to do instead; if it can't answer, the card waits for you; Native chats only) or Hold the risky ones (deleting anything, creating, renaming, archiving, transferring or editing a repository, secrets and variables, SSH and GPG keys, signing out; the rest are approved). A held command is declined and the agent carries on without it. Merging, creating pull requests and comments, releases and running workflows are hard limits of their own. Also ghostex autopilot gh-commands allow-all|supervisor|hold-risky."),
        ],
    )
}

/// The supervisor and the sweep sit in the page's collapsed Advanced fold.
///
/// CDXC:Autopilot 2026-11-14 DECISION: user (Q3037, "advanced"): the supervisor and the sweep move out of the middle of the page into its Advanced fold at the bottom.
fn supervisor() -> Section {
    let advanced = |row: crate::rows::SettingRow| crate::rows::SettingRow {
        advanced: true,
        ..row
    };
    section(
        "supervisor",
        "Advanced",
        vec![
            // CDXC:Autopilot 2026-11-26 SEE-ALSO: apps/desktop/src/app/window/settings_modal/tabs/autopilot/supervisor_picker.rs (issue #765: any agent, model and effort, and the fallback row).
            advanced(row("autopilotSupervisor", "Supervisor model", "The agent that wakes for judgment calls: any agent, model and effort from the new session's model picker (Claude Opus 5.5 at medium by default). It runs commands without asking and starts on an account with room.")),
            advanced(row("autopilotSupervisorFallback", "When it's at its limit", "What the supervisor moves to when its pick is at its usage limit: any agent, model and effort, or Automatic (Opus 5.5 at medium, then GPT 6.1 Sol at high, whichever has room).")),
            advanced(row("autopilotCheckup", "Supervisor check-up", "Off, or every 10 (the default), 20 or 30 minutes, or every hour: Ghostex looks for sessions that seem stuck in ways its rules don't settle (silent after a reload, told to carry on but doing nothing, failing again and again, saying the same thing in a loop, waiting on nothing) and wakes the supervisor only when it finds one, so a quiet check-up costs nothing. Also ghostex autopilot checkup.")),
            advanced(row("autopilotSweep", "Look at every session every", "How often Autopilot sweeps every session it covers, from 1 to 10 minutes (2 by default). A session whose turn ends is looked at right away.")),
        ],
    )
}

fn activity() -> Section {
    section(
        "activity",
        "What it did",
        vec![row("autopilotLog", "Summary and log", "Every decision Autopilot made, newest first: the session, what it saw, what it did, and what happened. Kept 30 days. Also ghostex autopilot log.")],
    )
}
