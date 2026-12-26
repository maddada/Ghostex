//! Why a session waits when it asks nothing the chat can show: its agent rang, needs a sign-in or
//! an answer to a dialog, exited, is at its usage limit, or stands still with a red dot.
//!
//! CDXC:VoiceMode 2026-12-23 WHY: Such a session was called waiting for an approval or on a question that nobody could find, so it is said in words of its own. A bell stays special: Codex, Copilot, Grok, Hermes and Rovo Dev ring for an approval and send no card for it, so what the program itself names (OSC 7501) or, for Grok and Copilot, one look at the screen decides, and what stays unclear is said to be perhaps an approval. Only the word changes, never `SessionInfo::state`, which decides announcements and Stop: an approval recognized after the bell would otherwise be announced a second time.

use std::collections::HashMap;
use std::sync::{mpsc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde_json::Value;

use super::sessions::{SessionInfo, Shown, VoiceState};
use crate::coordinators::{
    thread_prompt, thread_wait_info, usage_limit_behind_question, ThreadState, ThreadWaitKind,
};
use crate::presentation::attention_alerts::blocked_state;
use crate::server::AppState;
use crate::session_chat_options::SessionChatOptionDetector;

/// How often a call reads one session's screen at most.
const LOOK_EVERY: Duration = Duration::from_secs(5);
/// How long one read of the sessions waits for all the screens it has read.
const LOOK_WAIT: Duration = Duration::from_millis(500);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Attention {
    /// Its agent rang and nothing says what for.
    Rang,
    /// A sign-in or another dialog on its screen.
    NeedsALook,
    AgentExited,
    /// `stuck`: it does not go on by itself (`ThreadWaitInfo::auto_recover`).
    AtUsageLimit {
        stuck: bool,
    },
    /// It stands still with a red dot: a move to another account that did not go on, an error, a
    /// restart, or the memory guard, which also put it to sleep (presentation/attention_alerts.rs).
    Blocked,
}

/// The words the call lists a session in: its `attention`, also saying that it sleeps, or `state`.
pub(super) fn listed_as(attention: Option<Attention>, state: VoiceState) -> String {
    match attention {
        Some(it) if state == VoiceState::Sleeping => format!("{}, asleep", it.as_str()),
        Some(it) => it.as_str().to_string(),
        None => state.as_str().to_string(),
    }
}

impl Attention {
    /// Its state in the words the call lists it in.
    pub(super) fn as_str(self) -> &'static str {
        match self {
            Self::Rang => "needs a look, it may be waiting for your approval",
            Self::NeedsALook | Self::Blocked => "needs a look",
            Self::AgentExited => "agent exited",
            Self::AtUsageLimit { .. } => "at its usage limit",
        }
    }

    /// Whether it waits on the user although its state says idle or asleep.
    pub(super) fn waits(self) -> bool {
        matches!(self, Self::Blocked | Self::AtUsageLimit { stuck: true })
    }

    /// Its name for the app and in tool results.
    pub(super) fn key(self) -> &'static str {
        match self {
            Self::Rang | Self::NeedsALook | Self::Blocked => "needsALook",
            Self::AgentExited => "agentExited",
            Self::AtUsageLimit { .. } => "atUsageLimit",
        }
    }

    /// What `get_pending_prompt` says of it.
    pub(super) fn note(self) -> &'static str {
        match self {
            Self::Rang => "Its agent rang for the user, and what for can't be read from this call: it may be waiting for their approval. Tell them to look at this session in Ghostex.",
            Self::NeedsALook => "Its agent's screen needs the user, for a sign-in or another dialog that can't be read from this call. Tell them to look at this session in Ghostex.",
            Self::AgentExited => "Its agent exited. Tell the user they can continue it in Ghostex.",
            Self::AtUsageLimit { .. } => "It is at its usage limit.",
            // `SessionInfo::waiting` has the words of its red dot.
            Self::Blocked => "",
        }
    }
}

/// Why `session` waits, or finished its turn, without a question or an approval in its chat.
pub(super) fn attention(session: &Value, thread: ThreadState) -> Option<Attention> {
    if thread == ThreadState::Sleeping {
        // Asleep at its usage limit it is only called asleep.
        let stopped = thread_wait_info(session, thread).is_none()
            || crate::accounts::carry_on::blocked_state(session).is_some()
            || crate::memory_guard::blocked_by_memory_guard(session).is_some();
        return (stopped && blocked_state(session).is_some()).then_some(Attention::Blocked);
    }
    if !matches!(thread, ThreadState::Waiting | ThreadState::Finished) {
        return None;
    }
    let Some(wait) = thread_wait_info(session, thread) else {
        return blocked_state(session).map(|_| Attention::Blocked);
    };
    match wait.kind {
        ThreadWaitKind::AgentExited => Some(Attention::AgentExited),
        ThreadWaitKind::UsageLimit
            if thread_prompt(session).is_none()
                && crate::accounts::carry_on::blocked_state(session).is_some() =>
        {
            Some(Attention::Blocked)
        }
        // Also beside a card of its own: answered, the session still would not go on.
        ThreadWaitKind::UsageLimit => Some(Attention::AtUsageLimit {
            stuck: !wait.auto_recover,
        }),
        // `thread_wait_info` names the question first.
        ThreadWaitKind::Question if thread_prompt(session).is_some() => {
            usage_limit_behind_question(session).map(|limit| Attention::AtUsageLimit {
                stuck: !limit.auto_recover,
            })
        }
        // Its own card is there to answer.
        _ if thread_prompt(session).is_some() => None,
        ThreadWaitKind::SignIn | ThreadWaitKind::Other => Some(Attention::NeedsALook),
        _ => crate::coordinators::rang_without_a_prompt(session).then_some(Attention::Rang),
    }
}

