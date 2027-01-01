//! Words Settings search matches besides a row's title, subtitle and options, hidden from the UI.
//!
//! CDXC:Settings 2026-11-06 DECISION:
//! User: "make searching for Code Editor find VS Code also". A row (or a hotkey) is found by its
//! title, subtitle and options; some things go by another name people type ("code editor" for
//! VS Code) that reads badly in a description. Those names live here, keyed by the row key or
//! hotkey id, and Settings search matches each one like a title. `rows::row` copies a row's words
//! into `SettingRow::keywords`; the Hotkeys page looks a hotkey's up with `search_keywords`.

#![deny(unreachable_patterns)]

const CODE_EDITOR: &[&str] = &["code editor", "editor"];

/// CDXC:Settings 2026-11-11 DECISION:
/// User (Q2602-Q2611), renaming Settings groups that repeated their page's name: UI Scale (was Interface scale), Session Tags (was Sidebar Tags), Behavior and Scrolling (were Terminal Behavior and Terminal Scrolling), Past recordings (was Dictation history), Log (was Security log), Configuration (was Accounts), Your agentbox boxes (was Your boxes), and Check a 1Password reference moved into the 1Password group. A search for a group's old name still finds its rows: the old names below are search words of those rows.
const INTERFACE_SCALE: &[&str] = &["interface scale"];

/// The What Ghostex reads rows on Accounts (CDXC:AgentDataAccess 2026-11-29 in server/src/agent_data_access.rs).
const SIGN_INS: &[&str] = &["privacy", "tokens", "credentials", "keychain"];
const OUTSIDE_CHATS: &[&str] = &["privacy", "history", "transcripts", "external sessions"];

/// What people call Broadcast mode, its first name (Screenshot mode) included.
const BROADCAST: &[&str] = &[
    "privacy",
    "broadcast",
    "broadcast mode",
    "broadcast privacy",
    "screenshot mode",
    "screen sharing",
    "screen recording",
    "live stream",
    "streamer mode",
    "streaming",
    "obs",
    "redact",
    "hide secrets",
    "presentation mode",
];

/// Built-in extensions and optional features people search by everyday names.
const CLOUD_BOXES: &[&str] = &[
    "cloud",
    "cloud box",
    "cloud boxes",
    "remote box",
    "sandbox",
    "cloud sandbox",
    "vm",
    "virtual machine",
    "container",
    "docker",
    "ephemeral",
    "instabox",
    "boat",
    "agent37",
    "agentbox",
];
const CONNECTORS: &[&str] = &[
    "mcp",
    "mcp server",
    "slack",
    "gmail",
    "google",
    "google calendar",
    "linear",
    "github",
    "notion",
    "discord",
    "integrations",
    "connected apps",
    "oauth",
    "composio",
    "executor",
];
const BEADS: &[&str] = &[
    "kanban",
    "kanban board",
    "board",
    "project board",
    "tasks",
    "task board",
    "tickets",
    "issues",
    "epics",
    "todo",
    "tracker",
];
const ACTIONS: &[&str] = &[
    "quick actions",
    "scripts",
    "macros",
    "shortcuts",
    "custom commands",
    "run commands",
    "start button",
    "workflow",
];
const AUTOMATE: &[&str] = &[
    "cron",
    "schedule",
    "scheduled",
    "automate",
    "automations",
    "workflow",
    "workflows",
    "routines",
    "recurring",
    "jobs",
];
const WORKSPACES: &[&str] = &[
    "work",
    "personal",
    "profiles",
    "company",
    "client",
    "team",
    "multi-workspace",
    "slack",
    "linear",
    "jira",
];
const DEFAULT_APPS: &[&str] = &[
    "default apps",
    "default editor",
    "os integration",
    "file associations",
    "url handler",
    "protocol handler",
    "ghostex links",
    "open with",
];
const OPEN_IN: &[&str] = &[
    "open in",
    "open with",
    "external editor",
    "ide",
    "cursor",
    "vscode",
    "zed",
    "finder",
    "file manager",
];
const CLI_PROXY_API: &[&str] = &[
    "hub",
    "proxy",
    "cliproxy",
    "api proxy",
    "account pool",
    "pool",
    "shared accounts",
];
const DELAYED_SEND: &[&str] = &[
    "schedule message",
    "scheduled message",
    "send later",
    "timer",
    "delay",
    "delayed actions",
    "queue later",
];
const CLOSE_AFTER_DONE: &[&str] = &[
    "auto close",
    "close automatically",
    "delayed actions",
    "cleanup",
];
const SESSION_TAGS: &[&str] = &[
    "tags",
    "labels",
    "tag sessions",
    "categories",
    "status tags",
    "filter by tag",
];
const SESSION_NOTES: &[&str] = &["notes", "memo", "scratchpad", "session memo"];
const WORKTREES: &[&str] = &[
    "git",
    "branch",
    "worktree",
    "worktrees",
    "git worktree",
    "checkout",
    "setup script",
];
const AUTO_APPROVE_PERMISSIONS: &[&str] = &[
    "auto-approve",
    "auto approve",
    "permissions",
    "approvals",
    "skip permissions",
    "bypass permissions",
    "full permissions",
    "full access",
    "accept all",
    "yolo",
    "safe mode",
    "guardrails",
    "autonomous",
];
const BACKGROUND_MODEL: &[&str] = &[
    "background model",
    "title agent",
    "title generation",
    "quick tasks",
    "quick tasks model",
    "helper model",
    "cheap model",
    "fast model",
    "auto title",
    "commit message model",
];

