//! The one line under every Settings page's title that says what the page is for, by the page's
//! rail id (the desktop's `SettingsTabId::id`, the catalog's page ids, `theme` for Themes).
//!
//! CDXC:Settings 2026-11-08 DECISION:
//! User (Q1712 "Page title and line", Q1713 skipped so the proposed lines stand as written): every Settings page shows its title with a one-line intro under it, kept here per page so a new page can't ship without one (`every_rail_page_has_an_intro` in the desktop's settings_modal/model.rs and this crate's tests).
//! SEE-ALSO: apps/desktop/src/app/window/settings_modal/page.rs (the header), apps/mobile/app/src/screens/settings/pages.ts (the phone's lines).

/// `(page id, intro)`, in rail order.
pub const PAGE_INTROS: &[(&str, &str)] = &[
    ("updates", "Your Ghostex version, newer releases, and the tools Ghostex installs for you, such as Hex."),
    ("experience", "How many buttons and details Ghostex shows: Chill, Regular or Advanced, for the whole app or each area. Try one on the preview first; nothing changes until you press Apply."),
    ("chat", "What chats do: the default view, tips on new chats, question cards, Live pages, the Inbox and Read aloud."),
    ("chatBox", "The chat box: its buttons, how it sends, queues and interrupts, and the cards above it, with a preview of every change."),
    ("chatTranscript", "How the chat transcript looks: its width, your messages and the agent's replies, spacing and Quiet View, with a preview of every change."),
    ("sidebarLook", "How the sidebar looks and is laid out: Project or Unified, how sessions are grouped and ordered, its buttons, what each row shows, tooltips and dimming, with a preview of every change."),
    ("sidebar", "What your sessions do: closing and parking them, their hover buttons and titles, their tags, and waking sleeping sessions."),
    ("terminal", "The terminal's width, cursor, scrolling and tab behavior, and the Commands pane."),
    ("theme", "Themes, colours and glass for the whole app, the chat and the terminal, with the terminal's background."),
    ("textFonts", "The app and monospace fonts, the terminal's weight and spacing, and how strong text reads in chat."),
    ("sizeZoom", "How big the sidebar, chat, Files and terminal text are drawn, and the sidebar's and Commands pane's sizes."),
    ("windowLayout", "The window's frame, its buttons, the outline of the active pane, and how panels open and dock."),
    ("broadcastMode", "Hide what is private on screen while you stream, record or take screenshots."),
    ("macPermissions", "What macOS lets Ghostex do on this Mac."),
    ("notifications", "Sounds and alerts when an agent finishes or needs you."),
    ("tools", "Where files, links and dev servers open: in Ghostex, your browser or your editor."),
    ("grokWeb", "The Grok Bot view: the page it opens on and the Grok Bot logins its bar switches between."),
    ("browser", "The Browser view: how agents and links open pages in it, how its pages run, and its sign-ins."),
    ("browserProfiles", "Rename the Browser's profiles, give each an icon, and delete the ones you no longer need."),
    ("system", "What Ghostex does when your computer starts, when idle views sleep, and keeping the computer awake."),
    ("dictation", "Talk instead of typing: the engine that turns speech into text, the hotkey and past recordings."),
    ("voiceAgent", "A spoken conversation about your sessions: its provider, voice, speed and memory."),
    ("freefall", "Say what you want done on your computer and Freefall does it: its models, how it acts and its keys."),
    ("hotkeys", "Every keyboard shortcut in Ghostex, to look up or change."),
    ("agents", "The coding agents Ghostex runs: which are on, their defaults, approvals and resume hooks."),
    ("backgroundModel", "Small, fast model for Ghostex's automatic and on-demand jobs."),
    ("mediaGen", "Image, image-edit, and video generation models, API keys, spending caps, and main computer gallery."),
    ("accounts", "Your agent accounts, their usage, and moving on when one hits a limit."),
    ("boosts", "The pills that ask the agent for a Live page, a chart, a browser run and more: edit what each one tells the agent, or make your own."),
    ("coordinators", "Which agents your coordinators give work to, what they do when usage runs low, and the playbook they follow."),
    ("permissions", "How agents ask before acting, how you approve requests for this computer, and the activity log."),
    ("autopilot", "Keeps your sessions going while you're away, within limits you set, and logs what it did."),
    ("collab", "Share a chat through a link that opens in a browser, and what guests may do in it."),
    ("storage", "See what fills each computer's disk, and clean up what Ghostex leaves behind."),
    ("secrets", "Where Ghostex reads keys from (1Password), and how agents ask you for a secret privately."),
    ("integrations", "What Ghostex adds to your agents and computer: the ghostex CLI, skills, Floating Capture and tools."),
    ("browserUse", "How agents use websites: in your own signed-in Chrome with OpenCode Browse, or in Ghostex's own Browser."),
    ("computerUse", "Manage computer use tools and their permissions."),
    ("grokBot", "Control your agents from xAI's Grok Bot on your phone, with a step-by-step setup."),
    ("remote", "Your computers and phones."),
    ("easyConnect", "The phones and computers that can reach this computer, and connecting another one."),
    ("remoteMachines", "The computers this one connects to: add one, change it or remove it."),
    ("currentMachine", "This computer's name, icon and SSH access."),
    ("tailscale", "Reach this computer over your own tailnet."),
    ("remoteScreen", "See and control this computer's screen from your other devices."),
    ("remoteAdvanced", "The relay, ports, allowed keys and pairing address."),
    ("sync", "Carry Spaces, settings, skills and agents between your computers."),
    ("projects", "Per-project worktree command, docs folders and cloud box choices."),
    ("about", "Your version, links and privacy."),
    ("extensions", "Turn optional built-in features (like Cloud Boxes, Connectors, Workspaces, Actions, and Beads) and extensions on or off. Enabled features with their own settings appear in the Settings sidebar."),
    ("workspaces", "Separate setups for work and personal projects, each with its colour, Claude account and keys."),
    ("cloudBoxes", "Run agents in cloud sandboxes: where they run, the monthly cap and your boxes."),
    ("connectors", "Let agents use your other apps' accounts, with your say on anything that changes something."),
    ("actions", "Buttons that run a command or open a page, for every project or just one."),
    ("openTargets", "The editors and apps a project or file can open in."),
    ("beads", "How the Beads view opens, how board cards show status, and default ticket key and directory for projects."),
    ("osIntegration", "Make Ghostex the default app for files and links, and check that it worked."),
    ("debugging", "Debug controls and diagnostic logs, for tracking down a problem."),
];

/// The intro of the page with rail id `id`.
pub fn page_intro(id: &str) -> Option<&'static str> {
    PAGE_INTROS
        .iter()
        .find(|(page, _)| *page == id)
        .map(|(_, intro)| *intro)
}
