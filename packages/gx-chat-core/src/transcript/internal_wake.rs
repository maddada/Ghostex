//! Which user-role prompts Ghostex wrote itself, in any agent's chat, as opposed to words the user
//! typed: the whole messages no chat draws (a coordinator's or GBot's first instructions, pipeline
//! checks, "carry on" after a restart, a limit or an account switch, the fixed `Ghostex: …`
//! notices), and Ghostex's part of a message that also holds the user's words.
//! [`read`] is the one rule; `ghostex_words.rs` holds the mark and the wording of the parts.

use ghostex_gx_protocol::{ChatBlock, ChatMessage, ChatRole};

use crate::session::appended_notes::{mark_of, without_added_notes};
use crate::transcript::ghostex_words::{words, Words};

/// The first and last words of what Ghostex writes to a coordinator that left the user's message
/// without an answer. What the agent says next is that answer.
pub const STILL_WAITS_OPEN: &str = "Ghostex: the user still waits for your answer to \"";
pub const STILL_WAITS_END: &str = "If they asked for no answer, reply only `ok`.";

/// Starts of prompts that Quiet View folds and a turn's end reads as Ghostex's, but that keep
/// their row in the full view: a report and a note are their own cards, a `<ghostex-system>` block
/// is dropped before it gets here (`session/appended_notes.rs`), and a version update from before
/// it was wrapped in one has the words of release notes a user can paste (the 2026-12-12 decision
/// in `server/src/coordinators/versions.rs`).
const FOLDED_PREFIXES: &[&str] = &[
    "Ghostex thread report:",
    "Ghostex thread note:",
    "Ghostex batched ",
    "<ghostex-system>",
    "Ghostex: your instructions were updated from Coordinator ",
];