/// What people type when macOS stands in the way (Settings > System > Permissions). "macOS
/// permissions" was the page's name until 2026-12-28.
const MACOS_PERMISSIONS: &[&str] = &["macos permissions", "mac permissions"];
const MACOS_SCREEN: &[&str] = &[
    "macos permissions",
    "mac permissions",
    "screen recording",
    "screen & system audio recording",
    "screen capture",
    "privacy & security",
    "tcc",
];
const MACOS_CONTROL: &[&str] = &[
    "macos permissions",
    "mac permissions",
    "screen recording",
    "screen & system audio recording",
    "accessibility",
    "device control and data access",
    "privacy & security",
    "tcc",
];

/// Settings > Updates > Release notes on GitHub (CDXC:Updates 2026-12-04).
const RELEASE_NOTES: &[&str] = &["changelog", "release notes", "releases", "what's new"];

/// The names a Settings row had before, which still open its page when typed whole (Settings
/// search's `pages_with_row_named`): the user looked for "default agent" and could not find it
/// (CDXC:AgentLauncher 2026-12-20 in packages/gx-core/src/sidebar_menu/agent_choice.rs).
pub fn earlier_names(key: &str) -> &'static [&'static str] {
    match key {
        "defaultAgentId" => &["default agent"],
        "agentPermissionModes" => &["permission mode"],
        "preferredAgentInterface" => &["default view for compatible agents"],
        "agentSessionMode" => &["session mode"],
        "preferredAgentInterfaceOverrides" => &["default view per agent", "default interface"],
        "agentResumeHooks" => &["session resume hooks"],
        // The pages rebuilt on 2026-12-28 and 29. Each of these is in `search_keywords` too, which
        // is what finds the row. Not here: "openrouter api key" (Media Gen), a row of Freefall now.
        "addCustomAgent" => &["add custom agent"],
        "worktreeCommand" => &["worktree command"],
        "globalWorktreeCommand" => &["global worktree command"],
        "globalWorktreesFolder" => &["worktrees folder"],
        "docsDirectory" => &["docs directory"],
        "globalDocsDirectory" => &["global docs directory"],
        "docsFolders" => &["docs folders"],
        "defaultProjectsFolder" => &["default projects folder"],
        "noProjectChatsFolder" => &["no project chats start in"],
        "agentsFolder" => &["agents folder"],
        "projectLinearApiKey" => &["project linear api key"],
        "beadsDirectory" => &["beads directory"],
        "projectCloudBoxDefaults" => &["cloud box provider and size"],
        "projectCloudBoxSnapshots" => &["cloud box snapshots"],
        "projectCloudBoxSecrets" => &["send to the box"],
        "cloudBoxesPrices" => &["prices"],
        "cloudBoxesMonthlyCapUsd" => &["monthly cap"],
        "permissionsConnectors" => &["connectors rules"],
        "autopilotHardLimits" => &["hard limits"],
        "stillAsks" => &["what still asks"],
        "mediaGenMainComputer" => &["main computer for media gen"],
        "mediaGenGeminiKey" => &["google ai studio api key"],
        "mediaGenFalKey" => &["fal.ai api key"],
        "mediaGenAntigravityWorker" => &["antigravity worker"],
        "mediaGenCodexWorker" => &["codex worker"],
        "mediaGenImageModels" => &["image generation"],
        "mediaGenEditModels" => &["image editing"],
        "mediaGenVideoModels" => &["video generation"],
        "mediaGenConfirmAbove" => &["confirm paid calls"],
        "mediaGenDailyCap" => &["daily spending cap"],
        "mediaGenOutputDir" => &["gallery save folder"],
        _ => &[],
    }
}

