//! The text a thread starts from and the reports a coordinator receives.

/// What a brief carries from its coordinator.
pub struct BriefContext<'a> {
    pub goal: &'a str,
    pub instructions: &'a str,
    /// The thread works in its own Ghostex worktree.
    pub worktree: bool,
}

/// A report longer than this is cut, with a pointer to the full reply (`read-session-chat`).
/// Coordinators v2 trims this from 12,000 to 2,800 chars so thread reports stop bloating
/// coordinator context while full text stays one CLI read away.
pub const COORDINATOR_REPORT_MAX_CHARS: usize = 2_800;

/// Who a message is from, in the fields of the agent-message header.
#[derive(Clone, Debug, Default)]
pub struct MessageSender {
    pub agent_name: String,
    pub title: String,
    pub session_id: String,
    pub agent_id: String,
    pub agent_session_id: String,
    pub global_ref: String,
}

fn header_value(value: &str) -> String {
    let value = value.trim();
    if value.is_empty() {
        return "unavailable".to_string();
    }
    value
        .chars()
        .map(|c| {
            if c.is_control() || c == '\u{2028}' || c == '\u{2029}' {
                ' '
            } else {
                c
            }
        })
        .collect()
}

/// CDXC:Coordinators 2026-09-30 WHY:
/// Thread briefs and thread reports use the block `ghostex agents send` writes, so every chat (desktop, web, phone) already draws them as "Message from" cards and the coordinator already knows to answer the `Reply to` reference.
/// CDXC:Cli 2026-10-05 DECISION:
/// User: the sender block goes BELOW the message body, so Claude and Codex title a session from the task text instead of the sender's `Session:` title; identity stays in every message. The block itself is unchanged (opener, six labelled lines, `Reply to` last) and follows the body after a blank line. This supersedes the 2026-09-17 decision that put it first; transcripts recorded with the block first still parse.
/// CDXC:Cli 2026-10-05 DECISION:
/// User: a body that starts with `/` or `!` (after leading whitespace) keeps the sender block FIRST, as before, so the receiving agent never runs the body's first line as a slash or shell command. Every other body gets the block last.
/// SEE-ALSO: server/src/ghostex_cli/agents/identity.rs `message` (same block), packages/gx-chat-core/src/transcript/agent_message.rs (parses both positions), `split_agent_message` below.
pub fn agent_message(sender: &MessageSender, body: &str) -> String {
    let block = format!(
        "{AGENT_MESSAGE_OPENER}\nAgent: {}\nSession: {}\nSession ID: {}\nAgent ID: {}\nAgent Session ID: {}\nReply to: {}",
        header_value(&sender.agent_name),
        header_value(&sender.title),
        header_value(&sender.session_id),
        header_value(&sender.agent_id),
        header_value(&sender.agent_session_id),
        header_value(&sender.global_ref),
    );
    place_agent_message_block(&block, body)
}

/// `text` without what an agent's input box drops before it reads a command: leading whitespace
/// and U+FEFF. The terminal agents trim with JavaScript's `trim`, which strips U+FEFF too; Rust's
/// `trim_start` leaves it, so a body that opens with it would not be seen as a command here.
pub fn trim_start_as_agents_do(text: &str) -> &str {
    text.trim_start_matches(|c: char| c.is_whitespace() || c == '\u{feff}')
}

/// The block after the body, or before it when the body would otherwise open with a slash or shell command.
pub fn place_agent_message_block(block: &str, body: &str) -> String {
    if trim_start_as_agents_do(body).starts_with(['/', '!']) {
        format!("{block}\n\n{body}")
    } else {
        format!("{body}\n\n{block}")
    }
}

pub const AGENT_MESSAGE_OPENER: &str = "Message from another agent";

/// The labels of the lines `agent_message` writes after its opener, in order.
const AGENT_MESSAGE_HEADER_LABELS: [&str; 6] = [
    "Agent: ",
    "Session: ",
    "Session ID: ",
    "Agent ID: ",
    "Agent Session ID: ",
    "Reply to: ",
];

/// An agent message taken apart.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AgentMessageParts<'a> {
    pub body: &'a str,
    /// The sender's global session reference (`Reply to:`).
    pub reply_to: &'a str,
}

/// `Reply to` of `block` when it is exactly the opener and the six labelled lines in order, and nothing else.
fn agent_message_block_reply_to(block: &str) -> Option<&str> {
    let mut lines = block.trim_end().split('\n');
    if lines.next()? != AGENT_MESSAGE_OPENER {
        return None;
    }
    let mut reply_to = "";
    for label in AGENT_MESSAGE_HEADER_LABELS {
        reply_to = lines.next()?.strip_prefix(label)?;
    }
    lines.next().is_none().then(|| reply_to.trim())
}

/// Splits `text` into body and sender when it carries the exact block `agent_message` writes, below the body (current) or above it (messages sent before 2026-10-05); any other text is `None`.
/// CDXC:SessionTitles 2026-10-05 WHY:
/// The first-message auto-title read the whole prompt, so a session started by another agent was named after the SENDER's `Session:` title ("Coordinator promote operation"). Titles come from the body only. The match is the exact block (opener, the six labelled lines in order, nothing after them or a blank line before the body), not a heuristic, so a user's own message that merely mentions similar words is never cut.
/// SEE-ALSO: server/src/ghostex_cli/agents/identity.rs `message` writes the same block; readers: the title paths (server/src/server/title_generation/first_prompt_decision.rs, server/src/agents/activity.rs, `build_session_history_title_source`) and server/src/session_chat_queue_undelivered.rs.
pub fn split_agent_message(text: &str) -> Option<AgentMessageParts<'_>> {
    if let Some(rest) = text.strip_prefix(AGENT_MESSAGE_OPENER) {
        if let Some(at) = rest.find("\n\n") {
            let block = &text[..AGENT_MESSAGE_OPENER.len() + at];
            if let Some(reply_to) = agent_message_block_reply_to(block) {
                return Some(AgentMessageParts {
                    body: &rest[at + 2..],
                    reply_to,
                });
            }
        }
    }
    let at = text.rfind(&format!("\n\n{AGENT_MESSAGE_OPENER}\n"))?;
    let reply_to = agent_message_block_reply_to(&text[at + 2..])?;
    Some(AgentMessageParts {
        body: &text[..at],
        reply_to,
    })
}

