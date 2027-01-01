//! The mark on a message Ghostex sends to an agent by itself, so every chat leaves out Ghostex's
//! instructions and shows the user's words (the rule and its 2026-12-24 DECISION:
//! packages/gx-chat-core/src/transcript/internal_wake.rs `read`).

use ghostex_gx_chat_core::transcript::ghostex_words::{mark_note, SentBy};

use super::SessionChatMessageSource;

/// The note that says which words of `text`, as the agent gets it, are Ghostex's; `None` when
/// none are. `own_words` is whether one of the user's own callers sent it (`users_own_words`).
pub(super) fn note(
    text: &str,
    source: SessionChatMessageSource,
    own_words: bool,
) -> Option<String> {
    let by = match source {
        // Already a note of Ghostex's own, which no chat draws.
        SessionChatMessageSource::GhostexNote => return None,
        // Its "." says nothing by itself, and the user may have sent one earlier.
        SessionChatMessageSource::AccountSwitch(_) => SentBy::Ghostex,
        _ if own_words => SentBy::User,
        _ => SentBy::Other,
    };
    mark_note(&without_blocks(text), by)
}

/// `text` without the blocks already under it (a Boost's prompt, quotes of earlier messages): the
/// mark counts the lines of the message alone, which is how a chat reads it back.
fn without_blocks(text: &str) -> String {
    ghostex_gx_chat_core::session::appended_notes::without_added_notes(text)
}

/// Checks for the tests beside each writer of such a message: its words must stay known to
/// packages/gx-chat-core/src/transcript/ghostex_words.rs and internal_wake.rs, which recognise the
/// messages of older versions by them.
#[cfg(test)]
pub(crate) mod check {
    use ghostex_gx_chat_core::session::appended_notes::with_system_notes;
    use ghostex_gx_chat_core::transcript::internal_wake::shown_words;

    use super::*;

    /// Asserts that a chat shows only `kept` of `text` (nothing for ""), with the mark and, as in
    /// a chat from before it, without.
    #[track_caller]
    pub(crate) fn shows(text: &str, kept: &str) {
        assert_eq!(shown_words(text), kept, "without the mark: {text}");
        let Some(mark) = note(text, SessionChatMessageSource::AutomaticQueue, false) else {
            // The block naming another agent marks the message already.
            assert!(
                crate::coordinators::split_agent_message(text).is_some(),
                "no mark: {text}"
            );
            return;
        };
        let sent = with_system_notes(text, &[&mark]);
        assert_eq!(shown_words(&sent), kept, "with the mark: {text}");
        assert!(
            sent.starts_with(text),
            "the agent gets the message as it was"
        );
    }
}

#[cfg(test)]
mod tests {
    use super::check::shows;
    use super::*;

    #[test]
    fn a_messages_sender_decides_its_mark() {
        use ghostex_gx_chat_core::session::appended_notes::with_system_notes;
        use ghostex_gx_chat_core::transcript::internal_wake::shown_words;
        let carry_on = crate::coordinators::CARRY_ON_AFTER_RESTART;
        // The user quoting Ghostex: the same words, shown.
        let mark = note(carry_on, SessionChatMessageSource::Composer, true).unwrap();
        let sent = with_system_notes(carry_on, &[&mark]);
        assert_eq!(shown_words(&sent), carry_on);
        // The "." after an automatic account switch, also when the user sent one before.
        let switch = SessionChatMessageSource::AccountSwitch(uuid::Uuid::new_v4());
        let mark = note(".", switch, true).unwrap();
        assert_eq!(shown_words(&with_system_notes(".", &[&mark])), "");
        assert_eq!(note(".", SessionChatMessageSource::Composer, true), None);
        assert_eq!(
            note("Fix it", SessionChatMessageSource::AutomaticQueue, false),
            None
        );
        assert_eq!(
            note(carry_on, SessionChatMessageSource::GhostexNote, false),
            None
        );
    }

