use crate::rows::{row, section, Page, Section};

/// Settings > Agent Permissions: what agents may do, what differs from it, what Autopilot may do,
/// then what agents did and what always asks (pages/security.rs), on one page (permission_level.rs
/// has the user's decision). The level and the switches are keys of the settings file; the
/// supervisor, read-only threads and the steps Autopilot may take are gxserver's Autopilot choices
/// (`/api/autopilot`).
pub(crate) fn page() -> Page {
    Page {
        id: "permissions",
        title: "Agent Permissions",
        sections: vec![
            level(),
            fine_tune(),
            exceptions(),
            autopilot(),
            super::security::agents_did(),
            super::security::always_asks(),
            other_pages(),
            super::security::helper_names(),
        ],
    }
}

fn level() -> Section {
    section(
        "level",
        "How much agents may do",
        vec![row("agentPermissionLevel", "Permission level", "How every agent on this computer asks before acting. Ask for everything: agents ask before edits, commands and leaving plan mode. Ask for risky things (the default): agents edit, build and test in the project and trust its folders; risky commands still ask. Skip permissions: agents do everything without asking, delete commands are checked by the supervisor model first, and turning it on shows a notice and asks for Touch ID, Windows Hello or your password once. Changing a switch below shows Custom. Pairing, Easy Connect, Collab and private secret cards always ask. Agents can lower the level but never raise it.")],
    )
}

fn fine_tune() -> Section {
    section(
        "everyday",
        "Fine-tune this level",
        vec![
            row("trustProjectFoldersAutomatically", "Trust project and worktree folders", "Mark each project and worktree folder as trusted before its agent starts, so no session stops at a \"Do you trust this folder?\" question. On with Ask for risky things and Skip permissions."),
            row("permissionsOpenPages", "Let agents open pages without asking", "When Agents open pages in is your default browser, an agent's page opens there right away, and an extension's view opens in the side panel without asking. Pages in Ghostex's Browser open in the background. A page or file you asked an agent to show comes to the front by itself when its project is on screen. The same switch as Settings > Browser."),
            row("autopilotReadOnlyLeavePlan", "Let read-only helper threads leave plan mode", "Off by default. When on, a read-only helper's request to stop planning and start changing files is approved instead of keeping it in plan mode."),
            row("agentCheckDeletesWithSupervisor", "Check delete commands with the supervisor", "In Native chats on Skip permissions, every command that deletes files or data (rm, git clean, find -delete, dropping a database) goes to Autopilot's supervisor model first, even while Autopilot is off. It runs if the supervisor approves; otherwise it is blocked and the agent is told to try another way. If the supervisor doesn't answer in 10 minutes, the card waits for you. Removing your home, system or project folder is always blocked."),
            row("permissionsSupervisor", "Supervisor model", "The model that checks delete commands. It is the same supervisor Autopilot uses; change it under Settings > Autopilot > Advanced."),
            row("agentApprovePlanExit", "Switch from plan mode to edit mode", "Approve an agent's \"Ready to code?\" request at once in Native chats on Skip permissions, instead of showing the card."),
        ],
    )
}

fn exceptions() -> Section {
    section(
        "overrides",
        "Exceptions",
        vec![
            row("agentPermissionLevelProjects", "Project levels", "Give a project its own level; its worktrees follow it. Projects without one use this computer's level."),
            row("permissionsGbotLevels", "GBot levels", "How much each GBot may do without asking. A new GBot follows this computer's level; give one its own (Ask first, Allow edits, Autopilot or Full permissions) or pick This computer's level to put it back. New chats start at it; an open chat's Mode menu changes that chat. Also in GBot Settings > Profile."),
            row("permissionsAgentModes", "Agent modes", "An agent's own answer, set with What it may do on Settings > Agents, wins over the level for that agent."),
        ],
    )
}

fn autopilot() -> Section {
    section(
        "guardrails",
        "While Autopilot answers for you",
        vec![
            row("autopilotHardLimits", "Steps you allow", "Each off until you turn it on: push a branch, finish a release you asked for, push main, merge pull requests, delete outside the project, change files outside the project, post publicly. They count while Autopilot answers permission cards. Sign-ins, 2FA, identity checks and payments are never done."),
            // CDXC:Autopilot 2026-12-07 DECISION in server/src/autopilot/allowed_folders.rs (#1345).
            row("autopilotAllowedFolders", "Allowed folders", "Folders outside the project where Autopilot may still change and delete files, such as the temporary folders a build tool leaves behind. Shown while Delete outside the project or Change files outside the project is off; Edit folders opens the list to add or remove them. Keys, logins and settings files stay protected inside them, and / or your home folder can't be added. Also ghostex autopilot allowed-folders list|add|remove."),
            row("autopilotGhCommands", "GitHub commands", "What Autopilot does with GitHub CLI (gh) commands that change something on GitHub: Allow all (the default), Check them with the supervisor, or Hold the risky ones. Also ghostex autopilot gh-commands allow-all|supervisor|hold-risky."),
        ],
    )
}

fn other_pages() -> Section {
    section(
        "otherPages",
        "Set on other pages",
        vec![
            row("permissionsHomeFolders", "Folders agents can't read in your home folder", "Set under Settings > Agents > Home folder."),
            row("permissionsConnectors", "Connected apps", "What agents may do through your connected apps is set under Settings > Connectors."),
        ],
    )
}
