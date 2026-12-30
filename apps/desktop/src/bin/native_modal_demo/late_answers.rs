//! `GHOSTEX_NATIVE_MODAL_DEMO_ANSWERS_MS=<ms>`: the answers a Settings page waits for come one after
//! the other, that many milliseconds apart, instead of at once. With
//! `GHOSTEX_NATIVE_MODAL_DEMO_SNAPSHOT_WAIT` the picture shows the page before, between or after
//! them, so a row that moves when an answer comes is easy to see.
//! `GHOSTEX_NATIVE_MODAL_DEMO_LATE=agentCliMaintenance,agentHookStatus`: these come ten turns after
//! their own, when all the others are there.
//! `GHOSTEX_NATIVE_MODAL_DEMO_NEVER=agentbox:status,spend`: these never come. A name is the last part
//! of the route, the request's `action`, or both; for what the app sends by itself, its `type`.
//! `GHOSTEX_NATIVE_MODAL_DEMO_FAIL=<names>`: these fail, so a first visit has nothing but its
//! skeletons and the reason. With `GHOSTEX_NATIVE_MODAL_DEMO_REOPEN` they fail only once the page was
//! opened again, so it shows what it knew from the first time and why that may be old.
//! `GHOSTEX_NATIVE_MODAL_DEMO_REOPEN=<ms>`: after that long the page closes and opens a second time,
//! with only what the app remembers.
use super::super::settings_modal::GpuiSettingsModalWindow;
use gpui::{App, Entity};
use serde_json::Value;
use std::cell::Cell;
use std::time::{Duration, Instant};

thread_local! {
    /// When the answer before the next one comes.
    static LAST: Cell<Option<Instant>> = const { Cell::new(None) };
    /// The app asks before the page opens (first_visit.rs).
    static AHEAD: Cell<bool> = const { Cell::new(false) };
    /// The page was opened a second time.
    static REOPENED: Cell<bool> = const { Cell::new(false) };
}

/// How many turns after its own a late answer comes.
const LATE_TURNS: u32 = 10;

/// Runs `answer` when its turn comes, or well after it.
fn in_turn(cx: &mut App, late: bool, answer: impl FnOnce(&mut App) + 'static) {
    let apart = super::super::env("GHOSTEX_NATIVE_MODAL_DEMO_ANSWERS_MS")
        .parse()
        .unwrap_or(0);
    if apart == 0 {
        answer(cx);
        return;
    }
    let now = Instant::now();
    let turn = LAST.get().map_or(now, |last| last.max(now)) + Duration::from_millis(apart);
    LAST.set(Some(turn));
    let after = Duration::from_millis(apart) * if late { LATE_TURNS } else { 0 };
    cx.spawn(async move |cx| {
        cx.background_executor().timer(turn - now + after).await;
        cx.update(answer);
    })
    .detach();
}

/// What a page does with an answer.
type Reply<T> = Box<dyn FnOnce(T, &mut App)>;

/// `reply` to this request, called when its turn comes.
pub(super) fn reply<T: 'static>(path: &str, params: &Value, reply: Reply<T>) -> Reply<T> {
    if AHEAD.get() {
        return reply;
    }
    let late = named("GHOSTEX_NATIVE_MODAL_DEMO_LATE", path, params);
    Box::new(move |answer, cx| in_turn(cx, late, move |cx| reply(answer, cx)))
}

/// Whether the app asks now, before the page opens.
pub(super) fn is_ahead() -> bool {
    AHEAD.get()
}

/// Runs `ask`, whose answer waits for no turn.
pub(super) fn ahead(ask: impl FnOnce()) {
    AHEAD.set(true);
    ask();
    AHEAD.set(false);
}

/// Runs `deliver`, which hands the page what the app sends as `payload`, when its turn comes.
pub(super) fn deliver(payload: &Value, cx: &mut App, deliver: impl FnOnce(&mut App) + 'static) {
    let kind = payload["type"].as_str().unwrap_or_default();
    let late = named("GHOSTEX_NATIVE_MODAL_DEMO_LATE", kind, payload);
    in_turn(cx, late, deliver);
}

/// Whether `GHOSTEX_NATIVE_MODAL_DEMO_NEVER` names this request.
pub(super) fn never(path: &str, params: &Value) -> bool {
    named("GHOSTEX_NATIVE_MODAL_DEMO_NEVER", path, params)
}

/// Whether `GHOSTEX_NATIVE_MODAL_DEMO_FAIL` names this request, and the page was opened again if it
/// will be.
pub(super) fn fails(path: &str, params: &Value) -> bool {
    let reopens = !super::super::env("GHOSTEX_NATIVE_MODAL_DEMO_REOPEN").is_empty();
    (REOPENED.get() || !reopens) && named("GHOSTEX_NATIVE_MODAL_DEMO_FAIL", path, params)
}

/// Whether the environment's `list` names this request.
fn named(list: &str, path: &str, params: &Value) -> bool {
    let route = path.rsplit('/').next().unwrap_or(path);
    let action = params["action"].as_str().unwrap_or_default();
    std::env::var(list)
        .unwrap_or_default()
        .split(',')
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .any(|name| name == route || name == action || name == format!("{route}:{action}"))
}

/// Opens the page a second time after `GHOSTEX_NATIVE_MODAL_DEMO_REOPEN` milliseconds.
pub(super) fn reopen(view: Entity<GpuiSettingsModalWindow>, cx: &mut App) {
    let Ok(wait) = super::super::env("GHOSTEX_NATIVE_MODAL_DEMO_REOPEN").parse() else {
        return;
    };
    cx.spawn(async move |cx| {
        cx.background_executor()
            .timer(Duration::from_millis(wait))
            .await;
        REOPENED.set(true);
        cx.update(|cx| {
            view.update(cx, |modal, cx| {
                let open: Vec<_> = modal.open_tabs().collect();
                modal.close_tabs(&open, cx);
                cx.notify();
            })
        });
    })
    .detach();
}
