//! What the voice agent reads out: six settings (questions and options, diffs, commands, code,
//! paths, long answers), the lines they add to the call's instructions, and the content-free
//! texts that stand in for an approval whose diff or command the user chose to leave out.
//!
//! CDXC:VoiceMode 2026-11-28 WHY: the read-out is configurable, with today's behaviour as the default: diffs, commands, code and paths are summarized, and only questions and options are read whole. Diffs, commands, code, paths and long answers offer "summarize" or "omit"; questions and options offer "whole", "summarize" or "omit", where "whole" is the whole question and every option in plain words, with code, paths, commands, URLs and ids inside them still summarized, because the instructions in prompt.rs never have those read aloud. The existing caps stay. Where two settings meet, the stricter one wins for what is spoken (omit, then summarize, then whole). An approval's diff or command reaches the voice provider only while its setting is not "omit", and such an approval can still be answered by voice, unheard, where it can be answered by voice at all, after the agent says its content is hidden. Nothing new goes to the provider.
//!
//! CDXC:VoiceMode 2026-11-28 WHY: gxserver can only withhold what it can tell apart: an approval's structured title, detail and rows. Code, paths, long answers and questions arrive inside free text (a session's own messages, a question's words), so for them "omit" is a line in the model's instructions only, and the provider still receives that text. What a card or a Needs you to-do asks is told apart (inbox.rs), so with questions on "omit" it is withheld. An approval whose kind is unknown (a tool name or screen prompt that names neither a command nor a change) is hidden when either diffs or commands is "omit", since its content can be either.
//!
//! CDXC:VoiceMode 2026-11-28 WHY: with every setting at its default the instructions gain nothing (`instructions` is empty), so a computer with no saved setting, and an older phone that never sends one, get exactly what calls got before these settings.
//!
//! CDXC:VoiceMode 2026-11-29 WHY: when the system refuses to read the settings file (an error other than a missing file, which the settings layer logs), gxserver cannot tell what the user saved, so it keeps diffs, commands and what cards and to-dos ask from the provider as if they were "omit" and leaves the rest at its defaults. Such a read never counts as letting content through (`ReadOut::for_provider`), an approval's hidden texts say the read-out settings could not be read instead of naming the user's setting, and `readVoiceAgent` leaves out `readOut`, so no client shows levels nobody saved. A missing file reads as the defaults, as before, and a damaged one is repaired by the settings layer before it gets here (packages/paths/src/settings_file.rs).

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{LazyLock, Mutex};

use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

use crate::paths::GxserverPaths;

/// How much of one kind of content the agent reads out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Level {
    Whole,
    Summarize,
    Omit,
}

impl Level {
    fn as_str(self) -> &'static str {
        match self {
            Self::Whole => "whole",
            Self::Summarize => "summarize",
            Self::Omit => "omit",
        }
    }
}

/// One setting: its key in the settings file, its field in `readOut`, its default and the levels
/// it offers.
struct Kind {
    key: &'static str,
    field: &'static str,
    default: Level,
    levels: &'static [Level],
}

const SUMMARIZE_OR_OMIT: &[Level] = &[Level::Summarize, Level::Omit];

const QUESTIONS: usize = 0;
const DIFFS: usize = 1;
const COMMANDS: usize = 2;
const CODE: usize = 3;
const PATHS: usize = 4;
const LONG_ANSWERS: usize = 5;

const KINDS: [Kind; 6] = [
    Kind {
        key: "voiceAgentReadQuestions",
        field: "questions",
        default: Level::Whole,
        levels: &[Level::Whole, Level::Summarize, Level::Omit],
    },
    Kind {
        key: "voiceAgentReadDiffs",
        field: "diffs",
        default: Level::Summarize,
        levels: SUMMARIZE_OR_OMIT,
    },
    Kind {
        key: "voiceAgentReadCommands",
        field: "commands",
        default: Level::Summarize,
        levels: SUMMARIZE_OR_OMIT,
    },
    Kind {
        key: "voiceAgentReadCode",
        field: "code",
        default: Level::Summarize,
        levels: SUMMARIZE_OR_OMIT,
    },
    Kind {
        key: "voiceAgentReadPaths",
        field: "paths",
        default: Level::Summarize,
        levels: SUMMARIZE_OR_OMIT,
    },
    Kind {
        key: "voiceAgentReadLongAnswers",
        field: "longAnswers",
        default: Level::Summarize,
        levels: SUMMARIZE_OR_OMIT,
    },
];

