pub(crate) mod account_login;
mod account_login_codex;
mod accounts;
mod accounts_hub;
mod accounts_hub_setup;
pub mod acp_agents;
pub mod actions;
mod agent_cli;
mod agent_controls;
mod agent_guide;
mod agent_hooks;
pub mod agent_sync;
mod agentbox_cli;
mod agents;
mod app_restart;
pub mod app_update;
pub mod args;
pub mod attach;
pub mod automations;
mod autopilot;
pub mod board;
mod box_cli;
mod broadcast;
pub mod browser_mcp;
mod built_in_extensions;
mod chief;
mod claude_cloud_cli;
mod cleanup;
mod clear_command;
mod cloud_attach;
mod cloud_cli;
mod codex_shell;
mod compact_command;
mod computer_code;
mod computers;
mod connectors;
mod connectors_executor;
mod connectors_mcp;
mod connectors_servers;
mod connectors_setup;
mod coordinator;
mod debug;
mod device_checks;
pub mod diagnostics;
mod docs;
pub mod editors;
pub mod extension_panel;
pub mod extensions;
mod extensions_builtin;
mod feedback;
mod flow_limits;
pub(crate) mod free_computers;
mod gbots_api_cli;
mod gbots_cli;
mod gbots_computer_cli;
mod gbots_day_watch_cli;
mod gbots_department_cli;
mod gbots_look_cli;
mod gbots_main_cli;
mod gbots_memory_cli;
mod gbots_problem_cli;
mod gbots_routine_cli;
mod gbots_team_cli;
mod gbots_voice_cli;
mod ghostex_app;
mod ghostex_tools;
mod ghostex_tools_mcp;
mod grokbot_cli;
pub mod guide;
mod help_ask;
mod hidden_input;
mod hookless_activity;
mod image_peek;
mod import_chats;
mod lanes;
pub mod launchers;
mod lead;
mod mcp_stdio;
mod media;
mod message;
mod move_project_folder;
mod named_files;
mod needs_you;
pub mod notify;
pub mod output;
mod page;
pub mod paired_device;
pub mod picker;
mod port_web_metadata;
pub mod ports;
mod previous_sessions;
mod project_folders;
mod project_status;
mod projects;
mod question;
mod reminders;
pub mod resources;
mod role;
pub mod rpc;
mod run_in_terminal;
pub mod saved_prompts;
mod screen;
mod secret;
mod security;
pub mod selector;
mod server_links_cli;
mod session_chat_model;
mod session_chat_rpc;
pub(crate) mod session_chat_transcript;
mod session_groups;
mod session_links;
mod session_parking;
pub mod sessions;
mod sessions_brief;
pub mod settings;
mod settings_hotkeys;
mod settings_transfer;
mod show;
mod shown_command;
mod side_chats;
pub mod skills;
mod spaceo_heal;
pub mod tailcat;
pub mod tailcat_tunnel;
mod task_wait;
mod team;
mod team_slack;
mod theme_cli;
pub mod usage;
mod visual;
#[cfg(unix)]
pub(crate) use visual::check_output;
mod visual_choice_mix;
mod visual_export;
mod visual_guide;
mod visual_page_build;
pub(crate) mod visual_page_check;
mod visual_page_fill;
mod visual_page_media;
pub(crate) use visual_page_media::mp4_needs_conversion;
mod voice;
pub mod wait;
pub mod web;
mod work;
mod work_mode;
mod workspace;

use rpc::{CliError, CliResult};

/*
CDXC:Cli 2026-07-13:
Rust replacement for scripts/ghostex-cli.mjs. The dispatch table, bare-`ghostex`
desktop launch, VS Code-style bare-path open, help gating, and the JSON error
shape (`{ error, ok: false }` + exit 1 when --json) are preserved verbatim so
every existing consumer (skills, agents, React Native Android automation, remote hosts)
sees identical behavior after the Node CLI deletion.
*/

pub fn run() -> i32 {
    reset_sigpipe();
    // Started by Codex Swap as its Codex during a Settings login (account_login_codex.rs).
    if let Some(code) = account_login_codex::shim() {
        return code;
    }
    let argv: Vec<String> = std::env::args().skip(1).collect();
    if argv.first().map(String::as_str)
        == Some(crate::acp::claude_session_start_hook::NATIVE_CLAUDE_SESSION_START_COMMAND)
    {
        let _ = crate::acp::claude_session_start_hook::run();
        return 0;
    }
    adopt_caller_session_from_process_tree();
    if let Some(warning) = crate::paths::migrate_legacy_storage() {
        eprintln!("{warning}");
    }
    let result = codex_shell::check_address(&argv).and_then(|()| dispatch(&argv));
    rpc::stop_all_gxserver_tunnels();
    match result {
        Ok(code) => code,
        Err(error) => {
            let message = error.to_string();
            if output::cli_args_want_json(&argv) {
                output::print_json(&serde_json::json!({ "error": message, "ok": false }));
            } else {
                eprintln!("{message}");
            }
            1
        }
    }
}

/// Restore the default Unix SIGPIPE disposition so piping CLI output into a
/// downstream consumer that closes stdout early (such as `head`, `grep -q`, or
/// `sed -q`) exits cleanly instead of panicking with `Broken pipe (os error 32)`.
/// Only `ghostex_cli::run()` calls this (covering both the `ghostex` binary and
/// `gxserver` invoked via a `ghostex`/`gx` link); the `gxserver` daemon never
/// calls it and keeps Rust's default `SIG_IGN`.
#[cfg(unix)]
fn reset_sigpipe() {
    // SAFETY: Restoring `SIGPIPE` to `SIG_DFL` before any threads start is
    // standard POSIX process initialization with no custom signal handler.
    unsafe {
        libc::signal(libc::SIGPIPE, libc::SIG_DFL);
    }
}

