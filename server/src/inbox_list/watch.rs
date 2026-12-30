//! Keeps the list current while someone is connected, and says when it changed.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use tokio::sync::{Mutex, Notify};

use crate::constants::GXSERVER_PROTOCOL_VERSION;
use crate::server::AppState;

/// How soon after a change the sessions are looked over again, at least.
const SOONEST: Duration = Duration::from_secs(2);
/// A look costs at most this share of the time (one part in it), until it is so slow that the list
/// would go stale ([`pause_after`]).
const SHARE: u32 = 25;
/// How long a change nothing announced stays unseen (a board, a page seen elsewhere).
const LATEST: Duration = Duration::from_secs(12);
/// With no client connected and nobody reading, the watch ends; the next read starts it again.
const IDLE: Duration = Duration::from_secs(120);

static RUNNING: AtomicBool = AtomicBool::new(false);
static WANTED: std::sync::Mutex<Option<Instant>> = std::sync::Mutex::new(None);

fn poke() -> &'static Notify {
    static POKE: OnceLock<Notify> = OnceLock::new();
    POKE.get_or_init(Notify::new)
}

/// Something new was put in an Inbox: the next look does not wait for the pause of a slow one.
///
/// CDXC:Inbox 2026-12-26 DECISION:
/// User: "When I'm in catchup and new inbox items come in, please show them in their correct spot. Don't keep them hidden from me until I close it". With hundreds of chats the pause grows to `LATEST`, so what is really new says so here. Only for a page, a to-do, or a thread's card that is over (coordinators/card_wake.rs), which come now and then: called for every change of a session, the looks would cost far more than their `SHARE`.
pub(crate) fn hurry() {
    if RUNNING.load(Ordering::SeqCst) {
        arrival().notify_one();
    }
}

fn arrival() -> &'static Notify {
    static ARRIVAL: OnceLock<Notify> = OnceLock::new();
    ARRIVAL.get_or_init(Notify::new)
}

/// The list as last made; reads return immediately while a background refresh runs.
fn cached() -> &'static std::sync::RwLock<Option<Value>> {
    static LAST: OnceLock<std::sync::RwLock<Option<Value>>> = OnceLock::new();
    LAST.get_or_init(|| std::sync::RwLock::new(None))
}

/// Serializes refreshes so only one `super::list` runs at a time without blocking cached reads.
fn looking() -> &'static Mutex<()> {
    static LOOKING: OnceLock<Mutex<()>> = OnceLock::new();
    LOOKING.get_or_init(|| Mutex::new(()))
}

/// The list for a client: as the watch last made it, or made now when none is running.
pub(crate) async fn wanted(state: &AppState) -> Result<Value, String> {
    if let Ok(mut wanted) = WANTED.lock() {
        *wanted = Some(Instant::now());
    }
    let running = RUNNING.swap(true, Ordering::SeqCst);
    if !running {
        if let Ok(mut guard) = cached().write() {
            *guard = None;
        }
        tokio::spawn(watch(state.clone()));
    }
    if let Ok(guard) = cached().read() {
        if let Some(list) = guard.as_ref() {
            return Ok(list.clone());
        }
    }
    let _guard = looking().lock().await;
    if let Ok(guard) = cached().read() {
        if let Some(list) = guard.as_ref() {
            return Ok(list.clone());
        }
    }
    let list = super::list(state).await?;
    if let Ok(mut guard) = cached().write() {
        *guard = Some(list.clone());
    }
    Ok(list)
}

/// Looks again now, after something the user did here, and gives the new list.
pub(crate) async fn refresh(state: &AppState) -> Result<Value, String> {
    let list = look(state).await?;
    poke().notify_one();
    Ok(list)
}

async fn look(state: &AppState) -> Result<Value, String> {
    let _guard = looking().lock().await;
    let list = super::list(state).await?;
    let changed = match cached().write() {
        Ok(mut guard) => {
            if guard.as_ref() != Some(&list) {
                *guard = Some(list.clone());
                true
            } else {
                false
            }
        }
        Err(_) => false,
    };
    if changed {
        state.event_hub.broadcast(json!({
            "protocolVersion": GXSERVER_PROTOCOL_VERSION,
            "serverId": state.metadata.server_id.clone(),
            "type": super::INBOX_CHANGED_EVENT_TYPE,
        }));
    }
    Ok(list)
}

async fn watch(state: AppState) {
    let mut seen = state.event_hub.presentation_change_count();
    let mut looked = Instant::now();
    let mut pause = SOONEST;
    loop {
        let mut arrived = false;
        tokio::select! {
            () = tokio::time::sleep(pause) => {}
            () = arrival().notified() => {
                arrived = true;
                tokio::time::sleep(SOONEST.saturating_sub(looked.elapsed())).await;
            }
            () = poke().notified() => { looked = Instant::now(); continue; }
        }
        if idle(&state) {
            RUNNING.store(false, Ordering::SeqCst);
            // Goes on for a reader who came just then, unless that reader started another.
            if idle(&state) || RUNNING.swap(true, Ordering::SeqCst) {
                return;
            }
        }
        let changes = state.event_hub.presentation_change_count();
        if !arrived && changes == seen && looked.elapsed() < LATEST {
            continue;
        }
        seen = changes;
        let started = Instant::now();
        let _ = look(&state).await;
        looked = Instant::now();
        pause = pause_after(started.elapsed());
    }
}

/// CDXC:Inbox 2026-12-24 WHY: the share alone had no upper end. Right after a start the first look
/// reads every chat again while everything else starts too, and a look of twelve seconds left the
/// list as it was for five minutes, whatever changed. A slow look now waits `LATEST` at most.
fn pause_after(look: Duration) -> Duration {
    (look * SHARE).clamp(SOONEST, LATEST)
}

fn idle(state: &AppState) -> bool {
    let read = WANTED.lock().ok().and_then(|wanted| *wanted);
    state.event_hub.viewer_count() == 0 && read.is_none_or(|at| at.elapsed() > IDLE)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_slow_look_never_leaves_the_list_stale() {
        assert_eq!(pause_after(Duration::from_millis(10)), SOONEST);
        assert_eq!(
            pause_after(Duration::from_millis(200)),
            Duration::from_secs(5)
        );
        assert_eq!(pause_after(Duration::from_secs(12)), LATEST);
    }
}
