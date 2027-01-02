//! The named tools and what each takes: one definition per command, from which the tool's schema,
//! its command line (argv.rs) and the flags that run without a question (quiet.rs) all come.

use serde_json::{json, Map, Value};

/// The MCP server's name: its tools read `mcp__ghostex__<tool>`.
pub const MCP_SERVER_NAME: &str = "ghostex";

/// What the server says it is for. An agent reads it beside the tools, so it also carries the rule
/// for using them.
///
/// CDXC:AgentSandbox 2026-12-19 DECISION:
/// User (Q1997 to Q1999): Native chats have the tools and Terminal-based ones the command, and an agent is told which it has.
///
/// CDXC:AgentSandbox 2026-12-19 WHY:
/// The rule is here and not in the Ghostex note: Codex keeps the developer instructions a conversation started with, so a chat switched between Native and Terminal-based, or started before it had the tools, would go on with the wrong ones. It does announce this text when the server comes, and says the server went, on every resume; it shows only the first 250 characters there, so the rule comes first (measured on 0.179.0).
pub const SERVER_ABOUT: &str = "Ghostex's commands as tools: call them instead of running `ghostex` in the shell. Words join with underscores and flags keep their names (`ghostex needs-you add` is needs_you_add); the tool `ghostex` runs any other command. Your sandbox may cut a `ghostex` run in the shell off from Ghostex, so wherever you are told to run one, call its tool: `ghostex needs-you add \"Pick a color\" --answer Red --answer Blue` is needs_you_add with {\"title\": \"Pick a color\", \"answer\": [\"Red\", \"Blue\"]}, and `ghostex agents close <ref>` is ghostex with {\"args\": [\"agents\", \"close\", \"<ref>\"]}. They show the user a Live page, ask them something or add a to-do, request a secret, report a work item, read other chats, and message or start agents. The user is asked before a call messages or starts an agent or changes something else. Only `ghostex visual build` is for the shell: it just writes a file.";

/// How a flag takes its value.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Takes {
    Text,
    Number,
    /// On or off, no value.
    Switch,
    /// A switch on one verb and a value on another (`work item step --done`, `ask --done Q12`).
    SwitchOrText,
    /// Given once per value.
    List,
}

#[derive(Clone, Copy, Debug)]
pub struct Flag {
    pub name: &'static str,
    pub takes: Takes,
    pub about: &'static str,
}

const fn flag(name: &'static str, takes: Takes, about: &'static str) -> Flag {
    Flag { name, takes, about }
}

/// A value the command takes by its place, in order.
#[derive(Clone, Copy, Debug)]
pub struct Word {
    pub name: &'static str,
    pub about: &'static str,
    pub required: bool,
    /// The only values it takes; any text when empty.
    pub choices: &'static [&'static str],
}

const fn word(name: &'static str, required: bool, about: &'static str) -> Word {
    Word {
        name,
        about,
        required,
        choices: &[],
    }
}

/// Long text a tool sends on the command's standard input, as `<flag> -` (or `-` in place of the
/// file when `flag` is empty), so its words can never be read as flags.
#[derive(Clone, Copy, Debug)]
pub struct Body {
    pub name: &'static str,
    pub flag: &'static str,
    pub about: &'static str,
    pub required: bool,
}

/// How the command reads its arguments.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reads {
    /// `--flag=value`, and `--` before the words (ghostex_cli/args.rs `parse_args`).
    Inline,
    /// `--flag value` only, and `--` before the words (ghostex_cli/agents/arguments.rs).
    Separate,
    /// `--flag value` only, with no `--` (ghostex_cli/visual_options.rs).
    SeparateWithoutDashes,
}

pub struct Tool {
    pub name: &'static str,
    pub about: &'static str,
    pub command: &'static [&'static str],
    pub words: &'static [Word],
    pub flags: &'static [Flag],
    pub body: Option<Body>,
    pub reads: Reads,
    /// Runs without a question (with these flags); the others are decided as any command is.
    pub quiet: bool,
    pub read_only: bool,
}

const JSON: Flag = flag("json", Takes::Switch, "Print JSON.");

