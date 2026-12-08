//! Claude Code's first-run text style picker, answered with its default row so the chat never
//! shows it.
//!
//! CDXC:AgentScreenDetection 2026-12-08 DECISION:
//! User (Q920): "theme doesn't matter. we're running claude in chat view. just pick default one for that doesn't matter i care about sign in". A new Claude Code opens on "Choose the text style that looks best with your terminal" before its login; Ghostex presses Enter on the row Claude highlights (its default) from the detection funnel, and hides the picker's card while it does. The login method screen after it becomes the sign-in card (session_chat_agent_sign_in.rs `claude_first_run`). This supersedes the 2026-09-27 DECISION in session_chat_claude_dialog.rs for this one screen.
//! SEE-ALSO: server/src/session_chat_options/detector.rs (the funnel), server/src/session_chat_notice/watchdog_store.rs (`session_chat_notice_hidden`).

use std::{
    collections::HashMap,
    sync::{Mutex, OnceLock},
    time::{Duration, Instant},
};

use crate::session_chat_claude_dialog::{claude_first_run_screen, ClaudeFirstRun};
use crate::session_chat_notice::SessionChatTerminalNotice;
use crate::session_chat_send::capture_session_terminal_text;

const SETTLE: Duration = Duration::from_millis(700);
const CLEAR_WAIT: Duration = Duration::from_millis(2000);
const ATTEMPTS: usize = 3;
const RETRY_AFTER: Duration = Duration::from_secs(30);

static IN_FLIGHT: OnceLock<Mutex<HashMap<String, Instant>>> = OnceLock::new();
static FAILED: OnceLock<Mutex<HashMap<String, Instant>>> = OnceLock::new();

fn key(project_id: &str, session_id: &str) -> String {
    format!("{project_id}|{session_id}")
}

fn map(
    cell: &'static OnceLock<Mutex<HashMap<String, Instant>>>,
) -> &'static Mutex<HashMap<String, Instant>> {
    cell.get_or_init(|| Mutex::new(HashMap::new()))
}

fn picker_on_screen(screen: &str) -> bool {
    claude_first_run_screen(screen) == Some(ClaudeFirstRun::TextStyle)
}

/// For the detection funnel: whether the notice it just classified is the text style picker of a
/// Claude Code session.
pub(crate) fn notice_is_picker(
    session: &serde_json::Value,
    notice: Option<&SessionChatTerminalNotice>,
) -> bool {
    crate::agents::identity::normalize_agent_id(
        crate::session_chat_follower::session_chat_agent_for_session(session).as_deref(),
    )
    .as_deref()
        == Some("claude")
        && notice.is_some_and(|notice| {
            notice.blocks_input() && notice.screen_tail.as_deref().is_some_and(picker_on_screen)
        })
}

fn claim(project_id: &str, session_id: &str) -> bool {
    let key = key(project_id, session_id);
    if map(&FAILED)
        .lock()
        .ok()
        .and_then(|failed| failed.get(&key).copied())
        .is_some_and(|at| at.elapsed() < RETRY_AFTER)
    {
        return false;
    }
    map(&IN_FLIGHT)
        .lock()
        .is_ok_and(|mut in_flight| in_flight.insert(key, Instant::now()).is_none())
}

fn release(project_id: &str, session_id: &str, cleared: bool) {
    let key = key(project_id, session_id);
    if let Ok(mut failed) = map(&FAILED).lock() {
        if cleared {
            failed.remove(&key);
        } else {
            failed.insert(key.clone(), Instant::now());
        }
    }
    if let Ok(mut in_flight) = map(&IN_FLIGHT).lock() {
        in_flight.remove(&key);
    }
}

/// The picker's card stays hidden while Ghostex answers it.
pub(crate) fn picker_being_answered(
    project_id: &str,
    session_id: &str,
    notice: &SessionChatTerminalNotice,
) -> bool {
    notice.blocks_input()
        && notice.screen_tail.as_deref().is_some_and(picker_on_screen)
        && map(&IN_FLIGHT)
            .lock()
            .is_ok_and(|in_flight| in_flight.contains_key(&key(project_id, session_id)))
}

async fn answer_claimed(project_id: &str, session_id: &str, zmx_name: &str) -> bool {
    let showing = || async {
        capture_session_terminal_text(zmx_name)
            .await
            .is_some_and(|screen| picker_on_screen(&screen))
    };
    let mut cleared = false;
    for _ in 0..ATTEMPTS {
        // Read it twice, so Enter never lands while Claude is still painting the screen.
        if !showing().await {
            cleared = true;
            break;
        }
        tokio::time::sleep(SETTLE).await;
        if !showing().await {
            cleared = true;
            break;
        }
        if crate::session_chat_send::write_session_chat_payload(
            project_id,
            session_id,
            zmx_name,
            "claude-text-style",
            "\r",
        )
        .await
        .is_err()
        {
            continue;
        }
        tokio::time::sleep(CLEAR_WAIT).await;
        cleared = !showing().await;
        if cleared {
            break;
        }
    }
    release(project_id, session_id, cleared);
    cleared
}

/// From the detection funnel: claim the session now, so the card is hidden from the first
/// publish, then answer in the background and redetect so clients see what comes next.
pub(crate) fn dispatch_answer(
    detector: crate::session_chat_options::SessionChatOptionDetector,
    project_id: &str,
    session_id: &str,
    zmx_name: String,
    agent: Option<&str>,
) {
    let Ok(handle) = tokio::runtime::Handle::try_current() else {
        return;
    };
    if !claim(project_id, session_id) {
        return;
    }
    let project_id = project_id.to_string();
    let session_id = session_id.to_string();
    let agent = agent.map(str::to_string);
    handle.spawn(async move {
        answer_claimed(&project_id, &session_id, &zmx_name).await;
        detector
            .detect(&project_id, &session_id, agent.as_deref(), true)
            .await;
        detector.publish_screen_state(&project_id, &session_id);
    });
}
