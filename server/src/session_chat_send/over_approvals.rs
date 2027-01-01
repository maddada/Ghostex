//! How a session's last approvals were answered, so an Allow or Deny that arrives after its
//! approval is over says who answered it ("Already allowed by Autopilot.") instead of a refusal
//! that explains nothing. Kept in memory only: after a restart such a press reads "already over".
//!
//! CDXC:Coordinators 2026-12-29 WHY:
//! It also says which question a coordinator's lists must not ask again. An answered question never shows again, whatever was answered beside it. A prompt that is still up after its answer counts as answered for up to 20 seconds (`NEVER_TAKEN_AFTER`), unless the agent asked again in the same words: a busy computer draws late, and an answered question must not come back, while a late one costs a short wait. So the second of two requests made at once in the same words can show up to 20 seconds late. So a question is over by its own name (the `detectedAt` of its prompt, the stored card's words until they are asked again), never because something was answered a moment ago: Claude asks two things at once, and stores a card only for the last.
//! SEE-ALSO: server/src/coordinators/screen_questions.rs (how the lists follow the screen).

use std::collections::{HashMap, VecDeque};
use std::sync::{Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use ghostex_gx_protocol::over_approval::{already_answered, ALREADY_OVER};
use serde_json::{Map, Value};

use super::*;
use crate::session_chat::SessionChatInteractivePrompt;

const KEPT_PER_SESSION: usize = 16;

/// Once the agent asked again in the same words, its prompt is the new one this long after the
/// answer. The readings after an answer (`SESSION_CHAT_OPTION_REDETECT_DELAYS_MS`) come before and
/// after it.
const ANSWER_TAKEN_WITHIN: Duration = Duration::from_millis(1_500);

/// Without such a request, an answered prompt that is still up is only slow to go: a busy computer
/// can take seconds to draw what follows. After this long it never got the answer, or it is the
/// next one of an agent whose hooks said nothing.
const NEVER_TAKEN_AFTER: Duration = Duration::from_secs(20);

/// Longest wait for a reading after an answer ([`answer_is_unread`]).
const READ_WITHIN: Duration = Duration::from_secs(60);

struct Answered {
    tool: Option<String>,
    summary: Option<String>,
    tool_use_id: Option<String>,
    /// The `detectedAt` of the terminal prompt it was answered on.
    notice: Option<String>,
    /// `None`: answered in the terminal, nobody knows how.
    allowed: Option<bool>,
    by_autopilot: bool,
    at: Instant,
    at_ms: i64,
    /// The agent works on after it: allowed, or seen at work since.
    goes_on: bool,
    /// The session's hooks asked for an approval since, maybe in the same words.
    asked_since: bool,
    /// They did in the same words.
    asked_again: bool,
    /// `notice` could not be read, so it is this one only until another is asked.
    guessed: bool,
    /// Its key was typed, and nobody has read the whole screen since without its prompt.
    unread: bool,
}

/// How the prompt on a screen compares with an answered approval.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Compared {
    Same,
    Another,
    Unreadable,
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
    note(
        project_id,
        session_id,
        prompt,
        notice,
        Some(allowed),
        allowed,
    );
}

/// The same for one that was answered in the terminal: its prompt left the screen, and the agent
/// `goes_on` or is back at its input box.
pub(crate) fn note_answered_in_terminal(
    project_id: &str,
    session_id: &str,
    prompt: Option<&SessionChatInteractivePrompt>,
    notice: Option<String>,
    goes_on: bool,
) {
    note(project_id, session_id, prompt, notice, None, goes_on);
}

fn note(
    project_id: &str,
    session_id: &str,
    prompt: Option<&SessionChatInteractivePrompt>,
    notice: Option<String>,
    allowed: Option<bool>,
    goes_on: bool,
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
        at: Instant::now(),
        at_ms: chrono::Utc::now().timestamp_millis(),
        goes_on,
        asked_since: false,
        asked_again: false,
        guessed: false,
        unread: false,
    });
    while answered.len() > KEPT_PER_SESSION {
        answered.pop_front();
    }
}

/// The session's hooks ask for the approval `prompt` now: a stored card with the words of an
/// answered one is a new question. `true` when that is news.
pub(crate) fn note_asked(
    project_id: &str,
    session_id: &str,
    prompt: Option<&SessionChatInteractivePrompt>,
) -> bool {
    let asks = match prompt {
        Some(SessionChatInteractivePrompt::Approval { tool, summary, .. }) => Some((tool, summary)),
        _ => None,
    };
    let mut sessions = sessions().lock().unwrap_or_else(PoisonError::into_inner);
    let key = (project_id.to_string(), session_id.to_string());
    let mut news = false;
    for answered in sessions.get_mut(&key).into_iter().flatten() {
        news |= !std::mem::replace(&mut answered.asked_since, true);
        let again = (answered.tool.as_ref().zip(asks))
            .is_some_and(|(tool, asks)| (tool, &answered.summary) == asks);
        answered.asked_again |= again;
        if std::mem::take(&mut answered.guessed) {
            answered.notice = None;
        }
    }
    news
}