impl Kind {
    /// `value` when this kind offers it.
    fn level(&self, value: &str) -> Option<Level> {
        self.levels
            .iter()
            .copied()
            .find(|level| level.as_str() == value)
    }
}

/// The six settings as saved (each missing or unknown value is its default), or the state kept
/// while the settings file cannot be read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct ReadOut {
    levels: [Level; 6],
    /// The settings file could not be read: diffs and commands are omitted whatever was saved.
    unreadable: bool,
}

impl Default for ReadOut {
    fn default() -> Self {
        Self {
            levels: KINDS.map(|kind| kind.default),
            unreadable: false,
        }
    }
}

impl ReadOut {
    /// The computer's settings, read fresh from the shared settings file. A missing file is the
    /// defaults; a file the system refuses to read omits diffs and commands (`unreadable`).
    pub(super) fn read(paths: &GxserverPaths) -> Self {
        match crate::shared_settings_file::read_shared_settings_checked(paths) {
            Ok(settings) => Self::from_settings(&settings.unwrap_or(Value::Null)),
            Err(_) => Self::unreadable(),
        }
    }

    /// Diffs and commands omitted and the other kinds at their defaults, for a settings file the
    /// system refused to read.
    fn unreadable() -> Self {
        let mut levels = KINDS.map(|kind| kind.default);
        levels[DIFFS] = Level::Omit;
        levels[COMMANDS] = Level::Omit;
        Self {
            levels,
            unreadable: true,
        }
    }

    /// The settings, read to decide what of an approval goes to the provider (the session rows,
    /// `get_pending_prompt` and `answer_prompt`). Each read that lets one of `Omitted` through
    /// is counted (`Shown`), so a call can tell whether such content was built for the provider
    /// while it ran, even when the settings changed before that content was recorded. An
    /// unreadable read omits them all, so it is never counted.
    pub(super) fn for_provider(paths: &GxserverPaths) -> Self {
        let read = Self::read(paths);
        let omitted = read.omitted();
        let mut shown = shown_counts();
        let counts = shown.entry(paths.root_dir.clone()).or_default();
        if !omitted.diffs {
            counts[0] += 1;
        }
        if !omitted.commands {
            counts[1] += 1;
        }
        if !omitted.questions {
            counts[2] += 1;
        }
        read
    }

    pub(super) fn from_settings(settings: &Value) -> Self {
        Self {
            levels: KINDS.map(|kind| {
                settings
                    .get(kind.key)
                    .and_then(Value::as_str)
                    .and_then(|value| kind.level(value))
                    .unwrap_or(kind.default)
            }),
            unreadable: false,
        }
    }

    /// `readOut` of `/api/readVoiceAgent`: each kind's level by its field.
    pub(super) fn to_client(self) -> Value {
        Value::Object(
            KINDS
                .iter()
                .zip(self.levels)
                .map(|(kind, level)| (kind.field.to_string(), json!(level.as_str())))
                .collect(),
        )
    }

    /// `readOut` of `/api/readVoiceAgent`, or `None` while the settings file cannot be read: the
    /// levels are unknown then, and a client must not show them as saved.
    pub(super) fn client_view(self) -> Option<Value> {
        (!self.unreadable).then(|| self.to_client())
    }

    /// Whether an approval with `content` is kept from the provider.
    pub(super) fn hides(self, content: Content) -> bool {
        let omitted = self.omitted();
        match content {
            Content::Command => omitted.commands,
            Content::Change => omitted.diffs,
            Content::Unknown => omitted.diffs || omitted.commands,
        }
    }

    /// Whether what a card or a Needs you to-do asks is kept from the provider (`inbox.rs`), also
    /// while the settings file, which may say so, cannot be read.
    pub(super) fn hides_questions(self) -> bool {
        self.unreadable || self.levels[QUESTIONS] == Level::Omit
    }

    /// Which of diffs, commands and what cards and to-dos ask are kept from the provider.
    pub(super) fn omitted(self) -> Omitted {
        Omitted {
            diffs: self.levels[DIFFS] == Level::Omit,
            commands: self.levels[COMMANDS] == Level::Omit,
            questions: self.hides_questions(),
        }
    }