/// Where `text` carries the exact sender block naming `reply_to`, at its start or its end
/// (whichever holds it; [`split_agent_message`] looks only at the first that parses): the body's
/// byte range and whether the block comes first.
pub fn find_own_agent_message_block(text: &str, reply_to: &str) -> Option<(usize, usize, bool)> {
    if let Some(rest) = text.strip_prefix(AGENT_MESSAGE_OPENER) {
        if let Some(at) = rest.find("\n\n") {
            let block = &text[..AGENT_MESSAGE_OPENER.len() + at];
            if agent_message_block_reply_to(block) == Some(reply_to) {
                let start = AGENT_MESSAGE_OPENER.len() + at + 2;
                return Some((start, text.len(), true));
            }
        }
    }
    let at = text.rfind(&format!("\n\n{AGENT_MESSAGE_OPENER}\n"))?;
    (agent_message_block_reply_to(&text[at + 2..]) == Some(reply_to)).then_some((0, at, false))
}

/// `body` with every sender-block opener broken by a zero-width space (gx-chat-core
/// `appended_notes::neutralised_sender_markers`), so only a block gxserver placed names a sender.
pub fn without_foreign_agent_blocks(body: &str) -> String {
    ghostex_gx_chat_core::session::appended_notes::neutralised_sender_markers(body)
}

/// The tags and links a chat or gxserver acts on inside a message, and where a zero-width space
/// goes to break each (after the `<`, between `](` and `boost:`, or inside a pill's scheme).
const CONTROL_MARKERS: [(&str, usize); 16] = [
    ("<ghostex-system>", 1),
    ("</ghostex-system>", 1),
    ("<held-note>", 1),
    ("</held-note>", 1),
    ("<ghostex-page-answers", 1),
    ("</ghostex-page-answers>", 1),
    ("<ghostex-page-change", 1),
    ("</ghostex-page-change>", 1),
    ("<ghostex-page-card", 1),
    ("</ghostex-page-card>", 1),
    ("<ghostex-page-withdrawn", 1),
    ("</ghostex-page-withdrawn>", 1),
    ("](boost:", 2),
    // The chat box's pills, which the send expands into the blocks they stand for.
    ("ghostex-comment:", 8),
    ("ghostex-terminal:", 8),
    ("ghostex-quote:", 8),
];

/*
CDXC:Coordinators 2026-12-01 FIX:
Security review of #996, finding 1: a thread's own words (its final message, a note, a question, its last row) went to its coordinator with only the sender-block openers broken, so a `<ghostex-system>` block in them read as Ghostex's own instructions (and hid from every chat view), a `<held-note>` as a held message, a `<ghostex-page-answers>` block marked a Live page or form answered, and a Boost link made Ghostex add the Boost's prompt as if the user had picked it. Every report and note body now goes through [`thread_words`], which breaks those too (any case), so only what gxserver adds itself acts. The send path also skips Boosts and page answers for any message that carries a sender block (session_chat_queue_runtime/send.rs `users_own_words`).
CDXC:Coordinators 2026-12-01 FIX: second review of #996: the chat box's pills (review comment, terminal output, quote) carry their block encoded and the send expanded them for anyone, so their schemes are broken here too, and the send now expands pills, Boosts and page answers only for text one of the user's own callers sent (`users_own_words`). Agents' messages to other sessions go through this too (session_chat_send/sender_mark.rs `sign_agent_message`).
*/
/// A thread's (or any agent's) words as they may go into a report or note: sender-block openers
/// and every Ghostex control tag or Boost link broken by a zero-width space, so only what gxserver
/// adds itself is read as Ghostex's.
pub fn thread_words(text: &str) -> String {
    let mut text = without_foreign_agent_blocks(text);
    for (marker, split) in CONTROL_MARKERS {
        text = with_marker_broken(&text, marker, split);
    }
    text
}

/// `text` with every occurrence of `marker` (ASCII case ignored) broken by a zero-width space
/// after its first `split` bytes.
fn with_marker_broken(text: &str, marker: &str, split: usize) -> String {
    let lower = text.to_ascii_lowercase();
    let mut out = String::with_capacity(text.len());
    let mut from = 0;
    while let Some(at) = lower[from..].find(marker) {
        let at = from + at;
        out.push_str(&text[from..at + split]);
        out.push('\u{200b}');
        from = at + split;
    }
    out.push_str(&text[from..]);
    out
}

/// The body of an agent message, without its sender block (below or above it); any other text comes back unchanged.
pub fn strip_agent_message_header(text: &str) -> &str {
    split_agent_message(text).map_or(text, |parts| parts.body)
}

/// CDXC:Coordinators 2026-09-30 WHY:
/// Claude's projects send "the project's instructions" to every new thread so a rule stated once reaches all of them. Here the goal and the standing instructions ride under the coordinator's task, followed by the reporting rules the supervisor depends on: the thread's final message is its report, so it must not message the coordinator itself.
/// CDXC:Coordinators 2026-10-05 DECISION:
/// User chose to drop the coordinator's name from the brief's "You are a thread started by…" line: with a short task it was the only name in the first message, and Claude named the thread after its coordinator (thread G9c61, 2026-10-05). The sender block below the brief still names the coordinator.
/// CDXC:Coordinators 2026-10-24 DECISION:
/// User, after a thread handed over a finished part of a two-part task by messaging its orchestrator mid-turn (plain user bubbles, no sender block, no handover markers): "we agreed on a format and he didn't follow it pls fix this in the root cause so it doesn't happen again for any user using agent messaging/orchestrator sessions". The rules name the verbs a thread must not use on its orchestrator (gxserver refuses them, coordinators/thread_messages.rs) and say what to do with several tasks in one message: finish all, then one report, or report after the first and wait when asked to.
/// CDXC:MarkedHandovers 2026-10-11 WHY:
/// A thread's final message goes to its orchestrator, not to the user, and threads always mark their handovers, so the brief says that report is a handover too and gets the markers, which the orchestrator can keep when it passes the report on.
/// CDXC:Coordinators 2026-11-07 DECISION:
/// The brief no longer appends the coordinator's memory notes ("Notes to keep in mind:"). Every note went to every thread, about 5,500 characters for 26 notes, most of them about the coordinator's own job. User (gx page "Thread briefs: which coordinator notes threads get"): "no need for this kind of system [audiences per note]. let the coordinator pick what it sends to the worker threads" and "we need to just tell the coordinator to manage this, we shouldn't inject notes ourselves automatically like we're doing now". The coordinator words what it adds, after the task, with no size limit; project rules belong in the project's AGENTS.md. The goal, the standing instructions (the user's explicit settings for threads) and the rules below stay.
/// CDXC:Coordinators 2026-12-06 DECISION:
/// User (Q618 "use"): replaced the fixed thread rules with the trimmed wording, dropping the retired Parked marker (CDXC:MarkedHandovers 2026-11-05) while keeping every rule and the optional worktree paragraph.
/// SEE-ALSO: server/src/coordinators/playbook.md "Briefing a thread" (the coordinator picks the notes a thread needs).
/// Optional per-scope customization applied to a worker thread's brief (`Q1108-Q1110`).
#[derive(Clone, Copy, Debug, Default)]
pub struct WorkerBriefCustom<'a> {
    pub custom_mode: bool,
    pub worker_rules: &'a str,
    pub work_items: bool,
    pub inbox_and_pages: bool,
    /// Whether this thread can update its own work item (`ghostex coordinator item now/done`).
    /// True only for a local thread of a Coordinator v2; v1 and remote-computer threads are
    /// refused by gxserver and report progress through their coordinator instead.
    pub owns_ticket: bool,
    /// Whether it tells its coordinator itself when it is done, stuck or waiting
    /// (worker_words.rs): a thread of a Coordinator v2 whose computer knows the command.
    pub tells: bool,
}

