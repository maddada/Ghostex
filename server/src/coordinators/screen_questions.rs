//! What a terminal thread's screen asks, brought to the coordinator lists as it is read.
//!
//! CDXC:Coordinators 2026-12-29 WHY:
//! User: "I keep allowing it and it still shows". A terminal agent's question is both a stored card and a prompt on its screen. The screen was read after an answer, but the lists took that reading over only on the supervisor's next pass, a minute or more on a busy computer: until then they asked what was answered, or, when readings from before an answer were left out, hid what was not. So every reading counts from the moment it is made, whichever part of gxserver made it, and which question is over goes by its name (session_chat_send/over_approvals.rs).
//! SEE-ALSO: server/src/session_chat_options/detector.rs (every reading passes there), card_wake.rs (how the lists follow).

use std::collections::{HashMap, HashSet};
use std::sync::{Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use serde_json::{Map, Value};

use super::card_wake::{show_session, stored_session, thread_card_changed};
use super::records::SessionKey;
use super::state::{
    follows_screen_of, had_one_behind, note_behind, note_screen_wait, screen_asks,
    screen_asks_another, screen_can_be_read, screen_waits_changed, session_key, waits_behind,
    ThreadScreenWait,
};
use crate::agents::session_chat_prompt_setting;
use crate::server::AppState;
use crate::session_chat_composer::SessionChatComposerState;
use crate::session_chat_interactive::{is_post_tool_hook_event, parse_stored_session_chat_prompt};
use crate::session_chat_options::CachedSessionChatScreenState;
use crate::session_chat_send::over_approvals;

/// A prompt that left the screen is looked for once more after this long: between two requests an
/// agent can show its input box for a moment.
const LOOK_AGAIN: Duration = Duration::from_secs(2);

/// How often the screen is looked at while a stored card waits for its turn on it, as the stall
/// sweep looks at one that asks.
const LOOK_FOR_NEXT: Duration = Duration::from_secs(10);

/// How often a reading is tried that fails, as it can on a busy computer.
const TRIES: usize = 3;

type Left = HashMap<SessionKey, (Instant, ThreadScreenWait)>;

/// The permission prompts that are gone from the screen, until a second look.
fn left() -> std::sync::MutexGuard<'static, Left> {
    static LEFT: OnceLock<Mutex<Left>> = OnceLock::new();
    (LEFT.get_or_init(Default::default).lock()).unwrap_or_else(PoisonError::into_inner)
}

/// The session's screen was read just now, or what counts of its last reading changed. BLOCKING.
pub(crate) fn screen_was_read(state: &AppState, project_id: &str, session_id: &str) {
    let thread = (project_id.to_string(), session_id.to_string());
    if !follows_screen_of(&thread) {
        return;
    }
    static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());
    let (read, news, answered) = {
        // A reading looked up before a newer one must not be written down after it.
        let _one = ONE_AT_A_TIME.lock().unwrap_or_else(PoisonError::into_inner);
        let screen = crate::session_chat_options::cached_session_chat_screen_state(
            state, project_id, session_id,
        );
        let (news, answered) = note_reading(state, &thread, &screen);
        (screen.read, news, answered)
    };
    if news {
        show_session(state, &thread);
        thread_card_changed();
    }
    // Last: the lists know by now what is asked instead.
    if let (Some((read_at, true)), false) = (read, answered) {
        over_approvals::note_screen_read(project_id, session_id, read_at);
    }
}

/// Takes over `screen`, the last reading: whether the lists have to follow, and whether it shows a
/// prompt that was answered.
fn note_reading(
    state: &AppState,
    thread: &SessionKey,
    screen: &CachedSessionChatScreenState,
) -> (bool, bool) {
    let read = screen.read;
    let wait = ThreadScreenWait::from_screen(
        screen.notice.as_ref(),
        screen.prompt.as_ref(),
        &crate::ids::create_global_session_ref(
            state.metadata.server_id.as_str(),
            &thread.0,
            &thread.1,
        ),
    );
    if let (Some(wait), Some((read_at, _))) = (wait.as_ref(), read) {
        wait.name_if_answered(thread, read_at);
    }
    // A reading that failed does not say that nothing is asked.
    if wait.is_none() && read.is_some_and(|(_, whole)| !whole) {
        return (false, false);
    }
    let answered = (wait.as_ref()).is_some_and(|wait| wait.is_answered(thread));
    if answered {
        // Until it is gone, or known for the next one in the same words (`is_asked_anew`).
        read_screen(state, thread.clone(), LOOK_AGAIN);
    }
    let asks = wait.as_ref().is_some_and(ThreadScreenWait::is_question);
    let waits = wait.is_some();
    look_for_stored_card(state, thread, wait.as_ref().filter(|_| asks));
    let before = note_screen_wait(thread, wait);
    let was = before.as_ref().and_then(Option::as_ref);
    let ended = read.is_some_and(|(at, _)| prompt_is_gone(state, thread, asks, was, at));
    let news = before.is_some_and(|before| {
        asks || before.is_some() != waits
            || before.as_ref().is_some_and(ThreadScreenWait::is_question)
    });
    (news || ended, answered)
}