    /// Whether notes of an earlier call, made while `made` held, may go to the provider now: each
    /// kind kept from it now must have been kept from it then too.
    pub(super) fn allows_notes(self, made: Omitted) -> bool {
        let now = self.omitted();
        (!now.diffs || made.diffs)
            && (!now.commands || made.commands)
            && (!now.questions || made.questions)
    }

    /// The `## Read-out settings` section of the call's instructions; empty while every setting
    /// is at its default. Each line only narrows the read-out rules the instructions already have.
    pub(super) fn instructions(self) -> String {
        let level = |index: usize| self.levels[index];
        let mut lines: Vec<&str> = Vec::new();
        match level(QUESTIONS) {
            Level::Whole => {}
            Level::Summarize => lines.push("- Questions and options: give each question and its options in a few words of your own instead of word for word."),
            Level::Omit => lines.push("- Questions and options: never read them out, not even when the user asks for them. Say that a question is waiting and that its text is hidden by the user's read-out setting; the user answers by the option's number or in the app."),
        }
        if level(DIFFS) == Level::Omit {
            lines.push("- Diffs and file changes: Ghostex keeps them from you. Never describe what a change does, even when the user asks.");
        }
        if level(COMMANDS) == Level::Omit {
            lines.push("- Commands: Ghostex keeps them from you. Never describe what a command does, even when the user asks.");
        }
        if level(DIFFS) == Level::Omit || level(COMMANDS) == Level::Omit {
            lines.push(if self.unreadable {
                "- An approval whose content is hidden says so. Before the user approves or denies it, tell them its content is hidden because Ghostex could not read their read-out settings; they can still answer it. Pick a choice marked \"rest hidden\" only when the user names it by its number after hearing that part of it is hidden."
            } else {
                "- An approval whose content is hidden says so. Before the user approves or denies it, tell them its content is hidden by their read-out setting; they can still answer it. Pick a choice marked \"rest hidden\" only when the user names it by its number after hearing that part of it is hidden."
            });
        }
        if level(CODE) == Level::Omit {
            lines.push("- Code: never describe or summarize it; say only that there is code.");
        }
        if level(PATHS) == Level::Omit {
            lines.push("- File paths: leave them out, file and folder names included.");
        }
        if level(LONG_ANSWERS) == Level::Omit {
            lines.push("- Long answers: when a message or reply runs longer than about three sentences, do not retell it; say only that it is long and that the user can read it in the app.");
        }
        if lines.is_empty() {
            return String::new();
        }
        format!(
            "\n\n## Read-out settings\nThe user chose how much you read out. These lines narrow the rules above; where several apply, follow the stricter one (leaving out beats summarizing, and summarizing beats reading whole).\n{}",
            lines.join("\n")
        )
    }
}

/// Which of diffs, commands and what cards and to-dos ask were kept from the provider for a whole
/// call, recorded with its notes (`readOutOmitted` in memory.rs). Notes recorded before these
/// settings read as none, and older ones that do not tell about `questions` as not kept back.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Omitted {
    pub(super) diffs: bool,
    pub(super) commands: bool,
    #[serde(default)]
    pub(super) questions: bool,
}

impl Omitted {
    /// `self`, less each kind that some call let through to the provider since `since`
    /// (`ReadOut::for_provider`). Every call of this gxserver counts, so two calls at once each
    /// count the other's too: a call is never taken for having kept back what went out while it
    /// ran.
    pub(super) fn unless_shown_since(self, paths: &GxserverPaths, since: Shown) -> Self {
        let now = Shown::now(paths);
        Self {
            diffs: self.diffs && now.0[0] == since.0[0],
            commands: self.commands && now.0[1] == since.0[1],
            questions: self.questions && now.0[2] == since.0[2],
        }
    }

    /// What was kept from the provider for both stretches of a call.
    pub(super) fn and(self, other: Self) -> Self {
        Self {
            diffs: self.diffs && other.diffs,
            commands: self.commands && other.commands,
            questions: self.questions && other.questions,
        }
    }
}

