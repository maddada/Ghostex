use crate::json::J;

pub const GHOSTEX_OFFICIAL_EXTENSIONS: J = J::Arr(&[
    J::Obj(&[
        ("id", J::Str("linear")),
        ("title", J::Str("Linear")),
        ("description", J::Str("Open your team's issues and projects. Choose a home URL for each project or worktree.")),
        ("settingsKey", J::Str("linearViewTabHidden")),
        ("placement", J::Str("view")),
        ("category", J::Str("project-websites")),
    ]),
    J::Obj(&[
        ("id", J::Str("jira")),
        ("title", J::Str("Jira")),
        ("description", J::Str("Keep your team's board beside your work. Choose a home URL for each project or worktree.")),
        ("settingsKey", J::Str("jiraViewTabHidden")),
        ("placement", J::Str("view")),
        ("category", J::Str("project-websites")),
    ]),
    J::Obj(&[
        ("id", J::Str("github")),
        ("title", J::Str("GitHub")),
        ("description", J::Str("Open this project's GitHub repository automatically from its origin remote.")),
        ("settingsKey", J::Str("githubViewTabHidden")),
        ("placement", J::Str("view")),
        ("category", J::Str("project-websites")),
    ]),
    J::Obj(&[
        ("id", J::Str("sentry")),
        ("title", J::Str("Sentry")),
        ("description", J::Str("Investigate errors and stack traces beside your code. Choose a home URL for each project or worktree.")),
        ("settingsKey", J::Str("sentryViewTabHidden")),
        ("placement", J::Str("view")),
        ("category", J::Str("project-websites")),
    ]),
    J::Obj(&[
        ("id", J::Str("figma")),
        ("title", J::Str("Figma")),
        ("description", J::Str("Keep designs and component specs beside your implementation. Choose a home URL for each project or worktree.")),
        ("settingsKey", J::Str("figmaViewTabHidden")),
        ("placement", J::Str("view")),
        ("category", J::Str("project-websites")),
    ]),
    J::Obj(&[
        ("id", J::Str("vercel")),
        ("title", J::Str("Vercel")),
        ("description", J::Str("Check deployments and preview your changes. Choose a home URL for each project or worktree.")),
        ("settingsKey", J::Str("vercelViewTabHidden")),
        ("placement", J::Str("view")),
        ("category", J::Str("project-websites")),
    ]),
    J::Obj(&[
        ("id", J::Str("supabase")),
        ("title", J::Str("Supabase")),
        ("description", J::Str("Browse your database, authentication, and project logs. Choose a home URL for each project or worktree.")),
        ("settingsKey", J::Str("supabaseViewTabHidden")),
        ("placement", J::Str("view")),
        ("category", J::Str("project-websites")),
    ]),
    J::Obj(&[
        ("id", J::Str("github-actions")),
        ("title", J::Str("GitHub Actions")),
        ("description", J::Str("Follow workflow runs, build results, and job logs. Choose a home URL for each project or worktree.")),
        ("settingsKey", J::Str("githubActionsViewTabHidden")),
        ("placement", J::Str("view")),
        ("category", J::Str("project-websites")),
    ]),
    J::Obj(&[
        ("id", J::Str("posthog")),
        ("title", J::Str("PostHog")),
        ("description", J::Str("Explore product analytics and session replays. Choose a home URL for each project or worktree.")),
        ("settingsKey", J::Str("posthogViewTabHidden")),
        ("placement", J::Str("view")),
        ("category", J::Str("project-websites")),
    ]),
    J::Obj(&[
        ("id", J::Str("custom-website")),
        ("title", J::Str("Custom Website")),
        ("description", J::Str("Keep any website beside your work. Choose a home URL for each project or worktree.")),
        ("settingsKey", J::Str("customWebsiteViewTabHidden")),
        ("placement", J::Str("view")),
        ("category", J::Str("project-websites")),
    ]),
    J::Obj(&[
        ("description", J::Str("Build, browse, and annotate your project’s components without a persistent development server. Appears only in projects with Storybook.")),
        ("category", J::Str("code-and-files")),
        ("id", J::Str("storybook")),
        ("placement", J::Str("view")),
        ("settingsKey", J::Str("storybookViewTabHidden")),
        ("title", J::Str("Storybook")),
    ]),
    // CDXC:Canvas 2026-11-27: the built-in Canvas view (apps/desktop/src/app/canvas/), which
    // replaced the Community Canvas extension and keeps its id.
    J::Obj(&[
        ("description", J::Str("Sketch and diagram on a board. Drawings are kept in the project, out of git unless you include them.")),
        ("category", J::Str("code-and-files")),
        ("id", J::Str("canvas")),
        ("placement", J::Str("view")),
        ("settingsKey", J::Str("canvasViewTabHidden")),
        ("title", J::Str("Canvas")),
    ]),
    J::Obj(&[
        ("description", J::Str("Explore, edit, and search your project in a familiar, full-featured workspace without ever leaving Ghostex.")),
        ("category", J::Str("code-and-files")),
        ("id", J::Str("code")),
        ("placement", J::Str("view")),
        ("settingsKey", J::Str("codeViewTabHidden")),
        ("title", J::Str("VS Code")),
    ]),
    J::Obj(&[
        ("description", J::Str("Open websites alongside your project and keep useful pages organized without leaving Ghostex.")),
        ("category", J::Str("code-and-files")),
        ("id", J::Str("browser")),
        ("placement", J::Str("view")),
        ("settingsKey", J::Str("browserViewTabHidden")),
        ("title", J::Str("Browser")),
    ]),
    J::Obj(&[
        ("description", J::Str("Your Linear, GitHub and Jira tickets and pull requests, with Start chat on each. Shows once one of them is connected.")),
        ("category", J::Str("planning")),
        ("id", J::Str("issues")),
        ("placement", J::Str("view")),
        ("settingsKey", J::Str("issuesViewTabHidden")),
        ("title", J::Str("Issues")),
    ]),
    J::Obj(&[
        ("description", J::Str("Plan upcoming work and track task progress at a glance.")),
        ("category", J::Str("planning")),
        ("id", J::Str("kanban")),
        ("placement", J::Str("view")),
        ("settingsKey", J::Str("kanbanViewTabHidden")),
        ("title", J::Str("Beads")),
        ("settingsPages", J::Arr(&[J::Str("beads")])),
        (
            "settingKeys",
            J::Arr(&[
                J::Str("beadsViewLayout"),
                J::Str("beadsCardStatusColors"),
                J::Str("globalBeadsDisplayKey"),
                J::Str("globalBeadsDirectory"),
                J::Str("ticketKey"),
                J::Str("beadsDirectory"),
            ]),
        ),
        ("hotkeys", J::Arr(&[J::Str("switchKanbanView")])),
    ]),
    J::Obj(&[
        ("description", J::Str("Turn repeatable project routines into simple workflows you can run whenever you need them.")),
        ("category", J::Str("planning")),
        ("id", J::Str("automate")),
        ("placement", J::Str("view")),
        ("settingsKey", J::Str("automateViewTabHidden")),
        ("title", J::Str("Automate")),
    ]),
    J::Obj(&[
        ("appWide", J::Bool(true)),
        ("description", J::Str("Swap the sidebar to your Hermes agents: one row each, with a new session one click away. Needs the Hermes CLI.")),
        ("category", J::Str("planning")),
        ("id", J::Str("bots")),
        ("placement", J::Str("sidebar")),
        ("requiresAgentCli", J::Str("hermes-agent")),
        ("settingsKey", J::Str("botsHidden")),
        ("title", J::Str("Bots")),
    ]),
    J::Obj(&[
        ("appWide", J::Bool(true)),
        ("description", J::Str("A feed of every Hermes cron run, one channel per job, opened from the Bots sidebar. Needs Bots.")),
        ("category", J::Str("planning")),
        ("id", J::Str("botAutomations")),
        ("placement", J::Str("view")),
        ("requiresAgentCli", J::Str("hermes-agent")),
        ("requiresExtension", J::Str("bots")),
        ("settingsKey", J::Str("botAutomationsHidden")),
        ("title", J::Str("Bot automations")),
    ]),
    // CDXC:GBots 2026-11-08 DECISION:
    // User: native GBots show "under Chief of Staff in Main Hub"; the GBots switch stays and turns them on or off. Off by default under a key that enables (`gbotsEnabled`). Supersedes the 2026-11-06 entry, which put the previous GBots in the Bots space.
    // CDXC:Chief 2026-11-24 DECISION: Main Hub is always on (cannot be turned off), so GBots no longer has `requiresExtension: chief`.
    J::Obj(&[
        ("appWide", J::Bool(true)),
        ("description", J::Str("Your own team of bots, each a row in the sidebar in any Space you like, with its own instructions and memory, running on any agent you have turned on.")),
        ("category", J::Str("experimental")),
        ("id", J::Str("gbots")),
        ("placement", J::Str("feature")),
        ("settingsKey", J::Str("gbotsEnabled")),
        ("settingsKeyEnables", J::Bool(true)),
        ("title", J::Str("GBots")),
        // CDXC:GBots 2026-11-09 DECISION: User: "pls fully hide gbots if disabled in experimental under extensions". Its one row on another page leaves Settings and its search while GBots are off.
        ("settingKeys", J::Arr(&[J::Str("gbotsChiefAddsOnItsOwn")])),
    ]),
    J::Obj(&[
        ("description", J::Str("Browse your project’s notes, plans, and reference files together in one focused reading space.")),
        ("category", J::Str("code-and-files")),
        ("id", J::Str("docs")),
        ("placement", J::Str("view")),
        ("settingsKey", J::Str("docsViewTabHidden")),
        ("title", J::Str("Files")),
    ]),
    J::Obj(&[
        ("description", J::Str("Review what changed, comment on lines for your agent, revert a hunk, and commit, all beside your sessions.")),
        ("category", J::Str("code-and-files")),
        ("id", J::Str("changes")),
        ("placement", J::Str("view")),
        ("settingsKey", J::Str("changesViewTabHidden")),
        ("title", J::Str("Changes")),
    ]),
    J::Obj(&[
        ("description", J::Str("A command terminal beside your sessions, with its own tabs and splits, that works like the Commands pane but lives in the view panel.")),
        ("category", J::Str("code-and-files")),
        ("id", J::Str("terminal")),
        ("placement", J::Str("view")),
        ("settingsKey", J::Str("terminalViewTabHidden")),
        ("title", J::Str("Terminal")),
    ]),
    J::Obj(&[
        ("description", J::Str("A bell in the sidebar's top row that lists what your agents finished or need from you. Its number, also on the app icon, counts only what needs you. Off by default.")),
        ("category", J::Str("header-buttons")),
        ("id", J::Str("notifications")),
        ("placement", J::Str("titlebar-button")),
        ("settingsKey", J::Str("notificationsTitlebarButtonHidden")),
        ("title", J::Str("Notifications")),
    ]),
    J::Obj(&[
        ("appWide", J::Bool(true)),
        ("description", J::Str("Ask Ghostex Help in Commands, with sample questions that start a Ghostex Help chat: an agent explains the app or changes settings for you.")),
        ("category", J::Str("menus-and-panels")),
        ("id", J::Str("help")),
        ("placement", J::Str("titlebar-button")),
        ("settingsKey", J::Str("helpTitlebarButtonHidden")),
        ("title", J::Str("Ghostex Help")),
    ]),
    J::Obj(&[
        ("description", J::Str("A panel listing development servers running on this computer, opened from the rail's ⋯ menu.")),
        ("category", J::Str("menus-and-panels")),
        ("id", J::Str("devServers")),
        ("placement", J::Str("titlebar-button")),
        ("settingsKey", J::Str("devServersTitlebarButtonHidden")),
        ("title", J::Str("Dev servers")),
    ]),
    J::Obj(&[
        ("appWide", J::Bool(true)),
        ("description", J::Str("A panel listing what Ghostex is running right now, with the CPU and memory each part is using, opened from the rail's ⋯ menu.")),
        ("category", J::Str("menus-and-panels")),
        ("id", J::Str("resources")),
        ("placement", J::Str("titlebar-button")),
        ("settingsKey", J::Str("resourcesTitlebarButtonHidden")),
        ("title", J::Str("Resources")),
    ]),
    J::Obj(&[
        ("description", J::Str("A work area header button for commit, branch, and worktree helpers on the active project.")),
        ("category", J::Str("header-buttons")),
        ("id", J::Str("gitActions")),
        ("placement", J::Str("titlebar-button")),
        ("settingsKey", J::Str("gitActionsTitlebarButtonHidden")),
        ("title", J::Str("Git actions")),
    ]),
    // CDXC:Titlebar 2026-12-26 DECISION: User, on Work moving under the three dots: "i should be able to just disable it from customize basically" (render/workarea_header/header_pins.rs in the desktop app).
    J::Obj(&[
        ("description", J::Str("Work in the ⋯ menu at the top of a chat, which opens the chat's work items beside it.")),
        ("category", J::Str("header-buttons")),
        ("id", J::Str("work")),
        ("placement", J::Str("titlebar-button")),
        ("settingsKey", J::Str("workTitlebarButtonHidden")),
        ("title", J::Str("Work")),
    ]),
    // CDXC:Extensions 2026-10-01 DECISION:
    // User: "I want Actions to be an extension, and if I disable it then it should hide it from the settings and hide the button at the top of the screen (disables this whole feature), default to off." The switch is a new key (`actionsHidden`, default on = hidden) rather than the old `quickActionsTitlebarButtonHidden`, because the settings file stores every default, so the old key's saved `false` cannot tell a user who turned Actions on from one who never touched it; everyone starts with Actions off and their saved actions are kept.
    J::Obj(&[
        ("description", J::Str("Saved terminal commands and web pages you start in one click from the Start button, a hotkey, Quick Access or a project row.")),
        ("category", J::Str("features")),
        ("id", J::Str("quickActions")),
        ("placement", J::Str("feature")),
        ("settingsKey", J::Str("actionsHidden")),
        ("title", J::Str("Actions")),
        ("settingsPages", J::Arr(&[J::Str("actions")])),
        ("hotkeys", J::Arr(&[J::Str("runActionSlot1"), J::Str("runActionSlot2"), J::Str("runActionSlot3"), J::Str("runActionSlot4"), J::Str("runActionSlot5")])),
    ]),
    // CDXC:Extensions 2026-10-01 DECISION:
    // User: "Same for 'Open in': when turned off we need to turn it off in settings, default to on." It keeps its old `openInTitlebarButtonHidden` key, so a user who had hidden the Open button keeps Open In off.
    J::Obj(&[
        ("description", J::Str("Open the active project or a session's folder in your editor, terminal or file manager from the Open button and the Open In menus.")),
        ("category", J::Str("features")),
        ("id", J::Str("openIn")),
        ("placement", J::Str("feature")),
        ("settingsKey", J::Str("openInTitlebarButtonHidden")),
        ("title", J::Str("Open In")),
        ("settingsPages", J::Arr(&[J::Str("openTargets")])),
    ]),
    // CDXC:Spaces 2026-11-10 DECISION: Spaces is no longer a built-in extension; its switch is a normal setting on Settings > Sidebar (CDXC:Spaces 2026-12-07 in spaces.rs).
    // CDXC:CloudBoxes 2026-11-02 DECISION:
    // User (D11 "on everywhere"): Cloud Boxes is on by default on every desktop platform, Windows included, because boxes run Linux. This supersedes the 2026-10-06 AgentBox decision ("keep it off by default and only show it on linux/macos"); the switch stays, so it can still be turned off. The settings file stores every default, so the saved `cloudBoxesHidden: true` would have kept it off: the switch moved to a new key, `cloudBoxesEnabled` (default on, `settingsKeyEnables`), and the old key is no longer read. The agentbox part (Settings > Cloud Boxes > Advanced) still needs macOS or Linux and says so on Windows. Saved boxes, provider logins and `agentboxDefaultLocation` are kept while it is off.
    // CDXC:CloudBoxes 2026-11-27 DECISION:
    // User: "cloud boxes should be a staff picks extension to show that item in the sidebar of settings", and (Q5275) "Off for new users (keep it on for anyone who already set up a Cloud Box or provider)". This supersedes D11's "on everywhere" default: `cloudBoxesEnabled` is off by default (data/defaults.rs, the one place), the card is in Extensions > Staff picks (Work on code), and Settings > Cloud Boxes is in the Settings rail only while it is on (`settingsPages`). apps/desktop/src/shared_settings/cloud_boxes_default.rs keeps it on, once, for anyone who already connected a provider, made a box or used agentbox.
    J::Obj(&[
        ("description", J::Str("Give a chat's heavy work, like builds and tests, to a Cloud Box: a Linux machine on your Instabox, Boat or Agent 37 account. The agent stays on your computer. More providers through agentbox.")),
        ("category", J::Str("features")),
        ("id", J::Str("cloudBoxes")),
        ("placement", J::Str("feature")),
        ("settingsKey", J::Str("cloudBoxesEnabled")),
        ("settingsKeyEnables", J::Bool(true)),
        ("title", J::Str("Cloud Boxes")),
        ("settingsPages", J::Arr(&[J::Str("cloudBoxes")])),
    ]),
    // CDXC:Workspaces 2026-10-09 DECISION:
    // User: "Please make the workspaces feature as a built in extension in the app: when enabled we show the workspaces page in settings and we show the switcher and we allow enabling work mode etc." A whole-feature entry like Cloud Boxes, off by default, with a new key (`workspacesHidden`, default on = hidden) because the settings file stores every default. Off hides the workspace tile, Move to workspace and the Workspaces page; gxserver publishes no workspaces, runs no team sync and applies no workspace Claude account, so every window shows every project as before workspaces. Saved workspaces, Linear keys and team connections are kept, so turning it on restores everything. Its "we allow enabling work mode" part is superseded by the user's "Yes, no Workspaces needed" (CDXC:WorkMode 2026-10-24 below).
    // CDXC:WorkMode 2026-10-24 DECISION: User: Issues Workflow (formerly Work mode) is "On everywhere once set up", and asked whether it should still need the Workspaces extension: "Yes, no Workspaces needed". This replaces the 2026-10-09 "we allow enabling work mode" above: Link to, Create ticket, the Issues view and branch titles work with Workspaces off. Workspaces keeps what is per company: its Linear key and primary tracker (a project outside one uses the Personal workspace's), the team backend and Slack.
    // CDXC:Workspaces 2026-12-18 DECISION: User (W635, Q1886): Workspaces joins Staff picks (Your team's tools) with a Beta pill, and stays on the Beta tab (formerly Experimental, where the 2026-11-19 decision "move workspaces to experimental extensions so i keep working on it more" put it). Its switch is still `workspacesHidden` (off by default), so whoever has Workspaces on keeps it with no migration, and while it is off nothing of it shows.
    // SEE-ALSO: server/src/workspaces/feature.rs (gxserver's gate), packages/gx-core/src/sidebar_view/inputs.rs (`workspaces_enabled`).
    J::Obj(&[
        ("description", J::Str("Keep each company's projects, Spaces, browser sign-ins, Linear key and Claude and Codex accounts in its own workspace, pick each one's primary tracker, and share a team backend for your team's Slack flow.")),
        ("category", J::Str("experimental")),
        ("id", J::Str("workspaces")),
        ("placement", J::Str("feature")),
        ("settingsKey", J::Str("workspacesHidden")),
        ("appWide", J::Bool(true)),
        ("title", J::Str("Workspaces")),
        ("settingsPages", J::Arr(&[J::Str("workspaces")])),
        ("hotkeys", J::Arr(&[J::Str("goToWorkspace1"), J::Str("goToWorkspace2"), J::Str("goToWorkspace3"), J::Str("goToWorkspace4"), J::Str("goToWorkspace5"), J::Str("goToWorkspace6"), J::Str("goToWorkspace7"), J::Str("goToWorkspace8"), J::Str("goToWorkspace9")])),
    ]),
    // CDXC:VoiceMode 2026-10-25 DECISION:
    // User: "voice agent should be an extension so ppl can disable it's button and not see it top of the app if they want". This supersedes the 2026-10-20 decision that the voice agent is built in and not an extension (pages/voice_agent.rs). A whole-feature entry like Read aloud, on by default with a new key (`voiceAgentHidden`, default false, like `connectorsHidden`) and not behind Enable Experimental Features, so nothing changes for anyone who has not touched it. Off hides the header's headset and its arrow menu, the voice call rows and the three hotkeys, ends a call that is running, and gxserver refuses new calls (server/src/voice_agent/feature.rs); the phone follows through `builtInFeaturesOff`. Saved voice settings and the remembered conversation are kept.
    // CDXC:VoiceMode 2026-11-08 DECISION: User: Voice becomes two pages, "Dictation" and "Voice Agent" (CDXC:VoiceMode 2026-11-08 in pages/dictation.rs). The 2026-10-25 option A ("It stays in Settings with only the xAI key and Dictation history") and Q795 ("show the OpenAI key too") are kept by the Dictation page, which shows the key its engine needs and the Dictation history whether this is on or off, so the Voice Agent page is this feature's `settingsPages` and leaves the rail while it is off, with its key rows. Supersedes the 2026-10-30 version, where the shared page stayed for the keys.
    // SEE-ALSO: server/src/voice_agent/feature.rs (gxserver's gate), apps/desktop/src/app/voice_agent/conversation.rs (`voice_agent_on`), apps/mobile/app/src/voice/featureSwitch.ts, docs/2026-10-20/voice-mode/voice-agent-client-contract.md.
    J::Obj(&[
        ("description", J::Str("Talk with a voice agent about all your chats or a single one: start a call with Voice Call in the ⋯ menu at the top of the window, or in the phone app. Dictate in the chat box is separate and keeps working when this is off.")),
        ("category", J::Str("features")),
        ("id", J::Str("voiceAgent")),
        ("placement", J::Str("feature")),
        ("settingsKey", J::Str("voiceAgentHidden")),
        ("appWide", J::Bool(true)),
        ("title", J::Str("Voice agent")),
        ("settingKeys", J::Arr(&[J::Str("voiceAgentProvider"), J::Str("voiceAgentXaiKey"), J::Str("voiceAgentOpenaiKey"), J::Str("voiceAgentXaiVoice"), J::Str("voiceAgentOpenaiVoice"), J::Str("voiceAgentSpeed"), J::Str("voiceAgentLanguage"), J::Str("voiceAgentCallMode"), J::Str("voiceAgentWaitForReply"), J::Str("voiceAgentTurnWords"), J::Str("voiceAgentReadQuestions"), J::Str("voiceAgentReadDiffs"), J::Str("voiceAgentReadCommands"), J::Str("voiceAgentReadCode"), J::Str("voiceAgentReadPaths"), J::Str("voiceAgentReadLongAnswers"), J::Str("voiceAgentMemory")])),
        ("settingsPages", J::Arr(&[J::Str("voiceAgent")])),
        ("hotkeys", J::Arr(&[J::Str("toggleVoiceAgent"), J::Str("voiceCallAboutSession"), J::Str("holdToTalk")])),
    ]),
    // CDXC:Freefall 2026-12-16 DECISION:
    // User: "Please add an extension to ghostex for this: https://github.com/walidboulanouar/freefall show it as a new button in the rail i can click to activate this mode (similar ui to the voice agent we already have) i want it to have settings page under extensions". Q1662 ("let's do linux wayland hyperland to begin with ... i want this to be fork of freefall that we publish and use in ghostex") replaces Q1654's Mac only: listed on macOS and Linux (Hyprland and sway, through Ghostex's fork); Q1745 ("windows-upstream") adds Windows through the same fork caught up to upstream Freefall 0.2.0. Off by default: turning it on adds Settings > Freefall and lets the rail's Freefall button show (⋯ on the rail pins it). Freefall is third-party code (Walid Boulanouar and contributors, MIT) that Ghostex installs on first use (server/src/freefall/install.rs).
    // SEE-ALSO: server/src/freefall/ (install, keys, brain), apps/desktop/src/app/freefall/ (rail button, panel, driver), packages/settings-catalog/src/pages/freefall.rs.
    J::Obj(&[
        ("description", J::Str("Say what you want done on your computer and Freefall does it: it watches the screen and clicks and types for you, live like a call or when you ask. Turn it on from its button on the rail. On Linux it needs Hyprland or sway. By Walid Boulanouar, MIT license.")),
        ("category", J::Str("features")),
        ("id", J::Str("freefall")),
        ("placement", J::Str("feature")),
        ("settingsKey", J::Str("freefallEnabled")),
        ("settingsKeyEnables", J::Bool(true)),
        ("appWide", J::Bool(true)),
        ("title", J::Str("Freefall")),
        ("platforms", J::Arr(&[J::Str("macos"), J::Str("linux"), J::Str("windows")])),
        ("settingKeys", J::Arr(&[J::Str("freefallInstall"), J::Str("freefallStartIn"), J::Str("freefallLiveModel"), J::Str("freefallModel"), J::Str("freefallCustomModel"), J::Str("freefallDecider"), J::Str("freefallInputMode"), J::Str("freefallAllowDrive"), J::Str("freefallTargetApp"), J::Str("freefallOpenaiKey"), J::Str("freefallAnthropicKey"), J::Str("freefallGeminiKey"), J::Str("freefallOpenrouterKey")])),
        ("settingsPages", J::Arr(&[J::Str("freefall")])),
    ]),
    // CDXC:Chief 2026-11-24 DECISION:
    // User: "disable turning off main hub please make it always on thingy ppl can just keep it collapsed". Main Hub (with Ask Ghostex AI, GBots when enabled, and Autopilot supervisor sessions) is no longer a built-in extension switch and cannot be turned off; `mainHubHidden` is retired and ignored. Supersedes the 2026-11-08 and 2026-11-21 Main Hub extension entries.
    // CDXC:VoiceMode 2026-10-21 DECISION:
    // User: Read aloud ships as a Ghostex extension, disabled by default (2026-10-20), and (Q23) as a built-in extension, not a Store extension: a Store extension cannot reach the chat composer, a message's actions or the phone. A whole-feature entry like Workspaces, with a new key (`readAloudHidden`, default on = hidden) because the settings file stores every default; off hides the reply action, the ⋯ menu rows, the Voice and Speed rows and the two hotkeys, and keeps their saved values. No `platforms` list: the switch also governs the phone and Ghostex in a browser that talk to this computer, so it exists on Linux too, where the desktop draws no controls (Q25; `readAloudUnavailable` says why).
    // SEE-ALSO: packages/gx-chat-core/src/read_aloud/ (the rules), server/src/ghostex_cli/sessions/mobile_summary.rs (`builtInFeatures`, how the phone learns the switch), docs/2026-10-20/voice-mode/read-aloud-client-contract.md.
    J::Obj(&[
        ("description", J::Str("Hear the agent's replies spoken aloud: Read aloud on a reply, and Auto-read in the chat's ⋯ menu, which speaks each finished reply of the chat you're looking at. Uses this device's own voices.")),
        ("category", J::Str("experimental")),
        ("id", J::Str("readAloud")),
        ("placement", J::Str("feature")),
        ("settingsKey", J::Str("readAloudHidden")),
        // CDXC:VoiceMode 2026-12-18 DECISION: User (W635, Q1886): Read aloud joins Staff picks (Talk to your agents) with a Beta pill and stays on the Beta tab. Supersedes the 2026-10-22 "make it experimental for now if not finished yet": its card, its Chat rows and its hotkeys show only while its own switch is on, and the phone hears it is on (`builtInFeatures`) only then.
        ("appWide", J::Bool(true)),
        ("title", J::Str("Read aloud")),
        ("settingKeys", J::Arr(&[J::Str("readAloudVoice"), J::Str("readAloudRate"), J::Str("readAloudUnavailable")])),
        ("hotkeys", J::Arr(&[J::Str("readAloudLastReply"), J::Str("readAloudStop")])),
    ]),
    // CDXC:SessionDetails 2026-11-27 DECISION:
    // User: "this isn't an extension really.. this is a ui element that can be hidden from the top bar", "so we can't disable session details panel and it's no longer shown in extensions, but it can be removed from the top if someone wants". The Session details panel is no longer a built-in extension and cannot be turned off; `sessionDetailsPanelHidden` is retired, and read once only as the default of the header's Session Details pin (render/workarea_header/header_pins.rs), so someone who had it off finds the button in the header's ⋯ menu instead of the header. Supersedes the 2026-10-25 Session details panel extension entry.
    // CDXC:SessionNotes 2026-10-30 DECISION:
    // User: "please make session notes a built in extension in the extensions page so i can toggle it on and off and if it's off then hide it from the sessions context menu and from the more actions menu in the chat composer and everywhere (should be disabled by default)". A whole-feature entry with a new key (`sessionNotesHidden`, default on = hidden), so it starts off for new and existing users. Off removes the Note row of a session's menu and its hover button, the note dot and the note line in the card's tooltip, the Session note row of the chat's and the terminal bar's More actions, the note dialog, the Session Note hotkey and its Quick Access row, and `ghostex session-note`; the phone follows through `builtInFeaturesOff`. Saved notes are kept and come back when it is turned on.
    // SEE-ALSO: packages/gx-core/src/sidebar_view/inputs.rs (`session_notes_enabled`), apps/desktop/src/app/session_notes.rs, apps/gpui-web/src/app/session_notes.rs, apps/mobile/app/src/sessions/sessionNotesSwitch.ts.
    J::Obj(&[
        ("description", J::Str("Attach a note to an agent conversation, such as what to do next when you come back to it: Note in a session's menus (the sidebar and the chat box), and a dot on the session's card while it has one. Notes you wrote are kept while this is off.")),
        ("category", J::Str("features")),
        ("id", J::Str("sessionNotes")),
        ("placement", J::Str("feature")),
        ("settingsKey", J::Str("sessionNotesHidden")),
        ("appWide", J::Bool(true)),
        ("title", J::Str("Session notes")),
        ("hotkeys", J::Arr(&[J::Str("sessionNote")])),
    ]),
    // CDXC:SessionTags 2026-11-27 DECISION:
    // User: "please make tagging sessions in general an advanced feature. show it in staff picks extensions disabled by default. also dont show it here by default" ("here" being the sidebar ☰ menu's Show only sessions tagged section). A whole-feature entry, off by default under a key that enables (`sessionTagsEnabled`, data/defaults.rs, the one place), listed in Staff picks. Off hides tagging everywhere: Sort & Filter's Show only tagged submenu, Tag As in a session's menus and hover strip, Tag Selected As and Tag Sessions, the tag prompt when parking or snoozing, a tag's icon on a card and its tooltip, Quick Access's All tags filter, the Session Tags section of Settings > Sessions, and the phone's (through `builtInFeaturesOff`). Favorite is a tag value, and favouriting stays: while this is off a session's menu has Add to Favorites / Remove from Favorites in Tag As's place, and a favourite keeps its star. Tags already on sessions and the custom tag list are kept. apps/desktop/src/shared_settings/session_tags_default.rs keeps it on, once, for someone who already uses tags.
    // SEE-ALSO: packages/gx-core/src/sidebar_view/inputs.rs (`session_tags_enabled`), packages/gx-core/src/sidebar_menu/session.rs (the Favorite row), apps/mobile/app/src/sessions/sessionTagsSwitch.ts.
    J::Obj(&[
        ("description", J::Str("Tag your sessions (In Progress, Testing, Blocked, Done and your own tags), see each tag's icon on its card, and show only the sessions with a tag from the sidebar's menu. Favorites work while this is off; tags you set are kept.")),
        ("category", J::Str("features")),
        ("id", J::Str("sessionTags")),
        ("placement", J::Str("feature")),
        ("settingsKey", J::Str("sessionTagsEnabled")),
        ("settingsKeyEnables", J::Bool(true)),
        ("appWide", J::Bool(true)),
        ("title", J::Str("Session Tags")),
        ("settingKeys", J::Arr(&[J::Str("sidebarSessionTagListItems"), J::Str("showTagMenuWhenParking")])),
    ]),
    // CDXC:DelayedSend 2026-11-28 DECISION:
    // User: "make delayed actions (delayed send and close after done) both staff pick extensions disabled by default for new users pls. disable it even for existing users. when disabled no settings about it and not shown in any menus". Two whole-feature entries, off by default under keys that enable (`delayedSendEnabled`, `closeAfterDoneEnabled`, data/defaults.rs, the one place), listed in Staff picks (Talk to your agents). apps/desktop/src/shared_settings/delayed_actions_default.rs turns both off once for existing users too (marker `delayed-actions-default-migrated`), so someone who turns one back on keeps it. Off hides every offer of it: the session menu rows and hover button, the chat's and the terminal bar's More actions rows, the Delayed Send dialog's Close After Done switch, the hotkey and its Settings > Hotkeys and Quick Access rows, the hover strip's Settings option, the new-chat tip, the CLI help lines, and the phone's (through `builtInFeaturesOff`). gxserver refuses a new delayed send or a new Close After Done while it is off (server/src/delayed_actions_feature.rs), with this entry's title in the message. What is already scheduled or armed still runs, and its countdown and its Cancel stay on the card, so nothing the user asked for is lost or left without a way to stop it.
    // SEE-ALSO: packages/gx-core/src/sidebar_view/inputs.rs (`delayed_send_enabled`, `close_after_done_enabled`), apps/desktop/src/app/delayed_actions.rs, apps/mobile/app/src/sessions/delayedActionsSwitch.ts.
    J::Obj(&[
        ("description", J::Str("Write a message now and have it sent later: after a delay, at a time, or when an agent finishes. Messages already scheduled still go out while this is off.")),
        ("category", J::Str("features")),
        ("id", J::Str("delayedSend")),
        ("placement", J::Str("feature")),
        ("settingsKey", J::Str("delayedSendEnabled")),
        ("settingsKeyEnables", J::Bool(true)),
        ("appWide", J::Bool(true)),
        ("title", J::Str("Delayed Send")),
        ("hotkeys", J::Arr(&[J::Str("delayedSend")])),
    ]),
    J::Obj(&[
        ("description", J::Str("Close a session on its own a few minutes after its agent finishes, so finished work clears itself out of the sidebar. A session already set to close still closes while this is off.")),
        ("category", J::Str("features")),
        ("id", J::Str("closeAfterDone")),
        ("placement", J::Str("feature")),
        ("settingsKey", J::Str("closeAfterDoneEnabled")),
        ("settingsKeyEnables", J::Bool(true)),
        ("appWide", J::Bool(true)),
        ("title", J::Str("Close After Done")),
        ("hotkeys", J::Arr(&[J::Str("closeAfterDone")])),
    ]),
    // CDXC:SessionChat 2026-11-22 DECISION:
    // User, of the row of pills under the chat box (the status line, which old users saw as three empty grey placeholder pills): "i dont wanna see this anymore". It becomes opt-in: a built-in extension, Chat Status Line, off by default under a key that enables (`chatStatusLineEnabled`), so a settings file from before it, which has no such key, reads off and existing users lose the line too. Off, no line and no room for one under the chat box, in the desktop and Ghostex in a browser; on, the line shows the details pinned to it as before. The pinned details are kept either way.
    // SEE-ALSO: apps/desktop/src/app/gx_chat/boot.rs (`ChatSettings::status_line`, the desktop's and the browser's switch), packages/gx-chat-core/src/menus/context/document.rs (`statusLineOff`), apps/desktop/src/app/native_chat/context_meter.rs (the line).
    J::Obj(&[
        ("description", J::Str("A line under the chat box with the details you pin to it, such as your plan limits, context or account. Pick them with the pen at the line's end or with Customize session details.")),
        ("category", J::Str("features")),
        ("id", J::Str("chatStatusLine")),
        ("placement", J::Str("feature")),
        ("settingsKey", J::Str("chatStatusLineEnabled")),
        ("settingsKeyEnables", J::Bool(true)),
        ("appWide", J::Bool(true)),
        ("title", J::Str("Chat Status Line")),
        ("settingKeys", J::Arr(&[J::Str("chatStatusLineCommandEnabled"), J::Str("chatStatusLineCommand"), J::Str("chatStatusLineFontSize")])),
    ]),
    // CDXC:CatchMeUp 2026-11-27 DECISION:
    // User, of the Catch Me Up button's row on Settings > Chat: "move it to extensions", and to people who already turned it on (Q5228): "Keep it on". Catch Me Up is a built-in extension card (Built-in tab and Staff picks) whose switch is the same `chatCatchMeUp` key the Chat row wrote, so nothing is migrated and anyone who had it on keeps it on; the row leaves Settings > Chat. Off by default, as since it shipped (data/defaults.rs). gxserver still tells the phone through the chat read's `catchUp`, so the phone follows the same switch.
    // SEE-ALSO: server/src/session_chat_catch_up.rs (the summary and `catchUp`), packages/gx-chat-core/src/composer/catch_up.rs (the button).
    J::Obj(&[
        ("description", J::Str("A button at the top right of the empty chat box that sums up where the session stands: what needs you, what is done, in progress or untested.")),
        ("category", J::Str("features")),
        ("id", J::Str("catchMeUp")),
        ("placement", J::Str("feature")),
        ("settingsKey", J::Str("chatCatchMeUp")),
        ("settingsKeyEnables", J::Bool(true)),
        ("appWide", J::Bool(true)),
        ("title", J::Str("Catch Me Up")),
    ]),
    // CDXC:GhostexApps 2026-11-25 DECISION:
    // User: "this whole thing needs to be an extension called Ghostex Apps, disabled by default. put beta tag on its card in settings under extensions." Agents build HTML apps (dashboards, trackers, presentations) with `ghostex app show`, which open like Live pages and can be installed as their own small app. A whole-feature entry with a key that enables (`ghostexAppsEnabled`, default false), so a settings file from before it reads off. Off, nothing of it shows anywhere: no menu rows, no Settings page, no agent instructions, no CLI help beyond a one-line hint, and gxserver refuses its routes. Installed apps and their data are kept while it is off.
    // SEE-ALSO: server/src/ghostex_apps/ (store, routes, bridge, the gate), server/src/ghostex_cli/ghostex_app.rs (the verb and its hint).
    J::Obj(&[
        ("description", J::Str("Ask an agent for an app, a dashboard or a presentation: it builds one in HTML that opens like a Live page. Apps keep their own data and ask before they use anything more.")),
        ("category", J::Str("features")),
        ("id", J::Str("ghostexApps")),
        ("placement", J::Str("feature")),
        ("settingsKey", J::Str("ghostexAppsEnabled")),
        ("settingsKeyEnables", J::Bool(true)),
        ("appWide", J::Bool(true)),
        ("title", J::Str("Ghostex Apps")),
        ("badge", J::Str("Beta")),
    ]),
    // CDXC:Extensions 2026-10-25 DECISION:
    // User: claude.ai inside Ghostex "has to be built in extension", not an external Ghostex extension from the Store. Enabled, it adds a sidebar button that opens a global page, with "different claude profiles for each account" to switch between. The 2026-10-28 decision in apps/desktop/src/app/claude_web/takeover.rs supersedes "switches to a global page that just keeps just my sidebar shown": turning Claude on now hides the sidebar too. A whole-feature entry with a new key (`claudeWebHidden`, default on = hidden, so it starts off like Actions) because the settings file stores every default. Off removes the sidebar button and the Claude view; each account's claude.ai sign-in is kept.
    // SEE-ALSO: apps/desktop/src/app/claude_web/ (the view, the button and the account bar).
    J::Obj(&[
        ("description", J::Str("Use claude.ai inside Ghostex from a button on the rail, with one sign-in per saved Claude account and a bar above the page to switch between them.")),
        ("category", J::Str("features")),
        ("id", J::Str("claudeWeb")),
        ("placement", J::Str("feature")),
        ("settingsKey", J::Str("claudeWebHidden")),
        ("appWide", J::Bool(true)),
        ("title", J::Str("Claude")),
    ]),
    // CDXC:AgentProviders 2026-11-18 DECISION:
    // User picked option B on the CLIProxyAPI page (a hub the user runs, as a launch target in Accounts plus its accounts' usage, read only): "pls make the ui for it not show unless user picks to enable cliproxyapi in extensions (build in extension)". A whole-feature entry, off by default under a key that enables (`cliProxyApiEnabled`), that only the user can switch. Off, nothing about it shows: no hub in Settings > Accounts, no On the hub choice when a session starts, no hub on the phone; gxserver answers no hubs and refuses hub launches and edits. Saved hubs and their keys are kept.
    // SEE-ALSO: server/src/accounts/hub/ (the hubs, their usage, launches and limit waits), apps/desktop/src/app/window/settings_modal/tabs/accounts/hubs.rs.
    J::Obj(&[
        ("description", J::Str("Start Claude and Codex sessions on a CLIProxyAPI hub you run yourself, and see the usage of the accounts it pools in Settings > Accounts.")),
        ("category", J::Str("features")),
        ("id", J::Str("cliProxyApi")),
        ("placement", J::Str("feature")),
        ("settingsKey", J::Str("cliProxyApiEnabled")),
        ("settingsKeyEnables", J::Bool(true)),
        ("appWide", J::Bool(true)),
        ("title", J::Str("CLIProxyAPI")),
    ]),
    // CDXC:Extensions 2026-12-11 DECISION:
    // User (W360, finishing PR #1568): Codex Web lives in Settings > Extensions > Built-in, off by default, takes the work area like Claude and Grok, and has an account switcher at the top left like Claude's. A whole-feature entry with a new key (`codexWebHidden`, default on = hidden). Off removes the rail button and the view; every account's web sign-in is kept.
    // SEE-ALSO: apps/desktop/src/app/claude_web/codex.rs (the account bar), apps/desktop/src/app/claude_web/place.rs.
    J::Obj(&[
        (
            "description",
            J::Str(
                "Codex on chatgpt.com inside Ghostex, opened from the sidebar rail, with a bar to switch between your saved Codex accounts. Each keeps its own web sign-in, separate from Codex CLI logins.",
            ),
        ),
        ("category", J::Str("features")),
        ("id", J::Str("codexWeb")),
        ("placement", J::Str("feature")),
        ("settingsKey", J::Str("codexWebHidden")),
        ("appWide", J::Bool(true)),
        ("title", J::Str("Codex Web")),
    ]),
    // CDXC:Extensions 2026-12-13 DECISION:
    // User (W420, merging community PR #1616): Hermes Web must "work just like the claude.ai embed one". So it is a built-in, off by default (`hermesWebHidden`, default on = hidden), pinned on the rail by default like Claude, Grok and Codex Web (drawn only while it is on), takes the sessions column's place with Claude's takeover, has the same bar with Reload on the right, and keeps its sign-in in a browser profile of its own. Off removes the rail button and the view; the sign-in is kept. Only the sign-in differs: Hermes has no saved accounts, so the bar's Paste sign-in link loads the one-use link `hermes webapp --no-open` prints. Ghostex never runs that command itself, because it can restart the user's Hermes gateway.
    // SEE-ALSO: apps/desktop/src/app/claude_web/hermes.rs (the bar and the sign-in link), apps/desktop/src/app/claude_web/place.rs.
    J::Obj(&[
        (
            "description",
            J::Str(
                "The local Hermes Desktop workspace inside Ghostex, opened from the sidebar rail. Run hermes webapp --no-open and paste its one-use sign-in link in the bar above the page.",
            ),
        ),
        ("category", J::Str("features")),
        ("id", J::Str("hermesWeb")),
        ("placement", J::Str("feature")),
        ("settingsKey", J::Str("hermesWebHidden")),
        ("appWide", J::Bool(true)),
        ("title", J::Str("Hermes Web")),
    ]),
    // CDXC:Extensions 2026-11-09 DECISION:
    // User: "let's please add an extension to the app like the claude one that opens different claude accounts but this one is to open different grok bot logins". Built like Claude: its own sidebar button beside Claude's, the page in the sessions column's place with the same takeover (apps/desktop/src/app/claude_web/takeover.rs), and a bar above the page to switch logins. Ghostex has no saved Grok accounts, so the logins are its own (`grokWebLogins`), each a named browser profile with its own cookies; the bar adds one, its Settings page renames and removes them (Settings > Accounts since 2026-12-30, pages/accounts.rs; the start page is on Settings > Grok Bot Embed). The start page is one setting for every login (`grokWebStartPage`, grok.com by default; the coordinator, for the user: "that url is mine but it should open grok.com usually"), as Claude has no per-account settings. A whole-feature entry with a new key (`grokWebHidden`, default on = hidden, so it starts off like Claude). Off removes the button, the page and the two rows; every login's sign-in is kept.
    // SEE-ALSO: apps/desktop/src/app/claude_web/grok.rs (the logins and the bar), apps/desktop/src/app/claude_web/place.rs (Claude or Grok).
    J::Obj(&[
        ("description", J::Str("Use grok.com inside Ghostex from a button on the rail, with several Grok logins kept apart, each with its own sign-in, and a bar above the page to switch between them or add another.")),
        ("category", J::Str("features")),
        ("id", J::Str("grokWeb")),
        ("placement", J::Str("feature")),
        ("settingsKey", J::Str("grokWebHidden")),
        ("appWide", J::Bool(true)),
        // CDXC:Extensions 2026-11-19 DECISION: User: rename the extensions so they aren't confusing: this one (grok.com in Ghostex) is "Grok Bot Embed", the one that lets Grok Bot talk to Ghostex is "Grok Bot Integration".
        ("title", J::Str("Grok Bot Embed")),
        ("settingKeys", J::Arr(&[J::Str("grokWebStartPage"), J::Str("grokWebLogins")])),
        ("settingsPages", J::Arr(&[J::Str("grokWeb")])),
    ]),
    // CDXC:GrokBot 2026-11-19 DECISION:
    // User (Q4206 = A, the checklist), with: "don't put this under integrations put this as a new page in settings below integrations make it an enabled by default extension but allow people to disable this extension with a button at the top of the settings page". A whole-feature entry, on by default (`grokBotHidden`, default false; agents may switch it like any setting, Q2140). It owns no `settingsPages`: its Settings page (Settings > Grok Bot, right below Integrations) stays in the rail while it is off and shows only the switch, so the page is where it is turned back on. Since 2026-12-27 the rail lists it only once Grok Bot is connected or the page has a changed setting (CDXC:Settings in the desktop's settings_modal/page_listing.rs); until then search and Settings > Extensions > More settings open it. Off, gxserver refuses connect, test and notes, stops sending, and agents' launch notes and coordinators' guides leave out the Grok Bot line (server/src/grokbot/feature.rs); the saved connection is kept. Titled "Grok Bot Integration" (2026-11-19 rename) beside "Grok Bot Embed", the grok.com view above.
    // SEE-ALSO: apps/desktop/src/app/window/settings_modal/tabs/grok_bot.rs (the page), server/src/grokbot/ (the connection).
    J::Obj(&[
        ("description", J::Str("Control your agents from a \"Ghostex\" bot in xAI's Grok Bot app on your phone, and get their notes there. Settings > Grok Bot walks you through the setup.")),
        ("category", J::Str("features")),
        ("id", J::Str("grokBot")),
        ("placement", J::Str("feature")),
        ("settingsKey", J::Str("grokBotHidden")),
        ("appWide", J::Bool(true)),
        ("title", J::Str("Grok Bot Integration")),
        // The page's rows other than the switch, so Settings search leaves them out while it is off.
        ("settingKeys", J::Arr(&[J::Str("grokBotDesktopApp"), J::Str("grokBotMakeBot"), J::Str("grokBotWebhook"), J::Str("grokBotTestNote"), J::Str("grokBotConnection"), J::Str("grokBotSends")])),
    ]),
    // CDXC:Extensions 2026-10-19 DECISION:
    // User (Q306): Connectors, OS Integration and Debugging join the Settings rail's Extensions group, and "for the ones that aren't in extensions already add them to extensions and allow disabling/enabling them". Q313: "Switch on top of the gate": each is on by default and its page shows only while its switch is on and its gate (`gatedBy`) is open: Enable Experimental Features for Connectors and OS Integration. Debugging has no gate (CDXC:Settings 2026-10-29 in rail.rs: Show Advanced never hides a page), only its switch. Its Store card is left out while the gate is closed. Turning Connectors off also turns off `ghostex connectors` and its gxserver routes (server/src/connectors/gate.rs, whose CDXC:Connectors 2026-10-15 decision still holds). New `…Hidden` keys default to false, so nobody's Settings changes.
    J::Obj(&[
        ("description", J::Str("Connect Gmail, Slack, Linear and more apps to a workspace so its agents can use them, from the Connectors page and the ghostex connectors commands.")),
        ("category", J::Str("experimental")),
        ("id", J::Str("connectors")),
        ("placement", J::Str("feature")),
        ("settingsKey", J::Str("connectorsHidden")),
        ("appWide", J::Bool(true)),
        ("title", J::Str("Connectors")),
        ("settingsPages", J::Arr(&[J::Str("connectors")])),
        // CDXC:Extensions 2026-11-27 DECISION: User, adding Connectors to Staff picks (Q5223): "it's working great, let's add it to staff picks just put beta pill on it".
        ("badge", J::Str("Beta")),
    ]),
    J::Obj(&[
        ("description", J::Str("Make Ghostex your default editor, terminal-link handler and script runner, and check how this computer opens its files and links.")),
        ("category", J::Str("experimental")),
        ("id", J::Str("osIntegration")),
        ("placement", J::Str("feature")),
        ("settingsKey", J::Str("osIntegrationHidden")),
        ("appWide", J::Bool(true)),
        ("title", J::Str("Default Apps")),
        ("settingsPages", J::Arr(&[J::Str("osIntegration")])),
    ]),
    J::Obj(&[
        ("description", J::Str("The Debugging page in Settings: debug UI controls and the diagnostic logs you turn on while reproducing an issue.")),
        ("category", J::Str("features")),
        ("id", J::Str("debugging")),
        ("placement", J::Str("feature")),
        ("settingsKey", J::Str("debuggingHidden")),
        ("appWide", J::Bool(true)),
        ("title", J::Str("Debugging")),
        ("settingsPages", J::Arr(&[J::Str("debugging")])),
    ]),
    J::Obj(&[
        ("description", J::Str("An entry in the rail's ⋯ menu that lists your installed extensions.")),
        ("category", J::Str("menus-and-panels")),
        ("id", J::Str("extensionsButton")),
        ("placement", J::Str("titlebar-button")),
        ("settingsKey", J::Str("extensionsTitlebarButtonHidden")),
        ("title", J::Str("Installed extensions")),
    ]),
    // CDXC:Extensions 2026-11-09 DECISION:
    // User, on the Extensions tabs page (Q2043): "remove the 'Experimental features' toggle itself
    // and move toggling each of those individually here instead". Enable Experimental Features
    // (`showBetaFeatures`) is gone; everything it turned on is its own switch in the Experimental
    // tab, off by default. All Automations (projectless automations, a coming-soon overlay while
    // off) is a new entry; Read aloud, Connectors and OS Integration lost their gate. Someone who
    // had the old switch on keeps what it showed: `migrate_experimental_features_switch` in lib.rs.
    // Terminal shaders was an entry here until 2026-12-26 (CDXC:Terminal 2026-12-26 in
    // apps/desktop/src/terminal_ghostty_surface/config_file.rs); a saved `terminalShadersEnabled`
    // is ignored.
    // CDXC:KeepAwake 2026-12-08 DECISION: Keep Awake (Q829) left Experimental so every Mac user
    // sees Power in Settings > Power & Sleep and Keep Awake in the sidebar menu; `keepAwakeEnabled`
    // is retired and ignored, and its rows are macOS-only in `availability.rs`.
    // CDXC:GhostexCapture 2026-11-18 DECISION: User, on Settings > Integrations > Floating
    // Capture: "move this to experimental extension". A whole-feature entry in the Experimental
    // tab whose switch is the setting the floating button always had (`ghostexCaptureEnabled`,
    // off by default), so whoever has the button on today has the extension on and nothing
    // disappears for them, with no migration. Off: no button, no capture hotkeys, nothing of it
    // running (app/ghostex_capture/lifecycle.rs), and no Floating Capture section on Settings >
    // Integrations. On: that section shows with its remaining row. Wayland still has no button
    // (ghostex_capture/platform.rs `supported`).
    J::Obj(&[
        ("description", J::Str("A button over every app: screenshot an area, an app or the whole screen, mark it up and send a prompt to any session without switching to Ghostex. Its settings are under Settings > Integrations > Floating Capture.")),
        ("category", J::Str("experimental")),
        ("id", J::Str("floatingCapture")),
        ("placement", J::Str("feature")),
        ("settingsKey", J::Str("ghostexCaptureEnabled")),
        ("settingsKeyEnables", J::Bool(true)),
        ("appWide", J::Bool(true)),
        ("title", J::Str("Floating Capture")),
        ("settingKeys", J::Arr(&[J::Str("ghostexCapture"), J::Str("ghostexCaptureSwitchToSession")])),
    ]),
    // CDXC:AgentProviders 2026-12-22 DECISION: User: "we need to please test background compaction and make sure it's good for claude then we use that. Let's call it Quick Compact pls". Tested on real Claude Code 2.1.354: the next message starts in about 3 seconds instead of 14, with the same facts kept, and the summary reads the chat from the prompt cache. So it is named Quick Compact and on by default, which is what Q1826 of 2026-12-17 planned after one update ("off for one update, then on for everyone"). Codex too: the user picked "Turn it on for Codex too" (Q2259) after Codex's own version, which Codex keeps off as "under development", was to be tested first. On real Codex 0.179.0 with a full 272K window it swapped in 0.01 seconds, also between two steps of a job, where a normal compaction held the next message for 5 seconds on simple chats and a median 91 seconds on 117 real ones, and it kept the same facts (server/src/agents/codex_lean.rs). The key keeps its old name, `backgroundCompactionEnabled`; a saved off stays off.
    J::Obj(&[
        ("description", J::Str("Compacting takes seconds instead of a minute, because Claude and Codex prepare for it while you work. This uses some of your plan's usage.")),
        ("category", J::Str("experimental")),
        ("id", J::Str("backgroundCompaction")),
        ("placement", J::Str("feature")),
        ("settingsKey", J::Str("backgroundCompactionEnabled")),
        ("settingsKeyEnables", J::Bool(true)),
        ("appWide", J::Bool(true)),
        ("title", J::Str("Quick Compact")),
    ]),
    J::Obj(&[
        ("description", J::Str("Automations that belong to no project, in Automate's All Automations board. While this is off the board shows that it is coming soon.")),
        ("category", J::Str("experimental")),
        ("id", J::Str("allAutomations")),
        // CDXC:Automations 2026-12-27 DECISION:
        // User, on the page "A calmer first window", picked "Hide All Automations until it is ready". The coordinator's brief reads that as everywhere: sidebar, rail, menus, command search, Settings and Help. This line is the one switch: take it out and the page and its beta card are back, for everyone who had it pinned or turned on too. The menus and the rail ask gx-core `rail_item_ready`, which reads it. Each project's own Automate view is not part of it.
        ("unreleased", J::Bool(true)),
        ("placement", J::Str("feature")),
        ("settingsKey", J::Str("allAutomationsEnabled")),
        ("settingsKeyEnables", J::Bool(true)),
        ("appWide", J::Bool(true)),
        ("title", J::Str("All Automations")),
    ]),
    // CDXC:Resources 2026-12-17 DECISION: User: "let's please disable the low memory/low storage etc notifications and notice top of the sidebar for now unless people enable in experimental this". Off by default, per computer (its settings file); off, gxserver reports nothing low (`server/src/computer_load.rs`), so no sidebar notice on the desktop, web or phone, and no bell row or phone push. The Resources popup stays.
    J::Obj(&[
        ("description", J::Str("Warn in the sidebar, the bell and on your phone when this computer is low on memory or almost out of disk space. The Resources popup works either way.")),
        ("category", J::Str("experimental")),
        ("id", J::Str("computerLoadWarnings")),
        ("placement", J::Str("feature")),
        ("settingsKey", J::Str("computerLoadWarningsEnabled")),
        ("settingsKeyEnables", J::Bool(true)),
        ("appWide", J::Bool(true)),
        ("title", J::Str("Low memory and disk warnings")),
    ]),
    // CDXC:Islands 2026-12-23 DECISION: User: "i want you to go ahead and build the gpui islands into a button on the sidebar of ghostex but keep the current ui we have as another button in the sidebar so they live side by side for a bit while i work on the new beta infinite ui that you showed me". So this switch only adds two buttons at the top of the rail, today's window and Islands, and today's window stays as it is. macOS only for now. Since 2026-12-27 new installs start in Flow, Classic starts behind the rail's three dots (flow.rs), and it is no longer called a beta.
    J::Obj(&[
        ("description", J::Str("Your chats, terminals and web pages sit side by side, and you swipe through them. Every project in the sidebar has a strip of its own. Turn it off for Classic, the window with one chat and its tabs.")),
        ("category", J::Str("features")),
        ("id", J::Str("islands")),
        ("placement", J::Str("feature")),
        ("settingsKey", J::Str("islandsEnabled")),
        ("settingKeys", J::Arr(&[J::Str("flowSwipeKeys"), J::Str("flowSidewaysWheelKeys"), J::Str(crate::pages::FLOW_ASK_BEFORE_WINDOW_CLOSE), J::Str(crate::pages::FLOW_BACK_FORWARD)])),
        // A page of its own has its switch too (pages/flow.rs).
        ("switchPage", J::Str(crate::pages::FLOW_PAGE)),
        ("settingsKeyEnables", J::Bool(true)),
        ("appWide", J::Bool(true)),
        ("title", J::Str("Ghostex Flow")),
        ("platforms", crate::flow::READY_ON),
    ]),
    // CDXC:GxAir 2026-12-26 DECISION: User, on the Gx Air prototype: "please build this and merge it directly into main but put it as disabled beta extension". Off, nothing in the window changes; on, it only adds Switch to Gx Air to the sidebar's menu.
    // CDXC:GxAir 2026-12-30 DECISION: User (Q3828): "please set a setting page for this on the 2ndary sidebar". Turning Bots mode on adds its own Settings > Bots mode page under Extensions in the secondary sidebar (`settingsPages`), holding Big picture, Open Live pages and Archive quiet projects instead of inline rows under this card.
    J::Obj(&[
        ("description", J::Str("A second, much simpler way to use Ghostex: your bots and projects on the left, one chat on the right. It shows the same chats, Inbox and Live pages, and you can switch back at any time. Adds Switch to Bots mode to the sidebar's menu.")),
        ("category", J::Str("experimental")),
        ("id", J::Str("gxAir")),
        ("placement", J::Str("feature")),
        ("settingsKey", J::Str("gxAirEnabled")),
        ("settingsKeyEnables", J::Bool(true)),
        ("appWide", J::Bool(true)),
        ("title", J::Str("Bots mode")),
        ("badge", J::Str("Beta")),
        ("settingKeys", J::Arr(&[J::Str("gxAirShowBig"), J::Str("gxAirOpenPages"), J::Str("gxAirArchiveAfter")])),
        ("settingsPages", J::Arr(&[J::Str("gxAir")])),
    ]),
    // CDXC:Settings 2026-12-11 DECISION: User, on GitHub #1564: "let's please remove 'Faster rendering' from the app". The Experimental switch is gone and every window draws in full each frame; a saved `fasterRendering` is ignored (older versions still read their own value). Supersedes the 2026-10-08 and 2026-11-09 Faster rendering decisions.
    // CDXC:SessionChat 2026-11-09 DECISION: User, after picking design C for the tool calls ("one
    // quiet line per run, rows inside"): "let's keep the current way how things work as is ... still
    // keep the new behavior under a toggle please". Off by default; the tool rows stay the look
    // (gx-chat-core `transcript/tool_card.rs`).
    J::Obj(&[
        ("description", J::Str("Draw each run of an agent's tool calls as one quiet line that says what it is doing or did, with the calls as rows under it. Detailed view opens the lines, Normal keeps them shut. Off keeps the tool rows.")),
        ("category", J::Str("experimental")),
        ("id", J::Str("toolCallLines")),
        ("placement", J::Str("feature")),
        ("settingsKey", J::Str("chatToolCallLines")),
        ("settingsKeyEnables", J::Bool(true)),
        ("appWide", J::Bool(true)),
        ("title", J::Str("Tool call lines")),
    ]),
    // CDXC:Coordinators 2026-12-30 DECISION:
    // User: "hide the button that shows the ui to work on the coordinator in the ui under experimental (keep eveyrthing running the same just hide the ability to edit this please cuz i don't think we really need it for 99% of people and it's very rough ui still".
    // Off by default under Settings > Extensions > Beta (category `experimental`). While off, every UI button/entry that opens the Coordinator Control panel editor is hidden (desktop, web and phone), while all coordinator runtime behavior, saved overrides, and CLI commands (`ghostex coordinator panel ...`, `playbook ...`) keep running identically.
    // SEE-ALSO: apps/desktop/src/app/native_chat/first_message_card.rs (`control_panel_ui_enabled`), apps/mobile/app/src/coordinators/controlPanelSwitch.ts.
    J::Obj(&[
        ("description", J::Str("Show the Control panel button in coordinator chats to inspect and edit a coordinator's rules and playbook in the UI. Coordinators and their saved rules keep working when this is off.")),
        ("category", J::Str("experimental")),
        ("id", J::Str("coordinatorControlPanel")),
        ("placement", J::Str("feature")),
        ("settingsKey", J::Str("coordinatorControlPanelEnabled")),
        ("settingsKeyEnables", J::Bool(true)),
        ("appWide", J::Bool(true)),
        ("title", J::Str("Coordinator control panel")),
    ]),
]);

