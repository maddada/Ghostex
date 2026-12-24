//! How a session's last approvals were answered, so an Allow or Deny that arrives after its
//! approval is over says who answered it ("Already allowed by Autopilot.") instead of a refusal
//! that explains nothing. Kept in memory only: after a restart such a press reads "already over".

use std::collections::{HashMap, VecDeque};
use std::sync::{Mutex, OnceLock, PoisonError};

use ghostex_gx_protocol::over_approval::{already_answered, ALREADY_OVER};
use serde_json::{Map, Value};

use super::*;
use crate::session_chat::SessionChatInteractivePrompt;

const KEPT_PER_SESSION: usize = 16;

struct Answered {
    tool: Option<String>,
    summary: Option<String>,
    tool_use_id: Option<String>,
    /// The `detectedAt` of the terminal prompt it was answered on.
    notice: Option<String>,
    allowed: bool,
    by_autopilot: bool,
}

type Sessions = HashMap<(String, String), VecDeque<Answered>>;

fn sessions() -> &'static Mutex<Sessions> {
    static SESSIONS: OnceLock<Mutex<Sessions>> = OnceLock::new();
    SESSIONS.get_or_init(Default::default)
}

/// Records that an approval of this session was just answered: the card's own `prompt`, the
/// terminal prompt seen at `notice`, or both when they are the same one.
pub(crate) fn note_answered_approval(
    project_id: &str,
    session_id: &str,
    prompt: Option<&SessionChatInteractivePrompt>,
    notice: Option<String>,
    allowed: bool,
) {
    let (tool, summary, tool_use_id) = match prompt {
        Some(SessionChatInteractivePrompt::Approval {
            tool,
            summary,
            tool_use_id,
            ..
        }) => (Some(tool.clone()), summary.clone(), tool_use_id.clone()),
        _ if notice.is_none() => return,
        _ => (None, None, None),
    };
    let mut sessions = sessions().lock().unwrap_or_else(PoisonError::into_inner);
    let answered = sessions
        .entry((project_id.to_string(), session_id.to_string()))
        .or_default();
    answered.push_back(Answered {
        tool,
        summary,
        tool_use_id,
        notice,
        allowed,
        by_autopilot: false,
    });
    while answered.len() > KEPT_PER_SESSION {
        answered.pop_front();
    }
}

fn shown_text<'a>(shown: &'a Map<String, Value>, key: &str) -> Option<&'a str> {
    shown
        .get(key)
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
}

impl Answered {
    /// Whether this is the approval an answer names: by its call id, by when its prompt was seen,
    /// else by its tool and text.
    fn is_shown(&self, shown: &Map<String, Value>) -> bool {
        if let Some(notice) = shown_text(shown, "noticeDetectedAt") {
            return self.notice.as_deref() == Some(notice);
        }
        match (shown_text(shown, "toolUseId"), self.tool_use_id.as_deref()) {
            (Some(shown), Some(answered)) => shown == answered,
            _ => {
                self.tool.is_some()
                    && shown_text(shown, "promptTool") == self.tool.as_deref()
                    && shown_text(shown, "promptSummary") == self.summary.as_deref()
            }
        }
    }
}

/// Autopilot's `answer` to this session's approval went through.
pub(crate) fn note_autopilot_answered(
    project_id: &str,
    session_id: &str,
    answer: &Map<String, Value>,
) {
    let names_none = ["noticeDetectedAt", "toolUseId", "promptTool"]
        .iter()
        .all(|key| shown_text(answer, key).is_none());
    let mut sessions = sessions().lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(answered) = sessions
        .get_mut(&(project_id.to_string(), session_id.to_string()))
        .and_then(|answered| {
            answered
                .iter_mut()
                .rev()
                .find(|one| names_none || one.is_shown(answer))
        })
    {
        answered.by_autopilot = true;
    }
}

/// How the approval an answer names ended, when it was answered through Ghostex.
pub(crate) fn how_it_ended(
    project_id: &str,
    session_id: &str,
    shown: &Map<String, Value>,
) -> Option<&'static str> {
    sessions()
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get(&(project_id.to_string(), session_id.to_string()))?
        .iter()
        .rev()
        .find(|one| one.is_shown(shown))
        .map(|one| already_answered(one.allowed, one.by_autopilot))
}

/// The refusal of an answer whose approval is over, in the words of how that approval ended.
pub(crate) fn approval_over(
    project_id: &str,
    session_id: &str,
    shown: &Map<String, Value>,
) -> DomainStateError {
    DomainStateError {
        code: "invalidState",
        message: how_it_ended(project_id, session_id, shown)
            .unwrap_or(ALREADY_OVER)
            .to_string(),
    }
}