    /// A continuation still ends its own failure episode with the mark under it.
    #[test]
    fn the_mark_leaves_the_prompt_digest_alone() {
        use crate::accounts::api_errors::prompt_digest;
        let mark = note(
            ".",
            SessionChatMessageSource::AccountSwitch(uuid::Uuid::new_v4()),
            false,
        )
        .unwrap();
        let sent = ghostex_gx_chat_core::session::appended_notes::with_system_notes(".", &[&mark]);
        assert_eq!(prompt_digest(&sent), prompt_digest("."));
        assert_ne!(prompt_digest(&sent), prompt_digest("Fix the flaky tests"));
    }

    /// A joined chat's new agent gets the conversation so far in a note before the message
    /// (joined_chat/lead_in.rs), and the mark goes under it.
    #[test]
    fn the_mark_holds_with_a_lead_in_before_the_message() {
        use ghostex_gx_chat_core::session::appended_notes::{
            with_leading_system_notes, with_system_notes,
        };
        use ghostex_gx_chat_core::transcript::internal_wake::shown_words;
        let source = SessionChatMessageSource::AutomaticQueue;
        let brief =
            crate::coordinators::orchestrator_first_message("claude", "Fix the photo gallery.");
        for (text, kept) in [
            (crate::coordinators::CARRY_ON_AFTER_RESTART, ""),
            (brief.as_str(), "Fix the photo gallery."),
        ] {
            let led = with_leading_system_notes(text, &["You are taking over the chat."]);
            assert_eq!(shown_words(&led), kept, "without the mark: {text}");
            let mark = note(&led, source, false).unwrap();
            assert_eq!(Some(&mark), note(text, source, false).as_ref());
            let sent = with_system_notes(&led, &[&mark]);
            assert_eq!(shown_words(&sent), kept, "with the mark: {text}");
        }
    }

    #[test]
    fn whole_messages_are_known() {
        for text in [
            crate::coordinators::CARRY_ON_AFTER_RESTART,
            crate::coordinators::TELL_REREAD_MESSAGE,
            crate::session_self_heal::CARRY_ON_MESSAGE,
        ] {
            shows(text, "");
        }
    }

    /// The writers whose words stand inside a longer function: a change there fails here, as a
    /// reminder to add the new wording beside the old one.
    #[test]
    fn inline_wordings_are_the_ones_the_chat_knows() {
        for (source, words) in [
            (
                include_str!("../session_handovers.rs"),
                "Read the handover transcript at `{export_path_str}` and continue from there.",
            ),
            (
                include_str!("../gbots/routine_runs.rs"),
                "\\nRoutine {}: tell the user only what needs them.",
            ),
            (
                include_str!("../automations/report_to.rs"),
                "\\nAutomation {}: tell the user only what needs them (if a user decision is needed and not already pinged, open a real ping with `ghostex needs-you add`).",
            ),
            (
                include_str!("../server/autopilot_judge.rs"),
                "Ghostex Autopilot, wake {n}. First read {readme} and {notes}, then the session notes it names, then handle {wake}. Run Ghostex's CLI as `{cli}` (where the notes say `ghostex`): it is the one this Ghostex ships.",
            ),
            (
                include_str!("../gbots/problems/ops.rs"),
                "Ghostex restarted this chat for Ghostex AI {what}, on the same conversation. Check where you were and carry on.",
            ),
            (
                include_str!("../coordinators/import.rs"),
                "Standing instructions, memory rules and playbook overrides were not copied.",
            ),
            (
                include_str!("../coordinators/import.rs"),
                "Finished work stays here as history.",
            ),
            (
                include_str!("../coordinators/import.rs"),
                "Your goal, instructions, memory notes, and standing rules were added to the main coordinator with attribution; Control panel settings and finished work stay here.",
            ),
            (
                include_str!("../coordinators/import.rs"),
                "{policy_tail} No action needed.",
            ),
            (
                include_str!("../coordinators/handoff/operation.rs"),
                "Ghostex verified handoff {hid} committed: your work and role routing now belong to {target_ref}. Stop taking new work; any late message or report will route to the successor. No action needed.",
            ),
            (
                include_str!("../chief/endpoint.rs"),
                "Skip the getting-started greeting and handle this request from the user right away:\\n\\n{prompt}",
            ),
        ] {
            assert!(source.contains(words), "reworded: {words}");
        }
    }
}
