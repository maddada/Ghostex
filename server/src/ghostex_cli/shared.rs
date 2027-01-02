pub mod account_login;
pub mod account_login_codex;
pub mod account_login_grok;
pub mod actions;
#[path = "agents/shared.rs"]
pub mod agents;
pub mod args;
pub mod automations;
pub mod built_in_extensions;
mod code_boxes;
pub mod codex_shell;
pub mod computer_code;
pub mod computers;
pub mod connectors;
pub mod connectors_executor;
pub mod connectors_servers;
pub mod connectors_setup;
pub mod flow_limits;
pub mod launchers;
mod look_alikes;
pub mod named_files;
pub mod notify;
pub mod output;
pub mod page;
pub mod rpc;
pub mod selector;
pub mod server_links_cli;
pub mod session_chat_model;
pub mod session_chat_transcript;
pub mod session_groups;
pub mod session_parking;
pub mod sessions;
pub mod sessions_brief;
pub mod settings;
pub mod settings_hotkeys;
pub mod settings_transfer;
pub mod show;
pub mod skills;
pub mod spaceo_heal;
pub mod tailcat_tunnel;
pub mod usage;
#[cfg(unix)]
pub(crate) use visual_options::check_output;
pub mod visual_choice_mix;
pub mod visual_options;
pub mod visual_page_build;
pub mod visual_page_check;
pub mod visual_page_fill;
pub mod visual_page_media;
pub(crate) use visual_page_media::mp4_needs_conversion;
pub mod web;

use rpc::CliResult;

/// Runs `action` with `SIGPIPE` temporarily ignored on Unix and restores the
/// previous disposition on drop (including on panic). Use around writes to a
/// child process's `stdin` pipe that may close early so the caller can handle
/// `BrokenPipe` and fall through instead of terminating the CLI.
pub fn with_sigpipe_ignored<T>(action: impl FnOnce() -> T) -> T {
    #[cfg(unix)]
    struct Guard(libc::sighandler_t);

    #[cfg(unix)]
    impl Drop for Guard {
        fn drop(&mut self) {
            if self.0 != libc::SIG_ERR {
                // SAFETY: Restores the signal disposition returned by `libc::signal`.
                unsafe {
                    libc::signal(libc::SIGPIPE, self.0);
                }
            }
        }
    }

    #[cfg(unix)]
    // SAFETY: Temporarily sets `SIGPIPE` to `SIG_IGN` and saves the prior handler
    // for `Guard::drop`. Callers run on the CLI's single-threaded paths.
    let _guard = Guard(unsafe { libc::signal(libc::SIGPIPE, libc::SIG_IGN) });
    action()
}

/// Commands whose own `-h/--help` handling must not be swallowed by the
/// global help gate.
pub const HELP_GATE_EXCLUDED: &[&str] = &[
    "phone-log",
    "account-login",
    "app",
    "clear-command",
    "compact-command",
    "theme",
    "chief",
    "cleanup",
    "role",
    "security",
    "agent-guide",
    "computer-code",
    "computers",
    "autopilot",
    "help",
    "accounts",
    "agent-cli",
    "agent-hooks",
    "agentbox",
    "agents",
    "app-update",
    "box",
    "shown-command",
    "claude-cloud",
    "gbots",
    "grokbot",
    "cloud",
    "coordinator",
    "lanes",
    "lead",
    "leads",
    "orchestrator",
    "automations",
    "bd",
    "beads",
    "board",
    "browser",
    "browser-use",
    "computer-use",
    "spaceo",
    "cli",
    "editor-daemon",
    "extensions",
    "feedback",
    "f",
    "agents-orchestration",
    "find",
    "generate-title",
    "guide",
    "manage-beads",
    "notify",
    "needs-you",
    "reminder",
    "reminders",
    "messages",
    "question",
    "questions",
    "work",
    "secret",
    "secrets",
    "media",
    "image",
    "visual",
    "h",
    "history",
    "move-codex-session",
    "paired-device-seen",
    "ports",
    "resources",
    "quick-actions",
    "previous-sessions",
    "project-icon",
    "restore-previous-session",
    "import-chats",
    "saved-prompts",
    "acp-agents",
    "session-chat-rpc",
    "server",
    "settings",
    "tailcat",
    "tools",
    "voice",
    "web",
];

/// Whether `ghostex <command> [<subcommand>…] --help` only prints help: the gate in [`dispatch`]
/// does it, or the command was read to look for `--help` before it does anything.
pub(crate) fn only_prints_help(command: &str) -> bool {
    const PRINT_THEIR_OWN: &[&str] = &[
        "agents",
        "needs-you",
        "question",
        "work",
        "coordinator",
        "settings",
        "secret",
    ];
    PRINT_THEIR_OWN.contains(&command)
        || is_known_command(command) && !HELP_GATE_EXCLUDED.contains(&command)
}

/// The Node CLI signals failure by setting process.exitCode inside a few
/// commands (assert-card, wait-for, failed attach) instead of throwing.
/// Commands record that here.
static EXIT_CODE: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(0);

/// `gxserver computer-code`, the same command as `ghostex computer-code`.
pub fn run_computer_code(args: &[String]) -> CliResult<()> {
    computer_code::run(args)
}

pub fn set_exit_code(code: i32) {
    EXIT_CODE.store(code, std::sync::atomic::Ordering::SeqCst);
}

pub fn exit_code() -> i32 {
    EXIT_CODE.load(std::sync::atomic::Ordering::SeqCst)
}