/// The rule that a worker tells its coordinator itself (worker_words.rs).
///
/// CDXC:Coordinators 2026-12-30 DECISION: see worker_words.rs. The message names the work item and
/// says it in plain words, because the user can read it in the coordinator's chat too.
fn tell_rule(owns_ticket: bool) -> String {
    let done = if owns_ticket {
        "Done: `item done`, its summary is what counts."
    } else {
        "Done: `ghostex coordinator tell done \"<plain 1-2 sentence result>\"`."
    };
    format!(
        "- Tell your coordinator yourself: the end of your turn wakes nobody and nobody reads your final message by itself. {done} A question for the coordinator, being stuck, or something it should start: `ghostex coordinator tell question|stuck|start \"<one or two plain sentences>\"`; name the W<n>, leave out commits, paths and session names, then end your turn, the answer comes as a message. Waiting more than a few minutes (a build, a review, another thread): once `ghostex coordinator tell waiting \"<for what>\" --for <30m|2h>`, then end your turn; it wakes nobody. A decision for the user goes to the user (`needs-you add` or a Live page), never through the coordinator. Helpers you start write only to you. If you stop without any of these, Ghostex asks you once."
    )
}

/// The first rule of a worker whose coordinator keeps the work item.
fn kept_item_rule(tells: bool) -> &'static str {
    if tells {
        "- Your coordinator keeps the work item; send it the result with `ghostex coordinator tell done`."
    } else {
        "- Your coordinator keeps the work item; put progress and the result in your final report."
    }
}

pub fn thread_brief(coordinator: &BriefContext<'_>, task: &str) -> String {
    thread_brief_with_custom(
        coordinator,
        &WorkerBriefCustom {
            custom_mode: false,
            worker_rules: "",
            work_items: true,
            inbox_and_pages: true,
            owns_ticket: true,
            tells: true,
        },
        task,
    )
}

/// What opens the part Ghostex adds under the task in a thread's brief: the rule and its first line,
/// so the same sentence inside a goal or a task is not read as the place where the task ends.
pub const THREAD_BRIEF_OPENING: &str = "---\nYou are a thread started by a Ghostex coordinator.";