/// The fixed words of every plain message gxserver types into a chat, in order: the only ones are
/// the whole message; otherwise the first starts it, the last ends it (an empty last: one line, whose end varies), and the ones
/// between stand inside it.
const NOTICES: &[&[&str]] = &[
    // What the workers are doing (`server/src/server/coordinator_runtime/scout.rs`).
    &["Ghostex scout: ", "If nothing needs to change, reply only ok."],
    // Asked of a worker that stopped without a word (`server/src/coordinators/worker_words.rs`).
    &[
        "Ghostex: you stopped without telling your coordinator anything.",
        "Nobody reads your final message by itself.",
    ],
    &[
        "Ghostex: the time you gave for your wait is over.",
        "Nobody reads your final message by itself.",
    ],
    &[
        "Ghostex active pipeline check: open item(s) have no active owner:",
        "close the item, or park/wait it explicitly.",
    ],
    &[
        "Ghostex active pipeline check: scheduled wait(s) are now due:",
        "Resume, finish, or reschedule each item.",
    ],
    &["Ghostex active pipeline check: points are open that nobody has asked the user about. They are listed in the note with this message."],
    &[
        "Ghostex active trigger: ",
        " settled (",
        "). Unblocked items ready to start: ",
        ".",
    ],
    &[
        "Ghostex active trigger: ",
        " delivered. Unblocked items ready to start: ",
        ".",
    ],
    &[RULES_OPEN, RULES_END],
    &["Outcome target still unmet after merge to main", RULES_END],
    &[
        "Ghostex thread start: Thread \"",
        " was not started on ",
        "",
    ],
    &[
        "Ghostex thread start: Thread \"",
        " may have started on ",
        "",
    ],
    &["Ghostex thread start: Thread \"", " was created on ", ""],
    &["Ghostex thread start: Thread \"", " started on ", ""],
    &[
        "Ghostex thread start: The thread",
        " was not started on ",
        "",
    ],
    &[
        "Ghostex thread start: The thread",
        " may have started on ",
        "",
    ],
    &["Ghostex thread start: The thread", " was created on ", ""],
    &["Ghostex thread start: The thread", " started on ", ""],
    // The tag is Ghostex's own; the supervisor's words after it are free text.
    &["Ghostex: [Autopilot] ", ""],
    &["Ghostex: [Skip permissions] I blocked that ", ""],
    &[
        "Ghostex: this computer was offline from ",
        "any held reports follow.",
    ],
    &["Ghostex: no new output from you for ", "or carry on."],
    // A turn that left the user's message with only "ok" (server/src/coordinators/stop_guard.rs).
    &[STILL_WAITS_OPEN, STILL_WAITS_END],
    // What the user answered to an agent's own ask (server/src/cloud_boxes/runs/owner_answer.rs).
    &["Ghostex: the user said yes to \"", ""],
    &["Ghostex: the user said no to \"", ""],
    &["Ghostex: the user raised the cloud box limit, so \"", ""],
    &["Ghostex: the user allowed this project, so \"", ""],
    &[
        "Ghostex: your background job looks finished",
        "read its result and carry on.",
    ],
    WAIT_RESULT,
    &[
        "Ghostex: your last turn stopped before your task was done",
        "or say you're finished.",
    ],
    &[
        "Ghostex: this computer was running out of memory, so Ghostex stopped ",
        "Then carry on.",
    ],
    &[
        "Ghostex: you were restarted because your own process used ",
        "Check where you were and carry on.",
    ],
    &[
        "Ghostex: this session was stopped because the computer was running out of memory",
        "unless you need it.",
    ],
    &[
        "Ghostex: this session was stopped because the computer was running out of memory",
        "then carry on.",
    ],
    &[
        "Ghostex: your thread \"",
        "is working again. Its report will arrive when it finishes.",
    ],
    &["Ghostex: ", "Their reports will arrive when they finish."],
    &[
        "Your session stopped unexpectedly and was restarted on the same conversation;",
        "check where you were and carry on.",
    ],
    // After Ghostex itself closed (`server/src/coordinators/stopped_by_restart.rs`).
    &["Ghostex closed while you were working. Carry on where you left off, or say you're finished."],
    // After a usage limit or an error (`server/src/accounts/recovery.rs`); alone until 2026-11-14.
    &[
        "Ghostex sent this automatically after the usage limit reset. Continue the unfinished task from the last confirmed progress after the temporary error or usage limit.",
        CONTINUE_END,
    ],
    FULL_CHAT_RETRY,
    ERROR_RETRY,
    ERROR_RETRY_BARE,
    &[
        "Ghostex restarted this chat for Ghostex AI ",
        ", on the same conversation. Check where you were and carry on.",
    ],
    &[
        "Ghostex Autopilot, wake ",
        ". First read ",
        " (where the notes say `ghostex`): it is the one this Ghostex ships.",
    ],
    &[GO_ON_IN_PROJECT, ""],
    // GBots: the memory notice (`server/src/gbots/memory/notify.rs`) and the day watch offer.
    &["Your memory or instructions changed. If your project CLAUDE.md contains the GBot playbook, reread it with Read. Otherwise run `ghostex gbots brief` before you go on."],
    &["Your memory or instructions changed; run `ghostex gbots brief` before you go on."],
    &[
        "Ghostex: the user's ",
        " connected in Settings > Connectors, and nobody has offered to keep an eye on their day yet. Offer it once, now, in one short question: ",
        "and don't offer again. Ghostex sends this once.",
    ],
    // Coordinators: Tell it to re-read, and what a handed over one is told.
    &["Your playbook changed since you last read it: run `ghostex coordinator guide --changes` now and follow it from here on."],
    &[
        "Ghostex coordinator handover: your open work (",
        ") moved to \"",
        "Standing instructions, memory rules and playbook overrides were not copied. No action needed.",
    ],
    &[
        "Ghostex coordinator handover: your open work (",
        ") moved to \"",
        "Finished work stays here as history. No action needed.",
    ],
    &[
        "Ghostex coordinator handover: your open work (",
        ") moved to \"",
        "Your goal, instructions, memory notes, and standing rules were added to the main coordinator with attribution; Control panel settings and finished work stay here. No action needed.",
    ],
    &[
        "Ghostex verified handoff ",
        " committed: your work and role routing now belong to ",
        "any late message or report will route to the successor. No action needed.",
    ],
];

