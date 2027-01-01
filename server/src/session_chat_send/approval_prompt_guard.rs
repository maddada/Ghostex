//! An approval's key goes only to the prompt it was picked for.
//!
//! CDXC:SessionChat 2026-12-30 WHY (GitHub #3379): an answer belongs to the request it was pressed on. The terminal is read right before the key is typed; if it asks something else, or can't be read, nothing is typed and the person is told.
//! SEE-ALSO: server/src/server/autopilot_terminal_card.rs (what a prompt asks), omp_approval_answer.rs (OMP's own guard, and the wait for its outcome).

use super::*;
use crate::server::autopilot_terminal_card::{asks_another, readable_request, ShownRequest};
use crate::session_chat::SessionChatInteractivePrompt;
use crate::session_chat_notice::{
    classify_session_chat_terminal_notice, SessionChatTerminalNotice,
};

pub(super) const APPROVAL_SCREEN_UNREAD: &str =
    "The terminal could not be read, so nothing was sent. Try again.";
const APPROVAL_TOO_LATE: &str = "The chat was busy for too long, so nothing was sent. Try again.";
/// A linked computer gives up on an answer after 30 seconds and says that it failed.
const KEY_IS_GOOD_FOR: Duration = Duration::from_secs(25);

/// What an approval's key was picked for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PickedFor {
    /// The card the agent's hooks stored.
    Card(SessionChatInteractivePrompt),
    /// A prompt read off the screen.
    Prompt(ShownRequest),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ApprovalKey {
    pub(super) agent: Option<String>,
    pub(super) key: String,
    pub(super) picked_for: PickedFor,
    pub(super) picked_at: Instant,
}

impl ApprovalKey {
    /// The key for `screen`, or why it gets none.
    pub(super) fn for_screen(self, screen: &str) -> Result<String, String> {
        if self.picked_at.elapsed() > KEY_IS_GOOD_FOR {
            return Err(APPROVAL_TOO_LATE.to_string());
        }
        // Cut as the detector cuts it (session_chat_options/detection.rs), so both read the same.
        let claude = self.agent.as_deref() == Some("claude")
            && crate::session_chat_claude_dialog::detect_claude_dialog(screen).is_none();
        let cut = claude.then(|| crate::session_chat_screen_pane::strip_side_pane(screen));
        let screen = cut.as_deref().unwrap_or(screen);
        let now = classify_session_chat_terminal_notice(self.agent.as_deref(), screen)
            .as_ref()
            .and_then(readable_request);
        let changed = match &self.picked_for {
            PickedFor::Card(card) => now.is_some_and(|now| asks_another(&now, card)),
            // All of it could be read a moment ago.
            PickedFor::Prompt(prompt) => !now.is_some_and(|now| now.asks_the_same(prompt)),
        };
        if changed {
            return Err(prompt_changed().message);
        }
        Ok(self.key)
    }
}

/// The steps that type `key`, the answer to the approval of `target` on the verified prompt
/// `notice`, else on its hook card; `None` when neither says what it asks.
pub(super) fn approval_key_steps(
    target: &SessionChatSendTarget,
    key: &str,
    notice: Option<&SessionChatTerminalNotice>,
) -> Option<Vec<SessionChatSendStep>> {
    let picked_for = match notice {
        Some(notice) => PickedFor::Prompt(readable_request(notice)?),
        None => PickedFor::Card(
            crate::agents::session_chat_prompt_setting(&target.session)
                .as_deref()
                .and_then(crate::session_chat::parse_stored_session_chat_prompt)
                .filter(|card| matches!(card, SessionChatInteractivePrompt::Approval { .. }))?,
        ),
    };
    Some(vec![SessionChatSendStep::GuardApprovalKey(Box::new(
        ApprovalKey {
            agent: session_chat_agent_for_session(&target.session),
            key: key.to_string(),
            picked_for,
            picked_at: Instant::now(),
        },
    ))])
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Claude Code's panel (session_chat_claude_permission.rs).
    fn screen(command: &str) -> String {
        let (rule, dashes) = ("\u{2500}".repeat(60), "\u{254c}".repeat(60));
        format!("{rule}\n Bash command\n Run it\n{dashes}\n {command}\n{dashes}\n\n Do you want to proceed?\n \u{276f} 1. Yes\n   2. No\n\n Esc to cancel \u{b7} Tab to amend\n")
    }

    fn allow(picked_for: PickedFor) -> ApprovalKey {
        ApprovalKey {
            agent: Some("claude".into()),
            key: "1".into(),
            picked_for,
            picked_at: Instant::now(),
        }
    }

    #[test]
    fn a_key_goes_only_to_the_prompt_it_was_picked_for() {
        let card = SessionChatInteractivePrompt::Approval {
            tool: "Bash".into(),
            summary: Some("npm test".into()),
            tool_use_id: None,
            reason: None,
            summary_cut_at: None,
            summary_omitted_chars: None,
            why: None,
            note: None,
            plain: None,
        };
        let prompt = classify_session_chat_terminal_notice(Some("claude"), &screen("npm test"))
            .as_ref()
            .and_then(readable_request)
            .expect("a prompt that can be read");
        let no_prompt = "\u{276f} \n  ? for shortcuts\n";
        assert!(allow(PickedFor::Card(card.clone()))
            .for_screen(no_prompt)
            .is_ok());
        assert!(allow(PickedFor::Prompt(prompt.clone()))
            .for_screen(no_prompt)
            .is_err());
        let mut late = allow(PickedFor::Card(card.clone()));
        late.picked_at = Instant::now() - KEY_IS_GOOD_FOR - Duration::from_secs(1);
        assert!(late.for_screen(&screen("npm test")).is_err());
        for picked_for in [PickedFor::Card(card), PickedFor::Prompt(prompt)] {
            let on = |command: &str| allow(picked_for.clone()).for_screen(&screen(command));
            assert_eq!(on("npm test").as_deref(), Ok("1"));
            assert!(on("rm -rf dist").is_err());
        }
    }
}