#[cfg(not(unix))]
fn reset_sigpipe() {}

/// Runs `action` with `SIGPIPE` temporarily ignored on Unix and restores the
/// previous disposition on drop (including on panic). Use around writes to a
/// child process's `stdin` pipe that may close early so the caller can handle
/// `BrokenPipe` and fall through instead of terminating the CLI.
pub(super) fn with_sigpipe_ignored<T>(action: impl FnOnce() -> T) -> T {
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

/// CDXC:AgentSandbox 2026-11-18 WHY:
/// GitHub #669: a Codex whose environment policy hides Ghostex's variables
/// (`[shell_environment_policy] inherit = "core"`) ran `ghostex needs-you add` and `ghostex secret
/// request` with no session, though 11.10.0 had taught `agents whoami` and `agents send` to find it
/// from the process tree (#655). Every command that resolves its own session reads
/// `GHOSTEX_GLOBAL_SESSION_REF` first, so the lookup runs once here, before any command, whenever
/// the session variables or the session's token are missing. With no session variable set, the
/// `zmx run` pane above the Codex or Empryo process that ran this command names the session (also
/// when the command kept its token). With one set but no token (a Codex that drops only `*TOKEN*`
/// variables), the pane must be that same session. When the token is missing, that agent process's
/// own environment gives the session's `gxs_` token, so every command from such a Codex speaks as
/// its session, as one from an ordinary pane does (agent_hooks/ancestor_session.rs). A plain
/// terminal has no such pane above it and is left alone, on the token file.
/// SEE-ALSO: server/src/ghostex_cli/rpc.rs `caller_session_from_env`, `read_local_gxserver_auth_token`.
fn adopt_caller_session_from_process_tree() {
    crate::agent_hooks::adopt_ancestor_session_for_cli();
}

/// Commands whose own `-h/--help` handling must not be swallowed by the
/// global help gate.
const HELP_GATE_EXCLUDED: &[&str] = &[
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
        "work",
        "coordinator",
        "settings",
        "secret",
    ];
    PRINT_THEIR_OWN.contains(&command)
        || is_known_command(command) && !HELP_GATE_EXCLUDED.contains(&command)
}

/// The command whose help `-h`/`--help` further along asks for, when that command reads the flag
/// only right after its name (`server restart --help`).
///
/// CDXC:Cli 2026-12-24 DECISION: User: "with --help or -h, nothing may act". `ghostex server restart --help` restarted the live server and `ghostex app-update restart --help` the app, because a group left out of the help gate looked for the flag only in its first word. A group added to `HELP_GATE_EXCLUDED` either looks for it in all its words itself or is listed here.
fn help_further_along(command: &str, args: &[String]) -> Option<Vec<String>> {
    let (verb, rest) = args.split_first()?;
    if verb == "--" || verb.starts_with('-') && command != "notify" {
        return None;
    }
    if !args::asks_for_help(rest) {
        return None;
    }
    let own = match command {
        "agent-guide" | "app-update" | "board" | "box" | "notify" | "shown-command" | "tailcat" => {
            None
        }
        // gxserver prints these two's own help.
        "server" if !matches!(verb.as_str(), "agent-skills" | "computer-code") => None,
        "extensions" if matches!(verb.as_str(), "panel" | "message") => Some(verb.clone()),
        "extensions" if !matches!(verb.as_str(), "builtin" | "built-in") => None,
        "visual" if verb == "export" => None,
        _ => return None,
    };
    Some(own.into_iter().chain(["--help".to_string()]).collect())
}