/// Of requests made at the same time the terminal asks the first and the stored card is the last:
/// remembers whether that is so for `asks`, and looks for the stored one's turn when nothing is
/// asked now.
fn look_for_stored_card(state: &AppState, thread: &SessionKey, asks: Option<&ThreadScreenWait>) {
    let of_use = asks.map_or_else(
        || had_one_behind(thread),
        ThreadScreenWait::is_permission_prompt,
    );
    let Some(session) = of_use
        .then(|| stored_session(state, thread))
        .flatten()
        .filter(screen_can_be_read)
    else {
        return;
    };
    if let Some(asks) = asks {
        let stored = session_chat_prompt_setting(&session);
        let card = stored.as_deref().and_then(parse_stored_session_chat_prompt);
        let behind = card.is_some_and(|card| asks.asks_another(&card));
        note_behind(thread, stored.filter(|_| behind));
    } else if waits_behind(&session) {
        read_screen(state, thread.clone(), LOOK_FOR_NEXT);
    } else {
        note_behind(thread, None);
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
        let mut left = left();
        left.retain(|_, (at, _)| at.elapsed() < Duration::from_secs(60 * 60));
        left.insert(thread.clone(), (read_at, prompt.clone()));
        drop(left);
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
    let Some((_, prompt)) = gone else {
        return false;
    };
    let stored = stored_session(state, thread)
        .as_ref()
        .and_then(session_chat_prompt_setting)
        .and_then(|stored| parse_stored_session_chat_prompt(&stored));
    if prompt.is_answered(thread) {
        return false;
    }
    let at_work = shows_work(&composer.screen_tail);
    let card = stored.filter(|card| !prompt.asks_another(card));
    over_approvals::note_answered_in_terminal(
        &thread.0,
        &thread.1,
        card.as_ref(),
        prompt.name().map(str::to_string),
        at_work,
    );
    screen_waits_changed();
    true
}

/// Whether the agent's own working line is on the screen: Claude's "✻ Baking… (2m 14s)", which reads
/// "✻ Baked for 2m 14s" once its turn has ended, or one that says how to interrupt it. Its rows of
/// messages and tools are no sign: they stay, that of a refused command too.
fn shows_work(screen: &[String]) -> bool {
    screen.iter().any(|line| {
        line.contains("esc to interrupt")
            || line.contains("esc interrupt")
            || (line.starts_with(['·', '✢', '✳', '✶', '✻', '✽', '*']) && line.contains('…'))
    })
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
                if !read.captured {
                    // Nothing says what is asked: rather once too often.
                    note_behind(&thread, None);
                }
                if show_session(&state, &thread) || wait.is_zero() {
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
        && screen_can_be_read(session)
        && (screen_asks(session) || super::relay::is_open_unanswered(&session_key(session)))
        && tokio::runtime::Handle::try_current().is_ok();
    if reads {
        read_screen(state, session_key(session), Duration::ZERO);
        // The first reading can come before the terminal has drawn what follows.
        read_screen(state, session_key(session), LOOK_AGAIN);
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
        let card = stored_session(state, &thread)
            .as_ref()
            .and_then(session_chat_prompt_setting)
            .and_then(|stored| parse_stored_session_chat_prompt(&stored));
        let again = over_approvals::note_asked(project_id, session_id, card.as_ref());
        left().remove(&thread);
        note_behind(&thread, None);
        if let Some(session) = follows_screen_of(&thread)
            .then(|| stored_session(state, &thread))
            .flatten()
        {
            if screen_asks_another(&session) {
                note_behind(&thread, session_chat_prompt_setting(&session));
            }
            show_session(state, &thread);
            if again && !crate::acp::session_is_acp(&session) {
                // The same words are stored already, so nothing else tells the lists.
                screen_waits_changed();
                thread_card_changed();
            }
        }
    } else if is_post_tool_hook_event(event) && follows_screen_of(&thread) {
        // A command that ran was allowed, maybe in the terminal: what is asked now may be the next.
        let asks = stored_session(state, &thread).is_some_and(|session| {
            screen_can_be_read(&session)
                && (screen_asks(&session) || session_chat_prompt_setting(&session).is_some())
        });
        if asks {
            read_screen(state, thread, Duration::ZERO);
        }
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
        let thread = (project, session);
        let Some(session) = stored_session(&state, &thread) else {
            return;
        };
        // A Native chat's card goes when its host says so, and that wakes the pass by itself.
        if !crate::acp::session_is_acp(&session) {
            screen_waits_changed();
        }
        if show_session(&state, &thread) {
            thread_card_changed();
        }
    })
    .await;
}
