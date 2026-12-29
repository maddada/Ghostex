//! What a terminal thread's screen asks, brought to the coordinator lists as it is read.
//!
//! CDXC:Coordinators 2026-12-29 WHY:
//! User: "I keep allowing it and it still shows". A terminal agent's question is both a stored card and a prompt on its screen. The screen was read after an answer, but the lists took that reading over only on the supervisor's next pass, a minute or more on a busy computer: until then they asked what was answered, or, when readings from before an answer were left out, hid what was not. So every reading counts from the moment it is made, whichever part of gxserver made it, and which question is over goes by its name (session_chat_send/over_approvals.rs).
//! SEE-ALSO: server/src/session_chat_options/detector.rs (every reading passes there), card_wake.rs (how the lists follow).

use std::collections::{HashMap, HashSet};
use std::sync::{Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use serde_json::{Map, Value};

use super::card_wake::{show_session, thread_card_changed};
use super::records::SessionKey;
use super::state::{
    follows_screen_of, note_screen_wait, screen_asks, screen_waits_changed, session_key,
    ThreadScreenWait,
};
use crate::agents::session_chat_prompt_setting;
use crate::server::AppState;
use crate::session_chat_composer::SessionChatComposerState;
use crate::session_chat_interactive::{is_post_tool_hook_event, parse_stored_session_chat_prompt};
use crate::session_chat_send::over_approvals;

/// A prompt that left the screen is looked for once more after this long: between two requests an
/// agent can show its input box for a moment.
const LOOK_AGAIN: Duration = Duration::from_secs(2);

/// How often a reading is tried that fails, as it can on a busy computer.
const TRIES: usize = 3;

type Left = HashMap<SessionKey, (Instant, ThreadScreenWait)>;

/// The permission prompts that are gone from the screen, until a second look.
fn left() -> std::sync::MutexGuard<'static, Left> {
    static LEFT: OnceLock<Mutex<Left>> = OnceLock::new();
    (LEFT.get_or_init(Default::default).lock()).unwrap_or_else(PoisonError::into_inner)
}

fn stored_session(state: &AppState, thread: &SessionKey) -> Option<Value> {
    let db = crate::storage::open_gxserver_database(&state.paths).ok()?;
    crate::domain::DomainRepository::new(&db, state.metadata.server_id.as_str())
        .get_session(&thread.0, &thread.1)
        .ok()?
}

/// The session's screen was read just now, or what counts of its last reading changed. BLOCKING.
pub(crate) fn screen_was_read(state: &AppState, project_id: &str, session_id: &str) {
    let thread = (project_id.to_string(), session_id.to_string());
    if !follows_screen_of(&thread) {
        return;
    }
    let screen = crate::session_chat_options::cached_session_chat_screen_state(
        state, project_id, session_id,
    );
    let wait = ThreadScreenWait::from_screen(
        screen.notice.as_ref(),
        screen.prompt.as_ref(),
        &crate::ids::create_global_session_ref(
            state.metadata.server_id.as_str(),
            project_id,
            session_id,
        ),
    );
    // A reading that failed does not say that nothing is asked.
    let read = crate::session_chat_options::last_screen_reading(state, project_id, session_id);
    if wait.is_none() && read.is_some_and(|(_, whole)| !whole) {
        return;
    }
    if (wait.as_ref()).is_some_and(|wait| wait.is_answered(&thread)) {
        // Until it is gone, or known for the next one in the same words (`is_asked_anew`).
        read_screen(state, thread.clone(), LOOK_AGAIN);
    }
    let asks = wait.as_ref().is_some_and(ThreadScreenWait::is_question);
    let before = note_screen_wait(&thread, wait);
    let was = before.as_ref().and_then(Option::as_ref);
    let ended = read.is_some_and(|(at, _)| prompt_is_gone(state, &thread, asks, was, at));
    let news = before
        .is_some_and(|before| asks || before.as_ref().is_some_and(ThreadScreenWait::is_question));
    if !news && !ended {
        return;
    }
    if let Some(session) = stored_session(state, &thread) {
        show_session(state, &session);
        thread_card_changed();
    }
}

