//! The commands that run without a question, each with the flags it may carry.
//!
//! CDXC:AgentSandbox 2026-12-19 WHY:
//! A list of what may run, never of what may not: a command, a flag or an extra word that is not here asks. So a new CLI verb asks until someone reads what it does and adds it, and `--session`, `--coordinator`, `--computer`, `--server` and `--out` (another chat, another computer, a file written anywhere) ask on every command without being named. Before adding a command, check in ghostex_cli/ that it changes nothing the user would want to be asked about, with every flag listed for it.

use super::catalog::{Takes, Tool, TOOLS, WORK_ITEM_ACTIONS};

/// A command that runs without a question.
pub(super) struct Quiet {
    pub(super) command: Vec<&'static str>,
    /// Each flag and whether a value follows it.
    pub(super) flags: Vec<(&'static str, bool)>,
    /// How many words may follow the command.
    pub(super) words: usize,
    /// The only first word it may have; any when empty.
    pub(super) only: &'static [&'static str],
}

const JSON: &[(&str, bool)] = &[("json", false)];

/// `(command, flags, words after it, the only first word)` for the commands without a tool of
/// their own. Each was read in ghostex_cli/ on 2026-12-19.
type Entry = (
    &'static [&'static str],
    &'static [(&'static str, bool)],
    usize,
    &'static [&'static str],
);
const COMMANDS: &[Entry] = &[
    // Guides and help: text built into the CLI.
    (&["agent-guide"], &[], 0, &[]),
    (
        &["guide"],
        &[],
        1,
        &[
            "overview",
            "features",
            "settings",
            "hotkeys",
            "connectors",
            "list",
            "chapters",
        ],
    ),
    (&["help"], &[], 0, &[]),
    (&["help", "guide"], &[], 0, &[]),
    (&["agents", "guide"], &[], 1, &["leads"]),
    (&["secret", "guide"], &[], 0, &[]),
    (&["board", "guide"], &[], 0, &[]),
    (&["media", "guide"], &[], 0, &[]),
    (&["connectors", "guide"], &[], 0, &[]),
    (&["gbots", "guide"], &[], 0, &[]),
    (&["spaceo", "guide"], &[], 0, &[]),
    (&["app", "guide"], &[], 0, &[]),
    (&["lead", "guide"], &[], 0, &[]),
    (&["coordinator", "guide"], JSON, 1, &[]),
    (&["lanes", "guide"], &[], 0, &[]),
    // Reading Ghostex Flow's lanes.
    (
        &["lanes"],
        &[("json", false), ("all", false), ("space", true)],
        0,
        &[],
    ),
    (
        &["lanes", "list"],
        &[("json", false), ("all", false), ("space", true)],
        0,
        &[],
    ),
    (&["lanes", "show"], JSON, 1, &[]),
    (&["lanes", "history"], JSON, 0, &[]),
    (&["lanes", "suggestions"], JSON, 0, &[]),
    // One question of the chat's own: whose it is, decide.rs asks (`Lookup::own_questions`), so
    // another chat's still shows a card.
    (&["question", "show"], JSON, 1, &[]),
    // Each account's room and resets. Not `--refresh`, and not `accounts use-reset`, which spends one.
    (&["accounts", "status"], JSON, 0, &[]),
    // The same read as `coordinator status thread <ref>`.
    (&["coordinator", "thread"], JSON, 1, &[]),
    // Reading sessions, projects and settings.
    (&["agents", "whoami"], JSON, 0, &[]),
    (&["agents", "types"], JSON, 0, &[]),
    (&["agents", "held"], JSON, 1, &[]),
    (
        &["agents", "links"],
        &[("json", false), ("all", false)],
        0,
        &[],
    ),
    (&["agents", "role", "show"], JSON, 0, &[]),
    (
        &["sessions"],
        &[("json", false), ("full", false), ("ungrouped", false)],
        0,
        &[],
    ),
    (&["projects"], &[("json", false), ("all", false)], 0, &[]),
    (&["computers"], JSON, 0, &[]),
    (
        &["settings", "list"],
        &[("json", false), ("writable", false), ("tab", true)],
        0,
        &[],
    ),
    (&["settings", "get"], JSON, 1, &[]),
    (&["settings", "hotkeys", "list"], JSON, 0, &[]),
    (&["settings", "hotkeys", "get"], JSON, 1, &[]),
    (&["coordinator", "list"], JSON, 0, &[]),
    (&["coordinator", "options"], JSON, 0, &[]),
    (&["coordinator", "panel", "show"], JSON, 0, &[]),
    (&["coordinator", "panel", "changes"], JSON, 0, &[]),
    // The coordinator's own harmless switches: gxserver refuses every other setting and every
    // other coordinator, and the user sees each change with Undo (coordinators/control_direct.rs).
    (&["coordinator", "panel", "set"], JSON, 2, &[]),
    (&["coordinator", "panel", "undo"], JSON, 1, &[]),
    // What agents may do in Ghostex for the user (agent_controls/): each change is on the user's
    // list with Undo, and what needs their Approve asks for it in gxserver.
    (
        &["changes"],
        &[("json", false), ("since", true)],
        2,
        &["list", "undo"],
    ),
    (&["features"], JSON, 0, &[]),
    (&["phones"], JSON, 0, &[]),
    (&["spaces"], JSON, 0, &[]),
    (
        &["open-page"],
        &[("json", false), ("session", true)],
        1,
        &[],
    ),
    (&["coordinator", "setup", "show"], JSON, 0, &[]),
    (
        &["image", "peek"],
        &[
            ("size", true),
            ("max-edge", true),
            ("region", true),
            ("crop", true),
            ("no-trim", false),
            ("text-only", false),
            ("no-ocr", false),
            ("format", true),
            ("agent", true),
            ("json", false),
        ],
        1,
        &[],
    ),
    (
        &["coordinator", "status"],
        &[
            ("json", false),
            ("full", false),
            ("all", false),
            ("sleeping", false),
        ],
        2,
        &["threads", "thread", "memory", "usage"],
    ),
    (
        &["work", "list"],
        &[("json", false), ("all", false), ("search", true)],
        1,
        &[],
    ),
    (
        &["work", "item", "list"],
        &[
            ("json", false),
            ("all", false),
            ("check", false),
            ("search", true),
        ],
        1,
        &[],
    ),
    // The session's own Work panel (`starts_with` takes `coordinator item` for `work item`).
    (
        &["work", "item", "add"],
        &[
            ("json", false),
            ("from", true),
            ("now", true),
            ("later", true),
            ("thread", true),
            ("link", true),
            ("parent", true),
            ("release", true),
            ("target", true),
            ("done-when", true),
        ],
        1,
        &[],
    ),
    (&["work", "item", "ready"], JSON, 0, &[]),
    (
        &["work", "item", "requests"],
        &[("json", false), ("all", false)],
        0,
        &[],
    ),
    (&["work", "item", "search"], JSON, 1, &[]),
    (&["work", "item", "skip"], JSON, 2, &[]),
    (
        &["work", "item", "link"],
        &[("json", false), ("from", true)],
        1,
        &[],
    ),
    (&["work", "next-tag"], JSON, 0, &[]),
    (&["coordinator", "next-tag"], JSON, 0, &[]),
    (&["coordinator", "page", "list"], JSON, 0, &[]),
    (
        &["coordinator", "page", "add"],
        &[("json", false), ("ask", true)],
        1,
        &[],
    ),
    // A coordinator's short reports to the user.
    (
        &["coordinator", "answer"],
        &[
            ("json", false),
            ("detail", true),
            ("details", true),
            ("link", true),
            ("availability", true),
            ("checkpoint", false),
        ],
        1,
        &[],
    ),
    (
        &["coordinator", "suggest"],
        &[("json", false), ("detail", true)],
        1,
        &[],
    ),
    // The chat's own to-dos: gxserver limits them to the calling session's agent
    // (session_needs_you/api.rs `require_writer`).
    (
        &["needs-you", "list"],
        &[("json", false), ("all", false)],
        0,
        &[],
    ),
    (&["needs-you", "done"], JSON, 1, &[]),
    (&["needs-you", "drop"], JSON, 1, &[]),
    // A thread's word to its own coordinator, and its own title.
    (
        &["coordinator", "note"],
        &[("json", false), ("wake", false)],
        1,
        &[],
    ),
    (&["coordinator", "rename-self"], JSON, 1, &[]),
];