/// How many of `all` the call lists in the words of `key` ([`Attention::key`]).
pub(super) fn count(all: &[SessionInfo], key: &str) -> usize {
    all.iter()
        .filter(|s| s.attention().is_some_and(|it| it.key() == key))
        .count()
}

/// A session whose screen may say what its agent rang for.
pub(super) struct Bell {
    project_id: String,
    session_id: String,
    agent: String,
}

/// What a bell of a session on this computer is for, when its program says so. Answers the bell
/// when only a look at the screen can tell, which Ghostex knows how to read for Grok and Copilot.
pub(super) fn name_bell(session: &Value, shown: &mut Shown) -> Option<Bell> {
    if shown.attention != Some(Attention::Rang) || shown.state.is_some() {
        return None;
    }
    let id = |key: &str| session.get(key).and_then(Value::as_str).unwrap_or_default();
    let (project_id, session_id) = (id("projectId"), id("sessionId"));
    let program = crate::program_status::presentation_program_status(project_id, session_id)
        .filter(|status| status["governs"] == true && status["state"] == "blocked")
        .unwrap_or_default();
    match program["kind"].as_str() {
        Some("permission") => shown.state = Some(VoiceState::WaitingOnApproval),
        Some("question") => shown.state = Some(VoiceState::WaitingOnQuestion),
        Some("auth") => shown.attention = Some(Attention::NeedsALook),
        _ => {
            return crate::session_chat_composer::session_chat_composer_agent_id(session)
                .filter(|agent| matches!(agent.as_str(), "grok" | "copilot"))
                .map(|agent| Bell {
                    project_id: project_id.to_string(),
                    session_id: session_id.to_string(),
                    agent,
                })
        }
    }
    None
}

/// Reads the screens of `bells` while a call is open, and answers whether one shows an approval:
/// the detector then marked its session, as the red dot is drawn from. Only that mark leaves here;
/// what a screen says never reaches the provider. Blocking, for `LOOK_WAIT` at most, after any look
/// another read is taking.
///
/// CDXC:VoiceMode 2026-12-23 WHY: Nothing reads the screen of a session no chat is open on, so its approval stayed unknown during a call with the phone in the pocket. The clock is the call's own: the detector's cache may hold a picture from before the bell, and it reads more often while an agent starts. A terminal that hangs answers after five seconds only, and ten of them one after the other would have held up every announcement, so the screens are read side by side and a late one counts at the next read. A call reads the sessions twice as it starts (its own first list and the watcher's), so a read waits for the look another one is taking: else the one that skipped the screen came first and gave the call a list without the approval.
pub(super) fn look_at_screens(state: &AppState, bells: Vec<Bell>) -> bool {
    /// When each session's screen was last looked at, and whether that look found an approval.
    static LOOKED: OnceLock<Mutex<HashMap<String, (Instant, bool)>>> = OnceLock::new();
    if bells.is_empty() || super::registry::count() == 0 {
        return false;
    }
    let Ok(mut looked) = LOOKED.get_or_init(Default::default).lock() else {
        return false;
    };
    looked.retain(|_, (at, _)| at.elapsed() < LOOK_EVERY);
    let (found, looks) = mpsc::channel();
    let mut approval = false;
    for bell in bells {
        let key = format!("{}:{}", bell.project_id, bell.session_id);
        if let Some((_, shows)) = looked.get(&key) {
            approval |= *shows;
            continue;
        }
        looked.insert(key.clone(), (Instant::now(), false));
        let (found, detector) = (found.clone(), SessionChatOptionDetector::new(state));
        std::thread::spawn(move || {
            let screen = detector.detect_blocking(
                &bell.project_id,
                &bell.session_id,
                Some(&bell.agent),
                true,
            );
            let shows = screen
                .notice
                .is_some_and(|notice| notice.is_screen_approval());
            let _ = found.send((key, shows));
        });
    }
    drop(found);
    let until = Instant::now() + LOOK_WAIT;
    while let Ok((key, shows)) = looks.recv_timeout(until.saturating_duration_since(Instant::now()))
    {
        approval |= shows;
        if let Some(last) = looked.get_mut(&key) {
            last.1 = shows;
        }
    }
    approval
}

/// What is announced of a session that starts to wait.
pub(super) fn announced(session: &SessionInfo) -> String {
    let who = session.spoken_title();
    let state = match session.shown.state {
        // A bell whose reason is known.
        Some(state) if session.shown.attention.is_some() => state,
        _ => session.state,
    };
    // A finished turn is announced for the question it left, whatever else holds the session up.
    match session.attention().filter(|_| !session.shown.turn_over) {
        Some(Attention::Rang) => {
            format!("{who} needs a look. It may be waiting for your approval.")
        }
        Some(Attention::NeedsALook | Attention::Blocked) => format!("{who} needs a look."),
        Some(Attention::AgentExited) => format!("The agent in {who} exited."),
        Some(Attention::AtUsageLimit { .. }) if session.has_hidden_question_card() => {
            format!("{who} is at its usage limit, with a question card open.")
        }
        Some(Attention::AtUsageLimit { .. }) => format!("{who} is at its usage limit."),
        None if state == VoiceState::WaitingOnApproval => {
            format!("{who} is waiting for your approval.")
        }
        None => format!("{who} is waiting on a question."),
    }
}
