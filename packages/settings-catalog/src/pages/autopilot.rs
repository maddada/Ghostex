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
            row("autopilotEnabled", "Autopilot", "On or off. Turn it on when you go to sleep or step away. It keeps sessions going while you are away: carries on a session that stopped mid-task or while its background job finished, interrupts one stuck on a hung command, reloads one that stays frozen, moves one at a usage limit to an account with room, restarts one whose terminal ended. While it looks at a card, the card says so, with Leave it to keep that one card for yourself. Stays on until you turn it off. Also from a coordinator's chat (its Autopilot pill) and ghostex autopilot on|off."),
            row("autopilotScope", "Which sessions", "Every session, only the projects you pick (and their worktrees), or only sessions you pick one by one. A session's Autopilot pill in its chat takes it out or puts it back; a project's right-click menu, More > Autopilot, does the same for the project and its worktrees. The projects and sessions left out are listed here, each with a switch to put it back."),
        ],
    )
}

fn allowed() -> Section {
    section(
        "allowed",
        "While you are away",
        vec![
            row("autopilotAnswerQuestions", "When it asks a question", "Wait for me (the default), Right away, or after 5, 10 or 15 minutes without your answer pick each normal question or Ghostex form's recommended choice (a question with none goes to the supervisor). Separate from Live pages."),
            row("autopilotAnswerLivePages", "When it shows a Live page", "Wait for me (the default), Right away, or after 5, 10 or 15 minutes without your answer pick each Live page question's recommended choice and badge the answer as Autopilot. Separate from normal questions and Ghostex forms."),
            row("autopilotAnswerApprovals", "Answer approval cards", "On by default. While Autopilot is on, it answers an agent's approval card as soon as it shows: it approves what the agent asks for and declines the hard limits you haven't turned on in Settings > Agent Permissions. Off leaves every approval card for you."),
            row("autopilotUseLimitResets", "Use a limit reset when an account hits its limit", "Off by default. When a session Autopilot covers waits on its Claude account's usage limit and no other account has room, Autopilot uses one of that account's limit resets: the soonest-expiring one that clears the limit, once Anthropic confirms the account is at that limit. It waits if the limit lifts on its own within 30 minutes. Each use is in the security log and the bell. Only you can turn it on (agents are refused). Also ghostex autopilot limit-resets on|off."),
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
            advanced(row("autopilotSupervisor", "Supervisor model", "The agent that wakes for judgment calls: any agent, model and effort from the new session's model picker (Claude Opus 5.6 at medium by default). It runs commands without asking and starts on an account with room.")),
            advanced(row("autopilotSupervisorFallback", "When it's at its limit", "What the supervisor moves to when its pick is at its usage limit: any agent, model and effort, or Automatic (Opus 5.6 at medium, then GPT 6.2 Sol at high, whichever has room).")),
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