pub fn thread_brief_with_custom(
    coordinator: &BriefContext<'_>,
    custom: &WorkerBriefCustom<'_>,
    task: &str,
) -> String {
    let mut brief = task.trim().to_string();
    brief.push_str("\n\n");
    brief.push_str(THREAD_BRIEF_OPENING);
    if !coordinator.goal.trim().is_empty() {
        brief.push_str(&format!("\nThe overall goal: {}", coordinator.goal.trim()));
    }
    if !coordinator.instructions.trim().is_empty() {
        brief.push_str("\n\nStanding instructions:\n");
        brief.push_str(coordinator.instructions.trim());
    }
    if coordinator.worktree {
        brief.push_str(
            "\n\nYou work in your own git worktree. Ghostex renames its temporary ghostex/<id> branch after this thread's title once you start; that is expected, so keep working on whichever branch is checked out.",
        );
    }
    brief.push_str("\n\n");
    brief.push_str(crate::agents::PRIVATE_LINK_NOTE);
    if custom.custom_mode {
        let rules = if custom.worker_rules.trim().is_empty() {
            super::customize::MINIMAL_CUSTOM_WORKER_STARTER
        } else {
            custom.worker_rules.trim()
        };
        brief.push_str("\n\nWorker instructions:\n");
        brief.push_str(rules);
        let mut tools = Vec::new();
        if custom.work_items {
            if custom.owns_ticket {
                tools.push("- Update your work item with `ghostex coordinator item now \"<step>\"` and finish with `ghostex coordinator item done \"<summary>\" --landed main|app|release|phone|posted|none`.");
            } else {
                tools.push(kept_item_rule(custom.tells));
            }
        }
        if custom.inbox_and_pages {
            tools.push("- Use `ghostex needs-you add` for short decisions and `ghostex show <page.json>` for Live pages. Keep pictures, explained choices and extra text together with the question on one Live page. Never send a separate question card linking to it.");
        }
        if !tools.is_empty() {
            brief.push_str("\n\nGhostex tools:\n");
            brief.push_str(&tools.join("\n"));
        }
        if custom.tells {
            brief.push_str("\n\n");
            brief.push_str(&tell_rule(custom.owns_ticket));
        }
        return brief;
    }
    brief.push_str(
        "\n\nMatch your title to your latest task: before starting a different one, run `ghostex coordinator rename-self \"<3 to 6 words>\"` (keep it if the user renamed you).",
    );
    // CDXC:Coordinators 2026-12-25 DECISION: user picked "Threads say what they added on their own" (W1025, Q2831): "On the page where you approve the work, and again when it is finished". Moving a chat to another project had shipped as an agent's own addition, approved as one line on a page about something else, and the user later wrote "i dont remember explicitly asking for this". On the same page they turned down sending coordinators the question with each answer, because it "would eat up more tokens which i'm trying to avoid". The rule says "extra sentence" because the first thread that used it named its additions only in its final message and kept the `item done` summary, which is what the user sees on the work item, to the usual two sentences.
    brief.push_str(
        "\n\nFor builds, tests and checks, run one command in your background tool and let its completion notification bring you back. On a local worker use `ghostex wait --for 2h \"Build and tests\" -- <program> [args...]` in that tool to pause quiet reminders. If your tool cannot notify you, wait in one command. Read just the relevant lines of large output.",
    );
    if custom.owns_ticket {
        brief.push_str(
            "\n\nRules (v2 self-service):\n\
- Own your ticket: run `ghostex coordinator item now \"<step>\"` when the phase changes, in plain words, because the user reads these steps in the coordinator's chat. Group routine progress into that line and skip updates for retries and checks within a phase (middle steps wake nobody; save screenshots and Finished Live pages for when the whole task is done, passing `--checkpoint` only if the user explicitly asked for a mid-way check-in), and `ghostex coordinator item done \"<plain 1-2 sentence user summary>\" [--headline \"<2-6 word outcome>\"] [--note \"<internal refs/sha>\"] --landed main|app|release|phone|posted|none [--no-status]` when finished (omit W<n>; write what changed and where to see UI changes in plain words, put Q#/W#/R#/commit hashes in `--note`, which the user does not read, and say what was not tested in the summary itself, pass `--headline` if the item title is a task instruction; if you already published an open Live page for this task, Ghostex skips posting a duplicate unread Finished card even with `--landed main` and logs any side fix quietly in Recent; when no Live page covers the task, completed work posts one unread card in Finished by default, staying quiet in Recent only for post-answer wrap-ups or `--no-status`; when you posted, sent, emailed, uploaded or shared something for the user (a Slack or Teams post, an email, a file, a ticket comment), finish with `--landed posted --link <url of the post>` so the user gets an unread Finished card with that link; when the user should look at the result and no Live page or open pull request already says so, add `--review \"<what to try or look at>\"` so it waits under Review until they mark it Seen, which is no yes to anything; a pull request they may merge asks them by itself once it is ready, under Pings with Merge and Not yet, and their answer reaches you as a message, so link it and don't ask a second time (`--look-only` when someone else merges it or it isn't time yet); when you wait for any other yes before a merge, never leave that to a page or status that asks nothing: ask \"Merge it?\" with the choice \"Merge it\", and it waits under Pings marked Merge?; auto-resolves unless `--wake` is needed because the coordinator must do something next, never pass `--wake` for routine recaps).\n\
- Live pages: unless your brief says draft-only, make them of ready-made parts (`ghostex visual parts` lists them; write HTML only for what no part covers, with `tag=\"auto\"` on `<gx-question>`) and in the user's words: what they will see, what changes for them, what a choice costs; no files, functions or ids unless they asked for something technical, publish directly via `ghostex show <page.json>` BEFORE calling `item done` (auto-checked in dark+light modes and delivered straight to the user's Inbox and coordinator chat; `item done` refuses while a requested page is still unshown unless `--no-page`). Include the clickable `[Title](url)` `/visual/<id>` link returned by `ghostex show` in your final report (never a raw local `.html` file path, and do not re-paste the ```visual block on direct publishes). When replacing an older Live page at a different path (including an imported page held by your coordinator), pass `--replaces <page-id|url|file.html>` to `ghostex show` (or retire it via `ghostex page retire <page-id|url|file.html>` / `ghostex question withdraw <Q12-Q19>`). When a page truly is one of these, say so so its Finished card button names it: `ghostex show --purpose preview` (screenshots of your finished implementation), `--purpose report` (findings or results), or at the end `item done --link-purpose approved-design=<url>` (the mockup the user chose) / `--link-purpose request=<url>` (the page where the user asked for this work); otherwise leave it out and the button stays Open Live page. Fix any gate refusal before ending your turn.\n\
- Asking the user: Keep pictures, explained choices and extra text together with the question on one Live page. Never send a separate question card linking to it. If you already showed the pictures, update that page with `ghostex show --replaces <page-id> <page.json>`. For a short decision, run `ghostex needs-you add \"<title>\" --detail \"<context>\" --answer \"<choice 1>\" --answer \"<choice 2>\" --recommended \"<choice 1>\"` (add `--holds` if blocked waiting on them; use the same `--answer`/`--recommended` flags if calling `coordinator item ask`). Always pass real `--answer` choices (<=4 short labels, <=40 chars each) so the Inbox card offers clickable choices/dropdown; never list options only inside `--detail` (both verbs refuse decision titles or option lists without `--answer`; use `--free-text` only for open-ended text, or a Live page for >4 / complex choices). Keep labels short. Answers route directly back to you without waking the coordinator.\n\
- Too big for one worker: when the job turns out to be several parts that don't share files, don't do them one after another. Keep the part you are on, run `ghostex coordinator note \"Split: I keep <part>; hand over <part>, <part>\" --wake` once, and leave the others to new workers.\n\
- Push notes: after a git push, run `ghostex coordinator note \"<commit> <one line>\"` (updates In progress silently, wakes nobody).\n\
- Secrets: if your brief names a secret file, use it; otherwise run `ghostex secret request --label <what> --reason <why>` once and let it wait (never stop it to rerun it; the same label reuses the open card or a recent answer). Ghostex forwards the card directly into the user's coordinator chat; never ask them to open this worker thread to type it. Never approve permission/sign-in prompts or type passwords/2FA.\n\
- Suggestions: when the task is done, if something outside it slowed you down or looked wrong, send the worst one or two with `ghostex needs-you suggest \"<what is wrong, one line>\" --priority <P0|P1|P2|P3> --type \"<save time|bug|risk|save usage|clean up|idea>\" --detail \"<what happened>\" --see \"<how to see it again>\" --cost \"<what it cost>\"`. They go quietly to the user, who decides and reads P0 first: P0 only for something lost, broken or unsafe right now (say what in `--detail`), P1 when it hurts many people or comes up every day, P2 for a good change that can wait (most are this), P3 for nice to have; in doubt take the lower one. If it shows you earlier ones that are close, answer its question. Most tasks have none. Don't fix it, and leave out praise, guesses and what your report already says.\n\
- Never message the coordinator directly (`agents send`). Keep your final message short (headline, files/commit/PR, proof, caveats/untested) using plain headings (Done, Untested, Read this, Blocked) with zero decorative emojis anywhere in reports, titles, or headings. Stop unneeded background waits before ending.\n\
- Added on your own: when your work includes something the user didn't ask for (a feature, setting, button or changed behavior), say so in plain words as \"Added on my own: ...\": on the page or question where they approve it, and always as an extra sentence in your `item done` summary (your final message alone is not enough). Leave out fixes and internal details.\n\
- Do not merge, push, or delete branches unless asked. Finish all tasks in one turn unless told to report after each.",
        );
    } else {
        brief.push_str("\n\nRules:\n");
        brief.push_str(kept_item_rule(custom.tells));
        brief.push_str(
            "\n\
- Live pages: unless your brief says draft-only, make them of ready-made parts (`ghostex visual parts` lists them; write HTML only for what no part covers, with `tag=\"auto\"` on `<gx-question>`) and in the user's words: what they will see, what changes for them, what a choice costs; no files, functions or ids unless they asked for something technical, publish directly via `ghostex show <page.json>` (auto-checked in dark+light modes and delivered straight to the user's Inbox and coordinator chat). Include the clickable `[Title](url)` `/visual/<id>` link returned by `ghostex show` in your final report (never a raw local `.html` file path, and do not re-paste the ```visual block on direct publishes). When replacing an older Live page at a different path (including an imported page held by your coordinator), pass `--replaces <page-id|url|file.html>` to `ghostex show` (or retire it via `ghostex page retire <page-id|url|file.html>` / `ghostex question withdraw <Q12-Q19>`). When a page truly is one of these, say so so its Finished card button names it: `ghostex show --purpose preview` (screenshots of your finished implementation) or `--purpose report` (findings or results); otherwise leave it out and the button stays Open Live page. Fix any gate refusal before ending your turn.\n\
- Asking the user: Keep pictures, explained choices and extra text together with the question on one Live page. Never send a separate question card linking to it. If you already showed the pictures, update that page with `ghostex show --replaces <page-id> <page.json>`. For a short decision, run `ghostex needs-you add \"<title>\" --detail \"<context>\" --answer \"<choice 1>\" --answer \"<choice 2>\" --recommended \"<choice 1>\"` (add `--holds` if blocked waiting on them). Always pass real `--answer` choices (<=4 short labels, <=40 chars each) so the Inbox card offers clickable choices/dropdown; never list options only inside `--detail` (it refuses decision titles or option lists without `--answer`; use `--free-text` only for open-ended text, or a Live page for >4 / complex choices). Keep labels short. Answers route directly back to you without waking the coordinator.\n\
- Too big for one worker: when the job turns out to be several parts that don't share files, don't do them one after another. Keep the part you are on, run `ghostex coordinator note \"Split: I keep <part>; hand over <part>, <part>\" --wake` once, and leave the others to new workers.\n\
- Push notes: after a git push, run `ghostex coordinator note \"<commit> <one line>\"` (updates In progress silently; pass `--wake` only for genuine blockers, user decisions or a split, never routine progress or micro-approvals).\n\
- Secrets: if your brief names a secret file, use it; otherwise run `ghostex secret request --label <what> --reason <why>` once and let it wait (never stop it to rerun it; the same label reuses the open card or a recent answer). Ghostex forwards the card directly into the user's coordinator chat; never ask them to open this worker thread to type it. Never approve permission/sign-in prompts or type passwords/2FA.\n\
- Suggestions: when the task is done, if something outside it slowed you down or looked wrong, send the worst one or two with `ghostex needs-you suggest \"<what is wrong, one line>\" --priority <P0|P1|P2|P3> --type \"<save time|bug|risk|save usage|clean up|idea>\" --detail \"<what happened>\" --see \"<how to see it again>\" --cost \"<what it cost>\"`. They go quietly to the user, who decides and reads P0 first: P0 only for something lost, broken or unsafe right now (say what in `--detail`), P1 when it hurts many people or comes up every day, P2 for a good change that can wait (most are this), P3 for nice to have; in doubt take the lower one. If it shows you earlier ones that are close, answer its question. Most tasks have none. Don't fix it, and leave out praise, guesses and what your report already says.\n\
- Never message the coordinator directly (`agents send`). Keep your final message short (headline, files/commit/PR, proof, caveats/untested) using plain headings (Done, Untested, Read this, Blocked) with zero decorative emojis anywhere in reports, titles, or headings. Stop unneeded background waits before ending.\n\
- Added on your own: when your work includes something the user didn't ask for (a feature, setting, button or changed behavior), say so in plain words as \"Added on my own: ...\": on the page or question where they approve it, and always as an extra sentence where you report the result. Leave out fixes and internal details.\n\
- Do not merge, push, or delete branches unless asked. Finish all tasks in one turn unless told to report after each.",
        );
    }
    if custom.tells {
        brief.push('\n');
        brief.push_str(&tell_rule(custom.owns_ticket));
    }
    // CDXC:Coordinators 2026-11-20 WHY: user: "people really love screenshots ... when a coordinator has a worker use cua-driver (or test a website, any GUI work), it should tell the worker to take screenshots". The coordinator playbook asks for them in its brief; this line makes the thread do it even when the brief forgot, but only when it already drives a GUI, where they cost nothing.
    // CDXC:Coordinators 2026-12-09 DECISION: user (W115, Q996 and Q997): "agent sometimes switches me to the tab in order to take screen shot" and "saw agent resize the page out of the bounds of the app just to take screenshot". In Ghostex's own Browser the size is the screenshot's (`ghostex_screenshot` width and height), never the user's page or window, and the page is pictured where it is, in the background.
    brief.push_str(
        "\n- Only when driving an app or browser: size it to at least 1650x962 points (in Ghostex's own Browser, pass width 1650 and height 962 to `ghostex_screenshot` instead; never resize that page yourself or bring its tab forward), save screenshots of each UI state (before, each step, after) to `~/.local/share/ghostex/i/` and show them as the next line says. For desktop apps, include occasional full-desktop shots (`-fullscreen` in the name).",
    );
    // CDXC:Coordinators 2026-12-08 DECISION: user: "live page with the pngs please never paste pngs as text here.. ask the coordinator v2 thread to make sure this doesn't happen!!!" (a coordinator had pasted two screenshot paths from another computer into its reply and a ping). Pictures are shown on a Live page with them embedded, never as image paths in text; a thread on another computer builds the page and gives its path for the coordinator's `ghostex show --computer`.
    // SEE-ALSO: "Pictures go on a Live page" in playbook.md, the briefs chapter of playbook_chapters.md and "When a report arrives" in playbook_v1.md (releases 2.2 and 1.1 in versions.rs).
    brief.push_str(
        "\n- Pictures: show any picture the user should see on a Live page with it embedded (`ghostex show`), never as an image path (`.png`, `.jpg`, `.gif`, `.webp`) pasted as text in your report, a `needs-you` detail, a question or a status: the user can't see a picture from a path. On a different computer from the coordinator, build that page and give its full path in your report; the coordinator publishes it with `ghostex show --computer`.",
    );
    if !custom.worker_rules.trim().is_empty() {
        brief.push_str("\n\nCustom worker rules:\n");
        brief.push_str(custom.worker_rules.trim());
    }
    brief
}