/// Whether the stored card of `thread` is over because its prompt left the screen: Claude tells
/// nobody that it was answered No in the terminal. Two whole readings without a
/// question, the last with the input box, say so, as for a session about to sleep
/// (`retire_answered_approval_card`).
fn prompt_is_gone(
    state: &AppState,
    thread: &SessionKey,
    asks: bool,
    before: Option<&ThreadScreenWait>,
    read_at: Instant,
) -> bool {
    if asks {
        left().remove(thread);
        return false;
    }
    if let Some(prompt) = before.filter(|wait| wait.is_permission_prompt()) {
        left().insert(thread.clone(), (read_at, prompt.clone()));
        read_screen(state, thread.clone(), LOOK_AGAIN);
        return false;
    }
    let composer = crate::session_chat_options::cached_session_chat_composer_readiness(
        state, &thread.0, &thread.1,
    );
    if composer.state != SessionChatComposerState::Ready {
        return false;
    }
    let gone = {
        let mut left = left();
        // The pass comes by here with the reading it finds, which can be the first one.
        let second = |(first, _): &(Instant, _)| {
            read_at.saturating_duration_since(*first) >= LOOK_AGAIN.mul_f32(0.75)
        };
        if !left.get(thread).is_some_and(second) {
            return false;
        }
        left.remove(thread)
    };
    let stored = stored_session(state, thread)
        .as_ref()
        .and_then(session_chat_prompt_setting)
        .and_then(|stored| parse_stored_session_chat_prompt(&stored));
    let (Some((_, prompt)), Some(card)) = (gone, stored) else {
        return false;
    };
    if prompt.asks_another(&card)
        || over_approvals::stored_card_answer(&thread.0, &thread.1, &card).is_some()
    {
        return false;
    }
    over_approvals::note_answered_in_terminal(&thread.0, &thread.1, &card);
    screen_waits_changed();
    true
}

/// Reads the thread's screen after `wait` and lets the lists follow, at last also without a reading.
fn read_screen(state: &AppState, thread: SessionKey, wait: Duration) {
    static READING: OnceLock<Mutex<HashSet<(SessionKey, Duration)>>> = OnceLock::new();
    let reading =
        || (READING.get_or_init(Default::default).lock()).unwrap_or_else(PoisonError::into_inner);
    let Ok(runtime) = tokio::runtime::Handle::try_current() else {
        return;
    };
    // One that starts later sees all that this one would.
    let one = (thread.clone(), wait);
    if !reading().insert(one.clone()) {
        return;
    }
    let state = state.clone();
    runtime.spawn(async move {
        tokio::time::sleep(wait).await;
        for tries in 1..=TRIES {
            let (state, thread, one) = (state.clone(), thread.clone(), one.clone());
            let read = move || {
                if tries == 1 {
                    reading().remove(&one);
                }
                let Some(session) = stored_session(&state, &thread) else {
                    return true;
                };
                let agent = crate::session_chat_composer::session_chat_composer_agent_id(&session);
                let read = crate::session_chat_options::SessionChatOptionDetector::new(&state)
                    .detect_blocking(&thread.0, &thread.1, agent.as_deref(), true);
                if !read.captured && tries < TRIES {
                    return false;
                }
                if let Some(session) = stored_session(&state, &thread) {
                    show_session(&state, &session);
                    thread_card_changed();
                }
                true
            };
            if tokio::task::spawn_blocking(read).await.unwrap_or(true) {
                return;
            }
            tokio::time::sleep(LOOK_AGAIN).await;
        }
    });
}

/// The stored card of `session` is gone, and nobody knows of an answer or its screen still asked at
/// the last reading: the screen is read first, so the lists neither ask again what was answered nor
/// hide what was not. `false` when there is nothing to find out.
pub(super) fn reads_screen_first(state: &AppState, session: &Value) -> bool {
    let reads = session_chat_prompt_setting(session).is_none()
        && !crate::acp::session_is_acp(session)
        && (screen_asks(session) || super::relay::is_open_unanswered(&session_key(session)))
        && tokio::runtime::Handle::try_current().is_ok();
    if reads {
        read_screen(state, session_key(session), Duration::ZERO);
    }
    reads
}

/// A hook of the session's agent said `event`.
pub(crate) fn agent_reported(
    state: &AppState,
    project_id: &str,
    session_id: &str,
    event: Option<&str>,
) {
    let thread = (project_id.to_string(), session_id.to_string());
    if event == Some("PermissionRequest") {
        over_approvals::note_asked(project_id, session_id);
        left().remove(&thread);
        if let Some(session) = follows_screen_of(&thread)
            .then(|| stored_session(state, &thread))
            .flatten()
        {
            show_session(state, &session);
        }
    } else if is_post_tool_hook_event(event)
        && screen_asks(&serde_json::json!({ "projectId": project_id, "sessionId": session_id }))
    {
        // A command that ran was allowed, maybe in the terminal: what is asked now may be the next.
        read_screen(state, thread, Duration::ZERO);
    }
}

/// An answer to a question of the session `params` names went through.
pub(crate) async fn question_answered(state: &AppState, params: &Map<String, Value>) {
    let text = |key: &str| (params.get(key).and_then(Value::as_str)).map(str::to_string);
    let (Some(project), Some(session)) = (text("projectId"), text("sessionId")) else {
        return;
    };
    let state = state.clone();
    let _ = tokio::task::spawn_blocking(move || {
        screen_waits_changed();
        if let Some(session) = stored_session(&state, &(project, session)) {
            show_session(&state, &session);
            thread_card_changed();
        }
    })
    .await;
}