pub const GHOSTEX_OFFICIAL_EXTENSION_CATEGORIES: J = J::Arr(&[
    J::Obj(&[
        // CDXC:Extensions 2026-11-09 DECISION: User (Q2041): "features is bad category, too
        // general, wtf is features". These are the parts of Ghostex itself you can switch off;
        // with the page in tabs, Built-in sits beside Views, Panels & menus, Installed and
        // Community, which say what they are or where they come from.
        ("id", J::Str("features")),
        ("label", J::Str("Built-in")),
        ("typeLabel", J::Str("Feature")),
    ]),
    J::Obj(&[
        ("id", J::Str("project-websites")),
        ("label", J::Str("Project websites")),
        ("typeLabel", J::Str("View")),
    ]),
    J::Obj(&[
        ("id", J::Str("code-and-files")),
        ("label", J::Str("Code and files")),
        ("typeLabel", J::Str("View")),
    ]),
    J::Obj(&[
        ("id", J::Str("planning")),
        ("label", J::Str("Planning and automation")),
        ("typeLabel", J::Str("View")),
    ]),
    J::Obj(&[
        ("id", J::Str("header-buttons")),
        ("label", J::Str("Header buttons")),
        ("typeLabel", J::Str("Header button")),
    ]),
    J::Obj(&[
        ("id", J::Str("menus-and-panels")),
        ("label", J::Str("Menus and panels")),
        ("typeLabel", J::Str("Menu item")),
    ]),
    // Last, at the right of the tabs (User, Q2041: "Experimental should be the last one on the
    // right"). CDXC:Extensions 2026-11-09 DECISION: User (Q2038 on the Features list page): the features
    // shown only while Experimental features is on get their own group, "move gbots there too
    // please and main hub for now".
    J::Obj(&[
        ("id", J::Str("experimental")),
        // CDXC:Extensions 2026-12-18 DECISION: User (W635): "let's rename the tab to Beta also. Let's rename experimental everywhere to Beta". Every word a user reads says Beta; the id stays `experimental`, so a saved `extensionsTab` and every reader keep working.
        ("label", J::Str("Beta")),
        ("typeLabel", J::Str("Feature")),
    ]),
]);