pub fn is_known_command(name: &str) -> bool {
    const NAMES: &[&str] = &[
        "account-login",
        "app",
        "theme",
        "accounts",
        "agent-cli",
        "agent-hooks",
        "agentbox",
        "agents",
        "box",
        "claude-cloud",
        "gbots",
        "grokbot",
        "cloud",
        "coordinator",
        "lanes",
        "lead",
        "leads",
        "orchestrator",
        "role",
        "cleanup",
        "sessions",
        "s",
        "list-sessions",
        "ls",
        "find",
        "f",
        "history",
        "h",
        "android-check",
        "attach",
        "a",
        "resume",
        "r",
        "kill",
        "k",
        "sleep",
        "hold-sessions-awake",
        "hold-session-chat-grid",
        "client-hello",
        "client-view",
        "client-error",
        "wake",
        "focus",
        "floating-editor",
        "fe",
        "floating-monaco-editor",
        "fme",
        "editor-daemon",
        "extensions",
        "acp-host",
        "acp-agents",
        "acp-child-watch",
        "prompt-editor",
        "state",
        "dump-state",
        "open",
        "o",
        "edit",
        "e",
        "terminal",
        "t",
        "create-session",
        "create-agent",
        "run-agent",
        "run-command",
        "run-action",
        "run-in-terminal",
        "quick-actions",
        "click-button",
        "save-command",
        "save-agent",
        "focus-session",
        "acknowledge-session-attention",
        "mark-session-unread",
        "ack-session-attention",
        "focus-group",
        "switch-project",
        "move-project",
        "add-project",
        "group-project",
        "browse-directories",
        "discover-source-control",
        "lookup-repository",
        "clone-repository",
        "remove-project",
        "relocate-project",
        "rename-project",
        "project-icon",
        "project-folder",
        "move-project-folder",
        "restore-recent-project",
        "read-sidebar-project-collections",
        "update-sidebar-project-collections",
        "read-sidebar-spaces",
        "update-sidebar-spaces",
        "read-custom-session-tags",
        "update-custom-session-tags",
        "close-session",
        "restart-session",
        "fork-session",
        "bring-back-fork",
        "reload-session",
        "rename",
        "rename-session",
        "request-session-rename",
        "sleep-session",
        "tag-session",
        "session-groups",
        "create-session-group",
        "rename-session-group",
        "delete-session-group",
        "move-session-to-group",
        "remove-session-from-group",
        "session-note",
        "saved-prompts",
        "previous-sessions",
        "restore-previous-session",
        "import-chats",
        "paired-device-seen",
        "pin-session",
        "park-session",
        "issues",
        "work-mode",
        "workspace",
        "connectors",
        "team",
        "slack",
        "link-session",
        "link",
        "side-chat",
        "delayed-send",
        "close-after-done",
        "send-text",
        "send-enter",
        "send-key",
        "send-message",
        "message",
        "msg",
        "read-text",
        "read-messages",
        "read-thread",
        "search-agent-prompts",
        "read-agent-prompt-text",
        "toggle-agent-prompt-favorite",
        "resolve-agent-prompt-launch",
        "read-session-chat",
        "switch-chat-agent",
        "switch-draft-agent",
        "move-session-to-project",
        "send-session-chat-key",
        "select-session-chat-model",
        "read-session-chat-skills",
        "read-session-chat-files",
        "read-session-files-links",
        "read-session-details",
        "send-session-chat-message",
        "answer-session-chat-prompt",
        "rewind-session-chat",
        "interrupt-session-chat",
        "handoff-session-chat-draft",
        "read-session-chat-queue",
        "session-chat-rpc",
        "queue-session-chat-prompt",
        "update-session-chat-queued-prompt",
        "remove-session-chat-queued-prompt",
        "reorder-session-chat-queue",
        "send-session-chat-queued-prompt",
        "set-session-chat-draft",
        "export-transcript",
        "count-transcript-turns",
        "wait-for-text",
        "rename-command",
        "clear-command",
        "compact-command",
        "set-visible-count",
        "set-view-mode",
        "open-browser",
        "open-browser-pane",
        "browser",
        "browser-use",
        "browser-devtools-mcp",
        "browser-mcp",
        "bd",
        "beads",
        "board",
        "server",
        "tailcat",
        "app-update",
        "shown-command",
        "web",
        "ports",
        "resources",
        "project",
        "projects",
        "tools",
        "computer-code",
        "changes",
        "features",
        "notifications",
        "open-page",
        "phone-log",
        "phones",
        "spaces",
        "computers",
        "chief",
        "autopilot",
        "security",
        "install-browser-skill",
        "install-browser-mcp-skill",
        "install-browser-use-skill",
        "computer-use",
        "spaceo",
        "cli",
        "automations",
        "install-computer-use-skill",
        "install-spaceo-skill",
        "install-cli-skill",
        "agents-orchestration",
        "install-agents-orchestration-skill",
        "manage-beads",
        "install-manage-beads-skill",
        "generate-title",
        "install-generate-title-skill",
        "move-codex-session",
        "install-move-codex-session-skill",
        "docs",
        "guide",
        "agent-guide",
        "agent-sync",
        "feedback",
        "notify",
        "needs-you",
        "reminder",
        "reminders",
        "messages",
        "question",
        "questions",
        "work",
        "secret",
        "secrets",
        "media",
        "image",
        "show",
        "page",
        "visual",
        "install-help-skill",
        "screen",
        "settings",
        "broadcast",
        "toggle-sidebar",
        "assert-card",
        "wait-for",
        "screenshot",
        "debug",
        "logs",
        "hookless-activity",
        "bundle",
        "help",
        "voice",
    ];
    NAMES.contains(&name) || automations::is_automation_command(name)
}