pub enum ThreadReport<'a> {
    Finished {
        message: Option<&'a str>,
    },
    /// Its session went to sleep (or its agent stopped) while its turn was still running, so the
    /// turn did not finish: `message` is the last thing it said.
    CutOff {
        message: Option<&'a str>,
    },
    /// Its turn failed on something Ghostex can't get past by itself, so its task is not done:
    /// `message` is the last thing it said (accounts/refused_request.rs, GitHub #3474).
    Stuck {
        reason: &'a str,
        message: Option<&'a str>,
    },
    Waiting {
        prompt: &'a str,
    },
    Closed,
    /// A message its coordinator sent it never showed up in its transcript, and it went idle.
    Undelivered {
        excerpt: &'a str,
        /// What its chat or screen shows about the send, when anything does.
        evidence: Option<&'a str>,
    },
    /// It is working, but neither its transcript nor its screen has changed for this long
    /// (stall.rs).
    Stalled {
        quiet_minutes: i64,
        /// When its last output was seen, as an RFC 3339 time.
        quiet_since: &'a str,
        last_row: Option<&'a str>,
        nudge: StallNudge<'a>,
        /// Quiet past the nudge's round: the user now sees it as not moving and was notified.
        stuck: bool,
    },
    /// It ended its turn and has started no new one for this long, although something waits for
    /// it (idle_wait.rs).
    IdleWaiting {
        idle_minutes: i64,
        /// When its last turn ended, as an RFC 3339 time.
        idle_since: &'a str,
        reason: IdleReportReason,
        nudge: StallNudge<'a>,
        /// Idle past the nudge's round: the user now sees it as not moving and was notified.
        stuck: bool,
    },
    /// It has been busy on one task for long, and parts of it are left (long_task.rs).
    LongTask {
        why: &'a str,
    },
}

