/*
CDXC:Cli 2026-07-14:
The native Rust CLI owns these user-facing help contracts. Keep focused help
discoverable from the top-level output because agents and installed skills use
it to choose supported gxserver paths without inspecting implementation code.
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

/// `ghostex <command> --help`: the catalog rows for that one command, or the whole catalog when
/// none name it.
///
/// CDXC:Cli 2026-09-24 WHY:
/// A test agent reading another thread ran `read-session-chat --help` and got the 100-line catalog,
/// then had to grep it for the two rows that mattered.
pub fn command_usage(command_name: &str) -> String {
    let catalog = usage();
    let rows: Vec<&str> = catalog
        .lines()
        .filter(|line| {
            let signature = line.trim_start();
            line.starts_with("  ")
                && (signature == command_name
                    || signature.starts_with(&format!("{command_name} "))
                    || signature.starts_with(&format!("{command_name} |")))
        })
        .collect();
    if rows.is_empty() {
        return catalog;
    }
    let mut text = format!("Usage:\n{}\n", rows.join("\n"));
    if command_name == "read-session-chat" {
        text.push_str(READ_SESSION_CHAT_HELP);
    }
    if command_name == "page" {
        text.push_str(PAGE_HELP);
    }
    text.push_str("\nEvery command: ghostex --help");
    text
}

const PAGE_HELP: &str = "
Examples:
  ghostex page retire 0123456789abcdef0123456789abcdef
  ghostex page retire http://127.0.0.1:8899/visual/0123456789abcdef0123456789abcdef --json
  ghostex page retire /path/to/old-page.html
  ghostex page card 0123456789abcdef0123456789abcdef Q12 working --thread S1u:P2:G3
  ghostex page card 0123456789abcdef0123456789abcdef Q12 finished --link https://github.com/o/r/pull/7

Use it for a page you replaced with another file, or that is out of date. You do not need it after
publishing a newer version of the same file with ghostex show: the newest card already replaces
the older ones. You can also pass --replaces <page-id|url|file.html> to ghostex show when
publishing a replacement from a different file. Active worker threads may retire Live pages held
by their own parent coordinator (noted in the coordinator's passive digest). The page's card then
reads Replaced; nothing is sent to you.

page card is for one card the reader sent on its own while the rest of the page stays open: it
shows on that card whether its work is running, done or left alone.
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
  --since <date>        Keep rows at or after a local date or time (2026-09-21, 2026-09-21T18:00).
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

pub fn usage() -> String {
    let session_commands = [
        format_help_command(
            "account-login claude [--account NUMBER]",
            "Connect a new Claude account, or reconnect a selected cswap account",
        ),
        format_help_command(
            "accounts [--all] [--refresh] [--json]",
            "List every Claude and Codex account with its state, usage and reset times, available limit resets, the default, and the sessions on it, then the Antigravity, Grok Build, Cursor and Copilot usage",
        ),
        format_help_command(
            "accounts status [--refresh] [--json]",
            "One line per account: room with window reset times, available limit resets with each expiry, and whether an agent may switch a thread to it",
        ),
        format_help_command(
            "accounts use-reset <number|email> [--agent claude|codex] [--reset <n>] [--json]",
            "Spend one available limit reset on a saved Claude or Codex account (agents: only when the user asks)",
        ),
        format_help_command(
            "accounts hub [list|add|update|remove|setup|sign-in]",
            "List, add, change, remove or set up CLIProxyAPI hubs, or sign an account into one; keys are read from a file or standard input only",
        ),
        format_help_command(
            "sessions | s | ls [--ungrouped|-u] [--all] [--json [--full]] [--mobile-summary]",
            "List running and sleeping sessions; --all adds closed ones",
        ),
        format_help_command(
            "sessions search <text> [--project-id id] [--limit n] [--json]",
            "Search the messages of every chat",
        ),
        format_help_command(
            "find | f [--agent name] [--list]",
            "Search agent prompt history in a picker",
        ),
        format_help_command(
            "history | h [ghostex-history args...]",
            "View local agent transcripts in the alt-screen history TUI",
        ),
        format_help_command(
            "android-check [--json]",
            "Verify this computer is ready for Ghostex Android",
        ),
        format_help_command(
            "attach | a [selector]",
            "Attach to a provider session, or open the picker without a selector",
        ),
        format_help_command("resume | r [selector]", "Alias for attach"),
        format_help_command(
            "attach | a --session-id <id> [--project-id id] [--prompt-editor monaco|code-server]",
            "Flag form used by mobile and desktop remote session attach",
        ),
        format_help_command(
            "kill | k <selector|all> [--json]",
            "Close one session or every listed session",
        ),
        format_help_command(
            "sleep <selector|all> [--json]",
            "Sleep one session or every listed session",
        ),
        format_help_command(
            "wake <selector|all> [--json]",
            "Wake one session or every listed session",
        ),
        format_help_command(
            "focus <selector> [--json] | focus --agent-session-id <id> --agent <agent> --if-running",
            "Focus a live Ghostex session, including one owning an agent conversation",
        ),
        format_help_command(
            "(sleep|wake|kill) --session-id <id> [--json]",
            "Flag form used by Android sidebar actions",
        ),
        format_help_command(
            "hold-sessions-awake --sessions-json <json> [--ttl-ms <n>] [--holder-id <id>] [--release] [--json]",
            "Keep attached sessions out of a client's Auto Sleep sweep while a remote client is viewing them",
        ),
        format_help_command(
            "client-hello --client mobile --os <android|ios> [--os-version <v>] [--app-version <v>] [--json]",
            "Report a mobile client attach (OS and app version only) to the machine's usage analytics",
        ),
        format_help_command(
            "client-view --client mobile --view <mobile_*> [--json]",
            "Report which phone screen was opened (the screen's fixed name only) to the machine's usage analytics",
        ),
        format_help_command(
            "client-error --client mobile --category mobile_connect_failed [--reason <timeout|unreachable|auth_failed|ssh_failed|relay_failed|unknown>] [--json]",
            "Report why a phone could not reach this computer (a fixed reason only) to the machine's usage analytics",
        ),
        format_help_command(
            "saved-prompts <action> --payload-json json --json",
            "Read and update the daemon-owned Saved Prompts library",
        ),
        format_help_command(
            "previous-sessions [--query text] [--limit n] [--cursor c] [--project-id id] [--json]",
            "List closed sessions that can be brought back, newest closed first",
        ),
        format_help_command(
            "restore-previous-session --project-id id --session-id id [--json]",
            "Bring back a closed session as a new session (its agent resumes when it is opened) and print it",
        ),
        format_help_command(
            "import-chats [scan|run|progress] [--range 7d|30d|all] [--source id] [--project folder] [--include-missing-folders] [--confirm server:chats] [--json]",
            "List or import chats from Claude Code, the Claude desktop app, T3 Code and Codex into their projects. From inside a session, run stops first and says which Ghostex it would change and with how many chats; repeat it with --confirm only when the user asked for that import",
        ),
        format_help_command(
            "paired-device-seen --device-id <id> --json",
            "Mark a paired device as connected now (run by the mobile app over SSH)",
        ),
    ]
    .join("\n");

    let workspace_commands = [
        format_help_command("state | dump-state", "Print sidebar state as JSON"),
        format_help_command("open | o <path...>", "Open files or folders in Ghostex"),
        format_help_command(
            "edit | e [--wait] [--goto] <file...>",
            "Open files in embedded Code",
        ),
        format_help_command(
            "terminal | t [--cwd path] [--title title] [-- command...]",
            "Create a Quick terminal",
        ),
        format_help_command(
            "extensions --help",
            "Browse, install, and manage gxserver extensions",
        ),
        format_help_command(
            "acp-agents list | add --name n --command cmd | remove id",
            "Save any ACP agent's command as a Native agent",
        ),
        format_help_command(
            "tailcat status | enable | disable",
            "Inspect or toggle the tailcat remote-access sidecar",
        ),
        format_help_command(
            "app-update status | check | install [--wait] | auto on|off [--server profile] | restart (Linux packages)",
            "Update this or a connected computer's Ghostex app",
        ),
        format_help_command(
            "computer-code [--once] [--json] [--copy]",
            "Print this computer's pairing code (the one Connect a Computer shows) to paste into Connect a Computer on another computer; a computer that uses it waits for your Approve in Ghostex on a computer or phone that owns this one, which this command names; on a computer with no owner yet, or whose only owner is its own Ghostex app, approve it here when its PIN matches; --copy also puts the code on the clipboard; works on a server without the app; run it in your own terminal, not in a Ghostex session",
        ),
        format_help_command(
            "computers [--json]",
            "Which computers are free for new work (whether the user is using each one and since when, processor, memory, storage, graphics card, power, running sessions, by the rules in Settings > Coordinators > Where threads run) and which ones this one is connected to; any agent can then start, message and read sessions there with --computer <name> (sessions, agents create/send/list, coordinator start-thread, read-session-chat, read-text and the other session verbs), or with a session ref from that computer",
        ),
        format_help_command(
            "computers add <code> | remove <name> [--force] | access <name> on|off",
            "Server links: link this computer with another one's gxserver directly, no desktop app needed (two headless servers, say); paste the code ghostex computer-code prints there; you approve in Ghostex or on your phone once for each computer (one Approve links both ways when the app you approve in owns both), so a computer with no owner yet can't approve one (add says so at once and points to Connect a Computer); remove ends it on both, and leaves a link that still waits for your approval alone unless --force; run it in your own terminal, not in a Ghostex session",
        ),
        format_help_command(
            "computers reconnect <name> | wake <name>",
            "Connect again to a saved computer now, or wake a sleeping one on the same network (waking asks the user first)",
        ),
        format_help_command(
            "computers rename <name>|--default | icon [<icon>|default]",
            "This computer's own name and icon, as every device shows them; icon alone lists the icons",
        ),
        format_help_command(
            "changes [--since <today|30d|2026-12-01>] [--json] | undo <number>",
            "Everything agents changed in Ghostex on this computer (settings, features, models, projects, Spaces, Control panel switches), newest first with who and when, and one Undo for each",
        ),
        format_help_command(
            "features [--json] | on <name> | off <name>",
            "Ghostex's features and installed extensions, on or off; turning one on asks the user first, off is right away",
        ),
        format_help_command(
            "notifications clear [--before <today|30d|2026-12-01>] [--json]",
            "Clear finished notifications and Inbox reports; questions, approvals, suggestions and Live pages stay",
        ),
        format_help_command(
            "open-page <page> [--session <ref>] [--json]",
            "Show the user an Open button for a page of the app: usage, notifications, inbox, control-panel, agents-hub, automations, storage, media, devices, theme, commands, gbots or ask-ghostex",
        ),
        format_help_command(
            "phones [--json]",
            "The version of each phone app that connected since Ghostex started here, and whether it is the newest",
        ),
        format_help_command(
            "spaces [--json] | create <name> | rename <name> <new name> | delete <name> | add|remove <project> --space <name>",
            "The sidebar's Spaces and which projects are in them; deleting one keeps its projects",
        ),
        format_help_command(
            "autopilot [status|on|off|log [--last n]|project <id> on|off|session <project-id> <session-id> on|off|read-only-plan on|off] [--json]",
            "Autopilot keeps sessions going while you are away (carries on, interrupts a hung command, reloads, switches account at a limit) and logs every decision; Settings > Autopilot and Settings > Agent Permissions have its choices",
        ),
        format_help_command(
            "create-session [title] (--project-id id | --no-project) [--input text] [--start] [--group-id id] [--cwd path]",
            "Create a terminal session (ghostex projects lists the project ids; --no-project puts it in No project, in your home folder); --start materializes the live terminal immediately; --group-id (with --start) puts it in one of the project's session groups (ghostex session-groups lists them); --cwd starts it in another folder while it stays in the project",
        ),
        format_help_command(
            "create-agent <agentId> (--project-id id | --no-project) [--group-id id] [--model m] [--effort e] [--first-input-draft text] [--run-on location] [--account number|email] [--defer-start] [--standalone] [--replace-empty-sessions] [--allow-hidden]",
            "Create and start a configured agent session (ghostex projects lists the project ids); --no-project starts a chat without a project (listed in No project, working in your home folder); --group-id puts it in one of the project's session groups; an agent turned off in Settings > Agents is refused unless --allow-hidden is passed (ghostex agents types lists the visible ones); --model/--effort (Claude, Codex, Antigravity, Copilot, Grok Build, Hermes Agent; Pi and OMP take provider/model and a thinking level) apply to this session only; Empryo takes provider/model and starts on it without changing Empryo's default; --first-input-draft stages text in its input without sending; --run-on local|docker|hetzner|vercel|daytona|e2b|digitalocean|docker:<host> runs Claude, Codex, OpenCode or Pi in an agentbox box; --account starts a Claude or Codex session on that saved account (one that needs signing in is refused)",
        ),
        format_help_command(
            "board guide",
            "How to work a Project Board bead with bd: link this session first, swimlanes, review beads",
        ),
        format_help_command(
            "board start-work <bead-id> [--agent id [--allow-hidden]] [--model m] [--effort e] [--project-path path|--project-id id] [--coordinator] [--json]",
            "Dispatch a Project Board bead: reuse its usable linked session or create a new session; --coordinator sends it to the project's main coordinator instead (needs --project-id or --project-path), and its card moves to In Progress once the coordinator's session links to it",
        ),
        format_help_command(
            "board associate <bead-id> [--session-id id]",
            "Link a running session to a Project Board bead; defaults to the calling session",
        ),
        format_help_command(
            "notify --title text [--body text] [--session-id id]",
            "Post a notification to the Ghostex bell for a session; defaults to the calling session",
        ),
        format_help_command(
            "secret guide",
            "How to ask the user for a secret and use it without printing it (a sudo password, 1Password)",
        ),
        format_help_command(
            "image peek <path> [--size auto|small|medium|large|native] [--max-edge px] [--region name] [--crop x,y,w,h] [--text-only] [--no-ocr] [--no-trim] [--format auto|webp|jpeg|png] [--json]",
            "Create a cached, readable token-budgeted copy of a local screenshot or image (plus OCR text, source guess, and token estimate) so a coordinator or agent can inspect and route without reading full-Retina pixels",
        ),
        format_help_command(
            "secret request --label text --reason text [--placeholder text] [--timeout-minutes N] [--ask-again]",
            "Ask the user for a password, API key or token through a private card in this session's chat, and wait for the answer. The value never enters the chat or your context: when saved, the result names an owner-only file (kept as long as the user picked on the card: no expiry, 1 week or 1 month) to read inside the command that needs it. The user can also write back (status \"replied\"): the card stays open, so act on their words and run the same request again to go on waiting. Use it instead of asking for a secret in chat, and for a sudo password",
        ),
        format_help_command(
            "secret withdraw <request id>",
            "Take back this session's own open secret request when it is no longer needed; its card closes everywhere",
        ),
        format_help_command(
            "grokbot [status] | connect [<url>] [--key-stdin] | notify [--kind ask|blocked|done|report|info] \"<text>\" | test | disconnect | brief | instructions",
            "Connect the Ghostex bot in Grok Bot (xAI) so the user can drive agents from it and agents can reach them: connect keeps its webhook routine's address and key (asked without showing it, never printed), notify sends the user a note through it, brief is the bot's current command list",
        ),
        format_help_command(
            "needs-you add \"what to do\" [--detail text] [--command text] [--window id|app] [--answer label]... | list [--all] | done Q<n> | drop Q<n>",
            "Put a step only the user can do (a sudo command, a tap on their phone, a sign-in, a check by eye) above this session's chat box as a to-do with a Done button; it stays until they press Done or you clear it, and their answer arrives as \"Q61: Done\". Add one without being asked whenever such a step blocks your work. Pass --window <id|app> on a Mac when the step happens in another window on this computer so tapping its notification opens that window only",
        ),
        format_help_command(
            "message show <M12|G9jt7.M12> | list [--last N] [--grep words]",
            "Read one of the user's numbered messages whole (M12 in this chat, G9jt7.M12 in another), or list this chat's with their first line. When the user points at a message (a pill, #M12 or G9jt7.M12, not a bare M12), its start is already quoted at the bottom of their prompt",
        ),
        format_help_command(
            "question show <Q12|G9jt7.Q12> [--json]",
            "Read one question whole by its tag: its words, detail, choices, whether it is answered, the answer, and where it was asked (a work item, a Needs you to-do, a form in the chat or a Live page). When the user points at a question, work item or Live page in their message, a short quote of it is already at the bottom of their prompt",
        ),
        format_help_command(
            "work item add|now|step|ask|wait|done|drop|list … | work topic [\"one line\"] | work next-tag",
            "Keep this session's work items and its Topic in the Work panel (ghostex coordinator item is the same command); an ordinary session keeps its own while the Work items extension is on. ghostex work --help has the rules",
        ),
        format_help_command(
            "secret providers [list|add --name text --account text|remove <id>|check --provider id --reference op://…]",
            "List, add, remove or test the 1Password accounts Ghostex reads saved keys from (Settings > Secrets); check says only whether a reference can be read, never its value",
        ),
        format_help_command(
            "feedback send --title text --body-file file --github-user name [--image file]... [--attach file]... [--dry-run]",
            "File a Ghostex bug or feedback issue on GitHub through the Ghostex feedback relay, with screenshots (--image) and up to three .txt/.log/.md/.jsonl/.json/.zip files of 2 MB (--attach); --dry-run prints the request instead",
        ),
        format_help_command(
            "feedback comment --issue number --body-file file [--image file]... [--attach file]... [--token key] [--dry-run]",
            "Post a follow-up on an issue you sent earlier from this computer, as a comment there (--token for one sent from another computer)",
        ),
        format_help_command(
            "feedback brief --github-user name [--image file]...",
            "Get a report folder and the steps Send Bug / Feedback's agent follows to file an issue (read only, private things kept out, the draft shown to the user before feedback send posts it); posts nothing",
        ),
        format_help_command(
            "show <file.html> [--computer name] [--title text] [--replaces page]... [--purpose request|approved-design|preview|report] [--json] [--allow-broken --reason text]",
            "Publish a Live page (once called a Ghostex page or gx page): repairs safe mechanical slips, then runs the full six-size check (360, 600, 900 and 1280px, plus 360 and 900px at 130% text) along with generic-title and question-placement guards BEFORE publishing, and refuses before printing the ```visual card while overflow, overlap, unpickable cards, repeated lists, generic titles or bunched questions remain (--no-check is refused; for a rare emergency pass --allow-broken --reason \"<why>\"). Pass --replaces <page-id|url|file.html> (repeatable) to retire an earlier Live page published from a different file (including a worker thread replacing a page held by its parent coordinator). Pass --purpose only when the page truly is that, so a Finished card linking it names it: request (where the user asked for the work: View original request), approved-design (the mockup the user chose: View approved design), preview (screenshots of the finished implementation: Preview changes) or report (findings or results: View report); leave it out otherwise and the card says Open Live page. The same checks run locally for --computer <name> pages too. Once published, prints the ```visual block that shows the page as a card in chat; questions written as <gx-questions> (or ghostex.submit(answers)) send the reader's answers back as a message. Ghostex paints the page's backdrop and glass cards itself; follow `ghostex visual guide pages` and `ghostex visual guide example`",
        ),
        format_help_command(
            "page retire <page|url|file.html>... [--discard-answers] [--json]",
            "Retire Live pages you published and then replaced or no longer need: each page (its id, its address, or its HTML file path) and its open questions stop waiting on the reader in every chat that shows it (also one that printed its block after yours), so they leave the dock, the ? pill, the board's Needs you and the sidebar's dot on every computer and phone; the page still opens. Active worker threads may retire Live pages held by their own parent coordinator (including imported pages). A newer ghostex show of the same file already retires its older pages by itself, in every chat that shows them. A page where the reader typed answers they have not sent stays in their Inbox; pass --discard-answers to retire it anyway and drop those answers",
        ),
        format_help_command(
            "page card <page> <Q12> working|finished|left [--thread ref] [--link url] [--text words] [--json]",
            "Show on a Live page how the work of one card goes, after the reader sent that card on its own (a <ghostex-page-card> message): working with the session that does it, finished with a link to the result, or left when they asked to leave it. The card names its question's tag, or its name. A card whose thread is marked done shows Finished by itself",
        ),
        format_help_command(
            "visual check <file.json|-|page.html> [--width N] [--text-scale P] [--light] [--out file.png]",
            "Draw a Ghostex visual (a ```visual block's JSON) to a PNG and print its path, or read a Ghostex form (a ```questions block) and list its questions, so an agent can check it before replying. Given a page (.html), opens it in headless Chrome at 360, 600, 900 and 1280px and with 130% text at 360 and 900px, saves a screenshot of each and lists, by CSS selector, what overflows its box, is cut off or is drawn over other text; it fails while anything does",
        ),
        format_help_command(
            "run-agent <agentId> (--project-id id | --no-project) [--allow-hidden]",
            "Run a configured agent button; a hidden agent needs --allow-hidden",
        ),
        format_help_command(
            "run-command <commandId>",
            "Trigger a renderer command button; use run-action for project and Global quick actions",
        ),
        format_help_command(
            "click-button <agent|command> <id>",
            "Trigger a renderer sidebar button; use run-action for project and Global quick actions",
        ),
        format_help_command(
            "projects [--all] [--json] [--computer name]",
            "List the projects with their ids, the --project-id that create-session, create-agent and the other project verbs take; --all adds parked projects (Recent Projects); read-only",
        ),
        format_help_command(
            "projects close <project>|--unused-for <30d|4w> [--dry-run] | reopen <project>",
            "Close a project, or every one not used for that long, into Recent Projects (its chats stay), or open one again; pinned projects and ones with a chat running are left alone by --unused-for",
        ),
        format_help_command(
            "projects find [words] [--json]",
            "Where a project could be: this computer's projects, other folders in the projects folder, your other computers (with what isn't pushed there and a link that opens it there) and your GitHub; read-only",
        ),
        format_help_command(
            "projects open <project id|name|folder> [--then text]",
            "For the agent of a chat started with Ask an agent: adds that project to the sidebar if needed and brings the chat into it when the reply is finished; --then is what the chat goes on with there",
        ),
        format_help_command(
            "project status [--computer name | --all-computers] [--project-id id] [--json]",
            "This project's git state here and on every connected computer, as one table: uncommitted files, commits not on origin, stashes, and each submodule and worktree; an offline computer shows when it was last seen. Run it before a release; read-only",
        ),
        format_help_command(
            "switch-project (--project-id|--path|--name) <value>",
            "Switch active project",
        ),
        format_help_command(
            "move-project --project-id id --direction up|down",
            "Move a project in the desktop sidebar order",
        ),
        format_help_command(
            "add-project <path> [--name name] [--create-if-missing] [--workspace name|id]",
            "Add a project to Ghostex (in Personal unless --workspace names another workspace); --create-if-missing creates the folder first",
        ),
        format_help_command(
            "remove-project (--project-id id|--path path|--name name)",
            "Remove a project from Ghostex and delete its session records; the folder on disk is kept. The endpoint only deletes records and does not close running terminals, so close-session them first. A name shared by two projects fails with the matches listed",
        ),
        format_help_command(
            "relocate-project --project-id id --path <folder> [--json]",
            "Point a project whose folder is missing at the folder it is in now; its sessions move with it. Nothing on disk changes",
        ),
        format_help_command(
            "rename-project (--project-id id|--path path|--name name) <new name> [--computer name] [--json]",
            "Change a project's name in Ghostex; its id, folder, sessions, history, groups, board and settings stay. The folder on disk keeps its name. A worktree is renamed with Rename Worktree in the sidebar instead",
        ),
        format_help_command(
            "project-icon (--project-id id|--path path|--name name) [automatic|letter|<icon>] [--color #rrggbb] [--picture file] [--computer name] [--json]",
            "Change the icon a project shows in Ghostex: the logo found in its folder (automatic), the first letter of its name, one of the icons of Edit Project (`project-icon --help` lists them) or a picture file. With none of these it looks for the logo again and says which file it is. Nothing in the folder changes",
        ),
        format_help_command(
            "project-folder <add|remove|main> <folder> (--project-id id|--path path|--name name) [--json]",
            "A project's extra folders beside its main folder: add one (this computer only), remove one (nothing on disk changes) or make one the main folder, where chats start. Claude and Codex get extra folders as --add-dir, Gemini as --include-directories, other agents are told the paths; Changes and Files cover every folder. Running chats keep their folders until they restart",
        ),
        format_help_command(
            "move-project-folder (--project-id id|--path path|--name name) <new folder path> [--dry-run] [--force-open-files] [--json]",
            "Move a project's folder on disk (same drive) and point Ghostex at it: the project, its sessions (Claude and Codex resume in the new folder), worktrees, board and automations. Refuses, changing nothing, while one of its sessions runs, another program works inside the folder or has files there open, or Files has unsaved changes there; --dry-run lists what would change; --resume or --abandon a move that stopped part-way. This computer only; agents run it only when the user asked for the move",
        ),
        format_help_command(
            "group-project (--project-id id|--path path|--name name) --group title",
            "Move a project into a named sidebar group, creating the group when needed",
        ),
        format_help_command(
            "browse-directories <partialPath> [--cwd dir] [--limit n] --json",
            "List directory suggestions for an Add Project path input",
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
            "Clone a repository and register it as a project (waits for the job); a folder that already holds something becomes the parent, or with --new-folder stops the clone",
        ),
        format_help_command(
            "restore-recent-project --project-id id --json",
            "Restore a parked project to the active sidebar",
        ),
        format_help_command(
            "read-sidebar-project-collections --json",
            "Print the durable sidebar project collections state",
        ),
        format_help_command(
            "update-sidebar-project-collections --state-json json --json",
            "Replace the collections state; prints the normalized result",
        ),
        format_help_command(
            "read-sidebar-spaces --json",
            "Print the durable sidebar spaces state",
        ),
        format_help_command(
            "update-sidebar-spaces --state-json json --json",
            "Replace the spaces state; prints the normalized result",
        ),
        format_help_command(
            "read-custom-session-tags --json",
            "Print the daemon's custom session tag catalog",
        ),
        format_help_command(
            "update-custom-session-tags --state-json json --json",
            "Replace the custom session tag catalog; prints the normalized result",
        ),
        format_help_command(
            "focus-session <id|--index n|--session-number n>",
            "Focus a session by raw selector",
        ),
        format_help_command(
            "acknowledge-session-attention <selector>",
            "Mark a session's shared attention event as seen",
        ),
        format_help_command(
            "mark-session-unread <selector>",
            "Mark a session unread so its unseen indicator shows",
        ),
        format_help_command("focus-group <groupId>", "Focus a project group"),
    ]
    .join("\n");

    let quick_action_commands = [
        format_help_command(
            "quick-actions --help",
            "Show the complete Terminal and Browser quick-action workflow",
        ),
        format_help_command(
            "save-command --command-id id --name name --command command [--path path]",
            "Create or update a Terminal quick action through gxserver",
        ),
        format_help_command(
            "save-command --type browser --command-id id --name name --url url [--path path]",
            "Create or update a Browser quick action through gxserver",
        ),
        format_help_command(
            "run-action <commandId> --project-id id [--scope project|global]",
            "Run a Terminal action in a session or return a Browser action URL (ghostex projects lists the project ids); --scope global runs a Global Action in that project",
        ),
        format_help_command(
            "run-in-terminal --project-id id [--session-id id|--cwd path] [--paste] [--json] (--command text | -- command...)",
            "Run a command in the project's Commands panel terminal (a new terminal in the session's folder without one; ghostex projects lists the project ids); --paste types it without pressing Enter",
        ),
        format_help_command(
            "shown-command open <id> [--version v] [--workspace-id id] [--json]",
            "Open a new No project terminal with a command Ghostex shows typed in but not run, so you only press Enter (ghostex shown-command help lists the ids: linuxUpdate, ghAuthLogin, sshServer and more)",
        ),
    ]
    .join("\n");

    let settings_and_help_commands = [
        format_help_command(
            "settings list [--json] [--writable] [--tab id]",
            "List every app setting with its current value, type, and default",
        ),
        format_help_command(
            "settings get <key> [--json]",
            "Show one setting's value, meaning, options, and where it lives in Settings",
        ),
        format_help_command(
            "settings set <key> <value> [--json]",
            "Change an agent-writable setting through the running desktop app",
        ),
        format_help_command(
            "settings reset <key> [--json]",
            "Restore a setting to its default through the running desktop app",
        ),
        format_help_command(
            "settings open [<key>] [--tab id] [--json]",
            "Open Settings on a tab, with the setting's row searched",
        ),
        format_help_command(
            "settings hotkeys [list|get|set|reset] ...",
            "List hotkeys, or change, unassign or reset one (or --all) through the running desktop app",
        ),
        format_help_command(
            "settings export <file> [--json]",
            "Save this computer's settings to a JSON file for another computer (no secrets or sign-ins)",
        ),
        format_help_command(
            "settings import <file> [--dry-run] [--json]",
            "Apply a settings export here through the running desktop app and list what changed",
        ),
        format_help_command(
            "broadcast [on|off|status] [--json]",
            "Turn Broadcast mode on or off (it hides keys, emails, IPs and account names on screen while the user streams), or print whether it is on; while it is on, never print keys, tokens, emails or IPs in full",
        ),
        format_help_command(
            "theme [read|list|apply|set <key>=<value> ...|background|save|community|submit|undo|redo|history] [--json]",
            "Read the look settings, list and apply themes, change several settings as one change, undo or redo it, list the last 20 changes (ghostex theme --help)",
        ),
        format_help_command(
            "guide [list|overview|features|settings|hotkeys|connectors]",
            "Print one chapter of the built-in Ghostex guide; list names the chapters, and with no chapter it says where to search the guide",
        ),
        format_help_command("guide --help", "Show Ghostex Help: the built-in guide's chapters"),
        format_help_command("version | --version | -v", "Print the Ghostex version"),
        format_help_command(
            "docs [search <words>|read <page>[#section]|export|open [<page>[#section]]]",
            "List, search and read the Ghostex docs (ghostex.dev/docs), print all of them, or open a page in the Docs window",
        ),
        format_help_command(
            "agent-guide",
            "Print what an agent running in Ghostex can do: Live pages, Ghostex forms and visuals in the chat, the browser, other agents, secrets, and the guide to read for each job",
        ),
        format_help_command(
            "help guide",
            "Print how Ghostex Help answers questions about Ghostex and changes settings, the theme and hotkeys for the user",
        ),
        format_help_command(
            "help ask \"<question>\" [--new] [--timeout-seconds N] [--json]",
            "Ask a Ghostex Help session (the agent for Ghostex's own prompts following `ghostex help guide`) and print its answer once it finishes",
        ),
    ]
    .join("\n");

    let automation_commands = {
        let mut lines = vec![format_help_command(
            "automations --help",
            "Show the complete scheduled automation workflow",
        )];
        lines.extend(automation_help_commands());
        lines.push(format_help_command(
            "bd <args...>",
            "Compatibility passthrough to the machine-installed Beads CLI",
        ));
        lines.join("\n")
    };

    let input_commands = [
        format_help_command("send-text <selector> <text>", "Type text into a session by id or quoted title"),
        format_help_command("send-enter <selector>", "Send Enter to a session by id or quoted title"),
        format_help_command("send-key <selector> <key>", "Send enter, ctrl-c, escape, tab, or arrow keys"),
        format_help_command("send-message <selector> <text>", "Type text and Enter into an existing session"),
        format_help_command("read-text <selector> [--lines n | --all] [--visible] [--json]", "Read the last 40 terminal lines by id or quoted title"),
        format_help_command("search-agent-prompts [--query text] [--agents a,b] [--known-agents a,b] [--project path] [--group-by-day] [--limit n] [--offset n] --json", "Search every prompt this machine has sent to an agent (the GUI behind gx f); Muse Code prompts are included only when --known-agents names muse, the agents the caller can show"),
        format_help_command("read-agent-prompt-text --key <key> --json", "Read one prompt's full text by the key a search row reported"),
        format_help_command("toggle-agent-prompt-favorite --key <key> [--favorite true|false] --json", "Star or unstar a prompt; shares gx f's favorites file"),
        format_help_command("resolve-agent-prompt-launch --key <key> [--action resume|fork] [--fork-agent id] --json", "Resolve whether opening a prompt focuses a live session or runs a command"),
        format_help_command("read-session-chat <selector> [--subagent name-or-id] [--limit n] [--before-offset n] [--history-mode turns|detail] [--preserve-newest] [--wait-ms n --fingerprint f] --json", "Read a session or subagent transcript; --wait-ms long-polls the main chat; without --before-offset, --history-mode turns starts at the newest turn"),
        format_help_command("read-session-chat <selector> --all|--grep <text> [--role user,assistant] [--context n] [--before n] [--after n] [--since date] [--until date] [--last n] [--history-mode detail] [--format text|json]", "Read a whole thread in one call: --all walks it to the first turn, --grep searches it (a|b for either word), --context keeps rows around each match, --since/--until/--last trim it, --format text prints a readable conversation; read-session-chat --help has examples. <selector> can be a title, session id, global ref, zmx name, agent session id, or Copy > Ghostex Details' Session ID or Routing ID"),
        format_help_command("move-session-to-project <selector> --to <project> [--if-idle] --json", "Move a chat into another of your projects (id, name or folder) as the same chat, with its history, under a new ref; a working agent is stopped, and with --if-idle the chat stays instead"),
        format_help_command("bring-back-fork <selector> [--json]", "Send a forked session's new turns back into its parent conversation, waking a stopped parent first"),
        format_help_command("switch-chat-agent <selector> --agent-id <id> [--model <model>] [--effort <effort>] [--stop-working] --json", "Switch a chat that has a conversation to another agent, as the same chat; --stop-working stops a turn that is running"),
        format_help_command("switch-draft-agent <selector> --agent-id <id> --json", "Switch an unprompted draft session to another project agent"),
        format_help_command("send-session-chat-key <selector> --key <key> --json", "Queue Enter or a shifted option key behind this session's pending chat writes"),
        format_help_command("select-session-chat-model <selector> [--model <model> --effort <effort>] [--scope session|default] [--mode <mode>] [--fast-mode on|off] [--permissions ask-for-approval|approve-for-me|full-access|read-only] [--defer] --json", "Change chat model, effort or mode; --permissions changes a Codex session's permission mode; --scope session applies it to this session without changing the agent's default (Claude, Codex 0.157 or newer, OpenCode); --defer queues the choice until the agent is ready"),
        format_help_command("read-session-chat-skills <selector> --json", "List skills available to the session's agent"),
        format_help_command("read-session-chat-files <selector> --json", "List the session project's files for @ mentions"),
        format_help_command("read-session-files-links <selector> --json", "List every attachment, file and link the session mentioned, and for a coordinator its threads too, grouped by session"),
        format_help_command("read-session-details <selector> [--refresh] --json", "Read what the Session details panel shows for a Claude session: where it runs, its context use and Claude's own breakdown of it, connectors, skills, memory files, changes and finished background commands; --refresh asks Claude for a fresh breakdown (needs the Session details panel extension)"),
        format_help_command("send-session-chat-message <selector> <text>", "Send a chat message into an agent session"),
        format_help_command("answer-session-chat-prompt <selector> --answer-json '<json>'", "Answer a pending question/approval prompt or an on-screen picker row"),
        format_help_command("rewind-session-chat <selector> --message-id <uuid> --json", "Drive Claude Code or Codex rewind to the point before a user prompt"),
        format_help_command("interrupt-session-chat <selector>", "Interrupt the session's running agent turn"),
        format_help_command("handoff-session-chat-draft <selector>", "Move the agent CLI's composer draft out of the terminal and print it"),
        format_help_command("read-session-chat-queue <selector> --json", "Read the session's queued chat prompts and synced composer draft"),
        format_help_command("session-chat-rpc <method> --params-base64 <base64 json>", "Perform one session chat request for a remote chat client and print its outcome"),
        format_help_command("queue-session-chat-prompt <selector> <text>", "Queue a prompt for delivery the next time the agent stops"),
        format_help_command("update-session-chat-queued-prompt <selector> --prompt-id <id> [--text '<text>'] [--retry]", "Edit a queued prompt, or move a failed one back to queued"),
        format_help_command("remove-session-chat-queued-prompt <selector> --prompt-id <id> --json", "Delete a queued prompt and print the row that was removed"),
        format_help_command("reorder-session-chat-queue <selector> --prompt-ids <id,id,...>", "Reorder the queue; unlisted rows keep their order after the listed ones"),
        format_help_command("send-session-chat-queued-prompt <selector> --prompt-id <id>", "Deliver a queued prompt right now, regardless of agent state"),
        format_help_command("set-session-chat-draft <selector> --content '<text>' --client-id <id>", "Sync the unsent composer draft; empty content clears it"),
        format_help_command("export-transcript <selector> [--project-id id] [--include-commands true|false] [--include-patches true|false] [--include-reasoning true|false] [--last-turns n] [--json]", "Export the session's agent transcript to a markdown file and print its path"),
        format_help_command("count-transcript-turns <selector> [--project-id id] [--include-commands true|false] [--include-patches true|false] [--include-reasoning true|false] [--json]", "Count the transcript's turns and the export's size for each last N turns, without writing a file"),
        format_help_command("wait --for <duration> <reason> -- <program> [args...]", "Run a background task in your thread or GBot chat and pause quiet reminders for up to 8h. End it with ghostex wait cancel"),
        format_help_command("wait-for-text <selector> <regex> [--timeout-seconds n] [--interval-seconds n] [--lines n] [--json]", "Poll a session until a scrollback line matches the regex; exits 1 on timeout or dead session"),
        format_help_command("rename <session> <title> [--json]", "Rename a session, by its alias, id or title"),
        format_help_command("rename-session <sessionId> <title> [--json]", "The same as rename"),
        format_help_command("rename-session --session-id <id> --title <title> [--json]", "Flag form used by Android SSH actions"),
        format_help_command("rename-command <selector> <title>", "Rename a session through its agent's own rename command, waking a sleeping session to deliver it"),
        format_help_command("clear-command <selector> [--timeout <seconds>] [--no-wait] [--json]", "Start a Claude Code or Codex session's conversation over (its own /clear) in the same session, and print the new conversation id; refused while it works, waits on you or has queued messages"),
        format_help_command("compact-command <selector> [--timeout <seconds>] [--no-wait] [--json]", "Compact a Claude Code or Codex session's conversation (its own /compact) and wait for it to finish; same refusals as clear-command"),
        format_help_command("session-note read --session-id <id> [--project-id id] [--json]", "Read the note attached to the session's agent conversation (needs Session notes on in Settings > Extensions)"),
        format_help_command("session-note save --session-id <id> [--project-id id] --note '<text>' [--json]", "Attach a note to the session's agent conversation; an empty note clears it"),
    ]
    .join("\n");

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
    let ui_commands = [
        format_help_command(
            "lanes [show <lane>] | new | rename | merge | split | delete | move | add | remove | own | coordinator | hide | unhide | holds | undo | history | suggestions | guide",
            "Ghostex Flow's lanes (Beta): list them with their chats, put projects and chats in them, say which accounts and apps a Space's chats use, and take a change back; --help has each form",
        ),
        format_help_command(
            "app show <app.html> | list | guide",
            "Ghostex Apps (Beta): publish an HTML app the user keeps and can install, list the apps, read how to build one",
        ),
        format_help_command(
            "floating-editor | fe -- <editor> [args...]",
            "Open a draggable terminal overlay",
        ),
        format_help_command(
            "floating-monaco-editor | fme <file>",
            "Open the standalone Ghostex Editor app",
        ),
        format_help_command(
            "editor-daemon <ensure|status|warm|shutdown>",
            "Manage the standalone Ghostex Editor daemon",
        ),
        format_help_command(
            "(close|restart|fork|reload)-session <id>",
            "Manage a session lifecycle",
        ),
        format_help_command(
            "sleep-session|pin-session <id> [true|false]",
            "Set raw session flags",
        ),
        format_help_command(
            "pin-session <id> true --sidebar-order <n>",
            "Pin a session at a place among the pinned sessions (lower comes first)",
        ),
        format_help_command(
            "park-session <selector> [true|false] --json",
            "Park or unpark a session, honoring Sleep session when parking",
        ),
        format_help_command(
            "issues status | linear-key [--project-id id] [--clear]",
            "Issues Workflow (formerly work-mode, which still works as an alias): say what is set up (it is on for every project once a Linear key applies, its workspace is signed in to Jira, or gh is signed in), or save the Linear API key from stdin (only you, from a terminal outside Ghostex; agents are refused)",
        ),
        format_help_command(
            "issues jira --site acme.atlassian.net --email you@acme.com [--workspace name|id] | jira --clear [--workspace name|id]",
            "Sign a workspace in to Jira Cloud: the API token is read from stdin and checked with Jira before it is saved; --clear signs out (only you, from a terminal outside Ghostex; agents are refused)",
        ),
        format_help_command(
            "issues create-ticket --title t [--description d] [--team-id id] [--linear-project-id id] [--no-assign] [--start] | start <SPX-1245|#218|PR link> [--source linear|github|jira] [--pr 412] [--agent id] [--model m] [--effort e] [--cloud [--provider claude-code] [--prompt-file path]]",
            "Create a ticket assigned to you (a Linear ticket, or a GitHub issue when the workspace's tracker is GitHub; Jira issues are created on Jira's own page), or start an agent on a ticket in a worktree on its branch, linked to it; nothing is sent to the agent. A ticket ID is read as a GitHub issue number, else as a Jira issue in a project whose tracker is Jira, else as a Linear ticket; --source names the tracker to read it as. --cloud starts a Claude Code cloud session on the ticket's branch instead, with the file's task or one drafted from the ticket, and prints its link",
        ),
        format_help_command(
            "issues tracker [linear|github|jira] [--workspace name|id | --project-id id | --path path]",
            "Show or set the workspace's primary tracker: Linear tickets & projects, GitHub issues & projects, or Jira (a team workspace's owners set it for the whole team, Linear or GitHub only)",
        ),
        format_help_command(
            "issues cleanup <session> clean-up|keep",
            "Answer the offer a session gets when its linked PR is merged: remove its worktree and park it, or keep both",
        ),
        format_help_command(
            "workspace list | create <name> [--kind work|personal] | rename <workspace> <new name> | move-project <project> <workspace> | instructions <workspace> [--set <text> | --clear] | delete <workspace>",
            "List this computer's workspaces and their projects, read a workspace's instructions, or change workspaces. Creating, renaming, deleting, moving projects, and setting or clearing instructions only work in Settings > Workspaces, on your phone, or from a terminal outside Ghostex (agent sessions and Ghostex terminal panes are refused); a workspace is named by id or name",
        ),
        format_help_command(
            "tools allowed [--project-id id] [--json] | forget <number>|--all --project-id id",
            "List what each project's Native chats may always run through Ghostex's own tools (what you picked with Always allow in this project on a card), or take it back so they ask again",
        ),
        format_help_command(
            "connectors how <service> | setup <service> [--via server|composio|gh] [--name <name>] [--wait [minutes]] | check [<service>] | open [map|services|composio|executor|cli|rules] | guide",
            "Connect a service for the user the best way: how says where it stands and the best way in this workspace (Slack, Google, GitHub, Linear, Notion, Jira…), setup does it (the user signs in on the service's own page; inside a chat that step shows above the chat box as a to-do with the link, and --wait waits for it, then clears it), check says what works and the command that fixes the rest, open opens Settings > Connectors at that section for what only the user may do, and guide prints the Connectors chapter (which way for which service, and why). Inside a chat the workspace is the chat's own",
        ),
        format_help_command(
            "connectors [status] | sign-in | sign-out | refresh | connect <app> | disconnect <app> | tools | call <tool> [--args <json>]  (each takes --workspace name|id; sign-in and connect take --no-open and --wait)",
            "A workspace's connectors: sign it in to Composio in your browser, connect one of its apps (gmail, slack, discordbot to read a Discord server…) or disconnect one, list the apps and tools its agents get, and run a tool that only reads. Signing out and disconnecting are the user's, in Settings > Connectors",
        ),
        format_help_command(
            "connectors gh|gws [status] | sign-in | sign-out | gws client <client_secret.json>|default  (each takes --workspace name|id; sign-in takes --no-open and --wait)",
            "A workspace's own GitHub CLI or Google Workspace CLI sign-in: Claude and Codex agents started in that workspace use it instead of your usual one. Signing out is the user's, in Settings > Connectors",
        ),
        format_help_command(
            "connectors rules | rule <tool|all> <ask|allow|never|default>  (each takes --workspace name|id)",
            "What a workspace does when an agent's connector call would send, post, change or delete something: ask on a card in the session (the default), allow it, or never run it, for every call or one tool",
        ),
        format_help_command(
            "connectors executor [status] | setup --server-id <id> [--local | --hosted] [--cancel <request-id>] | install | sign-in [--host <url>] [--no-open] | this-computer | sign-out | remove-old",
            "This computer's Executor CLI, shared by every workspace: install it with Executor's own installer, sign it in to executor.sh (or a self-hosted Executor) or out, use a Local Executor on this computer without signing in (this-computer; sign-out stops using it), and remove what the old built-in Executor left. Add apps and their accounts in Executor itself. On the main computer for connectors, setup alone asks for installation only if missing. Use --local for a separate owner-approved switch to this hub’s local apps without signing out. Only --hosted offers executor.sh login. No custom host or command",
        ),
        format_help_command(
            "connectors main [auto|this|<computer>]",
            "Which computer holds your connector sign-ins: your other computers send their agents' connector calls there, and sign-ins started on them finish there. auto (the default) uses the main computer picked in Settings > Sync, else this computer; without a value it shows the pick and whether that computer answers",
        ),
        format_help_command(
            "connectors list | add <service|url> [--name <name>] [--no-open] [--wait] | reconnect <name> [--wait] | remove <name>  (each takes --workspace name|id)",
            "A workspace's connections to services' own MCP servers (linear, notion, atlassian, sentry, supabase, stripe, or any server's https:// address): add one and sign in once in your browser, sign it in again, or remove it; --name tells two connections to one service apart (Linear · acme). Agents in the workspace find their tools with mcp_search_tools and run them with mcp_call_tool. Agents may add the services Ghostex knows; adding a server by its address and removing one are the user's, in Settings > Connectors",
        ),
        format_help_command(
            "connectors map  (takes --workspace name|id)",
            "The Connectors Hub map: per workspace, which services each agent account reaches and how (through the hub, as a Claude login's own claude.ai connector, or from the agent's own MCP settings; one reached several ways loads each), and what each agent's own settings hold",
        ),
        format_help_command(
            "connectors check-login <account id> [--service <name>]",
            "Check which claude.ai connectors and MCP servers a saved Claude login has (its Claude starts for a moment without using any messages), and with --service whether that service is there now. The map shows what it found. Adding a service to a login is the user's, in Settings > Connectors",
        ),
        format_help_command(
            "connectors reload <session>",
            "Reload a chat's connectors: the agent restarts on its own conversation now if it is idle, else right after its current reply, and loads its claude.ai connectors and MCP servers again. The same as Session details > Connectors > Reload connectors",
        ),
        format_help_command(
            "team join <invite link> [--name n] [--slack-user U… --slack-code gxl_…] | status | invite | identity [--slack-user U… --slack-code gxl_…] [--linear-user id] | threads <ticket> | ping | leave | deploy [--team-name n] [--project slug] [--convex-team slug] [--dev]  (each takes --workspace name|id)",
            "Connect a Work workspace to its team's Convex project: join with an invite link, or deploy Ghostex's functions with your Convex CLI login.",
        ),
        format_help_command(
            "team flow [show] | set [--working-channel C…] [--watch-only C1,C2] [--default-run cloud|local] [--linear-team KEY] [--qc-owner U…] [--instructions-file path] | map <channel> --repo owner/name [--project name] [--linear-team KEY] [--linear-project name] | unmap <channel>",
            "Read or change the team's Slack flow: the working channel, watch-only channels, which repo each channel's work goes to, where new work runs, and the team instructions.",
        ),
        format_help_command(
            "team slack-manifest [--name n] | slack-connect [--dev] | linear-connect [--remove] | own-linear-key on|off",
            "Print the Slack app manifest for this team; store the Slack bot token and signing secret on the team's Convex project (read from stdin); owners set or remove the team's Linear key (read from stdin); own-linear-key on creates the Slack tickets you request with this workspace's Linear key instead",
        ),
        format_help_command(
            "slack post [--session <session>] \"<text>\" [--final]",
            "Post to the Slack working thread of the session's ticket; --final also posts it once in the threads the request came from",
        ),
        format_help_command(
            "link-session <selector> [--pr n|url|none] [--linear SPX-1,SPX-2|none] [--issue n|none] [--jira ACM-1,ACM-2|none] [--linear-project name|none] [--github-project owner/number|none] [--auto] | --candidates pullRequest|linearIssue|linearProject|githubIssue|githubProject [--query text]",
            "Link a session to a PR, Linear, GitHub or Jira issues, a Linear project or a GitHub Project; --auto goes back to what its branch says; --candidates lists what the Link to picker suggests",
        ),
        format_help_command(
            "link add|remove|restore|pin|unpin|watch|unwatch|merge|ready|close|task fix|resolve|refresh|list [<url|#123|owner/repo#123|!123|ABC-123>] [--session <session>] [--issue] [--json]",
            "Add, remove, restore, pin, unpin or list the PRs, GitHub issues and Linear tickets a session is linked to; restore brings back a link you removed, pin keeps one at the top of every list and in the sidebar, watch makes a PR's changes message the agent, merge, ready and close act on a PR, task fix|resolve prints the Fix or Resolve task for a PR, refresh reads them now; without --session it is the session the command runs in, so an agent can report the PR or issue it opened",
        ),
        format_help_command(
            "tag-session <id> <tag|none>",
            "Set or clear a session tag (built-in tag, or a custom tag by name or id)",
        ),
        format_help_command(
            "session-groups [--project-id id] [--json]",
            "List the session groups of every project, or of one: group id, title and member session ids. The group verbs below edit them through the running Ghostex app",
        ),
        format_help_command(
            "create-session-group --project-id id [--title title] [--json]",
            "Make a session group in a project (named Group <n> without --title) and print its group id",
        ),
        format_help_command(
            "rename-session-group --project-id id --group-id id --title title [--json]",
            "Rename a session group",
        ),
        format_help_command(
            "delete-session-group --project-id id --group-id id [--json]",
            "Close a session group and its sessions, as the sidebar's Close Group does; the closed sessions head the History list, where they can be restored",
        ),
        format_help_command(
            "move-session-to-group <selector> --group-id id [--json]",
            "Put a session in one of its own project's session groups",
        ),
        format_help_command(
            "remove-session-from-group <selector> [--json]",
            "Take a session out of its session group, back to the project's own list",
        ),
        format_help_command(
            "delayed-send <id> (--delay-ms <n> | --when-agent-finishes | --when-all-agents-finish) | --cancel",
            "Arm or cancel a Session Automations Enter trigger",
        ),
        format_help_command(
            "close-after-done <id>",
            "Toggle Close After Done for a session",
        ),
        format_help_command(
            "browser --help",
            "Show embedded CEF browser control and MCP setup",
        ),
        format_help_command(
            "browser-use --help",
            "Pages in Chrome, Edge or Electron apps: read the cua-driver skill",
        ),
        format_help_command(
            "computer-use --help",
            "Desktop apps through Cua Driver: read the cua-driver skill",
        ),
        format_help_command(
            "spaceo --help",
            "SpaceO status and recovery (macOS only)",
        ),
        format_help_command(
            "spaceo guide",
            "Private preview safety",
        ),
        format_help_command(
            "spaceo status [--json]",
            "Say whether SpaceO can give agents screens, or why it is stuck (read-only)",
        ),
        format_help_command(
            "spaceo repair",
            "Unstick SpaceO with its operator recovery; for you at a terminal, never for agents",
        ),
        format_help_command(
            "cli --help",
            "How to work with the Ghostex CLI, and the guide for each job",
        ),
        format_help_command(
            "agents --help",
            "Communicate and coordinate with other agents",
        ),
        format_help_command(
            "agents guide",
            "How to work with other agents: habits, Copy > Ghostex Details, other computers, stuck sessions, reading a thread, renaming",
        ),
        format_help_command(
            "agents default <agent> [--model <model>] [--effort <effort>] | --reset",
            "The model and effort new chats of an agent start on",
        ),
        format_help_command(
            "agents show|hide <agent>",
            "Show or hide an agent in the new chat menu",
        ),
        format_help_command(
            "agents switch-account <session-ref> --account <number|email> [--force] [--json]",
            "Move a Claude or Codex session to another account and resume its conversation there; --force ends a running turn first and sends \".\" after",
        ),
        format_help_command(
            "agents reload <session-ref> [--json]",
            "Stop a stuck session's agent and start it again on the same conversation (its current turn is lost)",
        ),
        format_help_command(
            "agents wait-reply <session-ref> [--contains <text>] [--timeout <seconds>] [--after <message-id>|now] [--json]",
            "Wait until the agent's next reply finishes (optionally one holding the text) and print it; exits 1 with a timeout message",
        ),
        format_help_command(
            "chief --help",
            "Ghostex AI, the Ghostex-wide coordinator one row per computer under Ghostex AI in the sidebar: its status, its playbook, a new chat, its agent, and messaging another computer's Ghostex AI",
        ),
        format_help_command(
            "coordinator --help",
            "Run a coordinator: one agent you talk to that starts, supervises, and reports on thread sessions",
        ),
        format_help_command(
            "lead --help",
            "Run a hands-on area lead with linked worker agents (unlocked via the *Lead Boost or explicit request)",
        ),
        format_help_command(
            "role --help",
            "Register, resolve, and point stable role addresses (role:...) for coordinators, Chiefs, and GBots",
        ),
        format_help_command(
            "cleanup --help",
            "Preview safe disk and chat cleanup, manage owner-granted archive scopes, and restore archived chats",
        ),
        format_help_command(
            "agentbox status | list | url <session> [--screen] [--json]",
            "Check agentbox readiness, list boxes, and print a box session's web app or screen URL",
        ),
        format_help_command(
            "cloud providers | connect | sizes | list | create | resume | stop | delete | spend | cap [--json]",
            "Run agent sessions on Cloud Boxes: connect Instabox, Boat or Agent 37, see the prices, start, wake, stop and delete boxes, and see what each cost (ghostex cloud --help)",
        ),
        format_help_command(
            "cloud run [--get <file>] -- <command> | look | runs | limit | projects | purpose | guide",
            "Run a heavy command of this project on the user's cloud box, or use the app there and bring back pictures (ghostex cloud guide)",
        ),
        format_help_command(
            "gbots --help",
            "Create and manage GBots, their chats, memory and routines",
        ),
        format_help_command(
            "media image|edit|video|models|status|history|defaults|guide",
            "Generate images and video, and see the models, defaults and history (ghostex media --help)",
        ),
        format_help_command(
            "screen open|status|enable|disable|displays|screenshot|...",
            "View and control a computer's screen with Remote screen (ghostex screen --help)",
        ),
        format_help_command(
            "security log [--last n] [--json]",
            "Print the activity log of sensitive actions and whether it is intact",
        ),
        format_help_command(
            "agent-cli status | install <agent> | update <agent> | add-to-path <agent> | switch-install <agent> [--json]",
            "Install, update, and check the agent CLIs (claude, codex, cursor, grok, …)",
        ),
        format_help_command(
            "agent-hooks status | (install | uninstall) (<agent>... | --all) [--computer <name>] [--json]",
            "Check, install and remove Ghostex's session resume hooks, here or on a connected computer",
        ),
        format_help_command(
            "agents-orchestration --help",
            "Launching and coordinating other agents (ghostex agents guide)",
        ),
        format_help_command(
            "manage-beads --help",
            "Project Board beads (ghostex board guide)",
        ),
        format_help_command(
            "generate-title --help",
            "Naming a session (ghostex agents guide)",
        ),
        format_help_command(
            "move-codex-session --help",
            "Moving a Codex session to another folder",
        ),
        format_help_command(
            "agent-sync status | plan | apply [--agent id] [--json]",
            "Point every agent at the shared ~/.agents skills, instructions, and hooks",
        ),
        format_help_command("toggle-sidebar", "Collapse or expand the sidebar"),
    ]
    .into_iter()
    .filter(|line| show_connectors || !line.starts_with("  connectors "))
    .filter(|line| show_apps || !line.starts_with("  app "))
    .filter(|line| show_lanes || !line.starts_with("  lanes "))
    .filter(|line| show_delayed_send || !line.starts_with("  delayed-send "))
    .filter(|line| show_close_after_done || !line.starts_with("  close-after-done "))
    .collect::<Vec<_>>()
    .join("\n");

    // CDXC:Cli 2026-09-06 DECISION:
    // User: keep `ghostex web` working, but hide it from the main --help listing while the web app is not shipped.
    let server_commands = [
        format_help_command(
            "ports [--json]",
            "List the TCP ports listening on this machine",
        ),
        format_help_command(
            "resources [--json]",
            "Print the CPU and RAM rows the desktop Resources panel shows",
        ),
        format_help_command("server", "Run gxserver in the foreground"),
        format_help_command("server start [--json]", "Start gxserver in the background"),
        format_help_command(
            "server stop [--json]",
            "Stop only the gxserver control plane",
        ),
        format_help_command(
            "server restart [--json]",
            "Stop the control plane and start it again (sessions keep running)",
        ),
        format_help_command(
            "server stop-all [--json]",
            "Stop gxserver and kill tracked zmx sessions",
        ),
        format_help_command("server status [--json]", "Print gxserver runtime state"),
        format_help_command(
            "server endpoint [--no-token]",
            "Print the running daemon's port and auth token as JSON (for SSH clients); --no-token leaves the token out",
        ),
        format_help_command(
            "server version | server --version",
            "Print the gxserver package version",
        ),
        format_help_command("server --help", "Show gxserver lifecycle command help"),
    ]
    .join("\n");

    let evidence_commands = [
        format_help_command(
            "screenshot [output.png] [--activate]",
            "Capture the screen (macOS only); --activate brings Ghostex to the front first",
        ),
        format_help_command(
            "debug show-modal <name> | --list",
            "Open a one-time pop-up (native-mode-intro, coordinators-v2-intro, ghostex-way) on this computer's Ghostex window for checks and screenshots; its once-only marker and your settings stay as they are",
        ),
        format_help_command(
            "logs [--file name] [--lines n] [--grep text] [--level level] [--event name] [--since time] [--until time] [--json]",
            "Print the newest log lines, oldest first; --grep searches the whole log (warnings and errors are always logged, info lines only while their Diagnostic logs area is on)",
        ),
        format_help_command(
            "bundle [output-dir] [--lines n]",
            "Save state, logs, and, on macOS, a screenshot",
        ),
        format_help_command(
            "hookless-activity [--reset]",
            "Compare Claude, Codex and OpenCode activity seen by their hooks and by their own state files (needs the Hook-free activity comparison Diagnostic logs area)",
        ),
    ]
    .join("\n");

    format!(
        "Ghostex CLI - manage running Ghostex terminal sessions

Usage:
\t  ghostex
\t  gx
\t  ghostex <path...>
\t  ghostex <command> [args...] [--flags]
\t  gx <command> [args...] [--flags]

Commands:
{session_commands}

Workspace:
{workspace_commands}

Settings and help:
{settings_and_help_commands}

Quick actions:
{quick_action_commands}

Automations:
{automation_commands}

Input:
{input_commands}

UI:
{ui_commands}

Server:
{server_commands}

Evidence:
{evidence_commands}

Selectors:
  <selector> can be an alias, session id, provider session name, title, or project:title.
  Numeric aliases come from the last \"ghostex sessions\" or \"gx sessions\" list.
  Titles match exact first, then case-insensitive substring.

Sessions:
  Running ghostex or gx with no subcommand launches or activates the Ghostex desktop app.
  gx find and gx f open the prompt-history picker; gx history and gx h open the transcript viewer.
  Direct attach stays available through attach/a/resume/r.
  Projects and sessions follow the sidebar order, including the active Last Active sort mode.
  Each project prints its path once as the section header, then compact session rows without field labels.
  --ungrouped/-u prints one flat list and prefixes each row with the project name.
  --json prints each session's agent, title, global ref, agent session id, zmx name, project and status;
  add --full for every field Ghostex keeps about each session and project.

Attach:
  attach/resume uses the stored tmux, zmx, or zellij provider session when present.
  Without provider metadata, it runs the supported agent resume command in the session project.

Global flags:
  --computer <name>     Run the command on a connected computer (ghostex computers lists them)
  --server <profile>    Run the command on another Ghostex server, by saved profile or address (not with --computer)
  --port <number>       Port of the Ghostex app on this computer
  --token-stdin         Read a temporary remote gxserver token from stdin
  --token <token>       The same token on the command line, where other programs can read it: prefer --token-stdin
  --timeout <ms>        How long to wait for an answer (15000 for most commands; a few take seconds, as their row says)
  automations --help    Show focused scheduled automation help
  cli --help            How to work with the Ghostex CLI
  quick-actions --help  Show focused project quick-action help
  server --help         Show server command help
  help                  Show this help
  -h, --help            Show this help
"
    )
}
