//! `GHOSTEX_NATIVE_MODAL_DEMO_ANSWERS_MS=<ms>`: the answers a Settings page waits for come one after
//! the other, that many milliseconds apart, instead of at once. With
//! `GHOSTEX_NATIVE_MODAL_DEMO_SNAPSHOT_WAIT` the picture shows the page before, between or after
//! them, so a row that moves when an answer comes is easy to see.
//! `GHOSTEX_NATIVE_MODAL_DEMO_NEVER=agentbox:status,spend`: these never come. A name is the last part
//! of the route, the request's `action`, or both.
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
}

/// Runs `answer` when its turn comes.
pub(super) fn in_turn(cx: &mut App, answer: impl FnOnce(&mut App) + 'static) {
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
    cx.spawn(async move |cx| {
        cx.background_executor().timer(turn - now).await;
        cx.update(answer);
    })
    .detach();
}

/// What a page does with an answer.
type Reply<T> = Box<dyn FnOnce(T, &mut App)>;

/// `reply`, called when its turn comes.
pub(super) fn late<T: 'static>(reply: Reply<T>) -> Reply<T> {
    Box::new(move |answer, cx| in_turn(cx, move |cx| reply(answer, cx)))
}

/// Whether `GHOSTEX_NATIVE_MODAL_DEMO_NEVER` names this request.
pub(super) fn never(path: &str, params: &Value) -> bool {
    let route = path.rsplit('/').next().unwrap_or(path);
    let action = params["action"].as_str().unwrap_or_default();
    std::env::var("GHOSTEX_NATIVE_MODAL_DEMO_NEVER")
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
