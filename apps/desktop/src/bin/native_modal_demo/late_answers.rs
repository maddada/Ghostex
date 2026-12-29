//! `GHOSTEX_NATIVE_MODAL_DEMO_ANSWERS_MS=<ms>`: the answers a Settings page waits for come one after
//! the other, that many milliseconds apart, instead of at once. With
//! `GHOSTEX_NATIVE_MODAL_DEMO_SNAPSHOT_WAIT` the picture shows the page before, between or after
//! them, so a row that moves when an answer comes is easy to see.
use gpui::App;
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
        let _ = cx.update(answer);
    })
    .detach();
}

/// `reply`, called when its turn comes.
pub(super) fn late<T: 'static>(
    reply: Box<dyn FnOnce(T, &mut App)>,
) -> Box<dyn FnOnce(T, &mut App)> {
    Box::new(move |answer, cx| in_turn(cx, move |cx| reply(answer, cx)))
}