fn takes_value(takes: Takes) -> bool {
    matches!(
        takes,
        Takes::Text | Takes::Number | Takes::SwitchOrText | Takes::List
    )
}

fn of_tool(tool: &'static Tool) -> Vec<Quiet> {
    let flags: Vec<(&'static str, bool)> = tool
        .flags
        .iter()
        .map(|flag| (flag.name, takes_value(flag.takes)))
        .collect();
    if tool.command == ["work", "item"] {
        return WORK_ITEM_ACTIONS
            .iter()
            .map(|action| Quiet {
                command: vec!["work", "item", action],
                flags: flags.clone(),
                words: tool.words.len() - 1,
                only: &[],
            })
            .collect();
    }
    vec![Quiet {
        command: tool.command.to_vec(),
        flags,
        words: tool.words.len(),
        only: tool.words.first().map_or(&[], |word| word.choices),
    }]
}

/// Whether `args` starts with `command`. `coordinator item` is the same command as `work item`
/// (ghostex_cli/work.rs), so either name matches.
fn starts_with(args: &[String], command: &[&str]) -> bool {
    let word = |at: usize| match args.get(at).map(String::as_str) {
        Some("coordinator") if at == 0 && args.get(1).is_some_and(|next| next == "item") => {
            Some("work")
        }
        word => word,
    };
    command
        .iter()
        .enumerate()
        .all(|(at, expected)| word(at) == Some(*expected))
}

/// The entry whose command starts `args`, the longest one.
pub(super) fn quiet_for(args: &[String]) -> Option<Quiet> {
    TOOLS
        .iter()
        .filter(|tool| tool.quiet)
        .flat_map(of_tool)
        .chain(COMMANDS.iter().map(|(command, flags, words, only)| Quiet {
            command: command.to_vec(),
            flags: flags.to_vec(),
            words: *words,
            only,
        }))
        .filter(|quiet| starts_with(args, &quiet.command))
        .max_by_key(|quiet| quiet.command.len())
}

/// Commands that talk to or start another agent, or change the lanes. Their card's Always allow
/// covers the command in this project, with only these flags and only on this computer; every other
/// command's covers exactly what the card shows. A thread started for a named account, project
/// or computer gets an Always allow of its own (scope.rs).
pub(super) struct Reaches {
    pub(super) command: &'static [&'static str],
    /// The card's question: "Allow this agent to <asks>?"
    pub(super) asks: &'static str,
    /// What Always allow covers: "Always allow covers <covers> …"
    pub(super) covers: &'static str,
    pub(super) flags: &'static [(&'static str, bool)],
    pub(super) words: usize,
}