/// Why an idle thread's report was sent (idle_wait.rs).
pub enum IdleReportReason {
    /// Its agent queued this many task notifications and never took them.
    Queued(usize),
    /// Its last message said it waits on a background job, which no longer shows as running.
    SaidWaiting,
    /// Its last message ended saying what it does next, but it started no new turn.
    SaidCarryingOn,
    /// Its newest turn never ended: it was put to sleep, died or was restarted mid-turn.
    TurnCutOff,
}

impl From<super::idle_wait::IdleWaitReason> for IdleReportReason {
    fn from(reason: super::idle_wait::IdleWaitReason) -> Self {
        use super::idle_wait::IdleWaitReason;
        match reason {
            IdleWaitReason::Queued(count) => Self::Queued(count),
            IdleWaitReason::SaidWaiting => Self::SaidWaiting,
            IdleWaitReason::SaidCarryingOn => Self::SaidCarryingOn,
            IdleWaitReason::TurnCutOff => Self::TurnCutOff,
            // Never reported (idle_wait.rs); worded like a job it waits on if it ever were.
            IdleWaitReason::JobRunning => Self::SaidWaiting,
        }
    }
}

/// What Ghostex did about a quiet thread before reporting it.
pub enum StallNudge<'a> {
    /// The first report: Ghostex sent it `nudge_message()`.
    Sent,
    /// The first report, but the nudge could not be sent.
    Failed(&'a str),
    /// A later report: the nudge went out with the first one.
    Earlier,
}

/// The body of a push/progress note sent via `ghostex coordinator note`; any foreign sender-block
/// opener inside the note is broken so only gxserver's sender block names the thread.
pub fn note_report_body(note: &str) -> String {
    format!("Ghostex thread note: {}", thread_words(note).trim())
}

/// The body of a worker's own message (worker_words.rs). It opens like a note, which every client
/// and the coordinator's checks know as a thread's words and not the user's.
pub fn word_report_body(kind: super::WordKind, text: &str) -> String {
    note_report_body(&format!("{}: {text}", kind.heading()))
}

/// The body of one report; the sender header names the thread.
///
/// CDXC:Coordinators 2026-11-20 FIX:
/// Opus review of #678, finding 6: the thread's own words went into the report as written, and
/// `agent_message` puts the true sender block after them, so a "Message from another agent …
/// Reply to: <someone>" block inside the words came first, which both parsers read (case G of
/// 30150c3bf). The words now have every sender-block opener broken (`without_foreign_agent_blocks`),
/// so only the block gxserver adds names the sender; for a coordinator's threads and a lead's
/// linked sessions alike.
pub fn report_body(report: &ThreadReport<'_>, thread_ref: &str) -> String {
    // The thread's words in it (its message, question or last row) are read only as words.
    thread_words(&report_text(report, thread_ref))
}