fn dispatch(argv: &[String]) -> CliResult<i32> {
    if argv.is_empty() {
        launchers::ghostex_desktop_command()?;
        return Ok(exit_code());
    }
    let command_name = argv[0].as_str();
    let args: Vec<String> = argv[1..].to_vec();
    if command_name == "-h" || command_name == "--help" {
        println!("{}", usage::usage());
        return Ok(0);
    }
    if matches!(command_name, "version" | "--version" | "-v" | "-V") {
        println!("ghostex {}", crate::constants::GXSERVER_VERSION);
        return Ok(0);
    }
    // A Linux desktop entry runs this CLI with the link a click opened (CDXC:OsIntegration
    // 2026-10-31 in apps/desktop/src/session_link_handoff.rs).
    #[cfg(target_os = "linux")]
    if ghostex_gx_protocol::is_session_link_route(command_name)
        || ghostex_gx_protocol::is_terminal_link_route(command_name)
    {
        launchers::open_session_link_command(command_name)?;
        return Ok(exit_code());
    }
    // The agent-side chat channels (Pi, OMP, OpenCode, dsh) are JavaScript and cannot read a
    // listener's owner, so they ask here before each request that carries the gxserver token:
    // exit 3 with the refusal when another account holds that port (ghostex_paths::loopback_owner).
    // Hidden: not a user command.
    if command_name == "loopback-owner-check" {
        return Ok(
            match args
                .first()
                .map(|url| ghostex_paths::loopback_owner::check_url(url))
            {
                Some(Err(foreign)) => {
                    eprintln!("{foreign}");
                    3
                }
                _ => 0,
            },
        );
    }
    // The child's flags belong to it, including --help and --computer.
    if command_name == "wait" {
        task_wait::run(&args)?;
        return Ok(exit_code());
    }
    if !is_known_command(command_name) {
        if launchers::is_existing_bare_path_argument(command_name) {
            actions::run_bridge_action(
                "openPaths",
                actions::Parser::OpenPaths,
                actions::BridgeOptions {
                    fail_on_not_ok: true,
                    assert_ok: false,
                },
                argv,
            )?;
            return Ok(exit_code());
        }
        return Err(CliError::Other(format!(
            "Unknown command: {command_name}\n\n{}",
            usage::usage()
        )));
    }
    if automations::is_automation_command(command_name)
        && args.iter().any(|arg| arg == "-h" || arg == "--help")
    {
        println!("{}", usage::automations_usage());
        return Ok(0);
    }
    if !HELP_GATE_EXCLUDED.contains(&command_name)
        && args.iter().any(|arg| arg == "-h" || arg == "--help")
    {
        println!("{}", usage::command_usage(command_name));
        return Ok(0);
    }
    let mut args = args;
    args::spell_out_help(&mut args);
    if let Some(help) = help_further_along(command_name, &args) {
        run_command(command_name, &help)?;
        return Ok(exit_code());
    }
    run_command(command_name, &args)
        .map_err(|error| computers::point_to_session_on_another_computer(&args, error))?;
    Ok(exit_code())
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

fn exit_code() -> i32 {
    EXIT_CODE.load(std::sync::atomic::Ordering::SeqCst)
}

fn is_known_command(name: &str) -> bool {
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

fn run_command(name: &str, args: &[String]) -> CliResult<()> {
    let routed = computers::args_for_session_on_another_computer(name, args);
    let args: &[String] = routed.as_deref().unwrap_or(args);
    use actions::{
        run_bridge_action, run_message_bridge_action, run_resolved_session_bridge_action,
        BridgeOptions, Parser,
    };
    let plain = BridgeOptions {
        fail_on_not_ok: false,
        assert_ok: false,
    };
    let fail_on_not_ok = BridgeOptions {
        fail_on_not_ok: true,
        assert_ok: false,
    };
    let assert_ok = BridgeOptions {
        fail_on_not_ok: false,
        assert_ok: true,
    };
    match name {
        "account-login" => account_login::run(args),
        "accounts" => accounts::run(args),
        "agent-cli" => agent_cli::run(args),
        "agent-hooks" => agent_hooks::run(args),
        "agentbox" => {
            require_built_in(ghostex_settings_catalog::built_in_extensions::CLOUD_BOXES)?;
            agentbox_cli::run(args)
        }
        "agents" => agents::run(args),
        "lanes" => lanes::run(args),
        "lead" | "leads" => lead::run(args),
        "computer-code" => computer_code::run(args),
        "changes" => agent_controls::changes(args),
        "features" => agent_controls::features(args),
        "notifications" => agent_controls::notifications(args),
        "open-page" => agent_controls::open_page(args),
        "phones" => agent_controls::phones(args),
        "spaces" => agent_controls::spaces(args),
        "computers" => computers::run(args),
        "project" => project_status::run(args),
        "projects" => projects::run(args),
        "tools" => ghostex_tools::run(args),
        "chief" => chief::run(args),
        "cleanup" => cleanup::run(args),
        "role" => role::run(args),
        "autopilot" => autopilot::autopilot_command(args),
        "security" => security::run(args),
        "box" => box_cli::run(args),
        "claude-cloud" => claude_cloud_cli::run(args),
        "gbots" => gbots_cli::run(args),
        "app" => ghostex_app::app_command(args),
        "grokbot" => grokbot_cli::run(args),
        "cloud" => cloud_cli::run(args),
        // CDXC:Coordinators 2026-10-28 DECISION: user renamed Orchestrator back to Coordinator and made `coordinator` the real command group; `orchestrator` stays as an alias (see ghostex_cli/coordinator/command.rs).
        "coordinator" | "orchestrator" => coordinator::run(args),
        "sessions" | "s" | "list-sessions" | "ls" => sessions::sessions_command(args),
        "find" | "f" => launchers::zehn_search_command(args),
        "history" | "h" => launchers::history_command(args),
        "android-check" => diagnostics::android_check_command(args),
        "attach" | "a" | "resume" | "r" => attach::attach_session_command(args),
        "kill" | "k" => {
            wait::session_action_command("closeSession", "killed", &serde_json::json!({}), args)
        }
        "sleep" => wait::session_action_command(
            "sleepSession",
            "slept",
            &serde_json::json!({ "sleeping": true }),
            args,
        ),
        "wake" => wait::session_action_command(
            "sleepSession",
            "woke",
            &serde_json::json!({ "sleeping": false }),
            args,
        ),
        "focus" => wait::focus_smart_session_command(args),
        "floating-editor" | "fe" => editors::floating_editor_command(args),
        "floating-monaco-editor" | "fme" => editors::floating_monaco_editor_command(args),
        "editor-daemon" => editors::editor_daemon_command(args),
        "extensions" => extensions::extensions_command(args),
        "acp-host" => {
            let code = crate::acp::host::run(args);
            if code == 0 {
                Ok(())
            } else {
                std::process::exit(code);
            }
        }
        "acp-child-watch" => {
            let code = crate::acp::run_watcher_command(args);
            if code == 0 {
                Ok(())
            } else {
                std::process::exit(code);
            }
        }
        "prompt-editor" => editors::prompt_editor_command(args),
        "state" => run_bridge_action("state", Parser::None, plain, args),
        "dump-state" => run_bridge_action("dumpState", Parser::None, plain, args),
        "open" | "o" => run_bridge_action("openPaths", Parser::OpenPaths, fail_on_not_ok, args),
        "edit" | "e" => run_bridge_action("openPaths", Parser::EditPaths, fail_on_not_ok, args),
        "terminal" | "t" => run_bridge_action(
            "createQuickTerminal",
            Parser::QuickTerminal,
            fail_on_not_ok,
            args,
        ),
        "create-session" => {
            run_bridge_action("createSession", Parser::CreateSession, fail_on_not_ok, args)
        }
        "create-agent" => run_bridge_action("createAgentSession", Parser::Agent, plain, args),
        "run-agent" => run_bridge_action("runAgent", Parser::Agent, plain, args),
        "run-command" => {
            require_actions()?;
            run_bridge_action("runCommand", Parser::CommandButton, plain, args)
        }
        "run-action" => {
            require_actions()?;
            sessions::run_quick_action_command(args)
        }
        "run-in-terminal" => run_in_terminal::run_in_terminal_command(args),
        "quick-actions" => quick_actions_command(args),
        "click-button" => {
            // `click-button command <id>` runs an Action; `click-button agent <id>` does not.
            if args.first().map(String::as_str) == Some("command") {
                require_actions()?;
            }
            run_bridge_action("clickButton", Parser::ClickButton, plain, args)
        }
        "save-command" => {
            require_actions()?;
            run_bridge_action("saveCommand", Parser::SaveCommand, fail_on_not_ok, args)
        }
        "save-agent" => run_bridge_action("saveAgent", Parser::SaveAgent, fail_on_not_ok, args),
        "focus-session" => run_bridge_action("focusSession", Parser::SessionSelector, plain, args),
        "acknowledge-session-attention" | "ack-session-attention" => run_bridge_action(
            "acknowledgeSessionAttention",
            Parser::SessionSelector,
            plain,
            args,
        ),
        "mark-session-unread" => {
            run_bridge_action("markSessionUnread", Parser::SessionSelector, plain, args)
        }
        "focus-group" => run_bridge_action("focusGroup", Parser::Group, plain, args),
        "switch-project" => run_bridge_action("switchProject", Parser::Project, plain, args),
        "move-project" => {
            run_bridge_action("moveProject", Parser::ProjectMove, fail_on_not_ok, args)
        }
        "add-project" => run_bridge_action("addProject", Parser::ProjectPath, plain, args),
        "group-project" => run_bridge_action(
            "assignProjectToSidebarCollection",
            Parser::ProjectCollection,
            fail_on_not_ok,
            args,
        ),
        /*
        CDXC:AddProject 2026-07-30:
        The Add Project flow's four gxserver reads/writes are exposed as CLI
        verbs so Ghostex mobile can run the same daemon-owned logic over SSH
        that gpui and the web app reach over the wire protocol.
        */
        "browse-directories" => run_bridge_action(
            "browseDirectories",
            Parser::BrowseDirectories,
            fail_on_not_ok,
            args,
        ),
        "discover-source-control" => {
            run_bridge_action("discoverSourceControl", Parser::None, fail_on_not_ok, args)
        }
        "lookup-repository" => run_bridge_action(
            "lookupRepository",
            Parser::LookupRepository,
            fail_on_not_ok,
            args,
        ),
        "clone-repository" => run_bridge_action(
            "cloneRepository",
            Parser::CloneRepository,
            fail_on_not_ok,
            args,
        ),
        "remove-project" => {
            run_bridge_action("removeProject", Parser::Project, fail_on_not_ok, args)
        }
        // A project whose folder is missing pointed at where it is now, its sessions moved with it
        // (the phone's Use on a missing folder's sheet; server/src/project_folder_problem.rs).
        "relocate-project" => {
            run_bridge_action("relocateProject", Parser::Project, fail_on_not_ok, args)
        }
        "rename-project" => actions::run_rename_project(args),
        "project-folder" => project_folders::run(args),
        "move-project-folder" => move_project_folder::run(args),
        "restore-recent-project" => run_bridge_action(
            "restoreRecentProject",
            Parser::Project,
            fail_on_not_ok,
            args,
        ),
        "read-sidebar-project-collections" => run_bridge_action(
            "readSidebarProjectCollections",
            Parser::None,
            fail_on_not_ok,
            args,
        ),
        "update-sidebar-project-collections" => run_bridge_action(
            "updateSidebarProjectCollections",
            Parser::SidebarProjectCollectionsState,
            fail_on_not_ok,
            args,
        ),
        "read-sidebar-spaces" => {
            require_spaces()?;
            run_bridge_action("readSidebarSpaces", Parser::None, fail_on_not_ok, args)
        }
        "update-sidebar-spaces" => {
            require_spaces()?;
            run_bridge_action(
                "updateSidebarSpaces",
                Parser::SidebarSpacesState,
                fail_on_not_ok,
                args,
            )
        }
        "read-custom-session-tags" => {
            run_bridge_action("readCustomSessionTags", Parser::None, fail_on_not_ok, args)
        }
        "update-custom-session-tags" => run_bridge_action(
            "updateCustomSessionTags",
            Parser::CustomSessionTagsState,
            fail_on_not_ok,
            args,
        ),
        "close-session" => run_bridge_action("closeSession", Parser::SessionSelector, plain, args),
        "restart-session" => {
            run_bridge_action("restartSession", Parser::SessionSelector, plain, args)
        }
        "fork-session" => wait::fork_session_command(args),
        "reload-session" => {
            run_bridge_action("fullReloadSession", Parser::SessionSelector, plain, args)
        }
        "rename-session" => {
            run_bridge_action("renameSession", Parser::Rename, fail_on_not_ok, args)
        }
        /*
        CDXC:Mobile 2026-08-01:
        Agent-aware rename for clients that only reach gxserver through this
        CLI (Ghostex mobile over SSH). `rename-session` writes the title with
        updateSession; this verb goes through the agent rename request so the
        caller learns `shouldSendAgentRenameCommand` and can stage `/rename`
        into the agent TUI exactly like the desktop and web chat surfaces.
        */
        "request-session-rename" => run_bridge_action(
            "requestSessionRename",
            Parser::RenameRequest,
            fail_on_not_ok,
            args,
        ),
        /*
        CDXC:KeepAwake 2026-08-19:
        Ghostex mobile has no HTTP path to gxserver, so the keep-awake lease is a
        CLI verb it SSH-execs on a timer while its attached tabs are on screen.
        */
        "hold-sessions-awake" => run_bridge_action(
            "holdSessionsAwake",
            Parser::KeepSessionsAwake,
            fail_on_not_ok,
            args,
        ),
        // The chat grid claim lease (`session_chat_grid_claim.rs`), with the keep-awake verb's flags.
        "hold-session-chat-grid" => run_bridge_action(
            "holdSessionChatGrid",
            Parser::KeepSessionsAwake,
            fail_on_not_ok,
            args,
        ),
        /*
        CDXC:Telemetry 2026-09-03:
        The mobile app's analytics hello. The phone reaches gxserver only through
        this CLI over SSH, so its "I connected, on this OS, at this version" ping
        is a verb rather than the loopback POST the desktop makes. It is
        fire-and-forget on the phone side and never fails the caller: the daemon
        validates the body against the closed taxonomy and drops what it does not
        recognise.
        */
        "client-hello" => run_bridge_action("recordClientEvent", Parser::ClientHello, plain, args),
        // CDXC:Telemetry 2026-10-27: the phone's screen-opened ping, the hello's sibling.
        "client-view" => run_bridge_action("recordClientEvent", Parser::ClientView, plain, args),
        // CDXC:Telemetry 2026-12-06: the phone's connection-failure ping, the view ping's sibling.
        "client-error" => run_bridge_action("recordClientEvent", Parser::ClientError, plain, args),
        "sleep-session" => run_bridge_action(
            "sleepSession",
            Parser::SessionBoolean("sleeping"),
            plain,
            args,
        ),
        "tag-session" => run_bridge_action("tagSession", Parser::SessionTag, plain, args),
        "session-groups"
        | "create-session-group"
        | "rename-session-group"
        | "delete-session-group"
        | "move-session-to-group"
        | "remove-session-from-group" => session_groups::session_groups_command(name, args),
        /*
        CDXC:SessionNotes 2026-08-24:
        Clients that reach gxserver only through this CLI (Ghostex mobile over
        SSH) read and write the per-conversation note here. `read` and `save`
        are explicit subactions so the note text can never be mistaken for a
        session selector; with neither, the presence of `--note` decides.
        */
        "session-note" => {
            require_built_in(ghostex_settings_catalog::built_in_extensions::SESSION_NOTES)?;
            let (action, parser, rest): (&str, Parser, &[String]) =
                match args.first().map(String::as_str) {
                    Some("read") => ("readSessionAgentNote", Parser::SessionSelector, &args[1..]),
                    Some("save") => ("saveSessionAgentNote", Parser::SessionNote, &args[1..]),
                    _ if args
                        .iter()
                        .any(|arg| arg == "--note" || arg.starts_with("--note=")) =>
                    {
                        ("saveSessionAgentNote", Parser::SessionNote, args)
                    }
                    _ => ("readSessionAgentNote", Parser::SessionSelector, args),
                };
            run_bridge_action(action, parser, fail_on_not_ok, rest)
        }
        "saved-prompts" => saved_prompts::saved_prompts_command(args),
        "acp-agents" => acp_agents::acp_agents_command(args),
        "previous-sessions" => previous_sessions::previous_sessions_command(args),
        "restore-previous-session" => previous_sessions::restore_previous_session_command(args),
        "import-chats" => import_chats::run(args),
        "paired-device-seen" => paired_device::paired_device_seen_command(args),
        "pin-session" => {
            run_bridge_action("pinSession", Parser::SessionBoolean("pinned"), plain, args)
        }
        "park-session" => run_bridge_action(
            "parkSession",
            Parser::SessionBoolean("parked"),
            fail_on_not_ok,
            args,
        ),
        // CDXC:WorkMode 2026-10-24 DECISION: User: Work mode is renamed "Issues Workflow"; `ghostex issues …` is its name in help and `ghostex work-mode …` keeps working as an alias, because older skills and scripts call it. Neither needs Workspaces any more.
        "issues" | "work-mode" => work_mode::work_mode_command(args),
        "workspace" => {
            require_built_in(ghostex_settings_catalog::built_in_extensions::WORKSPACES)?;
            workspace::workspace_command(args)
        }
        "connectors" => {
            // Sessions start `connectors mcp` themselves; while Connectors is off it lists no tools.
            if args.first().map(String::as_str) != Some("mcp") {
                connectors::require_connectors()?;
            }
            connectors::connectors_command(args)
        }
        "team" => {
            require_built_in(ghostex_settings_catalog::built_in_extensions::WORKSPACES)?;
            team::team_command(args)
        }
        "slack" => {
            require_built_in(ghostex_settings_catalog::built_in_extensions::WORKSPACES)?;
            team_slack::slack_command(args)
        }
        "link-session" => work_mode::link_session_command(args),
        "link" => session_links::link_command(args),
        "side-chat" => side_chats::side_chat_command(args),
        "delayed-send" => {
            // `--cancel` clears the armed automation; otherwise the parser
            // accepts the timer and both agent-completion trigger modes.
            // A new one needs the Delayed Send Staff pick on; cancelling never does
            // (CDXC:DelayedSend 2026-11-28, server/src/delayed_actions_feature.rs).
            if args.iter().any(|arg| arg == "--cancel") {
                run_bridge_action("cancelDelayedSend", Parser::SessionSelector, plain, args)
            } else {
                if !built_in_extensions::built_in_extension_enabled(
                    ghostex_settings_catalog::built_in_extensions::DELAYED_SEND,
                ) {
                    return Err(CliError::Other(
                        crate::delayed_actions_feature::delayed_send_off_message(),
                    ));
                }
                run_bridge_action("scheduleDelayedSend", Parser::DelayedSend, plain, args)
            }
        }
        "close-after-done" => {
            run_bridge_action("toggleCloseAfterDone", Parser::SessionSelector, plain, args)
        }
        "send-text" => {
            run_resolved_session_bridge_action("sendText", Parser::SendText, plain, args)
        }
        "send-enter" => {
            run_resolved_session_bridge_action("sendEnter", Parser::SessionSelector, plain, args)
        }
        "send-key" => run_resolved_session_bridge_action("sendKey", Parser::SendKey, plain, args),
        // `message show|list` reads the user's numbered messages (message.rs); any other
        // `message <selector> <text>` stays the older alias of send-message.
        "message" | "messages" if message::is_message_read(args) => message::message_command(args),
        "messages" => message::message_command(args),
        // `question show Q12` reads one question whole (question.rs).
        "question" | "questions" => question::question_command(args),
        "send-message" | "message" | "msg" => wait::send_message_command(args),
        "read-text" | "read-messages" | "read-thread" => wait::read_session_text_command(args),
        /*
        CDXC:Mobile 2026-07-31:
        Session Chat over SSH for Ghostex mobile: the chat endpoints as CLI
        verbs, mirroring the Add Project pattern. read-session-chat carries
        the --wait-ms/--fingerprint long-poll pair for transcript tailing
        without an /api/events socket.
        */
        /*
        CDXC:PromptSearch 2026-08-20:
        Find over SSH for Ghostex mobile: the four Find endpoints as CLI verbs,
        mirroring the Session Chat pattern above. Rows are addressed by their
        stable `--key`, so a phone can act on a result it listed minutes ago.
        */
        "search-agent-prompts" => {
            run_bridge_action("searchAgentPrompts", Parser::AgentPromptSearch, plain, args)
        }
        "read-agent-prompt-text" => run_bridge_action(
            "readAgentPromptText",
            Parser::AgentPromptRef,
            fail_on_not_ok,
            args,
        ),
        "toggle-agent-prompt-favorite" => run_bridge_action(
            "toggleAgentPromptFavorite",
            Parser::AgentPromptRef,
            fail_on_not_ok,
            args,
        ),
        "resolve-agent-prompt-launch" => run_bridge_action(
            "resolveAgentPromptLaunch",
            Parser::AgentPromptLaunch,
            fail_on_not_ok,
            args,
        ),
        "read-session-chat" if session_chat_transcript::wants_transcript_reader(args) => {
            session_chat_transcript::read_session_chat_transcript(args)
        }
        "read-session-chat" => {
            run_bridge_action("readSessionChat", Parser::SessionChatRead, plain, args)
        }
        "move-session-to-project" => run_bridge_action(
            "moveSessionToProject",
            Parser::MoveSessionToProject,
            fail_on_not_ok,
            args,
        ),
        "bring-back-fork" => run_bridge_action(
            "bringBackFork",
            Parser::SessionSelector,
            fail_on_not_ok,
            args,
        ),
        "switch-chat-agent" => run_bridge_action(
            "switchChatAgent",
            Parser::SessionChatDraftAgent,
            fail_on_not_ok,
            args,
        ),
        "switch-draft-agent" => run_bridge_action(
            "switchDraftAgent",
            Parser::SessionChatDraftAgent,
            fail_on_not_ok,
            args,
        ),
        "send-session-chat-key" => run_bridge_action(
            "sendSessionChatMessage",
            Parser::SessionChatKey,
            fail_on_not_ok,
            args,
        ),
        "select-session-chat-model" => run_bridge_action(
            "selectSessionChatModel",
            Parser::SessionChatModel,
            fail_on_not_ok,
            args,
        ),
        "read-session-chat-skills" => run_bridge_action(
            "readSessionChatSkills",
            Parser::SessionSelector,
            plain,
            args,
        ),
        "read-session-chat-files" => {
            run_bridge_action("readSessionChatFiles", Parser::SessionSelector, plain, args)
        }
        "read-session-files-links" => run_bridge_action(
            "readSessionFilesLinks",
            Parser::SessionSelector,
            plain,
            args,
        ),
        "read-session-details" => {
            run_bridge_action("readSessionDetails", Parser::SessionSelector, plain, args)
        }
        "send-session-chat-message" => run_message_bridge_action(
            "sendSessionChatMessage",
            Parser::SendText,
            fail_on_not_ok,
            args,
        ),
        "answer-session-chat-prompt" => run_bridge_action(
            "answerSessionChatPrompt",
            Parser::SessionChatAnswer,
            fail_on_not_ok,
            args,
        ),
        /*
        CDXC:SessionChat 2026-09-02:
        The terminal-side way to exercise the rewind driver without the chat UI:
        it takes the same transcript row id the chat surface would send.
        */
        "rewind-session-chat" => run_bridge_action(
            "rewindSessionChat",
            Parser::SessionChatRewind,
            fail_on_not_ok,
            args,
        ),
        "interrupt-session-chat" => {
            run_bridge_action("interruptSessionChat", Parser::SessionSelector, plain, args)
        }
        "handoff-session-chat-draft" => run_bridge_action(
            "handoffSessionChatDraft",
            Parser::SessionSelector,
            fail_on_not_ok,
            args,
        ),
        /*
        CDXC:SessionChat 2026-08-21:
        Ghostex mobile has no HTTP path to gxserver, so the queue and draft
        endpoints are CLI verbs the phone SSH-execs, exactly like the rest of
        Session Chat. Rows are always addressed by the `--prompt-id` the daemon
        handed out, never by a list position, so a phone acting on a row minutes
        later still lands on the prompt it displayed.
        */
        "session-chat-rpc" => session_chat_rpc::session_chat_rpc_command(args),
        "read-session-chat-queue" => {
            run_bridge_action("readSessionChatQueue", Parser::SessionSelector, plain, args)
        }
        "queue-session-chat-prompt" => run_message_bridge_action(
            "queueSessionChatPrompt",
            Parser::SendText,
            fail_on_not_ok,
            args,
        ),
        "update-session-chat-queued-prompt" => run_bridge_action(
            "updateSessionChatQueuedPrompt",
            Parser::SessionChatQueuedPrompt,
            fail_on_not_ok,
            args,
        ),
        "remove-session-chat-queued-prompt" => run_bridge_action(
            "removeSessionChatQueuedPrompt",
            Parser::SessionChatQueuedPrompt,
            fail_on_not_ok,
            args,
        ),
        "reorder-session-chat-queue" => run_bridge_action(
            "reorderSessionChatQueue",
            Parser::SessionChatQueueOrder,
            fail_on_not_ok,
            args,
        ),
        "send-session-chat-queued-prompt" => run_bridge_action(
            "sendSessionChatQueuedPrompt",
            Parser::SessionChatQueuedPrompt,
            fail_on_not_ok,
            args,
        ),
        "set-session-chat-draft" => run_bridge_action(
            "setSessionChatDraft",
            Parser::SessionChatDraft,
            fail_on_not_ok,
            args,
        ),
        /*
        CDXC:TranscriptExport 2026-08-20:
        The transcript lives on the machine the agent runs on, so the CLI only
        ships the selector and prints the daemon's absolute export path; mobile
        and external orchestrators reuse this verb over SSH.
        */
        "export-transcript" => run_bridge_action(
            "exportSessionTranscript",
            Parser::ExportTranscript,
            fail_on_not_ok,
            args,
        ),
        // The History slider's estimate on the phone: the turns and each "last N" size, no file.
        "count-transcript-turns" => run_bridge_action(
            "countSessionTranscriptTurns",
            Parser::ExportTranscript,
            fail_on_not_ok,
            args,
        ),
        "wait-for-text" => wait::wait_for_text_command(args),
        "rename-command" => {
            run_resolved_session_bridge_action("renameCommand", Parser::RenameRequest, plain, args)
        }
        // A session's agent starts a new conversation in place (GitHub #685, clear_command.rs).
        "clear-command" => clear_command::clear_command(args),
        // A session's agent compacts its conversation (GitHub #1697, compact_command.rs).
        "compact-command" => compact_command::compact_command(args),
        "set-visible-count" => {
            run_bridge_action("setVisibleCount", Parser::VisibleCount, plain, args)
        }
        "set-view-mode" => run_bridge_action("setViewMode", Parser::ViewMode, plain, args),
        "open-browser" => run_bridge_action("openBrowser", Parser::Url, plain, args),
        "open-browser-pane" => run_bridge_action("openBrowserPane", Parser::None, plain, args),
        "browser" => browser_mcp::browser_command(args),
        "browser-use" => skills::browser_use_command(args),
        "browser-devtools-mcp" | "browser-mcp" => browser_mcp::browser_devtools_mcp_command(args),
        "bd" | "beads" => launchers::beads_command(args),
        "board" => board::board_command(args),
        "notify" => notify::notify_command(args),
        "secret" | "secrets" => secret::secret_command(args),
        "media" => media::media_command(args),
        "image" => image_peek::image_command(args),
        "needs-you" => needs_you::needs_you_command(args),
        "reminder" | "reminders" => reminders::reminder_command(args),
        "work" => work::work_command(args),
        "feedback" => feedback::feedback_command(args),
        "show" => show::show_command(args),
        "page" => page::page_command(args),
        "visual" => visual::visual_command(args),
        "server" => server_command(args),
        "tailcat" => tailcat::tailcat_command(args),
        "app-update" => app_update::app_update_command(args),
        "shown-command" => shown_command::shown_command_command(args),
        "web" => web::web_command(args),
        "ports" => ports::ports_command(args),
        "resources" => resources::resources_command(args),
        "install-browser-skill" | "install-browser-mcp-skill" => {
            skills::install_browser_skill_command(args)
        }
        "install-browser-use-skill" => skills::install_browser_use_skill_command(args),
        "computer-use" => skills::computer_use_command(args),
        "install-computer-use-skill" => skills::install_computer_use_skill_command(args),
        "spaceo" => skills::spaceo_command(args),
        "install-spaceo-skill" => skills::install_spaceo_skill_command(args),
        "cli" => skills::cli_command(args),
        "install-cli-skill" => skills::install_cli_skill_command(args),
        "automations" => skills::automations_command(args),
        "agents-orchestration" => skills::agents_orchestration_command(args),
        "install-agents-orchestration-skill" => {
            skills::install_agents_orchestration_skill_command(args)
        }
        "manage-beads" => skills::manage_beads_command(args),
        "install-manage-beads-skill" => skills::install_manage_beads_skill_command(args),
        "generate-title" => skills::generate_title_command(args),
        "install-generate-title-skill" => skills::install_generate_title_skill_command(args),
        "move-codex-session" => skills::move_codex_session_command(args),
        "install-move-codex-session-skill" => {
            skills::install_move_codex_session_skill_command(args)
        }
        "docs" => docs::docs_command(args),
        "guide" => guide::guide_command(args),
        "agent-guide" => agent_guide::agent_guide_command(args),
        "voice" => voice::voice_command(args),
        "agent-sync" => agent_sync::agent_sync_command(args),
        "install-help-skill" => skills::install_help_skill_command(args),
        "settings" => settings::settings_command(args),
        "broadcast" => broadcast::broadcast_command(args),
        "screen" => screen::screen_command(args),
        "theme" => theme_cli::run(args),
        "toggle-sidebar" => run_bridge_action("toggleSidebarCollapsed", Parser::None, plain, args),
        "assert-card" => {
            run_bridge_action("assertSidebarCard", Parser::AssertCard, assert_ok, args)
        }
        "wait-for" => run_bridge_action("waitFor", Parser::WaitFor, assert_ok, args),
        "screenshot" => diagnostics::screenshot_command(args),
        "debug" => debug::debug_command(args),
        "logs" => diagnostics::logs_command(args),
        "hookless-activity" => hookless_activity::hookless_activity_command(args),
        "bundle" => diagnostics::bundle_command(args),
        "help" => help_ask::help_command(args),
        other if automations::is_automation_command(other) => {
            automations::run_automation_command(other, args)
        }
        other => Err(CliError::Other(format!("Unknown command: {other}"))),
    }
}

/// A verb of a built-in extension that is off (Actions, Cloud Boxes, Workspaces) answers
/// "turned off".
fn require_built_in(id: &str) -> CliResult<()> {
    built_in_extensions::require_built_in_extension(id)
}

/// `Ok` while Spaces is on for this machine; otherwise where to turn it on (spaces.rs).
fn require_spaces() -> CliResult<()> {
    let settings = settings::read_settings_file().unwrap_or_default();
    if ghostex_settings_catalog::spaces::enabled(&settings) {
        return Ok(());
    }
    Err(CliError::Other(
        ghostex_settings_catalog::spaces::turned_off_message(),
    ))
}

fn require_actions() -> CliResult<()> {
    require_built_in(ghostex_settings_catalog::built_in_extensions::ACTIONS)
}

fn quick_actions_command(args: &[String]) -> CliResult<()> {
    if args.is_empty()
        || matches!(
            args.first().map(String::as_str),
            Some("help") | Some("-h") | Some("--help")
        )
    {
        println!("{}", usage::quick_actions_usage());
        return Ok(());
    }
    Err(CliError::Other(format!(
        "Unknown quick-actions command: {}\n\n{}",
        args[0],
        usage::quick_actions_usage()
    )))
}

fn server_command(args: &[String]) -> CliResult<()> {
    /*
    `gx server ...` stays a thin launcher over the real gxserver binary
    (resolved next to this CLI or via dev fallbacks) exactly like the Node
    CLI. It must NOT run in-process: `gxserver start` respawns
    current_exe --foreground, which would be the ghostex CLI here.
    */
    if matches!(
        args.first().map(String::as_str),
        Some("help") | Some("-h") | Some("--help")
    ) {
        println!("{}", usage::server_usage());
        return Ok(());
    }
    launchers::run_gxserver_cli_command(args)
}

#[cfg(test)]
mod tests {
    use super::{help_further_along, is_known_command};

    fn help(line: &str) -> Option<String> {
        let words: Vec<String> = line.split(' ').map(str::to_string).collect();
        help_further_along(&words[0], &words[1..]).map(|args| args.join(" "))
    }

    #[test]
    fn help_after_a_subcommand_never_reaches_the_subcommand() {
        for line in [
            "server restart --help",
            "server stop-all --json -h",
            "app-update restart --help",
            "tailcat disable --help",
            "extensions uninstall an.extension -h",
            "board start-work B-1 --help",
            "box boot -h",
            "notify --title Done --help",
        ] {
            assert_eq!(help(line).as_deref(), Some("--help"), "{line}");
        }
        assert_eq!(
            help("extensions panel set x --help").as_deref(),
            Some("panel --help")
        );
        // These read the flag themselves, and words after `--` are not flags.
        assert_eq!(help("server agent-skills install --help"), None);
        assert_eq!(help("extensions builtin on --help"), None);
        assert_eq!(help("server restart --json"), None);
        assert_eq!(help("notify Done -- --help"), None);
        assert_eq!(help("notify -- --help"), None);
    }

    #[test]
    fn the_numeric_alias_is_removed() {
        assert!(is_known_command("sessions"));
        assert!(!is_known_command("tui"));
        assert!(!is_known_command("2"));
    }

    /// CDXC:Coordinators 2026-10-28 DECISION: `coordinator` is the real command group and
    /// `orchestrator` an alias that runs the same code; the help names `coordinator`.
    #[test]
    fn coordinator_is_the_command_and_orchestrator_its_alias() {
        assert!(is_known_command("coordinator"));
        assert!(is_known_command("orchestrator"));
        let help = include_str!("coordinator/help.txt");
        assert!(help.contains("ghostex coordinator start-thread"));
        assert!(!help.contains("ghostex orchestrator start-thread"));
        assert!(help.contains("`ghostex orchestrator …` is an alias"));
    }
}
