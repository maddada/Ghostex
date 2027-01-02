//! What every Settings page is for, behind the (i) after its title, by the page's
//! rail id (the desktop's `SettingsTabId::id`, the catalog's page ids, `theme` for Themes).
//!
//! CDXC:Settings 2026-11-08 DECISION:
//! User (Q1712 "Page title and line", Q1713 skipped so the proposed lines stand as written): every Settings page shows its title with a one-line intro under it, kept here per page so a new page can't ship without one (`every_rail_page_has_an_intro` in the desktop's settings_modal/model.rs and this crate's tests). Since 2027-01-02 the line is behind an (i) after the title (the decision in the desktop's settings_modal/fields/info.rs).
//! SEE-ALSO: apps/desktop/src/app/window/settings_modal/page.rs (the header), apps/mobile/app/src/screens/settings/pages.ts (the phone's lines).

/// `(page id, intro)`, in rail order.
pub const PAGE_INTROS: &[(&str, &str)] = &[
    ("updates", "Your Ghostex version, newer releases, and the tools Ghostex installs for you, such as Hex. Kept current with Ghostex, not listed here: agent hooks and plugins, bundled skills and connectors."),
    ("experience", "Language, text and size, and what happens when your computer starts."),
    ("chat", "What chats do: the default view, tips on new chats, question cards, Live pages, the Inbox and Read aloud."),
    ("chatBox", "The chat box: its buttons, how it sends, queues and interrupts, and the cards above it, with a preview of every change."),
    ("chatTranscript", "How the chat transcript looks: its width, your messages and the agent's replies, spacing and Quiet View, with a preview of every change."),
    ("sidebarLook", "How the sidebar looks and is laid out: Project or Unified, how sessions are grouped and ordered, its buttons, what each row shows, tooltips and dimming, with a preview of every change."),
    ("sidebar", "What your sessions do: closing and parking them, their hover buttons and titles, their tags, and waking sleeping sessions."),
    ("terminal", "The terminal's font, size and cursor. Its colors, background, spacing, scrolling and the Commands pane are under Power User Flags."),
    ("theme", "Themes, colours and glass for the whole app and the chat."),
    ("flow", "Turn on Ghostex Flow, with your chats, terminals and web pages side by side, and choose how you move around it."),
    ("broadcastMode", "Hide what is private on screen while you stream, record or take screenshots."),
    ("macPermissions", "What macOS lets Ghostex do on this Mac."),
    ("notifications", "Sounds and alerts when an agent finishes or needs you."),
    ("tools", "Where files, links and dev servers open: in Ghostex, your browser or your editor."),
    ("grokWeb", "The Grok Bot view: the page it opens on. Its logins are in Settings > Accounts."),
    ("browser", "The Browser view: how agents and links open pages in it, how its pages run, its sign-ins and its profiles."),
    ("system", "Guarding the computer's memory, when idle views sleep, and keeping the computer awake."),
    ("dictation", "Talk instead of typing: the engine that turns speech into text, the hotkey and past recordings."),
    ("voiceAgent", "A spoken conversation about your sessions: its provider, voice, speed and memory."),
    ("freefall", "Say what you want done on your computer and Freefall does it: its models, how it acts and its keys."),
    ("gxAir", "How Bots mode looks and behaves: project pictures, where Live pages open, and when quiet projects archive."),
    ("hotkeys", "Every keyboard shortcut in Ghostex, to look up or change."),
    ("agents", "The agents your chats run on, and how each one starts."),
    ("backgroundModel", "Small, fast model for Ghostex's automatic and on-demand jobs."),
    ("mediaGen", "Make pictures, videos and sounds yourself, or let your agents make them."),
    ("accounts", "Your agent accounts, their usage, and moving on when one hits a limit."),
    ("boosts", "The pills that ask the agent for a Live page, a chart, a browser run and more: edit what each one tells the agent, or make your own."),
    ("coordinators", "Which agents your coordinators give work to, what they do when usage runs low, and the playbook they follow."),
    ("permissions", "What agents may do without you, what they did, and what always asks you."),
    ("autopilot", "Keeps your sessions going while you're away, within limits you set, and logs what it did."),
    ("collab", "Share a chat through a link that opens in a browser, and what guests may do in it."),
    ("sharing", "Share a Live page or a local port through a link: how links are made, when they end, and the ones open now."),
    ("storage", "See what fills each computer's disk, and clean up what Ghostex leaves behind."),
    ("secrets", "Where Ghostex reads keys from (1Password), and how agents ask you for a secret privately."),
    ("integrations", "What Ghostex adds to your agents and computer: the ghostex CLI, skills, Floating Capture and tools."),
    ("browserUse", "How agents use websites: in your own signed-in Chrome with OpenCode Browse, or in Ghostex's own Browser."),
    ("computerUse", "Manage computer use tools and their permissions."),
    ("grokBot", "Control your agents from xAI's Grok Bot on your phone, with a step-by-step setup."),
    ("remote", "Click a computer to change its name, icon or settings."),
    ("easyConnect", "How your phones and other computers reach this one. Easy Connect is enough for most people."),
    ("remoteScreen", "See and control this computer's screen from your other devices."),
    ("outsideApps", "Ask Claude, Grok Bot and other apps about your chats, or let them send messages and start chats."),
    ("sync", "Carry Spaces, settings, skills and agents between your computers."),
    ("projects", "How each project is set up, and what they all share."),
    ("about", "Your version, links and privacy."),
    ("extensions", "Turn built-in features and extensions on or off."),
    ("workspaces", "Each workspace has its own projects, Spaces, Linear key, agent instructions, Claude and Codex accounts and browser sign-ins. Switch workspaces with the button left of your Spaces; each window shows one workspace."),
    ("cloudBoxes", "Let heavy work run on computers in the cloud, and see what it costs."),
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