/// What a chat that got its project goes on with there, one line that the rest of the user's request
/// ends (`server/src/no_project/after_turn.rs`).
pub const GO_ON_IN_PROJECT: &str = "Ghostex: this chat is in the project now, and its folder is your working folder. Go on with what the user asked for: ";

/// How a command ended that the agent left running with `ghostex wait --wake-me`, with the end of
/// its output inside (`server/src/kept_commands/message.rs`).
pub(crate) const WAIT_RESULT: &[&str] = &[
    "Ghostex: \"",
    "\", the command you left running with `ghostex wait --wake-me`, ",
    "\nCarry on with your task from here.",
];

const ERROR_RETRY: &[&str] = &[
    "Ghostex sent this automatically after a temporary error. Continue the unfinished task from the last confirmed progress after the temporary error or usage limit.",
    CONTINUE_END,
];
/// After Ghostex compacted a chat its agent refused to go on with
/// (`server/src/accounts/refused_request.rs`).
const FULL_CHAT_RETRY: &[&str] = &[
    "Ghostex compacted this chat because it was full and sent this automatically. Continue the unfinished task from the last confirmed progress after the temporary error or usage limit.",
    CONTINUE_END,
];
/// The same until 2026-11-14, when it was also sent after a usage limit.
const ERROR_RETRY_BARE: &[&str] = &[
    "Continue the unfinished task from the last confirmed progress after the temporary error or usage limit.",
    CONTINUE_END,
];

const CONTINUE_END: &str = " Check the current state first and do not repeat completed actions. If the task is already complete, report that and stop.";

/// The standing rules gxserver sends on their own, or under a pipeline check
/// (`server/src/coordinators/standing_rules.rs` `matching_wakeup_block`).
const RULES_OPEN: &str = "Standing rules triggered (";
const RULES_END: &str = "and Autopilot draft-only locks intact.";

/// Whether `text` is its fixed `words`, in order, with no blank line between; one alone is the
/// whole text.
pub(crate) fn has_words(text: &str, words: &[&str]) -> bool {
    let [start, inside @ .., end] = words else {
        return words.first().is_some_and(|whole| text == *whole);
    };
    let Some(middle) = text
        .strip_prefix(start)
        .and_then(|rest| rest.strip_suffix(end))
    else {
        return false;
    };
    let gap = if end.is_empty() { "\n" } else { "\n\n" };
    let mut rest = middle;
    !middle.contains(gap)
        && inside.iter().all(|part| {
            rest.split_once(part)
                .map(|(_, after)| rest = after)
                .is_some()
        })
}

/// Whether `text` is, from its first word to its last, one of gxserver's [`NOTICES`].
///
/// CDXC:Coordinators 2026-12-19 DECISION:
/// User, of a "Ghostex active pipeline check" drawn as his own bubble: "Can we please not show this ghostex system message to the user? other coordinator system messages too please". The coordinator still gets them; its chat draws no row for one ([`is_system_prompt`]). What the user typed always shows, so a notice is matched whole: one with the user's words before or after it, or split by a blank line, is his message. A new plain notice to a coordinator must be added to [`NOTICES`].
/// SEE-ALSO: the senders in `server/src/server/coordinator_runtime/`, `autopilot_runtime.rs`, `server/src/coordinators/{stall,idle_wait,standing_rules}.rs`, `server/src/memory_guard/words.rs`, `server/src/session_self_heal.rs` and `server/src/connected_computers/relay_watch.rs`.
pub(crate) fn is_notice(text: &str) -> bool {
    let whole = |text: &str| NOTICES.iter().any(|words| has_words(text, words));
    let text = text.trim();
    whole(text)
        || text.split_once("\n\n").is_some_and(|(check, rules)| {
            rules.starts_with(RULES_OPEN) && whole(check) && whole(rules)
        })
}