/// How many reads of `ReadOut::for_provider` let diffs, commands, and what cards and to-dos ask,
/// through, by gxserver home (one per computer; each test's own home keeps its counts apart).
fn shown_counts() -> std::sync::MutexGuard<'static, HashMap<PathBuf, [u64; 3]>> {
    static SHOWN: LazyLock<Mutex<HashMap<PathBuf, [u64; 3]>>> =
        LazyLock::new(|| Mutex::new(HashMap::new()));
    SHOWN
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// The counts of `ReadOut::for_provider` for one gxserver home at one moment.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Shown([u64; 3]);

impl Shown {
    pub(super) fn now(paths: &GxserverPaths) -> Self {
        Self(
            shown_counts()
                .get(&paths.root_dir)
                .copied()
                .unwrap_or_default(),
        )
    }
}

/// `readOutOptions` of `/api/readVoiceAgent`: the levels each kind offers, by its field.
pub(super) fn client_options() -> Value {
    Value::Object(
        KINDS
            .iter()
            .map(|kind| {
                (
                    kind.field.to_string(),
                    json!(kind
                        .levels
                        .iter()
                        .map(|level| level.as_str())
                        .collect::<Vec<_>>()),
                )
            })
            .collect(),
    )
}

/// `readOut` of `/api/setVoiceAgentSettings` for a patch keyed by the six settings keys: each
/// one's field with its value. Other keys are left out. `ghostex settings import` sends the
/// read-out settings of an export file this way (ghostex_cli/settings_transfer.rs).
pub(crate) fn request_fields(patch: &Map<String, Value>) -> Map<String, Value> {
    KINDS
        .iter()
        .filter_map(|kind| Some((kind.field.to_string(), patch.get(kind.key)?.clone())))
        .collect()
}

/// The settings patch for `readOut` of `/api/setVoiceAgentSettings` (an object of fields, each
/// optional), or why it is refused.
pub(super) fn settings_patch(read_out: &Value) -> Result<Map<String, Value>, String> {
    let Some(fields) = read_out.as_object() else {
        return Err("readOut must be an object.".to_string());
    };
    let mut patch = Map::new();
    for (field, value) in fields {
        let Some(kind) = KINDS.iter().find(|kind| kind.field == field) else {
            return Err(format!(
                "readOut has no setting {field}; it has {}.",
                KINDS.map(|kind| kind.field).join(", ")
            ));
        };
        let offered = || {
            kind.levels
                .iter()
                .map(|level| level.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        };
        let Some(level) = value.as_str().and_then(|value| kind.level(value)) else {
            return Err(format!("readOut.{field} must be one of {}.", offered()));
        };
        patch.insert(kind.key.to_string(), json!(level.as_str()));
    }
    Ok(patch)
}

/// What an approval would show: a command, a change to files, or something it does not say.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Content {
    Command,
    Change,
    Unknown,
}

impl Content {
    fn hidden_word(self) -> &'static str {
        match self {
            Self::Command => "command",
            Self::Change => "change",
            Self::Unknown => "details",
        }
    }
}

/// An approval a session waits on: the tool it is for and what it would show.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Approval {
    pub(super) tool: String,
    pub(super) content: Content,
}

impl Approval {
    /// The approval of a hook card for `tool`.
    pub(super) fn of_tool(tool: &str) -> Self {
        Self {
            tool: tool.trim().to_string(),
            content: tool_content(tool),
        }
    }

    /// What stands in for its title and its `waitingOn` while `settings` hide it: the tool is named
    /// only when [`named_tool`] knows its name, and any other value says "a tool".
    pub(super) fn hidden_title(&self, settings: ReadOut) -> String {
        let tool = if named_tool(&self.tool) {
            self.tool.as_str()
        } else {
            "a tool"
        };
        format!(
            "Approval for {tool} ({} hidden{})",
            self.content.hidden_word(),
            settings.hidden_why()
        )
    }
}

/// What a tool's approval shows, by the tool's name as the agents' hooks report it (Claude's
/// `Bash`, `Edit`, `Write`, `MultiEdit`, `NotebookEdit`; Codex's `shell`, `exec_command`,
/// `apply_patch`; OMP's `bash`, `edit`, `write`).
pub(super) fn tool_content(tool: &str) -> Content {
    let name = tool.trim().to_ascii_lowercase();
    match name.as_str() {
        "bash" | "shell" | "powershell" | "exec" | "exec_command" | "local_shell"
        | "run_terminal_cmd" | "run_shell_command" => Content::Command,
        "edit"
        | "multiedit"
        | "write"
        | "notebookedit"
        | "apply_patch"
        | "str_replace_editor"
        | "str_replace_based_edit_tool" => Content::Change,
        _ => Content::Unknown,
    }
}