/// The extra search words of a row key or hotkey id; empty for most.
pub fn search_keywords(key: &str) -> &'static [&'static str] {
    match key {
        // The Extensions page's VS Code card, the VS Code view's General rows, and its hotkey.
        "code"
        | "codeServerLinkVscodeUserConfig"
        | "codeServerUseVscodeInsidersUserConfig"
        | "codeServerNewWindowsAsTabs"
        | "switchSourceView" => CODE_EDITOR,
        "agentSignIns" => SIGN_INS,
        "agentPermissionModes" => &["permission mode", "full permissions", "auto mode"],
        "preferredAgentInterface" => &["default view for compatible agents", "default agent view"],
        "agentSessionMode" => &["session mode", "native", "terminal-based"],
        "preferredAgentInterfaceOverrides" => &["default interface", "default view"],
        "agentResumeHooks" => &["session resume hooks", "resume hook"],
        "computerUsePermissions" | "macPermissionNotifications" | "macPermissionsAskedLater" => {
            MACOS_PERMISSIONS
        }
        "macPermissionScreenshots" => MACOS_SCREEN,
        "macPermissionRemoteScreen"
        | "macPermissionComputerUse"
        | "macPermissionSpaceo"
        | "macPermissionFreefall" => MACOS_CONTROL,
        "macPermissionMicrophone" => &[
            "macos permissions",
            "mac permissions",
            "mic",
            "privacy & security",
            "tcc",
        ],
        "macPermissionFolders" => &[
            "macos permissions",
            "mac permissions",
            "full disk access",
            "files and folders",
            "tcc",
        ],
        "macPermissionStartWithMac" => &[
            "macos permissions",
            "mac permissions",
            "login items",
            "background items",
            "launch at login",
        ],
        // The Broadcast Mode page (Accounts > Privacy > Broadcast privacy until 2026-12-23).
        "screenshotMode" | "broadcastAutoOn" => BROADCAST,
        "agentsHideInPictures" => &[
            "privacy",
            "blur",
            "pixelate",
            "redact",
            "cover",
            "screenshots",
            "images",
        ],
        "hideAccountEmails" => &[
            "privacy",
            "broadcast privacy",
            "mask emails",
            "email address",
        ],
        // A query matches when one of these holds all its words ("move buttons", "buttons right").
        "closeButtonsOnRight" => &[
            "move the close buttons to the right side on mac",
            "x button position",
            "dialog buttons on the left side",
        ],
        // CDXC:Sidebar 2026-12-07 (#1353): what people call the two new-session buttons.
        "sidebarShowNewSessionButton" => &["new chat", "new thread", "hide new session", "plus"],
        "sidebarProjectClickOpens" => &[
            "first click",
            "second click",
            "expand",
            "collapse",
            "fold",
            "unfold",
            "chevron",
            "project header",
        ],
        "sidebarHeaderNewSessionAlwaysShown" => &[
            "new chat",
            "new thread",
            "project header",
            "group header",
            "hover",
            "plus",
        ],
        "updatesReleaseNotes" => RELEASE_NOTES,
        // The row whose Open button shows the Storage page.
        "storageInstall" => &[
            "disk space",
            "disk usage",
            "what uses space",
            "what is using my disk space",
            "free up space",
        ],
        // Settings > Updates > Downloads (CDXC:Updates 2026-12-10 in download_proxy.rs, #1538).
        "downloadProxy" | "downloadProxyUrl" => &[
            "proxy",
            "http_proxy",
            "https_proxy",
            "no_proxy",
            "network",
            "firewall",
        ],
        // Each language by its English name too, and the words people type for the row.
        "language" => &[
            "translate",
            "translation",
            "locale",
            "indonesian",
            "russian",
            "chinese",
            "japanese",
            "french",
            "german",
            "portuguese",
            "brazilian",
            "spanish",
            "polish",
            "turkish",
        ],
        "timeFormat" => &[
            "am",
            "pm",
            "am/pm",
            "clock",
            "12-hour",
            "12 hour",
            "24-hour",
            "24 hour",
            "military time",
        ],
        "readChatsOutsideGhostex" => OUTSIDE_CHATS,
        // General's size rows (the Size & Zoom page until 2026-12-28).
        "interfaceScalePercent"
        | "interfaceScaleAreasSeparately"
        | "agentManagerZoomPercent"
        | "sessionChatZoomPercent"
        | "filesZoomPercent"
        | "linuxDisplayScale" => INTERFACE_SCALE,
        // What people call it, its names until 2026-12-25 among them, and the buttons of its card.
        "computerMesh" => &[
            "your mesh",
            "change main computer",
            "add to mesh",
            "remove from mesh",
            "leave mesh",
            "mesh network",
            "meshnet",
            "hub",
            "link computers",
            "connect computers together",
            "connect all my computers",
        ],
        "secretReferenceCheck" => &["check a reference"],
        // Its name until 2026-12-17 (CDXC:CefRuntime 2026-12-17 in help/mod.rs) and the menu row.
        "windowlessWebViews" => &[
            "windowless",
            "windowless web views",
            "page looks wrong",
            "web view",
            "cef",
        ],
        "agentboxBoxes" => &["your boxes"],
        // Its row's title until 2026-12-28.
        "autopilotHardLimits" => &["hard limits", "guardrails"],
        "permissionsConnectors" => &["connectors rules"],
        "stillAsks" => &["what still asks"],
        "addCustomAgent" => &["add custom agent"],
        "cloudBoxesPrices" => &["prices"],
        "cloudBoxesMonthlyCapUsd" => &["monthly cap"],
        // The log was the security log until 2026-12-08 (CDXC:Security in pages/security.rs).
        "securityLog" | "securityLogCheck" => &["security", "security log", "audit log"],
        // CDXC:HelperNames 2026-11-21: what people see in a macOS or Windows prompt and search for.
        "helperNames" => &[
            "zmx",
            "gxserver",
            "wmx",
            "permission",
            "privacy",
            "privacy & security",
            "local network",
            "app management",
            "firewall",
        ],
        // CDXC:RemoteMachines 2026-11-15: people say machine and offline as often as computer and
        // not connected.
        "sidebarHideDisconnectedMachines" => &["offline", "disconnected machines", "hide offline"],
        // CDXC:RemoteMachines 2026-11-22: people say machine icon as often as computer icon.
        "hideComputerIconUntilHover" => &[
            "machine icon",
            "machine icons",
            "computer icon",
            "computer icons",
            "hover",
        ],
        // CDXC:RemoteMachines 2026-11-20: what people call the computer they're on, and the dot.
        "markComputerYouAreOn" => &[
            "this computer",
            "this machine",
            "current computer",
            "dot",
            "dock dot",
        ],
        // CDXC:SessionChat 2026-11-19: Live pages were Ghostex pages (gx page) and inline HTML
        // until the user renamed them (Q4207, Q4208); a search for the old names still finds them.
        // CDXC:AgentLauncher 2026-12-20 in default_agent.rs: the user searched for it and found nothing.
        "defaultAgentId" => &[
            "default agent",
            "default",
            "new chat agent",
            "new session agent",
            "starting agent",
            "main agent",
            "preferred agent",
            "which agent",
            "change agent",
        ],
        // Built-in extensions and their owned Settings pages, so searching everyday synonyms finds
        // them on Settings > Extensions and in off-extension search results.
        "cloudBoxes" | "cloudBoxesEnabled" | "cloudBoxesInstabox" | "agentboxWhatIsABox"
        | "agentboxProviders" => CLOUD_BOXES,
        "connectors"
        | "connectorsHidden"
        | "connectorsMap"
        | "connectorsConnectService"
        | "connectorsStartWhenUsed"
        | "connectorsStartWithEveryChat"
        | "connectorsFoundInAgents" => CONNECTORS,
        "kanban" | "kanbanViewTabHidden" | "beadsViewLayout" | "switchKanbanView" => BEADS,
        "quickActions" | "actionsHidden" | "actionShortcuts" | "terminalAction" => ACTIONS,
        "automate"
        | "automateViewTabHidden"
        | "allAutomations"
        | "allAutomationsEnabled"
        | "switchAutomateView" => AUTOMATE,
        "workspaces" | "workspacesHidden" | "workspaceName" => WORKSPACES,
        "osIntegration" | "osIntegrationHidden" | "setDefaultEditor" | "setAll" => DEFAULT_APPS,
        "openIn" | "openInTitlebarButtonHidden" | "addTarget" => OPEN_IN,
        "cliProxyApi" | "cliProxyApiEnabled" => CLI_PROXY_API,
        "delayedSend" | "delayedSendEnabled" => DELAYED_SEND,
        "closeAfterDone" | "closeAfterDoneEnabled" => CLOSE_AFTER_DONE,
        "sessionTags" | "sessionTagsEnabled" | "sidebarSessionTagListItems" => SESSION_TAGS,
        "sessionNotes" | "sessionNotesHidden" | "sessionNote" => SESSION_NOTES,
        "worktreeSessionsInProject" => WORKTREES,
        // Settings > Projects until 2026-12-28 (CDXC:Projects in tabs/projects/mod.rs): the names
        // its rows and groups had.
        "worktreeCommand" | "globalWorktreeCommand" => &[
            "git",
            "branch",
            "git worktree",
            "checkout",
            "setup script",
            "worktree command",
            "global worktree command",
            "global defaults",
            "project settings",
            "install dependencies",
        ],
        "globalWorktreesFolder" => &["worktrees folder", "worktree location", "global defaults"],
        "docsDirectory" | "globalDocsDirectory" => &[
            "docs directory",
            "global docs directory",
            "global defaults",
            "notes",
        ],
        "docsFolders" => &["docs folders", "scan folders"],
        "defaultProjectsFolder" => &["default projects folder", "projects folder"],
        "noProjectChatsFolder" => &["no project chats start in", "no project"],
        "agentsFolder" => &[
            "agents folder",
            "library",
            "downloads",
            "files made by agents",
        ],
        "projectLinearApiKey" => &[
            "project linear api key",
            "linear api key",
            "issues workflow",
        ],
        "beadsDirectory" => &["beads directory"],
        "projectCloudBoxDefaults" => &["cloud box provider and size", "box size"],
        "projectCloudBoxSnapshots" => &["cloud box snapshots", "default snapshot"],
        "projectCloudBoxSecrets" => &["send to the box", ".env", "secrets"],
        "voiceAgent" | "voiceAgentHidden" | "voiceAgentProvider" | "toggleVoiceAgent" => &[
            "voice call",
            "voice mode",
            "talk to agent",
            "hands free",
            "headset",
            "audio call",
        ],
        "readAloud" | "readAloudHidden" | "readAloudVoice" => &[
            "tts",
            "text to speech",
            "speak",
            "read replies",
            "auto-read",
            "voice output",
        ],
        "freefall" | "freefallEnabled" | "freefallInstall" => &[
            "voice control",
            "computer use",
            "screen agent",
            "hands free",
            "drive screen",
        ],
        "gbots" | "gbotsEnabled" | "gbotsChiefAddsOnItsOwn" => &[
            "bots",
            "team of bots",
            "persona",
            "personas",
            "autonomous bots",
            "departments",
        ],
        // Its first name, and that of the full window beside it (CDXC:GxAir 2026-12-30 in the desktop app's gx_air/mod.rs).
        "gxAir" | "gxAirEnabled" | "gxAirShowBig" | "gxAirOpenPages" | "gxAirArchiveAfter" => {
            &["gx air", "gx max", "simple mode"]
        }
        "coordinatorControlPanel" | "coordinatorControlPanelEnabled" => &[
            "control panel",
            "coordinator",
            "playbook",
            "thread rules",
            "experimental",
            "beta",
        ],
        "ghostexApps" | "ghostexAppsEnabled" => &[
            "html apps",
            "web apps",
            "dashboards",
            "mini apps",
            "presentations",
        ],
        "catchMeUp" | "chatCatchMeUp" => &["summary", "summarize", "recap", "catch up", "tldr"],
        "chatStatusLine" | "chatStatusLineEnabled" => &[
            "status bar",
            "footer",
            "context meter",
            "plan limits",
            "pinned details",
        ],
        "floatingCapture" | "ghostexCaptureEnabled" => &[
            "screenshot",
            "screen capture",
            "annotate",
            "quick prompt",
            "overlay",
            "floating button",
        ],
        "backgroundCompaction" | "backgroundCompactionEnabled" => &[
            "quick compact",
            "fast compact",
            "compaction",
            "context compaction",
            "background compact",
        ],
        "islands" | "islandsEnabled" => &[
            "ghostex flow",
            "flow",
            "islands",
            "infinite canvas",
            "canvas",
            "strips",
            "swipe",
            "side by side",
            "classic",
            "extension",
        ],
        "claudeWeb" | "claudeWebHidden" => &["claude.ai", "claude web", "browser claude"],
        "codexWeb" | "codexWebHidden" => &["chatgpt.com", "codex web", "chatgpt codex"],
        "hermesWeb" | "hermesWebHidden" => &["hermes", "hermes desktop", "hermes gateway"],
        "grokWeb" | "grokWebHidden" | "grokWebStartPage" => &["grok.com", "grok web", "xai"],
        "grokBot" | "grokBotHidden" => &["grok bot", "xai", "phone bot", "webhook"],
        "mediaGenDailyCap" => &["daily spending cap", "spending limit", "budget", "money"],
        "mediaGenConfirmAbove" => &["confirm paid calls", "spending limit", "budget", "money"],
        "mediaGenImageModels" => &["image generation", "main model", "secondary", "fallback"],
        "mediaGenEditModels" => &["image editing", "main model", "secondary", "fallback"],
        "mediaGenVideoModels" => &["video generation", "ask which video model", "fallback"],
        "mediaGenAudioModels" => &[
            "audio generation",
            "voice",
            "text to speech",
            "elevenlabs",
            "main model",
            "fallback",
        ],
        "mediaGenAntigravityWorker" => &["antigravity worker", "agy", "nano banana"],
        "mediaGenCodexWorker" => &["codex worker", "gpt image"],
        "mediaGenOpenrouterKey" => &["openrouter api key"],
        "mediaGenFalKey" => &["fal.ai api key"],
        "mediaGenGeminiKey" => &["google ai studio api key", "gemini api key"],
        "mediaGenMainComputer" => &["main computer for media gen"],
        "mediaGenOutputDir" => &["gallery save folder"],
        "debugging" | "debuggingHidden" | "debuggingMode" => &[
            "debug",
            "logs",
            "diagnostics",
            "diagnostic logs",
            "troubleshoot",
        ],
        "defaultPromptAgent" | "defaultPromptAgentId" => &["default prompt agent", "prompt agent"],
        "titleGenerationAgent"
        | "sessionTitleGenerationAgent"
        | "sessionTitleGenerationModel"
        | "sessionTitleGenerationEffort"
        | "backgroundModelAutoNameSessions" => BACKGROUND_MODEL,
        "customTitleCommand" | "customSessionTitleGenerationCommand" => &[
            "custom title command",
            "title command",
            "background command",
            "background model",
        ],
        "popUpSeconds" => &[
            "popup duration",
            "toast duration",
            "notification timeout",
            "how long pop-up messages stay",
            "dismiss messages faster",
        ],
        "chatSkipUnsendKey" => &[
            "cmd+enter",
            "ctrl+shift+enter",
            "skip unsend",
            "send now",
            "send immediately",
            "no delay",
        ],
        "chatUnsend" | "chatUnsendSeconds" => &[
            "undo",
            "undo send",
            "take back",
            "recall",
            "cancel",
            "delay",
            "seconds",
        ],
        "chatQueueWhileWorking" => &[
            "busy",
            "enter",
            "follow-up",
            "wait for idle",
            "steer",
            "next turn",
        ],
        "chatPageOpenTarget" | "chatAnswersWaitForIdle" => {
            &["ghostex page", "gx page", "inline html"]
        }
        "chatModelPickScope" => &[
            "model picker",
            "effort",
            "reasoning",
            "default model",
            "this session only",
            "save as default",
        ],
        "chatInboxReplyArrow" => &[
            "reply in chat box",
            "needs you",
            "to-do",
            "todo",
            "reply form",
        ],
        "chatAnswerTap" => &[
            "one-click answers",
            "question card",
            "send answers",
            "answer pill",
            "collect answers",
            "tap",
            "click",
        ],
        "chatEnterSends" => &[
            "enter sends",
            "return sends",
            "cmd+enter",
            "ctrl+enter",
            "shift+enter",
            "newline",
            "new line",
            "hardware keyboard",
        ],
        // CDXC:Theming 2026-11-22: Animated was called Live until the user renamed it; a search
        // for the old name still finds its rows.
        "windowGlassSource"
        | "windowGlassLiveStyleDark"
        | "windowGlassLiveStyleLight"
        | "windowGlassLiveSpeed"
        | "windowGlassLiveSpeedLight"
        | "windowGlassLiveBrightness"
        | "windowGlassLiveBrightnessLight"
        | "windowGlassVideoOnlyOnPower" => &["live", "live background"],
        "acceptAll"
        | "agentAcceptAllEnabled"
        | "agentPermissionLevel"
        | "trustProjectFoldersAutomatically"
        | "agentApprovePlanExit"
        | "agentCheckDeletesWithSupervisor" => AUTO_APPROVE_PERMISSIONS,
        "sidebarSessionLinks" => &[
            "github links",
            "pr number",
            "pull request number",
            "hide links",
        ],
        "analyticsEnabled" => &[
            "privacy",
            "telemetry",
            "posthog",
            "tracking",
            "do not track",
        ],
        "showAppIconUnreadBadge" => &[
            "badge", "dock", "taskbar", "launcher", "unread", "app icon", "counter",
        ],
        "needsYouSound" => &[
            "question sound",
            "approval sound",
            "ask sound",
            "needs input",
            "permission sound",
        ],
        "keepAwakeAlways" => &["stay awake", "prevent sleep", "caffeinate", "insomnia"],
        "keepAwakeScreenUnlocked" => &[
            "lock screen",
            "screen saver",
            "screensaver",
            "stay unlocked",
            "display off",
            "idle",
        ],
        "notificationSoundVolume" => &[
            "loudness",
            "louder",
            "quieter",
            "loud",
            "quiet",
            "mute",
            "notification volume",
        ],
        "keepAwakeWhileWorkingSessions" => &["stay awake", "prevent sleep", "caffeinate"],
        "remoteScreenEnabled" => &["remote desktop", "screen sharing", "view screen"],
        "remoteScreenClipboard" => &["remote screen", "copy", "paste", "clipboard sharing"],
        "remoteScreenMic" => &[
            "remote screen",
            "microphone",
            "mic",
            "virtual microphone",
            "ghostex microphone",
            "push to talk",
            "ptt",
            "audio input",
            "blackhole",
        ],
        "remoteScreenMicDriver" => &[
            "remote screen",
            "ghostex microphone",
            "audio driver",
            "sound driver",
            "install driver",
            "remove driver",
            "pipewire",
            "vb-cable",
        ],
        "remoteScreenNotificationTarget" => &[
            "remote screen",
            "notification",
            "that window",
            "whole screen",
            "waiting window",
            "single window",
            "snapshot",
            "full screen",
            "window only",
        ],
        "remoteScreenLockOnEnd" => &[
            "remote screen",
            "lock",
            "lock screen",
            "lock this computer",
            "auto lock",
            "end session",
        ],
        // The names of the agents that only run in a terminal lead here while they are hidden
        // (agents_in_terminal.rs), and so do the levels this question replaced.
        crate::agents_in_terminal::KEY => &[
            "cli",
            "tui",
            "command line",
            "terminal-based",
            "switch to terminal",
            "terminal view",
            "session mode",
            "experience",
            "chill",
            "regular",
            "advanced",
            "amp",
            "codebuddy",
            "command code",
            "copilot",
            "deepseek harness",
            "devin",
            "droid",
            "factory",
            "empryo",
            "freebuff",
            "kimi",
            "mastra",
            "openclaude",
            "qoder",
            "rovo dev",
            "zcode",
        ],
        "remoteScreenApprovedDevices" => &["remote screen", "trusted devices"],
        crate::pages::FLOW_ASK_BEFORE_WINDOW_CLOSE => &[
            "confirm close",
            "quit",
            "exit",
            "by mistake",
            "close button",
            "x button",
        ],
        crate::pages::FLOW_BACK_FORWARD => &[
            "navigation",
            "history",
            "arrows",
            "previous pane",
            "go back",
            "go forward",
        ],
        // CDXC:Hotkeys 2026-12-24: what people call the keys and the gesture (swipe_keys.rs).
        crate::swipe_keys::FLOW_KEY => &[
            "alt swipe",
            "option swipe",
            "alt scroll",
            "option scroll",
            "modifier keys",
            "trackpad gesture",
            "two finger swipe",
            "change project",
            "canvas",
        ],
        crate::swipe_keys::FLOW_SIDEWAYS_KEY => &[
            "alt shift scroll",
            "option shift scroll",
            "horizontal scroll",
            "modifier keys",
            "scroll wheel",
        ],
        crate::swipe_keys::SPACES_KEY => &[
            "switch spaces",
            "change space",
            "next space",
            "previous space",
            "profiles",
            "modifier keys",
            "trackpad gesture",
            "scroll wheel",
        ],
        "remoteScreenKeys" => &[
            "remote screen",
            "command key",
            "windows key",
            "super key",
            "option key",
            "modifier keys",
            "map keys",
            "swap ctrl and cmd",
        ],
        "remoteScreenShareClipboard" => &[
            "remote screen",
            "copy",
            "paste",
            "shared clipboard",
            "universal clipboard",
        ],
        "remoteScreenReverseMouseScroll" => &[
            "remote screen",
            "invert scrolling",
            "scroll direction",
            "natural scrolling",
            "mouse wheel",
        ],
        "remoteScreenReverseTrackpadScroll" => &[
            "remote screen",
            "invert scrolling",
            "scroll direction",
            "natural scrolling",
            "touchpad",
            "magic mouse",
        ],
        _ => &[],
    }
}