/// How `text`, a user-role prompt as the agent recorded it, reads to the user.
///
/// CDXC:SessionChat 2026-12-24 DECISION:
/// User, of Ghostex AI's first message ("Read and adhere to this skill: run `ghostex coordinator guide` …") drawn as his own bubble: "please let's hide this message and this kind of internal messages that ghostex sends in the chat view". Every chat, not only a coordinator's, leaves out what is only Ghostex's instructions to the agent, in old chats too; the agent still gets it. In a message that also holds the user's words only Ghostex's part goes, and the user's words always show. Messages from other agents, a worker's task, questions, approvals and errors keep showing. gxserver marks what it sends (`ghostex_words::mark_note`); a message from before the mark is matched by Ghostex's exact words. Extends the 2026-12-19 decision on [`is_notice`] from coordinators to every chat.
pub fn read(text: &str) -> Words {
    words(without_added_notes(text).trim(), mark_of(text).as_deref())
}

/// `text` as the user should read it wherever a message is shown outside its bubble (a title, a
/// preview, a notification, search): without Ghostex's notes and instructions, empty when it is
/// nothing else.
pub fn shown_words(text: &str) -> String {
    match read(text) {
        Words::Shown => without_added_notes(text),
        Words::Hidden => String::new(),
        Words::Mixed(kept) => kept,
    }
}

/// Whether `message` is a prompt Ghostex typed for the agent and nobody else, which no chat draws:
/// no picture and no held note beside it, and not one that failed to reach the agent.
pub fn is_system_prompt(message: &ChatMessage) -> bool {
    message.role == ChatRole::User
        && !message.user_wrote
        && message.held_notes.as_ref().is_none_or(Vec::is_empty)
        && message
            .startup_delivery
            .as_ref()
            .is_none_or(|delivery| delivery.state != "failed")
        && message
            .blocks
            .iter()
            .all(|block| matches!(block, ChatBlock::Text { .. }))
        && read(&crate::transcript::prose::prose_markdown(&message.blocks)) == Words::Hidden
}

/// Whether `message` is the one gxserver types to try again after a failed call
/// (`api_error_tries.rs`).
pub(crate) fn is_error_retry(message: &ChatMessage) -> bool {
    is_system_prompt(message) && {
        let text = without_added_notes(&crate::transcript::prose::prose_markdown(&message.blocks));
        let text = text.trim();
        has_words(text, ERROR_RETRY) || has_words(text, ERROR_RETRY_BARE)
    }
}

/// Whether `message` is the instructions a role's first message opens with (a coordinator's, a
/// GBot's) and nothing else: the reading it sets off is not work the user asked for.
pub(crate) fn is_opening_prompt(message: &ChatMessage) -> bool {
    is_system_prompt(message)
        && crate::transcript::prose::prose_markdown(&message.blocks)
            .trim_start()
            .starts_with(crate::composer::skill_invocation::SKILL_LINE_PREFIX)
}

/// Whether `text`, a user-role prompt, is one Ghostex wrote.
///
/// CDXC:Coordinators 2026-12-19 WHY: a bare `Ghostex: ` prefix also matched a message the user typed ("Ghostex: please stop the workers"), which Quiet View then folded and the turn end marked seen. Only the exact notices gxserver writes count.
/// SEE-ALSO: `server/src/coordinators/quiet_turn_end.rs` (`is_internal_coordinator_wake_text`).
pub fn is_internal_coordinator_wake_text(text: &str) -> bool {
    is_drawn_wake_text(text) || read(text.trim()) == Words::Hidden
}

/// Whether `text` is a reminder the agent set for itself (`ghostex reminder add`), which its chat
/// draws like a message of the user's.
/// SEE-ALSO: the sender, `server/src/automations/reminders.rs`.
pub(crate) fn is_reminder(text: &str) -> bool {
    text.trim_start()
        .strip_prefix("Reminder R")
        .and_then(|rest| rest.split_once(' '))
        .is_some_and(|(number, rest)| {
            number.parse::<u32>().is_ok() && rest.starts_with("(you set it on ")
        })
}

/// Whether `text`, of a row the chat draws, is one Ghostex wrote: the hidden ones are gone by then
/// ([`is_system_prompt`]), so a drawn row with their words is the user's.
pub(crate) fn is_drawn_wake_text(text: &str) -> bool {
    let trimmed = text.trim();
    FOLDED_PREFIXES
        .iter()
        .any(|prefix| trimmed.starts_with(prefix))
}
