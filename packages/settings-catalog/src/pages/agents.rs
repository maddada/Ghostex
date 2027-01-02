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
            agents_in_the_terminal(),
            home_folder(),
            advanced(),
        ],
    }
}

/// The card at the top of Settings > Agents: which agent or model Ghostex uses for each job.
///
/// CDXC:Settings 2026-12-09 DECISION:
/// User (Q975, option A "Top of Settings > Agents (Agent roles)"): the Quick tasks model, with Default Prompt Agent and Remember the agent you pick, moves out of the Defaults card below the agent list into an "Agent roles" card at the top of the page, so it shows without scrolling. Supersedes the 2026-10-06 order (agents first, Defaults below) for these three rows; the other Defaults rows stay below the agents.
/// Since 2026-12-28 (CDXC:Settings in apps/desktop settings_modal/tabs/agents/roster.rs) that one row stands without a card title and reads New chats start with.
pub(crate) fn agent_roles() -> Section {
    section(
        "agentRoles",
        "Agent roles",
        vec![
            // CDXC:AgentLauncher 2026-12-20 DECISION in default_agent.rs: the one row of this card that is no Power User Flag, so everyone sees it and search finds it.
            row("defaultAgentId", "New chats start with", "The default agent: new chats start with it, in every project where you haven't picked another one."),
            row("defaultPromptAgent", "Agent for Ghostex's own prompts", "The agent that runs the prompts Ghostex writes for you: Git help, the board's Start Work, a new worktree's first prompt, Ask Ghostex AI and bug reports. It changes with the agent new chats start with, until you pick another one here."),
            row("newSessionAgentScope", "Remember the agent you pick", "Which agent a project's new-session button (and New Agent Session) starts: the one you last picked in that project, in its Space, or one choice for every project. A project with no pick yet starts your default agent.").options(NEW_SESSION_AGENT_SCOPE_OPTIONS),
        ],
    )
}