/// Tool names a hidden title says although [`tool_content`] does not classify them, compared
/// exactly as written.
///
/// CDXC:VoiceMode 2026-12-02 WHY: some agents put an approval's own words where its tool's name goes (Grok's Native chat its command, its description or its title; Cursor the title of a tool call whose kind it does not map; Pi a confirmation's title; OMP a yes/no question's title), and the hidden title repeated them to the provider with diffs or commands on Omit. So an entry here is said only when the value equals it exactly, and a value that is not here, that [`tool_content`] does not classify and that is not an MCP tool's name is said as "a tool", also when it is a real tool's name.
const NAMED_TOOLS: &[&str] = &[
    // Claude's read and fetch tools (`claude_tool_kind`, acp/driver_claude.rs).
    "Read",
    "Glob",
    "Grep",
    "LS",
    "TaskList",
    "TaskGet",
    "TodoRead",
    "WebSearch",
    "WebFetch",
    // A plan's approval (acp/driver_grok/approvals.rs, acp/driver_claude.rs).
    "ExitPlanMode",
    // Grok's tool variants (`resolve_xai_tool_title`, acp/driver_grok/protocol.rs).
    "Task",
    "Monitor",
    "Task output",
    // Codex's permissions request (acp/driver_codex.rs) and Cursor's delete
    // (acp/driver_cursor/permissions.rs).
    "Permissions",
    "Delete",
    // OpenCode's actions as its driver names them (acp/driver_opencode/approvals.rs) and as its
    // own approval row carries them (session_chat_opencode/prompts.rs).
    "External Directory",
    "Web",
    "external_directory",
    "webfetch",
    "websearch",
    // Muse without a tool name (acp/driver_muse/state.rs) and Pi's web tools
    // (acp/driver_pi/transport.rs).
    "Muse Code",
    "web_fetch",
    "web_search",
    // The ACP kinds the host names a call by when it has no name (acp/host.rs).
    "execute",
    "delete",
    // A question that carries no questions, stored as an approval (acp/host.rs).
    "AskUserQuestion",
];

/// Whether `tool` is a tool's name a hidden title may say: one [`tool_content`] classifies, one of
/// [`NAMED_TOOLS`] exactly as written, or an MCP tool's (`mcp__<server>__<tool>`).
fn named_tool(tool: &str) -> bool {
    tool_content(tool) != Content::Unknown || NAMED_TOOLS.contains(&tool) || mcp_tool_name(tool)
}

/// `mcp__<server>__<tool>` of at most 128 characters, the most the Claude API allows a tool's
/// name, its server and its tool not empty and made of ASCII letters, digits, `_` and `-`.
fn mcp_tool_name(tool: &str) -> bool {
    if tool.len() > 128 {
        return false;
    }
    let allowed = |part: &str| {
        !part.is_empty()
            && part
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
    };
    tool.strip_prefix("mcp__")
        .and_then(|rest| rest.split_once("__"))
        .is_some_and(|(server, name)| allowed(server) && allowed(name))
}

