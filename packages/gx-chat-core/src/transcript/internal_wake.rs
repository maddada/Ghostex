//! Which user-role prompts in a coordinator's chat Ghostex wrote itself (thread reports, notes,
//! pipeline checks and the fixed `Ghostex: …` notices gxserver types in), as opposed to words the
//! user typed.

use ghostex_gx_protocol::{ChatBlock, ChatMessage, ChatRole};

/// Starts of prompts that Quiet View folds and a turn's end reads as Ghostex's, but that keep
/// their row in the full view: a report and a note are their own cards, a `<ghostex-system>` block
/// is dropped before it gets here (`session/appended_notes.rs`), and a version update from before
/// it was wrapped in one has the words of release notes a user can paste (the 2026-12-12 decision
/// in `server/src/coordinators/versions.rs`).
const FOLDED_PREFIXES: &[&str] = &[
    "Ghostex thread report:",
    "Ghostex thread note:",
    "<ghostex-system>",
    "Ghostex: your instructions were updated from Coordinator ",
];

/// The fixed words of every plain message gxserver types into a coordinator's chat, in order: the
/// first starts it, the last ends it (an empty last: one line, whose end varies), and the ones
/// between stand inside it.
const NOTICES: &[&[&str]] = &[
    &[
        "Ghostex active pipeline check: open item(s) have no active owner:",
        "close the item, or park/wait it explicitly.",
    ],
    &[
        "Ghostex active pipeline check: scheduled wait(s) are now due:",
        "Resume, finish, or reschedule each item.",
    ],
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
    &[
        "Ghostex: your background job looks finished",
        "read its result and carry on.",
    ],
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
];

/// The standing rules gxserver sends on their own, or under a pipeline check
/// (`server/src/coordinators/standing_rules.rs` `matching_wakeup_block`).
const RULES_OPEN: &str = "Standing rules triggered (";
const RULES_END: &str = "and Autopilot draft-only locks intact.";

/// Whether `text` is one of [`NOTICES`]: its fixed `words`, in order, with no blank line between.
fn has_words(text: &str, words: &[&str]) -> bool {
    let [start, inside @ .., end] = words else {
        return false;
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
/// SEE-ALSO: the senders in `server/src/server/coordinator_runtime.rs`, `autopilot_runtime.rs`, `server/src/coordinators/{stall,idle_wait,standing_rules}.rs`, `server/src/memory_guard/words.rs`, `server/src/session_self_heal.rs` and `server/src/connected_computers/relay_watch.rs`.
fn is_notice(text: &str) -> bool {
    let whole = |text: &str| NOTICES.iter().any(|words| has_words(text, words));
    let text = text.trim();
    whole(text)
        || text.split_once("\n\n").is_some_and(|(check, rules)| {
            rules.starts_with(RULES_OPEN) && whole(check) && whole(rules)
        })
}

/// Whether `message` is a prompt Ghostex typed for the agent and nobody else: a whole notice, with
/// no picture and no held note beside it.
pub fn is_system_prompt(message: &ChatMessage) -> bool {
    message.role == ChatRole::User
        && message.held_notes.as_ref().is_none_or(Vec::is_empty)
        && message
            .blocks
            .iter()
            .all(|block| matches!(block, ChatBlock::Text { .. }))
        && is_notice(&crate::session::appended_notes::without_notes(
            &crate::transcript::prose::prose_markdown(&message.blocks),
        ))
}

/// Whether `text`, a user-role prompt, is one Ghostex wrote into a coordinator's chat.
///
/// CDXC:Coordinators 2026-12-19 WHY: a bare `Ghostex: ` prefix also matched a message the user typed ("Ghostex: please stop the workers"), which Quiet View then folded and the turn end marked seen. Only the exact notices gxserver writes count.
/// SEE-ALSO: `server/src/coordinators/quiet_turn_end.rs` (`is_internal_coordinator_wake_text`).
pub fn is_internal_coordinator_wake_text(text: &str) -> bool {
    let trimmed = text.trim();
    FOLDED_PREFIXES
        .iter()
        .any(|prefix| trimmed.starts_with(prefix))
        || is_notice(&crate::session::appended_notes::without_notes(trimmed))
}
