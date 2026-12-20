//! Whether somebody is at the computer, as far as a web page can tell: input anywhere in the page,
//! mouse movement and scrolling included. The desktop asks the operating system (its file of the
//! same name); a browser tells a page neither the computer's idle time nor its lock, and a locked
//! or covered page simply gets no input.

use std::sync::{Mutex, PoisonError};

use ghostex_gx_core::user_presence::{ComputerPresence, SEEN_INPUT_LIMIT};
use web_time::Instant;

/// When the page last got input. Before any, `None`.
static LAST_INPUT: Mutex<Option<Instant>> = Mutex::new(None);

pub(crate) async fn read(_: &gpui::BackgroundExecutor) -> ComputerPresence {
    watch_input();
    let last = *LAST_INPUT.lock().unwrap_or_else(PoisonError::into_inner);
    ComputerPresence {
        away: false,
        recent_input: last
            .map(|at| Instant::now().saturating_duration_since(at) < SEEN_INPUT_LIMIT),
    }
}

/// Listens to the page's input from the first reading on (the page's main thread).
#[cfg(target_family = "wasm")]
fn watch_input() {
    use std::sync::Once;
    use wasm_bindgen::{JsCast as _, closure::Closure};

    static WATCHING: Once = Once::new();
    WATCHING.call_once(|| {
        let Some(window) = web_sys::window() else {
            return;
        };
        let listener = Closure::<dyn FnMut()>::new(|| {
            *LAST_INPUT.lock().unwrap_or_else(PoisonError::into_inner) = Some(Instant::now());
        });
        for event in ["pointermove", "pointerdown", "wheel", "keydown"] {
            let _ = window.add_event_listener_with_callback_and_bool(
                event,
                listener.as_ref().unchecked_ref(),
                true,
            );
        }
        listener.forget();
    });
}

/// The web crate's tests on this computer have no page.
#[cfg(not(target_family = "wasm"))]
fn watch_input() {}