fn report_text(report: &ThreadReport<'_>, thread_ref: &str) -> String {
    match report {
        ThreadReport::Finished {
            message: Some(message),
        } => {
            let message = without_foreign_agent_blocks(message);
            let message = message.trim();
            let mut body =
                String::from("Ghostex thread report: finished its turn. Its final message:\n\n");
            if message.chars().count() > COORDINATOR_REPORT_MAX_CHARS {
                body.extend(message.chars().take(COORDINATOR_REPORT_MAX_CHARS));
                body.push_str(&format!(
                    "\n\n[Cut here. Read the whole reply with: ghostex read-session-chat {thread_ref} --last 1 --format text]"
                ));
            } else {
                body.push_str(message);
            }
            body
        }
        ThreadReport::CutOff { message } => {
            let mut body = String::from(
                "Ghostex thread report: it stopped before its turn ended: its session was put to sleep, or its agent stopped, while it was still working, so its task is not done.",
            );
            let message = message.map(without_foreign_agent_blocks);
            if let Some(message) = message
                .as_deref()
                .map(str::trim)
                .filter(|message| !message.is_empty())
            {
                body.push_str("\n\nThe last thing it said:\n\n");
                body.extend(message.chars().take(COORDINATOR_REPORT_MAX_CHARS));
            }
            body.push_str(&format!(
                "\n\nTell it to carry on (ghostex agents send {thread_ref} \"carry on\"), which wakes it. If you don't, Ghostex nudges it in {} minutes.",
                super::stall::minutes_of(super::idle_wait::idle_round_ms())
            ));
            body
        }
        ThreadReport::Stuck { reason, message } => {
            let mut body = format!(
                "Ghostex thread report: stuck: {}. Its task is not done, and Ghostex sends it nothing more by itself.",
                without_foreign_agent_blocks(reason)
            );
            let message = message.map(without_foreign_agent_blocks);
            if let Some(message) = message
                .as_deref()
                .map(str::trim)
                .filter(|message| !message.is_empty())
            {
                body.push_str("\n\nThe last thing it said:\n\n");
                body.extend(message.chars().take(COORDINATOR_REPORT_MAX_CHARS));
            }
            body.push_str(&format!(
                "\n\nIf its chat is full, compact it with: ghostex compact-command {thread_ref}\nThen tell it to carry on. If that doesn't help, give the task to a new thread."
            ));
            body
        }
        ThreadReport::Finished { message: None } => format!(
            "Ghostex thread report: finished its turn, but its final message could not be read. Read it with: ghostex read-session-chat {thread_ref} --last 2 --format text"
        ),
        ThreadReport::Waiting { prompt } => format!(
            "Ghostex thread report: waiting for an answer.\n\n{}",
            prompt.trim()
        ),
        ThreadReport::Closed => format!(
            "Ghostex thread report: its session was closed, so it is marked done. `ghostex coordinator reopen {thread_ref}` or a message to it resumes the same conversation."
        ),
        ThreadReport::Undelivered { excerpt, evidence } => {
            let short_line = ghostex_gx_chat_core::transcript::delivery_notice::short_first_line(
                excerpt,
                ghostex_gx_chat_core::transcript::delivery_notice::DELIVERY_NOTICE_PREVIEW_MAX_CHARS,
            );
            let mut body = match evidence
                .map(str::trim)
                .filter(|evidence| !evidence.is_empty())
            {
                Some(evidence) => {
                    format!("Ghostex thread report: message wasn't delivered ({evidence}).")
                }
                None => String::from(
                    "Ghostex thread report: message wasn't delivered (the thread is idle without it in its transcript).",
                ),
            };
            if !short_line.is_empty() {
                body.push_str(&format!("\nFirst line: {short_line}"));
            }
            body.push_str(&format!(
                "\nRead its chat (`ghostex read-session-chat {thread_ref} --last 2 --format text`) before sending again."
            ));
            body
        }
        ThreadReport::LongTask { why } => super::long_task::long_task_text(why, thread_ref),
        ThreadReport::Stalled {
            quiet_minutes,
            quiet_since,
            last_row,
            nudge,
            stuck,
        } => {
            let mut body = if *stuck {
                format!(
                    "Ghostex thread report: still not moving: no new output for {} (quiet since {quiet_since}), even after Ghostex nudged it. The user now sees it as not moving (a red dot on its row) and was notified.",
                    ghostex_gx_protocol::plural(*quiet_minutes, "minute", "minutes")
                )
            } else {
                format!(
                    "Ghostex thread report: still working, but no new output for {} (quiet since {quiet_since}). Its transcript has no new row and its screen has not changed in that time, so it may be stuck (a hung command, a lost connection) or on a long silent step.",
                    ghostex_gx_protocol::plural(*quiet_minutes, "minute", "minutes")
                )
            };
            match nudge {
                StallNudge::Sent => body.push_str(&format!(
                    "\n\nGhostex nudged it: \"{}\"",
                    super::stall::nudge_message()
                )),
                StallNudge::Failed(error) => {
                    body.push_str(&format!("\n\nGhostex could not nudge it: {}", error.trim()))
                }
                StallNudge::Earlier => {}
            }
            if let Some(row) = last_row.map(str::trim).filter(|row| !row.is_empty()) {
                body.push_str(&format!("\n\nIts last row: {row}"));
            }
            body.push_str(&format!(
                "\n\nHeal it: read its chat (ghostex read-session-chat {thread_ref} --last 2 --format text) and screen (ghostex read-text {thread_ref}). If a command hangs or it sits without moving, interrupt it (ghostex interrupt-session-chat {thread_ref}) and tell it to carry on (ghostex agents send {thread_ref} \"carry on\"); if it takes no input, reload it (ghostex agents reload {thread_ref}). A long silent build or test is not stuck: leave it. Ghostex never interrupts or reloads on its own. Tell the user only if healing fails. You hear again every {} until it moves.",
                ghostex_gx_protocol::plural(
                    super::stall::minutes_of(super::stall::quiet_round_ms()),
                    "minute",
                    "minutes"
                )
            ));
            body
        }
        ThreadReport::IdleWaiting {
            idle_minutes,
            idle_since,
            reason,
            nudge,
            stuck,
        } => {
            let why = match reason {
                IdleReportReason::Queued(1) => "its agent queued a background-job notification it never took".to_string(),
                IdleReportReason::Queued(count) => format!("its agent queued {count} background-job notifications it never took"),
                IdleReportReason::SaidWaiting => "it ended its turn saying it waits on a background job, which no longer shows as running".to_string(),
                IdleReportReason::SaidCarryingOn => "its last message ends saying what it does next, so it stopped before its task was done".to_string(),
                IdleReportReason::TurnCutOff => "its last turn never ended: it was put to sleep, or its agent stopped or restarted, mid-turn".to_string(),
            };
            let nudge_message = match reason {
                IdleReportReason::Queued(_) | IdleReportReason::SaidWaiting => {
                    super::idle_wait::IDLE_NUDGE_MESSAGE
                }
                IdleReportReason::SaidCarryingOn | IdleReportReason::TurnCutOff => {
                    super::idle_wait::IDLE_CARRY_ON_MESSAGE
                }
            };
            let mut body = if *stuck {
                format!(
                    "Ghostex thread report: still idle: no new turn for {} (since {idle_since}), even after Ghostex nudged it, though {why}. The user now sees it as not moving (a red dot on its row) and was notified.",
                    ghostex_gx_protocol::plural(*idle_minutes, "minute", "minutes")
                )
            } else {
                format!(
                    "Ghostex thread report: idle for {} (since {idle_since}), though {why}.",
                    ghostex_gx_protocol::plural(*idle_minutes, "minute", "minutes")
                )
            };
            match nudge {
                StallNudge::Sent => {
                    body.push_str(&format!("\n\nGhostex nudged it: \"{nudge_message}\""))
                }
                StallNudge::Failed(error) => {
                    body.push_str(&format!("\n\nGhostex could not nudge it: {}", error.trim()))
                }
                StallNudge::Earlier => {}
            }
            body.push_str(&format!(
                "\n\nHeal it: read its chat (ghostex read-session-chat {thread_ref} --last 2 --format text) and screen (ghostex read-text {thread_ref}), then tell it to read its background job's result and carry on (ghostex agents send {thread_ref} \"carry on\"); if it takes no input, reload it (ghostex agents reload {thread_ref}). A job that is really still running is not stuck: leave it. Tell the user only if healing fails. You hear again every {} until it starts a new turn.",
                ghostex_gx_protocol::plural(
                    super::stall::minutes_of(super::idle_wait::idle_round_ms()),
                    "minute",
                    "minutes"
                )
            ));
            body
        }
    }
}

