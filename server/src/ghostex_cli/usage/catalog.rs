/*
CDXC:Cli 2026-07-14:
The native Rust CLI owns these user-facing help contracts. Keep focused help
discoverable from the top-level output because agents and installed skills use
it to choose supported gxserver paths without inspecting implementation code.

CDXC:Cli 2026-12-26 WHY:
Everyday `ghostex --help` is grouped by user/agent task and hides internal mobile,
SSH, and daemon RPC plumbing (`client-hello`, `client-view`, `client-error`,
`paired-device-seen`, `session-chat-rpc`, `hold-sessions-awake`, low-level queue/sidebar
verbs, etc.) behind `ghostex --help --all`. Every hidden verb remains 100% callable
with identical flags and behavior for older phones (11.2.1+), scripts, and hooks, and
`command_usage()` searches `usage_all()` so `ghostex <hidden-verb> --help` still works.
*/

/// Help rows use a two-space indent, 58-column command column with
/// a minimum two-space gap before the description.
pub fn format_help_command(signature: &str, description: &str) -> String {
    let command_column_width: usize = 58;
    let gap_width = command_column_width
        .saturating_sub(signature.chars().count())
        .max(2);
    format!("  {signature}{}{description}", " ".repeat(gap_width))
}

/// `ghostex <command> --help`: the catalog rows for that one command, or the everyday catalog when
/// none name it. Searches `usage_all()` so hidden internal/remote-client verbs still print their
/// exact usage.
///
/// CDXC:Cli 2026-09-24 WHY:
/// A test agent reading another thread ran `read-session-chat --help` and got the 100-line catalog,
/// then had to grep it for the two rows that mattered.
pub fn command_usage(command_name: &str) -> String {
    let catalog = usage_all();
    let prefix = format!("{command_name} ");
    let rows: Vec<&str> = catalog
        .lines()
        .filter(|line| {
            let Some(rest) = line.strip_prefix("  ") else {
                return false;
            };
            let signature = rest.split("  ").next().unwrap_or(rest).trim();
            signature.split(" | ").any(|part| {
                let part = part.trim();
                part == command_name || part.starts_with(&prefix)
            })
        })
        .collect();
    if rows.is_empty() {
        return usage();
    }
    let mut text = format!("Usage:\n{}\n", rows.join("\n"));
    if command_name == "read-session-chat" {
        text.push_str(READ_SESSION_CHAT_HELP);
    }
    if command_name == "page" {
        text.push_str(PAGE_HELP);
    }
    if command_name == "projects" {
        text.push_str(PROJECTS_HELP);
    }
    if command_name == "show" {
        text.push_str(SHOW_HELP);
    }
    text.push_str("\nEveryday commands: ghostex --help  (all commands: ghostex --help --all)");
    text
}

const PROJECTS_HELP: &str = "
Subcommands:
  ghostex projects [--all] [--json] [--computer <name>]
  ghostex projects close <project> [--dry-run] [--json]
  ghostex projects close --unused-for <30d|4w> [--dry-run] [--json]
  ghostex projects reopen <project> [--dry-run] [--json]
  ghostex projects find <name> | open <project>

--dry-run prints what close or reopen would change without changing anything.
";

const SHOW_HELP: &str = "
Publishes a Live page as a chat card. page.json is a list of ready-made parts, which Ghostex
draws first (ghostex visual parts); file.html is a page written by hand. Both are checked
across six screen sizes.

Options:
  --title <text>             Override the page's <title>.
  --replaces <page>          Retire an older Live page (id, /visual/<id> URL, or HTML path) and
                             carry its draft picks over (repeatable).
  --about <page>#<card>      The card (Q12) of another Live page this page explains, when the user
                             asked for it there: the card then links to it.
  --purpose <word>           Label a Finished card's button: request, approved-design, preview,
                             or report. Leave out for other pages.
  --keep-local               For a worker of a lead (such as a sub-lead): keep the page in this
                             chat instead of forwarding it to the lead. Refused for threads of a
                             coordinator, whose pages always go to their coordinator's Inbox.
  --browser                  Legacy hint for older Ghostex apps to open in a browser.
  --allow-broken --reason \"<why>\"
                             Rare emergency escape hatch when the layout check fails.
  --json                     Print the result as JSON.
";

const PAGE_HELP: &str = "
Examples:
  ghostex page retire 0123456789abcdef0123456789abcdef
  ghostex page retire http://127.0.0.1:8899/visual/0123456789abcdef0123456789abcdef --json
  ghostex page retire /path/to/old-page.html
  ghostex page card 0123456789abcdef0123456789abcdef Q12 working --thread S1u:P2:G3
  ghostex page card 0123456789abcdef0123456789abcdef Q12 finished --link https://github.com/o/r/pull/7
  ghostex page numbers 0123456789abcdef0123456789abcdef 2.4

