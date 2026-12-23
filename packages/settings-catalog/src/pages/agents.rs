use crate::data::*;
use crate::rows::{row, section, Page, Section};

pub(crate) fn page() -> Page {
    Page {
        id: "agents",
        title: "Agents",
        sections: vec![
            agent_roles(),
            agent_list(),
            config(),
            agent_hooks(),
            home_folder(),
            advanced(),
        ],
    }
}

/// The card at the top of Settings > Agents: which agent or model Ghostex uses for each job.
///
/// CDXC:Settings 2026-12-09 DECISION:
/// User (Q975, option A "Top of Settings > Agents (Agent roles)"): the Quick tasks model, with Default Prompt Agent and Remember the agent you pick, moves out of the Defaults card below the agent list into an "Agent roles" card at the top of the page, so it shows without scrolling. Supersedes the 2026-10-06 order (agents first, Defaults below) for these three rows; the other Defaults rows stay below the agents.
pub(crate) fn agent_roles() -> Section {
    section(
        "agentRoles",
        "Agent roles",
        vec![
            // CDXC:AgentLauncher 2026-12-20 DECISION in default_agent.rs: the one row of this card that is no Power User Flag, so everyone sees it and search finds it.
            row("defaultAgentId", "Default agent", "New chats start with this agent, in every project where you haven't picked another one."),
            row("defaultPromptAgent", "Agent for Ghostex's own prompts", "The agent that runs the prompts Ghostex writes for you: Git help, the board's Start Work, a new worktree's first prompt, Ask Ghostex AI and bug reports. It changes with Default agent until you pick another one here."),
            row("newSessionAgentScope", "Remember the agent you pick", "Which agent a project's new-session button (and New Agent Session) starts: the one you last picked in that project, in its Space, or one choice for every project. A project with no pick yet starts your Default agent.").options(NEW_SESSION_AGENT_SCOPE_OPTIONS),
        ],
    )
}

pub(crate) fn config() -> Section {
    section(
        "config",
        "Defaults",
        vec![
            // CDXC:Settings 2026-11-11 DECISION in apps/desktop settings_modal/model.rs (`RailTier`, Q2511): Tell agents about Ghostex and Claude task list moved here from Chat; they set what an agent is told and given when it starts, not how the chat looks.
            // CDXC:AgentProviders 2026-11-20 SEE-ALSO: server/src/agents/codex_lean.rs, where the user's decision is.
            // CDXC:AgentProviders 2026-12-22 SEE-ALSO: server/src/agent_model_follow.rs, where the user's decision is.
            row("agentModelsFollowNewest", "Follow new model versions", "Your Default model, the last model you picked in chat, and the models saved for coordinators, Autopilot, automations, GBots and titles start on the newest version of that model your agent offers, such as Opus 5.6 for Opus 5.5. 1M context and effort stay. Chats already running or resumed keep their model, and a model you type with /model or --model runs as typed."),
            row("leanCodexWorkers", "Lean Codex workers", "Codex threads a coordinator starts, and Codex sessions another session starts to report to it, run without Codex's own computer use, browser use, image generation, apps and plugins, so each request is about 12% smaller and they start faster. Sessions you start yourself keep all of them. Applies to sessions started or resumed after you change it."),
            // CDXC:AgentProviders 2026-11-30 SEE-ALSO: the size every agent shares, under Defaults so it reads as for all of them (server/src/agents/idle_compaction.rs, where the user's decision is; apps/desktop settings_modal/tabs/agents/config.rs draws it).
            row("claudeIdleCompactAbove", "Compact chats above", "The size at and above which a chat counts as long, for every agent: an idle chat is compacted, and Ghostex compacts before carrying a session on after a restart or a usage-limit reset. An agent's row can set its own size for its idle compaction; Inherit there follows this one.").options(CLAUDE_IDLE_COMPACT_MIN_TOKENS_OPTIONS),
            // CDXC:SessionChat 2026-12-22 DECISION: User (Q2249 "one row", "Automatic should be default for everyone"): when the card before sending asks is one row here, for every agent, on every Experience level: Automatic, a size, or Never. It replaces the switch that sat in Claude Code's row behind Power User Flags, where the card's Always sent people who then could not find it. config.rs draws it; Never is `offerCompactBeforeSending` off.
            row("compactBeforeSendingAbove", "Offer to compact before sending", "After a long break the agent reads the whole chat again, so sending to a big chat offers to compact it first. Automatic goes by the size each agent compacts at by itself. For Claude that is 367K in a 1M chat: Claude Code's own number, its 400K automatic size minus the 33K it keeps free. For the other agents it is 80% of theirs. Or pick a size, or Never.").options(COMPACT_BEFORE_SENDING_ABOVE_OPTIONS),
        ],
    )
}