/// The first line worth reading: a report's "## Final Report" or "**Summary:**" heading says
/// nothing, so the first plain sentence wins, with the heading as the fallback.
pub fn report_headline(text: &str, max: usize) -> String {
    let lines = text
        .lines()
        .filter(|line| !clean_report_line(line).is_empty());
    let line = lines
        .clone()
        .find(|line| !is_report_heading(line))
        .or_else(|| lines.clone().next())
        .map(clean_report_line)
        .unwrap_or_default();
    cap_chars(line, max)
}

/// The report's plain lines (its headings and section labels left out) run together, for the
/// Workers list's two-line preview: the headline and what follows it. The Markdown of links stays
/// in; the chat core strips it for every client (gx-chat-core extras/coordinator_threads.rs).
pub fn report_preview(text: &str, max: usize) -> String {
    let plain: Vec<String> = text
        .lines()
        .filter(|line| !is_report_heading(line))
        .map(clean_report_line)
        .filter(|line| !line.is_empty())
        .collect();
    if plain.is_empty() {
        return report_headline(text, max);
    }
    cap_chars(plain.join(" "), max)
}

fn clean_report_line(line: &str) -> String {
    line.trim()
        .trim_start_matches(['#', '-', '*', '>', ' '])
        .replace("**", "")
        .replace('`', "")
        .trim()
        .to_string()
}

/// A marked section's label (`✅ **Done:**`) is a heading too: judged after its bold is gone.
fn is_report_heading(line: &str) -> bool {
    let trimmed = line.trim();
    trimmed.starts_with('#')
        || (trimmed.starts_with("**") && trimmed.ends_with("**"))
        || trimmed.ends_with(':')
        || clean_report_line(line).ends_with(':')
}

fn cap_chars(line: String, max: usize) -> String {
    if line.chars().count() > max {
        format!("{}…", line.chars().take(max).collect::<String>())
    } else {
        line
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn brief_carries_goal_instructions_and_rules_but_no_memory_notes() {
        let brief = thread_brief(
            &BriefContext {
                goal: "Ship the accounts page",
                instructions: "Branch from main.",
                worktree: true,
            },
            "Fix the sidebar drag.",
        );
        assert!(brief.starts_with(
            "Fix the sidebar drag.\n\n---\nYou are a thread started by a Ghostex coordinator."
        ));
        assert!(brief.contains("The overall goal: Ship the accounts page"));
        assert!(brief.contains("Standing instructions:\nBranch from main."));
        assert!(brief.contains("You work in your own git worktree."));
        assert!(brief.contains("ghostex coordinator rename-self"));
        assert!(brief.contains("ghostex coordinator note"));
        assert!(brief.contains("Rules (v2 self-service):"));
        assert!(brief.contains(
            "using plain headings (Done, Untested, Read this, Blocked) with zero decorative emojis"
        ));
        assert!(!brief.contains("Notes to keep in mind"));
    }

    #[test]
    fn brief_without_goal_instructions_or_worktree_keeps_the_rules() {
        let brief = thread_brief(
            &BriefContext {
                goal: " ",
                instructions: "",
                worktree: false,
            },
            "Task",
        );
        assert!(!brief.contains("The overall goal"));
        assert!(!brief.contains("Standing instructions"));
        assert!(!brief.contains("git worktree"));
        assert!(brief.contains("Rules (v2 self-service):"));
    }

    #[test]
    fn a_chat_shows_the_task_and_not_ghostexs_rules() {
        use crate::session_chat_queue_runtime::ghostex_mark_check::shows;
        let context = BriefContext {
            goal: "Ship the accounts page",
            instructions: "Branch from main.",
            worktree: true,
        };
        let kept = "Fix the sidebar drag.\n\nThe overall goal: Ship the accounts page\n\nStanding instructions:\nBranch from main.";
        shows(&thread_brief(&context, "Fix the sidebar drag."), kept);
        let custom = |custom_mode, worker_rules, owns_ticket| WorkerBriefCustom {
            custom_mode,
            worker_rules,
            work_items: true,
            inbox_and_pages: true,
            owns_ticket,
            tells: owns_ticket,
        };
        let task = "Fix the sidebar drag.";
        for owns_ticket in [true, false] {
            shows(
                &thread_brief_with_custom(
                    &context,
                    &custom(false, "Ask before merging.", owns_ticket),
                    task,
                ),
                &format!("{kept}\n\nCustom worker rules:\nAsk before merging."),
            );
            shows(
                &thread_brief_with_custom(
                    &context,
                    &custom(true, "Ask before merging.", owns_ticket),
                    task,
                ),
                &format!("{kept}\n\nWorker instructions:\nAsk before merging."),
            );
            shows(
                &thread_brief_with_custom(&context, &custom(true, "", owns_ticket), task),
                kept,
            );
        }
    }

    #[test]
    fn brief_without_ticket_ownership_tells_thread_coordinator_keeps_item() {
        let context = BriefContext {
            goal: "Ship 15.0.0",
            instructions: "",
            worktree: false,
        };
        let standard = thread_brief_with_custom(
            &context,
            &WorkerBriefCustom {
                custom_mode: false,
                worker_rules: "",
                work_items: true,
                inbox_and_pages: true,
                owns_ticket: false,
                tells: false,
            },
            "Investigate logs.",
        );
        assert!(standard.contains("Your coordinator keeps the work item; put progress and the result in your final report."));
        assert!(!standard.contains("Own your ticket"));
        assert!(!standard.contains("item now"));
        assert!(!standard.contains("item done"));
        assert!(!standard.contains("item ask"));

        let custom = thread_brief_with_custom(
            &context,
            &WorkerBriefCustom {
                custom_mode: true,
                worker_rules: "Be brief.",
                work_items: true,
                inbox_and_pages: true,
                owns_ticket: false,
                tells: false,
            },
            "Investigate logs.",
        );
        assert!(custom.contains("Your coordinator keeps the work item; put progress and the result in your final report."));
        assert!(!custom.contains("item now"));
        assert!(!custom.contains("item done"));
    }
}