/// The approval a terminal notice asks for, or `None` when it asks something else (resuming,
/// switching a model, trusting a folder): the permission prompts the screen readers turn into
/// `permissionPrompt` notices (Claude, Copilot, Antigravity, Grok, OMP; `notice_from_picker` in
/// session_chat_notice/classify.rs), OMP's tool approval left to its terminal, Cursor's command
/// approval (session_chat_cursor_decision.rs) and Codex's approval dialogs, told apart by their
/// heading (`codex_approval_heading` in session_chat_codex_dialog.rs).
pub(super) fn notice_approval(notice: &Value) -> Option<Approval> {
    let text = |key: &str| {
        notice
            .get(key)
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or_default()
    };
    let (kind, title) = (text("kind"), text("title"));
    let command = !text("approvalCommand").is_empty();
    let request = notice
        .get("permissionRequest")
        .filter(|request| request.is_object());
    let screen_content = if kind
        == crate::session_chat_notice::SESSION_CHAT_NOTICE_CURSOR_INPUT_BLOCKED
        && title == crate::session_chat_cursor_decision::CURSOR_COMMAND_APPROVAL_TITLE
    {
        Some(Content::Command)
    } else if kind == crate::session_chat_notice::SESSION_CHAT_NOTICE_CODEX_INPUT_BLOCKED {
        use crate::session_chat_codex_dialog::{codex_approval_heading, CodexApproval};
        codex_approval_heading(title).map(|approval| match approval {
            CodexApproval::Command => Content::Command,
            CodexApproval::Edits => Content::Change,
            CodexApproval::Other => Content::Unknown,
        })
    } else {
        None
    };
    let approval = kind == crate::session_chat_notice::SESSION_CHAT_NOTICE_PERMISSION_PROMPT
        || (kind == crate::session_chat_notice::SESSION_CHAT_NOTICE_OMP_INPUT_BLOCKED
            && title == crate::session_chat_omp_blocking::OMP_TOOL_APPROVAL_TITLE)
        || command
        || request.is_some()
        || screen_content.is_some();
    if !approval {
        return None;
    }
    // Claude's panel names the tool first ("Bash command · from the general-purpose agent").
    let source_tool = request
        .and_then(|request| request.get("source"))
        .and_then(Value::as_str)
        .and_then(|source| source.split_whitespace().next())
        .map(|word| word.trim_matches(|c: char| !c.is_alphanumeric()))
        .unwrap_or_default();
    let content = if command {
        Content::Command
    } else {
        screen_content.unwrap_or_else(|| tool_content(source_tool))
    };
    Some(Approval {
        tool: String::new(),
        content,
    })
}

/// A hidden notice row: its content-free label, and whether its effect could be told.
pub(super) struct HiddenRow {
    pub(super) label: String,
    pub(super) classified: bool,
}

/// Why a hidden title or row is hidden: the user's setting, or a settings file that could not be
/// read (`ReadOut::unreadable`).
const BY_YOUR_SETTING: &str = " by your read-out setting";
const SETTINGS_UNREADABLE: &str = ": the read-out settings could not be read";

impl ReadOut {
    fn hidden_why(self) -> &'static str {
        if self.unreadable {
            SETTINGS_UNREADABLE
        } else {
            BY_YOUR_SETTING
        }
    }

    /// [`hidden_row`], saying why the row is hidden.
    pub(super) fn hidden_row(self, label: &str, number: usize) -> HiddenRow {
        if self.unreadable {
            hidden_row_saying(label, number, SETTINGS_UNREADABLE)
        } else {
            hidden_row(label, number)
        }
    }

    /// What a hidden approval's view tells the model, `unclassified` when some of its rows could
    /// not be told apart.
    pub(super) fn hidden_note(self, unclassified: bool) -> String {
        let mut note = String::from(if self.unreadable {
            "Ghostex could not read the user's read-out settings, so it hides what this approval would do. Before the user approves or denies it, tell them its content is hidden because their read-out settings could not be read; they can still answer it by voice."
        } else {
            "The user's read-out setting hides what this approval would do. Before the user approves or denies it, tell them its content is hidden by their read-out setting; they can still answer it by voice."
        });
        if unclassified {
            note.push_str(" Some of its choices are hidden and could not be classified: tell the user so, and that they can answer by the option's number or in the app.");
        }
        note
    }

    /// What a hidden approval that can only be answered in its terminal tells the model.
    pub(super) fn hidden_in_terminal(self) -> &'static str {
        if self.unreadable {
            "Ghostex hides what this approval would do because the read-out settings could not be read; tell the user so when you mention it."
        } else {
            "The user's read-out setting hides what this approval would do; tell them so when you mention it."
        }
    }
}