/// Main Hub's home: the project at the home folder whose header is Chief's row
/// (server/src/chief/home.rs), and the folders agents started there can't read.
pub(crate) fn home_folder() -> Section {
    section(
        "homeFolder",
        "Home folder",
        vec![
            row(
                "chiefShowOnAllSpaces",
                "Show Ghostex AI on all Spaces",
                "Show Ghostex AI at the top of every Space. Off, it stays at the top of the Space you moved it to.",
            ),
            row(
                "gbotsChiefAddsOnItsOwn",
                "Ghostex AI may add GBots on its own",
                "With GBots on, Ghostex AI adds a GBot when a job needs one and tells you in a card you can undo. Off, it asks you before adding each one.",
            ),
            row(
                "homeSecretFolders",
                "Folders agents can't read in your home folder",
                "Agents Ghostex starts in your home folder are kept out of these folders and files. Claude Code's file tools and every Codex command are held to the list; Claude's shell commands and other agents are not.",
            ),
        ],
    )
}

pub(crate) fn agent_list() -> Section {
    section(
        "agentList",
        "Agents",
        vec![
            row("agentSwitches", "Turn agents on or off", "Turn on the agents you use; they appear in a new chat's agent list, a project header's chat menu, and on your phone. Drag to set their order. Agents you turned off but used before stay dimmed in the list; agents you never used wait under More agents. Expand an agent that is on to edit its command, permission mode and default view; a turned-off agent's row keeps only its CLI install and update, Duplicate and, for a custom agent, Delete.").options_of(DEFAULT_SIDEBAR_AGENTS, "name", "name"),
            row("addCustomAgent", "Add custom agent", "Add your own command, or a variant of a built-in agent with other flags. Works like gives it that agent's logo, chat view, resume hook and permission handling. Custom agents can be turned off or deleted."),
            // Claude Code's row panel, its Context group (apps/desktop settings_modal/tabs/agents/claude_context.rs).
            row("claudeIdleCompaction", "Compact idle Claude chats automatically", "A long Claude chat that has sat idle for almost an hour is compacted automatically, just before it drops out of Claude's cache, so your next message costs less. The chat says when this happened, and the three dots there turn it off. It needs a 1-hour cache, and Auto Sleep waits for it. Native chats follow a change at once, Terminal-based ones when you start or reopen them."),
            row("claudeCodeIdleCompactAbove", "Compact Claude Code chats above", "The size at and above which Claude Code compacts an idle chat. Inherit follows Compact chats above under Defaults. In Claude Code's row, shown while its Compact idle chats is on. Applies to Claude sessions started or resumed after you change it.").options(AGENT_IDLE_COMPACT_ABOVE_OPTIONS),
            row("compactWorkersBeforeReturn", "Compact workers before a coordinator returns to them", "When a coordinator messages one of its workers after the worker sat idle longer than its prompt cache lasts (5 minutes or 1 hour for Claude, 30 minutes for Codex), Ghostex compacts a worker at or above Compact chats above first, then hands it the message, to save tokens. Messages you type are never held."),
            row("claudeOneHourPromptCache", "Use a 1-hour prompt cache", "Ask for Claude's 1-hour prompt cache on an API key, Bedrock, Vertex or Foundry, which otherwise get 5 minutes, so idle compaction runs there too. 1-hour cache writes cost more than 5-minute ones. A subscription already gets 1 hour."),
            // Claude Code's row panel, its Chat group (claude_context.rs `claude_chat_rows`).
            row("claudePromptSuggestions", "Suggested prompts", "After each reply in a Native chat, Claude guesses your next message: the empty chat box shows it as faint text (Tab puts it in the box), and the phone shows it as a pill above the chat box. Ghostex turns them on or off for its Claude chats, whatever Claude Code's own setting says. Turning it off hides them right away; turning it on applies to Claude sessions started or resumed after you change it."),
            // CDXC:AgentProviders 2026-12-22 SEE-ALSO: server/src/acp/claude_chrome.rs, where the user's decision is: the only place to turn Claude in Chrome off.
            row("claudeInChrome", "Claude in Chrome", "Claude Code chats this computer starts get the Chrome browser tools, Native and Terminal-based, on every account, whatever Claude Code's own setting says. They work while Chrome runs with the Claude in Chrome extension; without it, chats start and work as usual. Once turned off, only you can turn it back on, here in Settings. Applies to Claude sessions started or resumed after you change it."),
            row("chatStatusLineCommandEnabled", "Run a status line command", "Run a command of your own in Claude chats and show its first line as Status command, a detail you can pin to the Chat Status Line. Off by default. Only you can turn it on, here in Settings; it can be turned off from anywhere."),
            row("chatStatusLineCommand", "Status line command", "The command to run. It runs like a Claude Code statusLine command: in the agent's own environment, with Claude's status JSON on stdin, at most once every 5 seconds per chat. Changes take effect when you press Save or Enter; Escape puts back the saved one. Claude sessions only."),
            // CDXC:AgentProviders 2026-12-03: the Memory group of Claude Code's and Codex's rows
            // (server/src/agent_memory.rs, where the user's decision is); gxserver on the picked
            // computer owns the value, so these are search rows, not saved settings.
            row("claudeMemory", "Claude memory", "Claude Code saves notes about you and your projects and reads them back at the start of every new chat. In Claude Code's row, for the computer picked at the top: Ghostex sets autoMemoryEnabled in every Claude account's settings there, so it applies to Claude run outside Ghostex too. While memory is on for any account, or a project's own .claude/settings.json turns it back on, Claude Code's row says Memory is on with a yellow triangle, and the notice says why old notes can steer agents off course; Turn off switches memory off there, and Dismiss folds the notice into a yellow i beside the switch on that computer."),
            row("codexMemory", "Codex memories", "Codex saves notes about you and your projects and reads them back in new chats. In Codex's row, for the computer picked at the top: Ghostex sets [features] memories in every Codex config there, so it applies to Codex run outside Ghostex too. While memories are on for any account, or a project's own .codex/config.toml turns them back on, Codex's row says Memory is on with a yellow triangle, and the notice says why old notes can steer agents off course; Turn off switches memories off there, and Dismiss folds the notice into a yellow i beside the switch on that computer."),
            // The Context group of Antigravity's, OpenCode's and Grok Build's row panels; a custom agent that works like one of them follows its switch (apps/desktop settings_modal/tabs/agents/idle_compaction.rs).
            row("antigravityIdleCompaction", "Compact idle Antigravity chats automatically", "A long Antigravity chat that has sat idle for 25 minutes is compacted automatically, before it drops out of the cache, so your next message costs less. The chat says when this happened, and the three dots there turn it off. Only chats at or above its Compact chats above. Auto Sleep waits for it."),
            row("antigravityIdleCompactAbove", "Compact Antigravity chats above", "The size at and above which Ghostex compacts an idle Antigravity chat. Inherit follows Compact chats above under Defaults. In Antigravity's row, shown while its Compact idle chats is on.").options(AGENT_IDLE_COMPACT_ABOVE_OPTIONS),
            row("opencodeIdleCompaction", "Compact idle OpenCode chats automatically", "A long OpenCode chat that has sat idle for 25 minutes is compacted automatically, before it drops out of the cache, so your next message costs less. The chat says when this happened, and the three dots there turn it off. Only chats at or above its Compact chats above. Auto Sleep waits for it."),
            row("opencodeIdleCompactAbove", "Compact OpenCode chats above", "The size at and above which Ghostex compacts an idle OpenCode chat. Inherit follows Compact chats above under Defaults. In OpenCode's row, shown while its Compact idle chats is on.").options(AGENT_IDLE_COMPACT_ABOVE_OPTIONS),
            row("grokIdleCompaction", "Compact idle Grok Build chats automatically", "A long Grok Build chat that has sat idle for 25 minutes is compacted automatically, before it drops out of the cache, so your next message costs less. The chat says when this happened, and the three dots there turn it off. Only chats at or above its Compact chats above. Auto Sleep waits for it."),
            row("grokIdleCompactAbove", "Compact Grok Build chats above", "The size at and above which Ghostex compacts an idle Grok Build chat. Inherit follows Compact chats above under Defaults. In Grok Build's row, shown while its Compact idle chats is on.").options(AGENT_IDLE_COMPACT_ABOVE_OPTIONS),
            // OMP's and Pi's row panels, and every custom agent that works like one of them (apps/desktop settings_modal/tabs/agents/pi_messages.rs).
            row("piMessagesWhileWorking", "Messages sent while it works", "What a message you send to a working OMP or Pi does. Steer hands it over at the agent's next step, as Enter does in its own terminal. After yield waits until it finishes its turn. In the row of OMP, Pi and every agent that works like them; one setting for all of them.").options(PI_MESSAGES_WHILE_WORKING_OPTIONS),
            row("agentSessionMode", "Session mode", "Choose Native (best for most people: Ghostex talks to the agent directly, so it's more stable; the default on new Chat-first installs; switching a chat to Terminal-based asks first and interrupts any active turn) or Terminal-based (best if you prefer the terminal: the agent's own CLI, with all its options and instant switching between Chat and Terminal). Applies to sessions started or resumed after you change it."),
            // CDXC:AgentProviders 2026-11-29 SEE-ALSO: Antigravity's private profile, in Antigravity's row panel (server/src/acp/antigravity_profile.rs, where the user's decision is).
            row("antigravityPrivateProfile", "Private profile", "Native Antigravity chats start in a profile of their own, with its own chats and settings and only your skills and AGENTS.md. It uses this computer's Antigravity sign-in. Google and Antigravity variables from your environment and your own Antigravity agents, plugins, hooks and MCP servers are left out. Terminal-based chats and chats started before keep using your own Antigravity. Commands the agent runs see your config folders through links; a new one they create stays in the profile. The Profile account row under the switch says whether Antigravity is signed in. Only you can change it, in the desktop app's Settings. Needs this computer's keyring. Linux computers only for now."),
            row("agentDefaultModels", "Default model", "Choose the model and effort new chats and threads of this agent start on, in the same picker as a new chat. Overrides the last model you picked in chat."),
            row("agentDefaultEfforts", "Default effort", "The effort new chats and threads of an agent start on with its Default model, picked in the Default model picker's Reasoning list. A level the model lacks starts on the model's own."),
            row("preferredAgentInterfaceOverrides", "Default view per agent", "Agents that support Ghostex's Chat View are marked with a chat bubble and can open in Chat or Terminal regardless of the global Default Agent View. Inherit keeps following that global setting."),
        ],
    )
}