fn last<T>(
    project_id: &str,
    session_id: &str,
    find: impl FnMut(&Answered) -> Option<T>,
) -> Option<T> {
    let sessions = sessions().lock().unwrap_or_else(PoisonError::into_inner);
    let key = (project_id.to_string(), session_id.to_string());
    sessions.get(&key)?.iter().rev().find_map(find)
}

/// Whether the terminal prompt seen at `notice` was answered.
pub(crate) fn prompt_is_answered(project_id: &str, session_id: &str, notice: &str) -> bool {
    last(project_id, session_id, |one| {
        (one.notice.as_deref() == Some(notice)).then_some(())
    })
    .is_some()
}

/// Whether a screen read at `read_at` that still shows the prompt seen at `notice` shows another
/// one in the same words: the agent asked again, or the answer was never taken. The time runs from
/// when the answer is typed, which a busy computer can keep waiting for seconds.
pub(crate) fn is_asked_anew(
    project_id: &str,
    session_id: &str,
    notice: &str,
    read_at: Instant,
) -> bool {
    let typing = session_chat_send_writes_pending(project_id, session_id);
    let mut sessions = sessions().lock().unwrap_or_else(PoisonError::into_inner);
    let key = (project_id.to_string(), session_id.to_string());
    let answered = (sessions.get_mut(&key).into_iter().flatten().rev())
        .find(|one| one.notice.as_deref() == Some(notice));
    answered.is_some_and(|one| {
        if typing {
            one.at = Instant::now();
        }
        let enough = if one.asked_again {
            ANSWER_TAKEN_WITHIN
        } else {
            NEVER_TAKEN_AFTER
        };
        read_at.saturating_duration_since(one.at) >= enough
    })
}

/// A prompt first seen at `notice`, on a screen read at `read_at`, that `compare`s with a tool and
/// its text: the one just answered on the hook's card, when nobody had seen it on the screen by then.
pub(crate) fn name_answered_prompt(
    project_id: &str,
    session_id: &str,
    notice: &str,
    read_at: Instant,
    compare: impl Fn(&str, Option<&str>) -> Compared,
) {
    let typing = session_chat_send_writes_pending(project_id, session_id);
    let mut sessions = sessions().lock().unwrap_or_else(PoisonError::into_inner);
    let key = (project_id.to_string(), session_id.to_string());
    let Some(one) = (sessions.get_mut(&key)).and_then(|answered| answered.back_mut()) else {
        return;
    };
    let Some(tool) = one.tool.as_deref() else {
        return;
    };
    let compared = compare(tool, one.summary.as_deref());
    let its_own = match compared {
        Compared::Same => !one.asked_again,
        Compared::Unreadable => !one.asked_since,
        Compared::Another => false,
    };
    let in_time = typing || read_at.saturating_duration_since(one.at) < NEVER_TAKEN_AFTER;
    if one.notice.is_none() && one.allowed.is_some() && its_own && in_time {
        one.notice = Some(notice.to_string());
        one.guessed = compared == Compared::Unreadable;
    }
}

/// The answer just recorded was typed into the session's terminal.
pub(crate) fn note_typed(project_id: &str, session_id: &str) {
    let mut sessions = sessions().lock().unwrap_or_else(PoisonError::into_inner);
    let key = (project_id.to_string(), session_id.to_string());
    if let Some(one) = sessions.get_mut(&key).and_then(VecDeque::back_mut) {
        one.unread = true;
    }
}

/// The whole screen as it was from `read_at` on shows no answered prompt.
pub(crate) fn note_screen_read(project_id: &str, session_id: &str, read_at: Instant) {
    if session_chat_send_writes_pending(project_id, session_id) {
        return;
    }
    let mut sessions = sessions().lock().unwrap_or_else(PoisonError::into_inner);
    let key = (project_id.to_string(), session_id.to_string());
    for one in sessions.get_mut(&key).into_iter().flatten() {
        one.unread &= read_at <= one.at;
    }
}

/// Whether an answer was just typed into the session's terminal and nobody has read since what it
/// asks now.
pub(crate) fn answer_is_unread(project_id: &str, session_id: &str) -> bool {
    let sessions = sessions().lock().unwrap_or_else(PoisonError::into_inner);
    let key = (project_id.to_string(), session_id.to_string());
    (sessions.get(&key).and_then(VecDeque::back))
        .is_some_and(|one| one.unread && one.at.elapsed() < READ_WITHIN)
}