/// The old names of a renamed group (a catalog section, by its id), which Settings search
/// matches on each of the group's rows like a title. See [`INTERFACE_SCALE`]'s decision.
pub fn section_search_keywords(section_id: &str) -> &'static [&'static str] {
    match section_id {
        "sidebarTags" => &["sidebar tags"],
        // The one page left of the Interface group, which a search for the group still finds.
        "theming" => &["interface"],
        // Pages of their own until 2026-12-28 (CDXC:Settings in layout.rs).
        "textFonts" => &["text & fonts", "text and fonts"],
        "sizeZoom" => &["size & zoom", "size and zoom"],
        "windowLayout" => &["window and layout"],
        // Terminal's Colors and Text and cursor were Terminal colours (Themes) and Terminal text
        // (Text & Fonts) until 2026-12-27.
        "terminalColours" => &["terminal colours", "terminal colors"],
        "terminalText" => &["terminal text"],
        "terminalBehavior" => &["terminal behavior"],
        "terminalScrolling" => &["terminal scrolling"],
        "dictations" => &["dictation history"],
        "heyGhostex" => &[
            "wake word",
            "always listening",
            "hands free",
            "voice command",
            "pill",
            "screen edge",
            "microphone icon",
            "hide",
            "close",
            "over",
            "send it",
            "send automatically",
            "countdown",
            "stop talking",
        ],
        _ => &[],
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::search_keywords;

    #[test]
    fn islands_and_islands_enabled_share_merged_keywords() {
        let keywords = search_keywords("islandsEnabled");
        assert_eq!(search_keywords("islands"), keywords);
        for expected in [
            "ghostex flow",
            "flow",
            "islands",
            "infinite canvas",
            "canvas",
            "strips",
            "swipe",
            "side by side",
            "classic",
            "extension",
        ] {
            assert!(
                keywords.contains(&expected),
                "missing keyword {expected:?} for islandsEnabled"
            );
        }
        let unique: HashSet<&str> = keywords.iter().copied().collect();
        assert_eq!(
            unique.len(),
            keywords.len(),
            "duplicate keywords in islandsEnabled: {keywords:?}"
        );
    }
}