pub(crate) fn config() -> Section {
    section(
        "config",
        "For every agent",
        vec![
            // CDXC:Settings 2026-11-11 DECISION in apps/desktop settings_modal/model.rs (`RailTier`, Q2511): Tell agents about Ghostex and Claude task list moved here from Chat; they set what an agent is told and given when it starts, not how the chat looks.
            // CDXC:AgentProviders 2026-11-20 SEE-ALSO: server/src/agents/codex_lean.rs, where the user's decision is.
            // CDXC:AgentProviders 2026-12-22 SEE-ALSO: server/src/agent_model_follow.rs, where the user's decision is.
            row("agentModelsFollowNewest", "Follow new model versions", "Your Default model, the last model you picked in chat, and the models saved for coordinators, Autopilot, automations, GBots and titles start on the newest version of that model your agent offers, such as Opus 5.6 for Opus 5.5. 1M context and effort stay. Chats already running or resumed keep their model, and a model you type with /model or --model runs as typed."),
            row("leanCodexWorkers", "Lean Codex workers", "Codex threads a coordinator starts, and Codex sessions another session starts to report to it, run without Codex's own computer use, browser use, image generation, apps and plugins, so each request is about 12% smaller and they start faster. Sessions you start yourself keep all of them. Applies to sessions started or resumed after you change it."),
            // CDXC:AgentProviders 2026-11-30 SEE-ALSO: the size every agent shares, under For every agent so it reads as for all of them (server/src/agents/idle_compaction.rs, where the user's decision is; apps/desktop settings_modal/tabs/agents/config.rs draws it).
            row("claudeIdleCompactAbove", "Compact chats above", "The size at and above which a chat counts as long, for every agent: an idle chat is compacted, and Ghostex compacts before carrying a session on after a restart or a usage-limit reset. An agent's row can set its own size for idle compaction.").options(CLAUDE_IDLE_COMPACT_MIN_TOKENS_OPTIONS),
            // CDXC:SessionChat 2026-12-22 DECISION: User (Q2249 "one row", "Automatic should be default for everyone"): when the card before sending asks is one row here, for every agent and everyone: Automatic, a size, or Never. It replaces the switch that sat in Claude Code's row behind Power User Flags, where the card's Always sent people who then could not find it. config.rs draws it; Never is `offerCompactBeforeSending` off.
            row("compactBeforeSendingAbove", "Offer to compact before sending", "After a long break the agent reads the whole chat again, so sending to a big chat offers to compact it first. Automatic goes by the size each agent compacts at by itself. For Claude that is 367K in a 1M chat. For the other agents it is 80% of theirs. Or pick a size, or Never.").options(COMPACT_BEFORE_SENDING_ABOVE_OPTIONS),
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
                "Show Ghostex AI at the top of every Space. Off, it is only at Home, the first Space.",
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
        "Your agents",
        vec![
            row("agentSwitches", "Turn agents on or off", "Turn on the agents you use; they appear in a new chat's agent list, a project header's chat menu, and on your phone. Drag to set their order. Agents you turned off but used before stay dimmed in the list; agents you never used are under Add an agent. The arrow at the end of an agent's row opens its page with its other settings: long chats, memory, skills, its program and, under Power User Flags, its name and command."),
            // One dropdown per agent, saved with the agent (`acceptAllMode`), so this is a search row and no saved setting of its own.
            row("agentPermissionModes", "What it may do", "What one agent does without asking you: the same as every agent (Settings > Agent Permissions), Ask for everything, Ask for risky things (Claude Code, Codex and Antigravity) or Skip permissions."),
            row("addCustomAgent", "Your own agent", "Add your own command, or a variant of a built-in agent with other flags. Works like gives it that agent's logo, chat view, resume hook and permission handling. Custom agents can be turned off or deleted."),
            // Claude Code's page, Long chats (apps/desktop settings_modal/tabs/agents/claude_context.rs).
            row("claudeIdleCompaction", "Compact idle Claude chats automatically", "A long Claude chat that has sat idle for almost an hour is compacted automatically, just before it drops out of Claude's cache, so your next message costs less. The chat says when this happened, and the three dots there turn it off. It needs a 1-hour cache, and Auto Sleep waits for it. Native chats follow a change at once, Terminal-based ones when you start or reopen them."),
            row("claudeCodeIdleCompactAbove", "Compact Claude Code chats above", "The size at and above which Claude Code compacts an idle chat. Inherit follows Compact chats above under For every agent. On Claude Code's page, shown while its Compact idle chats is on. Applies to Claude sessions started or resumed after you change it.").options(AGENT_IDLE_COMPACT_ABOVE_OPTIONS),
            row("claudeCoordinatorCompactAbove", "Compact coordinators and workers above", "The size at which Claude coordinators and their worker threads are compacted, while they work and, with Compact idle chats on, while they sit idle. Larger chats use up your limit faster.\n\nWith Never, Ghostex sets no size and Claude decides by itself, in a 1M chat at about 367K. 400K and 500K let a chat grow past that. Applies to Claude sessions started or resumed after you change it.").options(CLAUDE_COORDINATOR_COMPACT_ABOVE_OPTIONS),
            row("compactWorkersBeforeReturn", "Compact workers before giving them more work", "When a worker thread has been idle for a while, Ghostex compacts it before its coordinator sends it something new. This saves usage. Your own messages never wait.\n\nOnly big workers are compacted: Claude's from the size in Compact coordinators and workers above, other agents' from Compact chats above under For every agent."),
            row("claudeOneHourPromptCache", "Use a 1-hour prompt cache", "Ask for Claude's 1-hour prompt cache on an API key, Bedrock, Vertex or Foundry, which otherwise get 5 minutes, so idle compaction runs there too. 1-hour cache writes cost more than 5-minute ones. A subscription already gets 1 hour."),
            // Claude Code's page, In the chat (claude_context.rs `claude_chat_rows`).
            row("claudePromptSuggestions", "Suggested prompts", "After each reply in a Native chat, Claude guesses your next message: the empty chat box shows it as faint text (Tab puts it in the box). Ghostex turns them on or off for its Claude chats, whatever Claude Code's own setting says. Turning it off hides them right away; turning it on applies to Claude sessions started or resumed after you change it."),
            // CDXC:AgentProviders 2026-12-22 SEE-ALSO: server/src/acp/claude_chrome.rs, where the user's decision is: the only place to turn Claude in Chrome off.
            row("claudeInChrome", "Claude in Chrome", "Claude Code chats this computer starts get the Chrome browser tools, Native and Terminal-based, on every account, whatever Claude Code's own setting says. They work while Chrome runs with the Claude in Chrome extension; without it, chats start and work as usual. Once turned off, only you can turn it back on, here in Settings. Applies to Claude sessions started or resumed after you change it."),
            row("chatStatusLineCommandEnabled", "Run a status line command", "Run a command of your own in Claude chats and show its first line as Status command, a detail you can pin to the Chat Status Line. Off by default. Only you can turn it on, here in Settings; it can be turned off from anywhere."),
            row("chatStatusLineCommand", "Status line command", "The command to run. It runs like a Claude Code statusLine command: in the agent's own environment, with Claude's status JSON on stdin, at most once every 5 seconds per chat. Changes take effect when you press Save or Enter; Escape puts back the saved one. Claude sessions only."),
            // CDXC:AgentProviders 2026-12-03: the Memory group of Claude Code's and Codex's rows
            // (server/src/agent_memory.rs, where the user's decision is); gxserver on the picked
            // computer owns the value, so these are search rows, not saved settings.
            row("claudeMemory", "Claude memory", "Claude keeps notes about you and your projects and reads them at the start of every new chat. Old or wrong notes can steer it off course.\n\nOn Claude Code's page. The switch counts for every Claude account on the computer picked at the top, also outside Ghostex. While memory is on, the agent's row says so."),
            row("codexMemory", "Codex memories", "Codex keeps notes about you and your projects and reads them in new chats. Old or wrong notes can steer it off course.\n\nOn Codex's page. The switch counts for every Codex account on the computer picked at the top, also outside Ghostex. While memory is on, the agent's row says so."),
            // Long chats on Antigravity's, OpenCode's and Grok Build's pages; a custom agent that works like one of them follows its switch (apps/desktop settings_modal/tabs/agents/idle_compaction.rs).
            row("antigravityIdleCompaction", "Compact idle Antigravity chats automatically", "A long Antigravity chat that has sat idle for 25 minutes is compacted automatically, before it drops out of the cache, so your next message costs less. The chat says when this happened, and the three dots there turn it off. Only chats at or above its Compact chats above. Auto Sleep waits for it."),
            row("antigravityIdleCompactAbove", "Compact Antigravity chats above", "The size at and above which Ghostex compacts an idle Antigravity chat. Inherit follows Compact chats above under For every agent. On Antigravity's page, shown while its Compact idle chats is on.").options(AGENT_IDLE_COMPACT_ABOVE_OPTIONS),
            row("opencodeIdleCompaction", "Compact idle OpenCode chats automatically", "A long OpenCode chat that has sat idle for 25 minutes is compacted automatically, before it drops out of the cache, so your next message costs less. The chat says when this happened, and the three dots there turn it off. Only chats at or above its Compact chats above. Auto Sleep waits for it."),
            row("opencodeIdleCompactAbove", "Compact OpenCode chats above", "The size at and above which Ghostex compacts an idle OpenCode chat. Inherit follows Compact chats above under For every agent. On OpenCode's page, shown while its Compact idle chats is on.").options(AGENT_IDLE_COMPACT_ABOVE_OPTIONS),
            row("grokIdleCompaction", "Compact idle Grok Build chats automatically", "A long Grok Build chat that has sat idle for 25 minutes is compacted automatically, before it drops out of the cache, so your next message costs less. The chat says when this happened, and the three dots there turn it off. Only chats at or above its Compact chats above. Auto Sleep waits for it."),
            row("grokIdleCompactAbove", "Compact Grok Build chats above", "The size at and above which Ghostex compacts an idle Grok Build chat. Inherit follows Compact chats above under For every agent. On Grok Build's page, shown while its Compact idle chats is on.").options(AGENT_IDLE_COMPACT_ABOVE_OPTIONS),
            // OMP's and Pi's pages, and every custom agent that works like one of them (apps/desktop settings_modal/tabs/agents/pi_messages.rs).
            row("piMessagesWhileWorking", "Messages sent while it works", "What a message you send to a working OMP or Pi does. Steer hands it over at the agent's next step, as Enter does in its own terminal. After yield waits until it finishes its turn. On the page of OMP, Pi and every agent that works like them; one setting for all of them.").options(PI_MESSAGES_WHILE_WORKING_OPTIONS),
            row("agentSessionMode", "Runs as", "Session mode: as a normal chat (Native) or in the terminal (Terminal-based). Native is best for most people. Ghostex talks to the agent directly, so it's more stable. It's the default.\n\nTerminal-based is best if you prefer the terminal. It runs the agent's own CLI with all its options, and you can switch between Chat and Terminal at any time. Applies to new or resumed sessions."),
            // CDXC:AgentProviders 2026-12-24 SEE-ALSO: on Codex's page (server/src/codex_workers/launch.rs, where the user's decision is).
            row("codexShowGhostexChats", "Show my chats in the Codex app", "Codex chats you start in Ghostex also show in the Codex app and in codex resume.\n\nTurn it off to keep that list to the chats you started in Codex. New ones, coordinators included, then stay in Ghostex, with the same sign-in, settings and connectors. Chats you already have stay where they are. Codex reads its memories in them but doesn't learn from them. Chats a coordinator's workers start never show there."),
            // CDXC:AgentProviders 2026-12-29 SEE-ALSO: in Codex's row panel, on Linux (server/src/acp/codex_share/identity.rs, where the decision to ship it off is).
            row("codexSharedByNativeChats", "Share one Codex between Native chats", "Every open Native Codex chat runs a Codex of its own. With this on, they run in one together, which takes much less memory: ten chats took 132 MB instead of 414 MB. If that Codex stops, all of these chats stop with it and come back by themselves.\n\nNew, and off until you turn it on. A chat changes over the next time it starts, also when you turn this off again. Terminal-based chats and chats in your home folder always keep their own."),
            row("agentDefaultModels", "Default model", "Choose the model and effort new chats and threads of this agent start on, in the same picker as a new chat. Overrides the last model you picked in chat."),
            row("agentDefaultEfforts", "Default effort", "The effort new chats and threads of an agent start on with its Default model, picked on the slider in the Default model picker. A level the model lacks starts on the model's own."),
            row("preferredAgentInterfaceOverrides", "Opens as", "Default view per agent. Agents that support Ghostex's Chat View are marked with a chat bubble and can open in Chat or Terminal regardless of the global Default Agent View. Inherit keeps following that global setting."),
        ],
    )
}

/// Shown only with Daily (agents_in_terminal.rs hides both rows).
///
/// CDXC:Settings 2026-12-28 DECISION in apps/desktop settings_modal/tabs/agents/roster.rs: with
/// Daily the Agents page has this one group more ("The same page with the terminal agents in the
/// list and one more group at the bottom"), so the default view moved here from General > Chat and
/// the resume hooks came out of the Power User Flags.
pub(crate) fn agents_in_the_terminal() -> Section {
    section(
        "agentHooks",
        "Agents in the terminal",
        vec![
            row("preferredAgentInterface", "Open their chats in", "The default view for compatible agents: Chat switches on automatically as soon as Ghostex detects that an agent session supports it. The terminal stays live in the background.").options(PREFERRED_AGENT_INTERFACE_OPTIONS),
            row("agentResumeHooks", "Pick up where you left off after a restart", "Session resume hooks. Claude Code, Codex and OpenCode need no hook: Ghostex follows them from the files they write themselves. Other agents use a hook so Ghostex can capture their native session id and resume the exact conversation after sleep, reload, or app restart. Install one agent's hook on its own page, every missing one here with Install, or remove every Ghostex hook with Uninstall all in the ⋯ menu.").options_of(AGENT_HOOK_SUPPORTED_DEFAULT_AGENTS, "name", "name"),
        ],
    )
}

/*
CDXC:AgentHooks 2026-11-18 DECISION (shown only while Claude is used Terminal-based since CDXC:Settings 2026-12-24 in server/src/agents/claude_rows_shown.rs):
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