pub const WORK_ITEM_ACTIONS: &[&str] = &["now", "step", "ask", "wait", "done"];

pub const TOOLS: &[Tool] = &[
    Tool {
        name: "show",
        about: "Publish a Live page: check a self-contained HTML file and show it to the user. Paste the block it prints into your reply.",
        command: &["show"],
        words: &[word("file", true, "The HTML file.")],
        flags: &[
            flag("title", Takes::Text, "The page's title; the file's own <title> without it."),
            flag("purpose", Takes::Text, "What the page is for, only when it truly is that (`ghostex show --help` lists the words)."),
            flag("replaces", Takes::List, "Older pages this one replaces: a page id, its URL or its HTML file."),
            flag("keep-local", Takes::Switch, "For a worker of a lead: keep the page in this chat instead of forwarding it to the lead (refused for coordinator threads)."),
            flag("browser", Takes::Switch, "Open it in the browser instead of the page window."),
            flag("allow-broken", Takes::Switch, "Rare emergency: publish although the check fails. Needs reason."),
            flag("reason", Takes::Text, "Why the failing check is skipped."),
            JSON,
        ],
        body: None,
        reads: Reads::Inline,
        quiet: true,
        read_only: false,
    },
    Tool {
        name: "visual_check",
        about: "Check a Live page (HTML file) or a visual or questions block before showing it. Give file, or block.",
        command: &["visual", "check"],
        words: &[word("file", false, "The page or the file holding the block's JSON.")],
        flags: &[
            flag("light", Takes::Switch, "Check in the light theme."),
            flag("dark", Takes::Switch, "Check in the dark theme."),
            flag("screens", Takes::Switch, "Also check every named screen of the page's working example."),
            flag("width", Takes::Number, "Check at this width only."),
            flag("text-scale", Takes::Number, "Text size in percent, 50 to 300."),
        ],
        body: Some(Body {
            name: "block",
            flag: "",
            about: "The block itself, instead of file.",
            required: false,
        }),
        reads: Reads::SeparateWithoutDashes,
        quiet: true,
        read_only: true,
    },
    Tool {
        name: "visual_guide",
        about: "Read how to make Ghostex visuals, forms and Live pages. Read the topic before your first one.",
        command: &["visual", "guide"],
        words: &[
            Word {
                name: "topic",
                about: "The topic; the list of topics without it.",
                required: false,
                choices: &["visuals", "forms", "pages", "example", "all"],
            },
            Word {
                name: "part",
                about: "With pages: one part of it.",
                required: false,
                choices: &["export", "picks"],
            },
        ],
        flags: &[],
        body: None,
        reads: Reads::SeparateWithoutDashes,
        quiet: true,
        read_only: true,
    },
    Tool {
        name: "needs_you_add",
        about: "Add a to-do or short question for the user. The answer arrives as a message. Keep pictures, explained choices and extra text together with the question on one Live page. Never send a separate question card linking to it.",
        command: &["needs-you", "add"],
        words: &[word("title", true, "What to do or decide, as a short title.")],
        flags: &[
            flag("detail", Takes::Text, "What it is about and why, with everything the user needs to do it (Markdown)."),
            flag("command", Takes::Text, "A command the user copies."),
            flag("answer", Takes::List, "One button per choice, each a short label."),
            flag("recommended", Takes::Text, "The answer you recommend, by its label."),
            flag("answer-detail", Takes::List, "\"<label>=<one or two sentences>\" explaining an answer."),
            flag("free-text", Takes::Switch, "The user answers in their own words."),
            flag("holds", Takes::Switch, "Your work stops until it is answered."),
            JSON,
        ],
        body: None,
        reads: Reads::Inline,
        quiet: true,
        read_only: false,
    },
    Tool {
        name: "needs_you_status",
        about: "Send the user a short report that asks nothing. It waits under Review or Finished in their Inbox.",
        command: &["needs-you", "status"],
        words: &[word("title", true, "What happened, in a few words.")],
        flags: &[
            flag("detail", Takes::Text, "The report (Markdown, up to 4000 characters). The user sees all of it when the card opens."),
            flag("link", Takes::Text, "A link: <url> or <label>=<url>."),
            flag("details", Takes::Text, "More of the report, shown under it (Markdown)."),
            flag("availability", Takes::Text, "Where the result can be used."),
            flag("checkpoint", Takes::Switch, "Only when the user asked for a check-in mid-task."),
            JSON,
        ],
        body: None,
        reads: Reads::Inline,
        quiet: true,
        read_only: false,
    },
    Tool {
        name: "secret_request",
        about: "Ask the user for a password, API key or token on a private card and wait. You get a private file holding it, never the value; use the file only inside the command that needs it.",
        command: &["secret", "request"],
        words: &[],
        flags: &[
            flag("label", Takes::Text, "What is needed, such as \"Cloudflare API token\". Required."),
            flag("reason", Takes::Text, "Why it is needed. Required."),
            flag("placeholder", Takes::Text, "A hint shown in the empty field."),
            flag("timeout-minutes", Takes::Number, "How long to wait, 10 without it, at most 60."),
        ],
        body: None,
        reads: Reads::Inline,
        quiet: true,
        read_only: false,
    },
    Tool {
        name: "work_item",
        about: "Report on a work item: now (where it stands), step (a step), ask (a question or task for the user), wait (what it waits on), done (finish it).",
        command: &["work", "item"],
        words: &[
            Word {
                name: "action",
                about: "What to report.",
                required: true,
                choices: WORK_ITEM_ACTIONS,
            },
            word("item", false, "The item (W7). A coordinator's thread may leave it out."),
            word("text", false, "The line, the step, the question's title or the summary."),
        ],
        flags: &[
            flag("done", Takes::SwitchOrText, "step: it is done (true). ask: the question the user did (\"Q12\")."),
            flag("chore", Takes::Switch, "step: keep it out of sight."),
            flag("undone", Takes::Switch, "step with request: not done after all."),
            flag("request", Takes::Text, "step: the user request it covers (R12)."),
            flag("detail", Takes::Text, "ask: the rest of the question. Keep pictures, explained choices and extra text together with the question on one Live page. Never send a separate question card linking to it."),
            flag("command", Takes::Text, "ask: a command the user copies."),
            flag("answer", Takes::List, "ask: one button per choice."),
            flag("answers", Takes::Text, "ask: the choices as one comma-separated text."),
            flag("recommended", Takes::Text, "ask: the answer you recommend, by its label."),
            flag("answer-detail", Takes::List, "ask: \"<label>=<text>\" explaining an answer."),
            flag("free-text", Takes::Switch, "ask: answered in the user's own words."),
            flag("multiple", Takes::Switch, "ask: the user may pick several answers."),
            flag("holds", Takes::Switch, "ask: the work stops until it is answered."),
            flag("tag", Takes::Text, "ask: the question tag to use (Q12)."),
            flag("withdraw", Takes::Text, "ask: take back this question (Q12)."),
            flag("on", Takes::List, "wait: an item (W8), a question (Q12), release, ota or rebuild."),
            flag("until", Takes::Text, "wait: a date (YYYY-MM-DD)."),
            flag("every", Takes::Text, "wait: repeat, such as 7d."),
            flag("landed", Takes::Text, "done: main, app, release, phone, posted or none."),
            flag("release", Takes::Text, "done: the release's name."),
            flag("headline", Takes::Text, "done: the headline the user reads."),
            flag("note", Takes::Text, "done: one more line."),
            flag("link", Takes::List, "A URL or file that belongs to it."),
            flag("link-purpose", Takes::List, "done: \"<purpose>=<Live page url>\"."),
            flag("status", Takes::Switch, "done: also post a status."),
            flag("no-status", Takes::Switch, "done: post no status."),
            flag("no-page", Takes::Switch, "done: make no page."),
            flag("checkpoint", Takes::Switch, "done: a check-in the user asked for mid-task."),
            flag("tested", Takes::Switch, "done: it was tested."),
            flag("untested", Takes::Switch, "done: it was not tested."),
            flag("final", Takes::Switch, "done: the last report."),
            flag("force", Takes::Switch, "done: finish although something is still open."),
            flag("wake", Takes::Switch, "done: wake the coordinator."),
            flag("thread", Takes::List, "The sessions working on it."),
            JSON,
        ],
        body: None,
        reads: Reads::Inline,
        quiet: true,
        read_only: false,
    },
    Tool {
        name: "agents_list",
        about: "List the running agents of this project.",
        command: &["agents", "list"],
        words: &[],
        flags: &[
            flag("all", Takes::Switch, "Every project's, sleeping ones too."),
            JSON,
        ],
        body: None,
        reads: Reads::Separate,
        quiet: true,
        read_only: true,
    },
    Tool {
        name: "read_session_chat",
        about: "Read another agent's chat. Start with last and format=text.",
        command: &["read-session-chat"],
        words: &[word("session", true, "The session: its reference (S…:P…:G…), id or title.")],
        flags: &[
            flag("last", Takes::Number, "Only the last messages."),
            flag("format", Takes::Text, "text for a readable conversation, json otherwise."),
            flag("all", Takes::Switch, "The whole chat, from its first message."),
            flag("grep", Takes::Text, "Only messages holding this text (a|b for either)."),
            flag("role", Takes::Text, "Only these speakers: user, assistant."),
            flag("context", Takes::Number, "Messages kept around each match."),
            flag("before", Takes::Number, "Messages kept before each match."),
            flag("after", Takes::Number, "Messages kept after each match."),
            flag("since", Takes::Text, "From this time on."),
            flag("until", Takes::Text, "Up to this time."),
            flag("limit", Takes::Number, "Messages per page."),
            flag("before-offset", Takes::Number, "Read the page before this offset."),
            flag("history-mode", Takes::Text, "turns or detail."),
            flag("preserve-newest", Takes::Switch, "Keep the newest messages when cutting."),
            flag("subagent", Takes::Text, "One of its subagents, by name or id."),
            JSON,
        ],
        body: None,
        reads: Reads::Inline,
        quiet: true,
        read_only: true,
    },
    Tool {
        name: "agents_send",
        about: "Send a message to another agent in Ghostex. The user is asked first.",
        command: &["agents", "send"],
        words: &[word("session", false, "Who gets it (S…:P…:G…). Leave it out only with main-coordinator.")],
        flags: &[
            flag("interrupt", Takes::Switch, "Stop what it does and read this now."),
            flag("queue", Takes::Switch, "Give it after its turn."),
            flag("with-next", Takes::Switch, "Give it with its next message."),
            flag("request-id", Takes::Text, "The same id on a retry never sends twice."),
            flag("main-coordinator", Takes::Switch, "Send to the main coordinator of project-id or path."),
            flag("project-id", Takes::Text, "With main-coordinator: the project."),
            flag("path", Takes::Text, "With main-coordinator: the project's folder."),
            flag("if-none", Takes::Text, "With main-coordinator: create or session when there is none."),
            flag("title", Takes::Text, "With if-none: the new session's title."),
            flag("computer", Takes::Text, "With main-coordinator: the computer it is on."),
            JSON,
        ],
        body: Some(Body {
            name: "message",
            flag: "--body-file",
            about: "The message.",
            required: true,
        }),
        reads: Reads::Separate,
        quiet: false,
        read_only: false,
    },
    Tool {
        name: "agents_create",
        about: "Start another agent as a session the user sees, with a task. The user is asked first.",
        command: &["agents", "create"],
        words: &[word("agent", true, "The agent's id, such as codex (`ghostex agents types` lists them).")],
        flags: &[
            flag("title", Takes::Text, "The session's title."),
            flag("model", Takes::Text, "Its model."),
            flag("effort", Takes::Text, "Its effort."),
            flag("project-id", Takes::Text, "Another project to start it in."),
            flag("path", Takes::Text, "A folder to add as a project and start it in."),
            flag("worktree", Takes::Switch, "Start it in a new git worktree."),
            flag("base-branch", Takes::Text, "The worktree's base branch."),
            flag("role", Takes::Text, "A standing line it keeps after compaction."),
            flag("lead", Takes::Text, "The session it reports to, or self."),
            flag("standalone", Takes::Switch, "From a coordinator: do not make it a thread."),
            flag("chrome", Takes::Switch, "Claude Code with its Chrome tools."),
            flag("allow-hidden", Takes::Switch, "Allow an agent turned off in Settings."),
            flag("computer", Takes::Text, "Another connected computer."),
            JSON,
        ],
        body: Some(Body {
            name: "task",
            flag: "--body-file",
            about: "Its first message. Without it the agent waits for one.",
            required: false,
        }),
        reads: Reads::Separate,
        quiet: false,
        read_only: false,
    },
];