pub(crate) fn agent_hooks() -> Section {
    section(
        "agentHooks",
        "Session resume hooks",
        vec![
            row("agentResumeHooks", "Session resume hooks", "Claude Code, Codex and OpenCode need no hook: Ghostex follows them from the files they write themselves. Other agents use a hook so Ghostex can capture their native session id and resume the exact conversation after sleep, reload, or app restart. Install one agent's hook from its row, fix every agent that is on with Fix all, install every missing hook with Install all (shown only when a hook is missing), or remove every Ghostex hook with Uninstall all in the ⋯ menu.").options_of(AGENT_HOOK_SUPPORTED_DEFAULT_AGENTS, "name", "name"),
        ],
    )
}

/*
CDXC:AgentHooks 2026-11-18 DECISION:
User (Q4160): the status line helper becomes a setting, on by default, "in the agents page under advanced", and "mention why this is essential in the tooltip". It was the first row of the Agents page's collapsed Advanced fold, now its Power User Flags (CDXC:Settings 2026-11-27 in power_user_flags.rs) (server/src/agent_hooks/statusline_setting.rs keeps the configs in step).
*/
pub(crate) fn advanced() -> Section {
    // CDXC:Settings 2026-11-27 DECISION: the Agents page's Power User Flags (power_user_flags.rs):
    // Read live status and Use agent hooks from the old Advanced fold, joined by Tell agents about
    // Ghostex and Claude task list (from Defaults) and Install the hook when I turn on an agent
    // (from Session resume hooks), the rows the user picked. Custom Title Command, the 1-hour
    // prompt cache and Messages sent while it works stay where they are and show only with them.
    section(
        "agentsAdvanced",
        "Agent configs",
        vec![
            row(
                "readAgentLiveStatus",
                "Read live status from Claude Code",
                "Claude Code sends its live model, effort, fast mode, context, cost and 5h / 7d limits only to a status line command, so the chat needs this to show them. Ghostex adds a small one to its settings: it keeps your own status line, draws nothing of its own in Claude, and does nothing outside Ghostex. It also adds the model to Codex's footer when you listed your own footer items. Off, Ghostex removes it and puts your own command back: the chat's model and effort update only after the next reply, fast mode, cost and More details stay empty, and limits show only for saved accounts.",
            ),
            // CDXC:AgentHooks 2026-11-19 DECISION: the user moved Use agent hooks here from Settings > Debugging, under Read live status (Q4170: only this row moves into Agents > Advanced, every other row stays where it is). Same switch, same behaviour, off by default (server/src/agent_hooks/hook_free.rs). It came to Debugging from Settings > Agents > Session resume hooks (Q3040).
            row(
                "useAgentHooks",
                "Use agent hooks",
                "Install hooks for Claude, Codex and OpenCode and follow them through their hooks. Ghostex follows these three without hooks, so turn this on only if it can't follow them on this computer. When off, a session Ghostex can't follow asks in its chat before turning that agent's hook on. Other agents always use their hooks.",
            ),
            row("agentGhostexNote", "Tell agents about Ghostex", "Agent sessions Ghostex starts get a short note that they run in Ghostex: it can show Live pages, Ghostex forms and visuals in the chat, run other agents and coordinators, explain or change its own settings, and `ghostex agent-guide` explains the rest. Agents use it only when you ask for one of those things. Except for coordinators, they answer in the chat, long reports included, and make a Live page only when you ask for one. It also asks them to link the files, PRs and issues they mention and to keep the images they show you in Ghostex's image folder. Applies to sessions started or resumed after you change it."),
            row("sessionDetailsClaudeTaskTools", "Claude task list", "Turn on Claude's task list tools, so Claude can keep a checklist that the Session details panel shows. Recent Claude models only get them when Ghostex asks. Applies to Claude sessions started or woken after you change it."),
            row("agentHooksAutoInstall", "Install the hook when I turn on an agent", "Install an agent's session resume hook as soon as you turn it on, without asking."),
        ],
    )
}