/// Whether the stored approval `prompt` was answered, and nothing was asked since.
pub(crate) fn stored_card_is_answered(
    project_id: &str,
    session_id: &str,
    prompt: &SessionChatInteractivePrompt,
) -> bool {
    let SessionChatInteractivePrompt::Approval {
        tool,
        summary,
        tool_use_id,
        ..
    } = prompt
    else {
        return false;
    };
    last(project_id, session_id, |one| {
        let same_call = match (&one.tool_use_id, tool_use_id) {
            (Some(answered), Some(stored)) => answered == stored,
            _ => one.tool.as_ref() == Some(tool) && one.summary == *summary,
        };
        (!one.asked_since && same_call).then_some(())
    })
    .is_some()
}

/// When the session's last approval was answered (Unix ms) and whether its agent works on after
/// that; `None` once it asked again.
pub(crate) fn last_answer(project_id: &str, session_id: &str) -> Option<(i64, bool)> {
    let sessions = sessions().lock().unwrap_or_else(PoisonError::into_inner);
    let one = sessions
        .get(&(project_id.to_string(), session_id.to_string()))?
        .back()?;
    (!one.asked_since).then_some((one.at_ms, one.goes_on))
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
        .and_then(|one| Some(already_answered(one.allowed?, one.by_autopilot)))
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

#[cfg(test)]
mod tests {
    use super::*;

    fn asks(summary: &str) -> SessionChatInteractivePrompt {
        SessionChatInteractivePrompt::Approval {
            tool: "Bash".into(),
            summary: Some(summary.into()),
            tool_use_id: None,
            reason: None,
            summary_cut_at: None,
            summary_omitted_chars: None,
            why: None,
            note: None,
            plain: None,
        }
    }

    fn after(seconds: u64) -> Instant {
        Instant::now() + Duration::from_secs(seconds)
    }

    #[test]
    fn an_answered_prompt_that_is_slow_to_go_is_no_new_question() {
        let anew = |session: &str, seconds| is_asked_anew("P-slow", session, "t1", after(seconds));
        let answered = |session: &str| {
            note_answered_approval(
                "P-slow",
                session,
                Some(&asks("ls")),
                Some("t1".into()),
                true,
            )
        };
        answered("G1");
        assert!(!anew("G1", 6));
        // The agent asks something else while the old prompt is still drawn.
        note_asked("P-slow", "G1", Some(&asks("git push")));
        assert!(!anew("G1", 6));
        assert!(anew("G1", 21), "the answer was never taken");
        // The same command again.
        answered("G2");
        note_asked("P-slow", "G2", Some(&asks("ls")));
        assert!(!anew("G2", 0));
        assert!(anew("G2", 2));
    }

    #[test]
    fn a_prompt_seen_only_after_its_answer_is_that_one_until_another_is_asked() {
        let answered = |session: &str| {
            note_answered_approval("P-name", session, Some(&asks("ls")), None, true)
        };
        let name = |session: &str, seconds, compared| {
            name_answered_prompt("P-name", session, "t1", after(seconds), |_, _| compared);
            prompt_is_answered("P-name", session, "t1")
        };
        answered("G1");
        assert!(!name("G1", 6, Compared::Another));
        assert!(name("G1", 6, Compared::Same));
        answered("G2");
        note_asked("P-name", "G2", Some(&asks("ls")));
        assert!(!name("G2", 6, Compared::Same), "asked again");
        answered("G3");
        note_asked("P-name", "G3", Some(&asks("git push")));
        assert!(!name("G3", 6, Compared::Unreadable));
        assert!(name("G3", 6, Compared::Same), "still drawn");
        // One that can't be read is taken for the answered one, until the agent asks another.
        answered("G4");
        assert!(name("G4", 6, Compared::Unreadable));
        note_asked("P-name", "G4", Some(&asks("git push")));
        assert!(!prompt_is_answered("P-name", "G4", "t1"));
    }

    #[test]
    fn what_a_terminal_asks_after_an_answer_is_known_with_the_next_reading() {
        note_answered_approval("P-read", "G1", Some(&asks("ls")), None, true);
        assert!(!answer_is_unread("P-read", "G1"), "no key was typed");
        note_typed("P-read", "G1");
        assert!(answer_is_unread("P-read", "G1"));
        note_screen_read("P-read", "G1", Instant::now() - Duration::from_secs(1));
        assert!(answer_is_unread("P-read", "G1"), "read before the answer");
        note_screen_read("P-read", "G1", after(1));
        assert!(!answer_is_unread("P-read", "G1"));
    }
}