pub(super) const REACHES: &[Reaches] = &[
    Reaches {
        command: &["agents", "send"],
        asks: "send a message to another agent",
        covers: "every message to an agent on this computer",
        flags: &[
            ("interrupt", false),
            ("queue", false),
            ("with-next", false),
            ("request-id", true),
            ("body-file", true),
            ("json", false),
        ],
        words: 2,
    },
    Reaches {
        command: &["agents", "create"],
        asks: "start another agent",
        covers: "every agent started in this project",
        flags: &[
            ("title", true),
            ("task", true),
            ("body-file", true),
            ("model", true),
            ("effort", true),
            ("role", true),
            ("lead", true),
            ("worktree", false),
            ("base-branch", true),
            ("standalone", false),
            ("json", false),
        ],
        words: 1,
    },
    Reaches {
        command: &["coordinator", "start-thread"],
        asks: "start a thread",
        covers:
            "every thread started in this project, also on the computer the Control panel picks",
        flags: &[
            ("title", true),
            ("task", true),
            ("body-file", true),
            ("work", true),
            ("revision", true),
            ("rule", true),
            ("agent", true),
            ("model", true),
            ("effort", true),
            ("item", true),
            ("no-item", false),
            ("from", true),
            ("parent", true),
            ("target", true),
            ("done-when", true),
            ("link", true),
            ("new-thread", false),
            ("worktree", false),
            ("base-branch", true),
            ("read-only", false),
            ("page", true),
            ("page-ask", true),
            ("json", false),
        ],
        words: 0,
    },
    // Deleting a lane always asks: with no word allowed after it, it is never covered. It comes
    // before the lanes' other changes, which would cover it.
    Reaches {
        command: &["lanes", "delete"],
        asks: "delete a lane",
        covers: "",
        flags: &[],
        words: 0,
    },
    // One Always allow for them all, so the chat with Flow asks once and not for every lane. Each
    // is in the lanes' history with its Undo.
    Reaches {
        command: &["lanes"],
        asks: "change your lanes in Ghostex Flow",
        covers: "every change to your lanes except deleting one",
        flags: &[
            ("project", true),
            ("chat", true),
            ("space", true),
            ("own-name", false),
            ("into", true),
            ("above", true),
            ("below", true),
            ("top", false),
            ("bottom", false),
            ("to-project", false),
            ("auto", false),
            ("yes", true),
            ("no", true),
            ("json", false),
        ],
        words: 100,
    },
];