/// The tool every other command goes through.
pub const ANY_COMMAND_TOOL: &str = "ghostex";

pub fn tool_named(name: &str) -> Option<&'static Tool> {
    TOOLS.iter().find(|tool| tool.name == name)
}

fn text_schema(about: &str, choices: &[&str]) -> Value {
    let mut schema = json!({ "type": "string", "description": about });
    if !choices.is_empty() {
        schema["enum"] = json!(choices);
    }
    schema
}

fn input_schema(tool: &Tool, portable: bool) -> Value {
    let mut properties = Map::new();
    let mut required = Vec::new();
    for word in tool.words {
        properties.insert(word.name.to_string(), text_schema(word.about, word.choices));
        if word.required {
            required.push(word.name);
        }
    }
    if let Some(body) = &tool.body {
        properties.insert(body.name.to_string(), text_schema(body.about, &[]));
        if body.required {
            required.push(body.name);
        }
    }
    for flag in tool.flags {
        let schema = match flag.takes {
            Takes::Text => text_schema(flag.about, &[]),
            Takes::Number => json!({ "type": "number", "description": flag.about }),
            Takes::Switch => json!({ "type": "boolean", "description": flag.about }),
            Takes::SwitchOrText => {
                if portable {
                    // Gemini / Antigravity model APIs reject union `type` arrays; `argv::is_on`
                    // accepts `"true"` / `"false"` as well as free strings like `"Q12"`.
                    json!({ "type": "string", "description": flag.about })
                } else {
                    json!({ "type": ["boolean", "string"], "description": flag.about })
                }
            }
            Takes::List => {
                json!({ "type": "array", "items": { "type": "string" }, "description": flag.about })
            }
        };
        properties.insert(flag.name.to_string(), schema);
    }
    let mut schema = json!({
        "type": "object",
        "properties": properties,
        "required": required,
    });
    if !portable {
        schema["additionalProperties"] = json!(false);
    }
    schema
}