/// The content-free label of picker row `number` (from 1) whose own `label` is hidden.
///
/// CDXC:VoiceMode 2026-11-28 WHY: a hidden row keeps what answering it does, so a one-time Allow
/// and an Allow that is remembered never sound the same, and nothing else of its words. Its effect
/// is read from the row's action, never from the command or prefix it quotes (an Antigravity
/// prefix such as 'git auto mode' is a command, not a mode): the words before the first quoted
/// part or "start with". An approving row starts with Yes, Allow or Approve (the Autopilot's
/// `approving_row`, server/src/server/autopilot_answers.rs) or is OMP's "Always Approve"
/// (session_chat_omp_blocking.rs); it is remembered when it says "don't ask", "always" or
/// "remember" (`approving_row` again), and lasts the session when it says "this session" or "this
/// conversation" (Antigravity's "always allow in this conversation"); a denying row starts with
/// No, Deny or Reject (the Autopilot's denying row). A row whose reach is wider than one kind of
/// approval names it: Grok's always-approve mode ("Yes, and don't ask again for anything
/// (always-approve mode)", which approves the rest of the session,
/// session_chat_grok_permission.rs), Claude's auto mode ("Yes, and switch to auto mode", which
/// then handles the prompts) and accept edits ("Yes, and switch to accept edits (auto-approve file
/// edits and common file commands) for this session", session_chat_resume_prompt.rs), and Claude's
/// "allow all edits during this session". Antigravity's prefix grants ("for commands that start
/// with '…'") say that they cover only commands that start the same way. Any other row ("Never
/// allow: …", an unknown picker) becomes its number only, since inventing an effect for it could
/// approve what the user meant to refuse.
pub(super) fn hidden_row(label: &str, number: usize) -> HiddenRow {
    hidden_row_saying(label, number, BY_YOUR_SETTING)
}

/// [`hidden_row`], with `why` after "hidden" in its label.
fn hidden_row_saying(label: &str, number: usize, why: &str) -> HiddenRow {
    let lower = label.trim().to_lowercase();
    let first = lower
        .split(|c: char| !c.is_alphanumeric())
        .next()
        .unwrap_or_default();
    let earliest = |markers: &[&str]| markers.iter().filter_map(|marker| lower.find(marker)).min();
    let prefix_start = earliest(&[" start with", " starts with", " starting with"]);
    let quote_start = earliest(&[" '", " \"", " `", " \u{2018}", " \u{201c}"]);
    let lead_end = [prefix_start, quote_start]
        .into_iter()
        .flatten()
        .min()
        .unwrap_or(lower.len());
    let lead = &lower[..lead_end];
    let prefix_grant = prefix_start == Some(lead_end);
    let lead_has = |needles: &[&str]| needles.iter().any(|needle| lead.contains(needle));
    let approves = matches!(first, "yes" | "allow" | "approve")
        || lower.starts_with("always approve")
        || lower.starts_with("always allow");
    let reach = |label: &str| HiddenRow {
        label: label.to_string(),
        classified: true,
    };
    if approves && lead.contains("(always-approve mode)") {
        return reach("Always approve every request in this session");
    }
    if lead.starts_with("yes, and switch to auto mode") {
        return reach("Allow and switch to auto mode for later requests");
    }
    if lead.starts_with("yes, and switch to accept edits") {
        return reach(
            "Allow and auto-approve file edits and common file commands for this session",
        );
    }
    let session = lead_has(&["this session", "this conversation"]);
    let remembered = lead_has(&["don't ask", "dont ask", "always", "remember"]);
    let (said, bare): (&str, &[&str]) = if matches!(first, "no" | "deny" | "reject") {
        ("Deny", &["no", "deny", "reject"])
    } else if approves && prefix_grant && session {
        (
            "Allow commands that start the same way for this session",
            &[],
        )
    } else if approves && prefix_grant && remembered {
        (
            "Allow commands that start the same way and don't ask again",
            &[],
        )
    } else if approves && session && lead.contains("all edits") {
        ("Allow all edits for this session", &[])
    } else if approves && session {
        ("Allow for this session", &["allow for this session"])
    } else if approves && remembered {
        (
            "Allow and don't ask again",
            &["always approve", "always allow"],
        )
    } else if approves {
        (
            "Allow once",
            &["yes", "allow", "approve", "allow once", "approve once"],
        )
    } else {
        return HiddenRow {
            label: format!("Option {number} (hidden{why})"),
            classified: false,
        };
    };
    let plain = lower.trim_end_matches(|c: char| c == '.' || c == '!' || c.is_whitespace());
    let label = if bare.contains(&plain) {
        said.to_string()
    } else {
        format!("{said} (rest hidden{why})")
    };
    HiddenRow {
        label,
        classified: true,
    }
}