Use it for a page you replaced with another file, or that is out of date. You do not need it after
publishing a newer version of the same file with ghostex show: the newest card already replaces
the older ones. You can also pass --replaces <page-id|url|file.html> to ghostex show when
publishing a replacement from a different file. Active worker threads may retire Live pages held
by their own parent coordinator (noted in the coordinator's passive digest). The page's card then
reads Replaced; nothing is sent to you.

page card is for one card the reader sent on its own while the rest of the page stays open: it
shows on that card whether its work is running, done or left alone.

page numbers says what the numbers on a page stand for (its sections and the
headings under them), when the reader writes \"make 2.4 smaller\". Without a number it lists them all.
";

const READ_SESSION_CHAT_HELP: &str = "
Examples:
  ghostex read-session-chat <session> --grep \"mobile|react native\" --context 1 --format text
  ghostex read-session-chat <session> --all --role user --format text
  ghostex read-session-chat <session> --since \"2026-09-21 23:00\" --until \"2026-09-21 23:30\" --format text
  ghostex read-session-chat <session> --grep \"rust only\" --role user --before 0 --after 1 --format text

<session> is a title, session id, global ref (S…:P…:G…), zmx name, agent session id, or the
Session ID or Routing ID from the sidebar's Copy > Ghostex Details. Sleeping sessions read without waking.

Whole-thread reader (any of these flags switches to it):
  --all                 Walk the thread back to its first turn. Older turns come as prompt plus
                        final reply, their tool work collapsed into one note.
  --grep <a|b>          Case-insensitive plain-text search over the whole thread (not a regex;
                        ^ $ . * match themselves); | separates alternatives. Matched rows are
                        marked \"match\" in text output.
  --role <list>         user, assistant, tool, system, reasoning or harness (injected task
                        notifications and reminders). With --grep it limits which rows match.
  --context <n>         Keep n rows before and after each match.
  --before <n>          Keep n rows before each match (overrides --context on that side).
  --after <n>           Keep n rows after each match; --before 0 --after 1 gives a prompt and its reply.
  --since <date>        Keep rows at or after a local date or time (2026-09-21, 2026-09-21T18:00,
                        \"2026-09-21 6:00 PM\").
  --until <date>        Keep rows before a local date or time; with --since it reads one window.
  --last <n>            Keep only the newest n of the rows left after the other filters (with
                        --grep, the newest n matches).
  --format text|json    text prints a readable conversation in local time; json is the default.
  --history-mode detail Every row, including each tool call, instead of collapsed turns.
";

/// The automations module owns the commands; this file owns their help rows.
pub(super) fn automation_help_commands() -> Vec<String> {
    vec![
        format_help_command(
            "automation-state [--path path|--project-id id]",
            "Print gxserver automations and run history",
        ),
        format_help_command(
            "automation-save --path path --definition-json json",
            "Create or update a gxserver automation",
        ),
        format_help_command(
            "automation-delete <automationId> --path path",
            "Delete a gxserver automation",
        ),
        format_help_command(
            "automation-run-now <automationId> --path path",
            "Queue a gxserver automation immediately",
        ),
        format_help_command(
            "automation-fire <automationId> [--detail text] [--source name]",
            "Fire an automation's event trigger from a script or CI step",
        ),
        format_help_command(
            "automation-set-enabled <automationId> <true|false> --path path",
            "Pause or resume a gxserver automation",
        ),
        format_help_command(
            "automation-archive-run --run-id id --path path [--remove-worktree true]",
            "Archive a completed gxserver run",
        ),
        format_help_command(
            "automation-mark-run-read --run-id id --path path",
            "Mark a gxserver run as read",
        ),
        format_help_command(
            "automation-cancel-reminder <reminderId|R<n>> --path path",
            "Cancel an agent's reminder and print the automation state",
        ),
        format_help_command(
            "reminder add \"<message>\" (--in 2h|--at \"2026-12-10 09:00\")",
            "Remind yourself: at that time the message arrives in this session's chat",
        ),
        format_help_command(
            "reminder list [--all]",
            "List this session's reminders (--all adds fired and cancelled ones)",
        ),
        format_help_command("reminder cancel R<n>", "Cancel a reminder before it fires"),
    ]
}

/// Full `connectors` subcommand rows used by `ghostex connectors help` and `ghostex --help --all`.
pub fn connectors_help_rows() -> Vec<String> {
    vec![
        format_help_command(
            "connectors how <service> | setup <service> [--via server|composio|gh] [--name <name>] [--wait [minutes]] | check [<service>] | open [map|services|composio|executor|cli|rules] | guide",
            "Connect a service the best way, verify it, open owner-only Settings > Connectors sections, or print the guide",
        ),
        format_help_command(
            "connectors [status] | sign-in | sign-out | refresh | connect <app> | disconnect <app> | tools | call <tool> [--args <json>]",
            "Workspace Composio connectors: sign in, connect apps (gmail, slack, discordbot…), list tools, or call a read tool",
        ),
        format_help_command(
            "connectors gh|gws [status] | sign-in | sign-out | gws client <client_secret.json>|default",
            "Workspace GitHub CLI or Google Workspace CLI sign-in used by agents in that workspace",
        ),
        format_help_command(
            "connectors rules | rule <tool|all> <ask|allow|never|default>",
            "Approval rule for state-changing connector calls (ask, allow, or never)",
        ),
        format_help_command(
            "connectors executor [status] | setup --server-id <id> [--local | --hosted] [--cancel <request-id>] | install | sign-in | this-computer | sign-out | remove-old",
            "Manage this computer's Executor CLI (local or executor.sh), shared across workspaces",
        ),
        format_help_command(
            "connectors main [auto|this|<computer>]",
            "Choose which computer holds connector sign-ins for all connected computers",
        ),
        format_help_command(
            "connectors list | add <service|url> [--name <name>] [--no-open] [--wait] | reconnect <name> | remove <name>",
            "Workspace connections to services' own remote MCP servers (linear, notion, atlassian, sentry, supabase, stripe…)",
        ),
        format_help_command(
            "connectors map",
            "Show which services each agent account reaches and how",
        ),
        format_help_command(
            "connectors check-login <account id> [--service <name>]",
            "Check which claude.ai connectors and MCP servers a saved Claude login has",
        ),
        format_help_command(
            "connectors reload <session>",
            "Reload a chat's connectors once idle (restarts the agent on its same conversation)",
        ),
    ]
}

/// Everyday `ghostex --help` catalog: grouped cleanly by task, omitting internal phone/SSH/RPC
/// plumbing (still available via `ghostex --help --all` and `ghostex <command> --help`).
pub fn usage() -> String {
    let show_connectors = super::connectors::connectors_enabled();
    let show_apps = crate::ghostex_cli::built_in_extensions::built_in_extension_enabled(
        ghostex_settings_catalog::built_in_extensions::GHOSTEX_APPS,
    );
    // CDXC:DelayedSend 2026-11-28: the two Staff picks' commands are listed only while each is on.
    let show_delayed_send = crate::ghostex_cli::built_in_extensions::built_in_extension_enabled(
        ghostex_settings_catalog::built_in_extensions::DELAYED_SEND,
    );
    let show_close_after_done = crate::ghostex_cli::built_in_extensions::built_in_extension_enabled(
        ghostex_settings_catalog::built_in_extensions::CLOSE_AFTER_DONE,
    );
    let show_lanes = crate::ghostex_cli::built_in_extensions::built_in_extension_enabled(
        ghostex_settings_catalog::built_in_extensions::ISLANDS,
    );

    let settings_and_features = [
        format_help_command(
            "settings list|get|set|reset|open|hotkeys|export|import",
            "Read, change, reset, transfer, or open app settings and hotkeys (ghostex settings --help)",
        ),
        format_help_command(
            "features [--json] | on <name> | off <name>",
            "List or toggle Ghostex features and installed extensions (on asks user; off is immediate)",
        ),
        format_help_command(
            "theme [read|list|apply|set|background|save|community|submit|undo|redo|history]",
            "Inspect, apply, save, or undo themes, artwork, and look settings (ghostex theme --help)",
        ),
        format_help_command(
            "changes [--since today|30d] [--json] | undo <number>",
            "List changes agents made to Ghostex on this computer and undo any of them",
        ),
        format_help_command(
            "broadcast [on|off|status] [--json]",
            "Toggle Broadcast mode (hides keys, emails, IPs, and account names while streaming)",
        ),
        format_help_command(
            "extensions --help",
            "Browse, install, and manage built-in and community extensions",
        ),
        format_help_command(
            "spaces [--json] | create|rename|delete|add|remove ...",
            "Manage sidebar Spaces and which projects belong to them",
        ),
        format_help_command(
            "open-page <page> [--session <ref>]",
            "Show the user an Open button for an app page (usage, inbox, storage, media, devices…)",
        ),
    ]
    .join("\n");

    let docs_and_guides = [
        format_help_command(
            "docs [search <words>|read <page>[#part]|export|open]",
            "Search, read, export, or open the public docs at ghostex.dev/docs (incl. For Agents)",
        ),
        format_help_command(
            "guide [list|overview|features|settings|hotkeys|connectors]",
            "Print installed-release local guide chapters matching this binary",
        ),
        format_help_command(
            "agent-guide",
            "Compact quickstart for agents running inside Ghostex (Live pages, browser, agents, guides)",
        ),
        format_help_command(
            "help [guide | ask \"<question>\" | --all]",
            "Show CLI help, print Ghostex Help's instructions, or ask a Ghostex Help session",
        ),
        format_help_command(
            "version [--computer <name>] [--json]",
            "Print the Ghostex version of this computer or a connected one (--version, -v)",
        ),
    ]
    .join("\n");

    let sessions_and_agents = [
        format_help_command(
            "sessions | s | ls [--ungrouped|-u] [--all] [--json [--full]]",
            "List running and sleeping sessions (--all adds closed ones)",
        ),
        format_help_command(
            "sessions search <text> [--project-id id] [--limit n] [--json]",
            "Search the messages of every chat",
        ),
        format_help_command(
            "agents --help | guide",
            "Create, list, message, wait on, reload, switch accounts, or set defaults for agents",
        ),
        format_help_command(
            "create-agent <agentId> (--project-id id|--no-project) [--model m] [--effort e]",
            "Start a configured agent session (ghostex create-agent --help for box/account flags)",
        ),
        format_help_command(
            "create-session [title] (--project-id id|--no-project) [--start] [--cwd path]",
            "Create a terminal session",
        ),
        format_help_command(
            "read-session-chat <selector> [--all|--grep <text>] [--last n] [--format text|json]",
            "Read or search a session transcript (ghostex read-session-chat --help for examples)",
        ),
        format_help_command(
            "send-message | msg <selector> <text>",
            "Send a message into an existing session",
        ),
        format_help_command(
            "read-text <selector> [--lines n|--all] [--visible] [--json]",
            "Read recent terminal scrollback lines",
        ),
        format_help_command(
            "attach | a | resume | r [selector]",
            "Attach to a session in your terminal (or open the picker)",
        ),
        format_help_command(
            "focus | sleep | wake | kill | k <selector|all>",
            "Focus, sleep, wake, or close sessions",
        ),
        format_help_command(
            "rename | rename-session <selector> <title>",
            "Rename a session",
        ),
        format_help_command(
            "clear-command | compact-command <selector> [--json]",
            "Start a Claude/Codex session fresh (/clear) or compact it (/compact) while idle",
        ),
        format_help_command(
            "fork-session <id> | bring-back-fork <selector>",
            "Fork a session or merge a fork's new turns back into its parent",
        ),
        format_help_command(
            "move-session-to-project <selector> --to <project> | switch-chat-agent <selector> --agent-id <id>",
            "Move a chat to another project or switch its agent mid-conversation",
        ),
        format_help_command(
            "select-session-chat-model <selector> [--model m] [--effort e] [--mode m] [--permissions p]",
            "Change a chat's model, effort, mode, fast mode, or Codex permissions",
        ),
        format_help_command(
            "export-transcript <selector> [--last-turns n] [--json]",
            "Export a session transcript to Markdown and print its path",
        ),
        format_help_command(
            "read-session-details <selector> | read-session-files-links <selector>",
            "Inspect a session's context breakdown, tools, or mentioned files and links",
        ),
        format_help_command(
            "find | f [--agent name] [--list]",
            "Search agent prompt history in the picker",
        ),
        format_help_command(
            "history | h [args...]",
            "Browse local agent transcripts in the history TUI",
        ),
        format_help_command(
            "accounts [status|use-reset|hub] [--refresh] [--json]",
            "Inspect Claude/Codex/Cursor/Copilot accounts, usage limits, resets, and CLIProxyAPI hubs",
        ),
        format_help_command(
            "account-login claude [--account NUMBER]",
            "Connect a new Claude account or reconnect a saved cswap account",
        ),
        format_help_command(
            "account-login grok [--account NUMBER]",
            "Connect another Grok Build account or sign in to a saved one again",
        ),
        format_help_command(
            "autopilot [status|on|off|log|project|session|...]",
            "Supervise sessions while away and inspect Autopilot's decision log",
        ),
        format_help_command(
            "import-chats [scan|run|progress] [--range 7d|30d|all]",
            "Import chats from Claude Code, Claude Desktop, T3 Code, and Codex",
        ),
        format_help_command(
            "projects [--all] | projects close|reopen|find|open | project status",
            "List, close/reopen, find/open projects (AI Adds a Project), or check cross-computer git status",
        ),
        format_help_command(
            "add-project | remove-project | rename-project | project-icon | move-project-folder | project-folder ...",
            "Add, remove, rename, set icon, move, or attach extra folders to a project",
        ),
        format_help_command(
            "open | o <path...> [--show] | edit | e <file...> | terminal | t [--cwd path] [-- cmd...]",
            "Open paths in Ghostex (--show, when the user asked you to open or show a file: comes to the front when its own project is on screen and the file opens inside it in Files or Ghostex's Browser), edit files in embedded Code, or start a Quick terminal",
        ),
        format_help_command(
            "quick-actions --help | run-action <id> --project-id <id> [--scope project|global] | run-in-terminal ...",
            "Manage/run project or Global (--scope global) quick actions, or run a command in Commands pane",
        ),
        format_help_command(
            "issues status|create-ticket|start|tracker|cleanup | link add|list|pin|watch|merge|...",
            "Work with Linear, GitHub, and Jira tickets, PR links, and worktrees",
        ),
        format_help_command(
            "workspace list|create|rename|move-project|instructions|delete",
            "Manage isolated Workspaces (requires Workspaces enabled in Settings > Extensions)",
        ),
        format_help_command(
            "connectors how|setup|check|open|map|guide [--workspace name]",
            "Connect and inspect workspace app connectors (ghostex connectors help for all verbs)",
        ),
        format_help_command(
            "tools allowed|forget [--project-id id]",
            "List or revoke always-allowed Ghostex tools for Native chats",
        ),
        format_help_command(
            "agent-cli status|install|update | agent-hooks status|install | agent-sync status|apply",
            "Install/update agent CLIs, manage hooks, or sync shared ~/.agents skills and rules",
        ),
        format_help_command(
            "acp-agents list|add|remove | gbots --help | grokbot --help | voice --help",
            "Manage ACP agents, GBots, Grok Bot webhooks, and Voice Agent",
        ),
        format_help_command(
            "side-chat | session-groups | park-session | pin-session | tag-session | session-note",
            "Manage side chats, session groups, parking, pins, tags, and session notes",
        ),
        format_help_command(
            "delayed-send <id> (--delay-ms <n>|--when-agent-finishes|--cancel)",
            "Arm or cancel a Session Automations delayed Enter trigger",
        ),
        format_help_command(
            "close-after-done <id>",
            "Toggle Close After Done for a session",
        ),
        format_help_command(
            "team ... | slack post \"<text>\"",
            "Connect a Work workspace to a team Convex/Slack flow (requires Workspaces)",
        ),
    ]
    .into_iter()
    .filter(|line| show_connectors || !line.starts_with("  connectors "))
    .filter(|line| show_delayed_send || !line.starts_with("  delayed-send "))
    .filter(|line| show_close_after_done || !line.starts_with("  close-after-done "))
    .collect::<Vec<_>>()
    .join("\n");

    let coordinators_and_board = [
        format_help_command(
            "coordinator --help | guide",
            "Start and supervise coordinator threads, playbooks, rules, and Control panel",
        ),
        format_help_command(
            "chief --help",
            "Ghostex AI: cross-project/cross-computer meta-agent status, chats, and routing",
        ),
        format_help_command(
            "lead --help",
            "Run a hands-on area lead with linked worker agents",
        ),
        format_help_command(
            "work item add|now|step|ask|wait|done|drop|list | work topic",
            "Manage this session's Work panel items and topic (ghostex work --help)",
        ),
        format_help_command(
            "role --help",
            "Register and resolve stable role addresses (role:...) for coordinators, Ghostex AI, and GBots",
        ),
        format_help_command(
            "needs-you add|connect|status|suggest|list|done|drop ...",
            "Surface human-only steps, decision cards, statuses, or typed suggestions in chat/Inbox",
        ),
        format_help_command(
            "message show <M12> | list | question show <Q12>",
            "Read numbered user messages (M#) or questions (Q#) in full",
        ),
        format_help_command(
            "secret request|withdraw|list|guide | secret providers ...",
            "Request/withdraw passwords or keys via private card without printing them, or configure 1Password",
        ),
        format_help_command(
            "board guide | start-work <bead-id> | associate <bead-id> | bd <args...>",
            "Work Project Board beads and pass through to the Beads CLI",
        ),
        format_help_command(
            "automations --help | reminder add|list|cancel",
            "Manage scheduled/event-triggered automations and self-scheduled reminders",
        ),
        format_help_command(
            "wait --for <duration> <reason> -- <program> [args...]",
            "Run a long background command while pausing quiet-session alerts (up to 8h)",
        ),
        format_help_command(
            "notify --title text [--body text] | notifications clear [--before today|30d]",
            "Post a bell notification or clear finished notifications and Inbox reports",
        ),
        format_help_command(
            "lanes --help",
            "Manage Ghostex Flow lanes and per-Space account/connector scoping (Beta)",
        ),
    ]
    .into_iter()
    .filter(|line| show_lanes || !line.starts_with("  lanes "))
    .collect::<Vec<_>>()
    .join("\n");

    let computers_and_remote = [
        format_help_command(
            "computers [check|add|remove|access|reconnect|wake|rename|icon]",
            "Inspect connected/free computers, manage server links, rename, or wake on LAN",
        ),
        format_help_command(
            "computer-code [--once] [--copy] [--json]",
            "Print this computer's pairing code for Connect a Computer or server links",
        ),
        format_help_command(
            "phones [--json]",
            "List paired phone app versions seen since Ghostex started and whether they are current",
        ),
        format_help_command(
            "cloud providers|connect|sizes|list|create|resume|stop|delete|run|look|spend|cap|limit|guide",
            "Manage Cloud Boxes, inspect prices/spend, and offload heavy commands (ghostex cloud --help)",
        ),
        format_help_command(
            "agentbox status|list|url <session>",
            "Check agentbox readiness, list boxes, and print box app/screen URLs",
        ),
        format_help_command(
            "screen open|status|enable|disable|displays|screenshot|...",
            "View and control a connected computer's screen via Remote screen (ghostex screen --help)",
        ),
        format_help_command(
            "tailcat status|enable|disable",
            "Inspect or toggle the Easy Connect (tailcat) remote-access sidecar",
        ),
        format_help_command(
            "app-update status|check|install|auto|restart",
            "Check or install Ghostex updates on this or a connected computer",
        ),
        format_help_command(
            "server [start|stop|restart|stop-all|status|version|--help]",
            "Manage the local gxserver background daemon",
        ),
        format_help_command(
            "ports [--json] | resources [--json]",
            "List listening TCP ports or CPU/RAM usage by project and process",
        ),
        format_help_command(
            "cleanup --help | security log [--last n]",
            "Preview safe disk/chat cleanup or inspect the tamper-evident security activity log",
        ),
    ]
    .join("\n");

    // CDXC:Cli 2026-09-06 DECISION:
    // User: keep `ghostex web` working, but hide it from the main --help listing while the web app is not shipped.
    let visuals_and_browser = [
        format_help_command(
            "show <page.json|file.html> [--title text] [--replaces page] [--purpose ...] [--keep-local]",
            "Check and publish a Live page as a chat card (ghostex show --help)",
        ),
        format_help_command(
            "page retire <page>... | page card <page> <Q12> working|finished|left | page numbers <page> [2.4]",
            "Retire old Live pages, update one card's progress state, or look up a page's section numbers",
        ),
        format_help_command(
            "visual check|build|guide|boosts|export ...",
            "Check visuals/forms/pages, build Live pages from JSON, or manage Boosts (ghostex visual --help)",
        ),
        format_help_command(
            "media image|edit|video|audio|models|status|history|defaults|guide",
            "Generate images, image edits, video, and sound through Media Gen (ghostex media --help)",
        ),
        format_help_command(
            "image peek <path> [--size auto|small|medium|large] [--json]",
            "Create a token-budgeted resized copy and OCR summary of a local image",
        ),
        format_help_command(
            "app show <app.html> | list | guide",
            "Publish or list persistent HTML Ghostex Apps (Beta)",
        ),
        format_help_command(
            "browser --help | browser-use --help | computer-use --help",
            "Drive Ghostex's embedded browser, user browsers (OpenCode Browse), or desktop apps",
        ),
        format_help_command(
            "spaceo status|repair|guide",
            "Check or recover SpaceO hidden virtual displays (macOS only)",
        ),
        format_help_command(
            "screenshot [out.png] | logs [--lines n] [--grep text] | bundle [dir]",
            "Capture a macOS screenshot, inspect gxserver logs, or save a diagnostic bundle",
        ),
        format_help_command(
            "feedback send|comment|brief | debug show-modal <name>|--list",
            "File GitHub bug/feedback reports or trigger one-time modals for inspection",
        ),
        format_help_command(
            "floating-editor | fe | floating-monaco-editor | fme | toggle-sidebar",
            "Open a floating terminal/code editor or toggle the sidebar",
        ),
    ]
    .into_iter()
    .filter(|line| show_apps || !line.starts_with("  app "))
    .collect::<Vec<_>>()
    .join("\n");

    format!(
        "Ghostex CLI - manage running Ghostex terminal sessions

Usage:
\t  ghostex
\t  gx
\t  ghostex <path...>
\t  ghostex <command> [args...] [--flags]
\t  gx <command> [args...] [--flags]

Settings & Features:
{settings_and_features}

Docs & Guides:
{docs_and_guides}

Sessions & Agents:
{sessions_and_agents}

Coordinators & Board:
{coordinators_and_board}

Computers & Remote:
{computers_and_remote}

Visuals & Browser:
{visuals_and_browser}

Selectors:
  <selector> can be an alias, session id, global ref (S…:P…:G…), zmx name, title, or project:title.
  Running ghostex or gx with no subcommand launches or activates the Ghostex desktop app.

Global flags:
  --computer <name>     Run the command on a connected computer (ghostex computers lists them); local-only commands refuse it
  --server <profile>    Run the command on another Ghostex server, by saved profile or address
  --port <number>       Port of the Ghostex app on this computer
  --token-stdin         Read a temporary remote gxserver token from stdin
  --timeout <ms>        How long to wait for an answer (default 15000)
  <command> --help      Show focused help for one command
  -h, --help            Show this everyday catalog
  --help --all          Show every command, including mobile/SSH/daemon internal RPC plumbing
"
    )
}

/// Complete catalog: everyday `usage()` plus internal mobile, SSH, daemon, and low-level verbs.
/// Shown by `ghostex --help --all` / `ghostex help --all` and searched by `command_usage()`.
pub fn usage_all() -> String {
    let mut plumbing = vec![
        format_help_command(
            "hold-sessions-awake --sessions-json <json> [--ttl-ms <n>] [--holder-id <id>] [--release] [--json]",
            "Keep attached sessions out of Auto Sleep while a remote client is viewing them",
        ),
        format_help_command(
            "hold-session-chat-grid --sessions-json <json> [--ttl-ms <n>] [--holder-id <id>] [--release] [--json]",
            "Hold a chat grid claim lease for a remote client",
        ),
        format_help_command(
            "client-hello --client mobile --os <android|ios> [--os-version <v>] [--app-version <v>] [--json]",
            "Report a mobile client attach to local usage analytics",
        ),
        format_help_command(
            "client-view --client mobile --view <mobile_*> [--json]",
            "Report a mobile screen open to local usage analytics",
        ),
        format_help_command(
            "client-error --client mobile --category mobile_connect_failed [--reason <r>] [--json]",
            "Report a mobile connection failure reason to local usage analytics",
        ),
        format_help_command(
            "phone-log [--last <n>] [--since <minutes>] [--slow <n>] [--phone <id>] [--from <folder>] [--json]",
            "Show where the time went when a phone with the Net Test app connected or opened a chat",
        ),
        format_help_command(
            "paired-device-seen --device-id <id> --json",
            "Mark a paired device as connected now (run by the mobile app over SSH)",
        ),
        format_help_command(
            "session-chat-rpc <method> --params-base64 <base64 json>",
            "Perform one session chat RPC request for a remote chat client",
        ),
        format_help_command(
            "attach | a --session-id <id> [--project-id id] [--prompt-editor monaco|code-server]",
            "Flag form used by mobile and desktop remote session attach",
        ),
        format_help_command(
            "(sleep|wake|kill) --session-id <id> [--json]",
            "Flag form used by mobile SSH sidebar actions",
        ),
        format_help_command(
            "rename-session --session-id <id> --title <title> [--json]",
            "Flag form used by mobile SSH actions",
        ),
        format_help_command(
            "request-session-rename --session-id <id> --title <title> [--json]",
            "Agent-aware rename over SSH for remote clients",
        ),
        format_help_command(
            "state | dump-state",
            "Print raw sidebar state as JSON",
        ),
        format_help_command(
            "saved-prompts <action> --payload-json json --json",
            "Read and update the daemon-owned Saved Prompts library",
        ),
        format_help_command(
            "previous-sessions [--query text] [--limit n] [--cursor c] [--project-id id] [--json]",
            "List closed sessions that can be restored",
        ),
        format_help_command(
            "restore-previous-session --project-id id --session-id id [--json]",
            "Restore a closed session as a new session",
        ),
        format_help_command(
            "search-agent-prompts [--query text] [--agents a,b] [--project path] [--limit n] --json",
            "Search local prompt history over SSH (backs gx f and mobile Find)",
        ),
        format_help_command(
            "read-agent-prompt-text --key <key> --json",
            "Read one prompt's full text by search result key",
        ),
        format_help_command(
            "toggle-agent-prompt-favorite --key <key> [--favorite true|false] --json",
            "Star or unstar a prompt in the shared favorites file",
        ),
        format_help_command(
            "resolve-agent-prompt-launch --key <key> [--action resume|fork] [--fork-agent id] --json",
            "Resolve whether opening a prompt focuses a live session or launches a command",
        ),
        format_help_command(
            "browse-directories <partialPath> [--cwd dir] [--limit n] --json",
            "List directory suggestions for remote Add Project inputs",
        ),
        format_help_command(
            "discover-source-control --json",
            "Report which hosting CLIs (gh/glab) this machine can clone with",
        ),
        format_help_command(
            "lookup-repository <github|gitlab> <owner/repo> --json",
            "Resolve a repository into its clone URLs",
        ),
        format_help_command(
            "clone-repository <remoteUrl> <destinationPath> [--new-folder] [--workspace name|id] --json",
            "Clone a repository and register it as a project",
        ),
        format_help_command(
            "relocate-project --project-id id --path <folder> [--json]",
            "Point a missing-folder project at its new folder without changing disk",
        ),
        format_help_command(
            "restore-recent-project --project-id id --json",
            "Restore a parked project to the active sidebar",
        ),
        format_help_command(
            "switch-project | move-project | group-project | focus-group | focus-session ...",
            "Low-level sidebar selection, reordering, and focus bridge actions",
        ),
        format_help_command(
            "read-sidebar-project-collections | update-sidebar-project-collections --state-json json --json",
            "Read or replace durable sidebar project collections state",
        ),
        format_help_command(
            "read-sidebar-spaces | update-sidebar-spaces --state-json json --json",
            "Read or replace durable sidebar spaces state",
        ),
        format_help_command(
            "read-custom-session-tags | update-custom-session-tags --state-json json --json",
            "Read or replace the daemon's custom session tag catalog",
        ),
        format_help_command(
            "acknowledge-session-attention <selector> | mark-session-unread <selector>",
            "Mark a session's attention event as seen or unread",
        ),
        format_help_command(
            "send-text | send-enter | send-key <selector> ...",
            "Send raw text, Enter, or keystrokes into a session terminal",
        ),
        format_help_command(
            "send-session-chat-message | send-session-chat-key | answer-session-chat-prompt <selector> ...",
            "Low-level Session Chat message, key, and prompt-answer verbs",
        ),
        format_help_command(
            "rewind-session-chat | interrupt-session-chat | handoff-session-chat-draft <selector>",
            "Drive rewind, interrupt, or draft handoff on a Session Chat",
        ),
        format_help_command(
            "read-session-chat-queue | queue-session-chat-prompt | update-session-chat-queued-prompt <selector> ...",
            "Inspect, add, or edit Session Chat queued prompts",
        ),
        format_help_command(
            "remove-session-chat-queued-prompt | reorder-session-chat-queue | send-session-chat-queued-prompt <selector> ...",
            "Remove, reorder, or immediately deliver queued Session Chat prompts",
        ),
        format_help_command(
            "set-session-chat-draft | switch-draft-agent | read-session-chat-skills | read-session-chat-files <selector> ...",
            "Sync composer drafts, switch draft agent, or list chat skills and @-mention files",
        ),
        format_help_command(
            "count-transcript-turns <selector> [--json]",
            "Estimate transcript turn counts and export sizes without writing a file",
        ),
        format_help_command(
            "wait-for-text <selector> <regex> [--timeout-seconds n]",
            "Poll terminal scrollback until a line matches regex",
        ),
        format_help_command(
            "rename-command <selector> <title>",
            "Rename a session via its agent's own rename command",
        ),
        format_help_command(
            "close-session | restart-session | reload-session | sleep-session <id>",
            "Low-level raw session lifecycle and sleep flag verbs",
        ),
        format_help_command(
            "create-session-group | rename-session-group | delete-session-group | move-session-to-group | remove-session-from-group",
            "Low-level session group mutations",
        ),
        format_help_command(
            "run-agent | run-command | click-button | save-command | save-agent",
            "Low-level sidebar button and quick-action definition bridge verbs",
        ),
        format_help_command(
            "shown-command open <id> | link-session <selector> ...",
            "Stage a shown command in Chats or link a session via raw flags",
        ),
        format_help_command(
            "editor-daemon <ensure|status|warm|shutdown>",
            "Manage the standalone Ghostex Editor daemon",
        ),
        format_help_command(
            "server endpoint [--no-token]",
            "Print the running daemon's port and auth token as JSON (for SSH clients)",
        ),
        format_help_command(
            "android-check [--json] | hookless-activity [--reset]",
            "Verify Android SSH readiness or compare hook vs. file-based agent activity",
        ),
        format_help_command(
            "cli --help | agents-orchestration --help | manage-beads --help | generate-title --help | move-codex-session --help",
            "Focused workflow guide shortcuts (legacy skill aliases)",
        ),
    ];

    plumbing.extend(automation_help_commands());
    plumbing.extend(connectors_help_rows());

    format!(
        "{}\nInternal & remote-client plumbing (mobile, SSH, daemon, low-level):\n{}\n",
        usage(),
        plumbing.join("\n")
    )
}