/// The tools as MCP's `tools/list` gives them, reduced to single types without
/// `additionalProperties` when `portable` is true (clients other than Claude Code and Codex, such
/// as Antigravity / Gemini).
pub fn tool_list_for(portable: bool) -> Vec<Value> {
    let mut tools: Vec<Value> = TOOLS
        .iter()
        .map(|tool| {
            json!({
                "name": tool.name,
                "description": format!("{} Same as `ghostex {}`.", tool.about, tool.command.join(" ")),
                "inputSchema": input_schema(tool, portable),
                "annotations": annotations(tool.read_only, tool.quiet),
            })
        })
        .collect();
    let mut any_schema = json!({
        "type": "object",
        "properties": {
            "args": {
                "type": "array",
                "items": { "type": "string" },
                "minItems": 1,
                "description": "The words after `ghostex`, one per item, without shell quoting.",
            },
        },
        "required": ["args"],
    });
    if !portable {
        any_schema["additionalProperties"] = json!(false);
    }
    tools.push(json!({
        "name": ANY_COMMAND_TOOL,
        "description": "Run any other `ghostex` command: args holds the words after `ghostex`, one per item, such as [\"agents\", \"close\", \"<ref>\"]. [\"agent-guide\"] says what Ghostex can do and [\"help\"] lists every command. The user is asked first unless the command only reads.",
        "inputSchema": any_schema,
        "annotations": annotations(false, false),
    }));
    tools
}

fn annotations(read_only: bool, quiet: bool) -> Value {
    if read_only {
        json!({ "readOnlyHint": true, "openWorldHint": false })
    } else if quiet {
        json!({ "readOnlyHint": false, "destructiveHint": false, "openWorldHint": false })
    } else {
        json!({ "readOnlyHint": false, "destructiveHint": true })
    }
}
