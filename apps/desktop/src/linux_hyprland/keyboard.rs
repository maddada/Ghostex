//! The keyboard for Hey Ghostex's card and Ghostex Capture's area picture, and back to the window
//! that had it.
//!
//! CDXC:HeyGhostex 2026-12-26 WHY: the card is an XWayland window no window manager looks after, and asks X11 for the keyboard itself. With a Wayland app in front Hyprland never hears of that: the card showed a cursor while everything typed went into the user's terminal. So Hyprland is asked. Its focus dispatcher also puts the mouse in the middle of the window, so that is off for this request. Putting the mouse back afterwards counted as a move, and gave the keyboard to the window under it again.

use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use serde_json::Value;

use super::{instance_directory, running_on_hyprland, send_request};
use crate::app::ghostex_capture::platform::AREA_TITLE;
use crate::app::hey_ghostex::floating::{CARD_TITLE, TITLES};

/// The address of the window that had the keyboard before the card.
static BEFORE: Mutex<Option<String>> = Mutex::new(None);
/// The last request is the one that counts.
static REQUESTS: AtomicU64 = AtomicU64::new(0);
/// A card that just opened is on the screen a moment later.
const TRIES: u32 = 20;
const BETWEEN: Duration = Duration::from_millis(30);

/// The title and the address of the window that has the keyboard.
fn active(directory: &PathBuf) -> Option<(String, String)> {
    let answer = send_request(directory, "j/activewindow").ok()?;
    let window: Value = serde_json::from_str(&answer).ok()?;
    let text = |name: &str| window[name].as_str().map(str::to_string);
    Some((text("title")?, text("address")?))
}

/// `window` is a selector of Hyprland's.
fn focus(directory: &PathBuf, window: &str) {
    let lua = format!(
        r#"eval local was = hl.get_config("cursor.no_warps"); hl.config({{ cursor = {{ no_warps = true }} }}); hl.dispatch(hl.dsp.focus({{ window = "{window}" }})); hl.config({{ cursor = {{ no_warps = was }} }})"#
    );
    if !send_request(directory, &lua).is_ok_and(|answer| answer.trim() == "ok") {
        let _ = send_request(directory, &format!("dispatch focuswindow {window}"));
    }
}

fn is_last(request: u64) -> bool {
    REQUESTS.load(Ordering::SeqCst) == request
}

fn start(work: impl FnOnce(PathBuf, u64) + Send + 'static) {
    let Some(directory) = running_on_hyprland().then(instance_directory).flatten() else {
        return;
    };
    let request = REQUESTS.fetch_add(1, Ordering::SeqCst) + 1;
    let _ = std::thread::Builder::new()
        .name("hey-ghostex-keyboard".into())
        .spawn(move || work(directory, request));
}

/// Gives the card the keyboard. With `once` it is asked for one time: where the focus follows the
/// mouse, the app under it has it back at once, and would lose it again and again.
pub(crate) fn take(once: bool) {
    take_for(CARD_TITLE.to_string(), once);
}

/// `take` for the window with this title.
pub(crate) fn take_for(title: String, once: bool) {
    start(move |directory, request| {
        for _ in 0..if once { 1 } else { TRIES } {
            let front = active(&directory);
            if !is_last(request) || matches!(&front, Some((front, _)) if *front == title) {
                return;
            }
            // A click on one of the pen's pictures of the screens gave it to that.
            if let Some((_, address)) = front.filter(|(title, _)| {
                !TITLES.contains(&title.as_str()) && !title.starts_with(AREA_TITLE)
            }) && let Ok(mut before) = BEFORE.lock()
            {
                *before = Some(address);
            }
            focus(&directory, &format!("title:^({title})$"));
            std::thread::sleep(BETWEEN);
        }
    });
}

/// Unless the user is somewhere else by now.
pub(crate) fn give_back() {
    start(|directory, request| {
        let on_card = active(&directory).is_some_and(|(title, _)| title == CARD_TITLE);
        // The card opened again meanwhile.
        if !is_last(request) {
            return;
        }
        let before = BEFORE.lock().ok().and_then(|mut before| before.take());
        if let Some(address) = before.filter(|_| on_card) {
            focus(&directory, &format!("address:{address}"));
        }
    });
}

/// After an area picture, whose windows close with a key or a click of the user's. They may be gone
/// before Hyprland answers, and what it gave the keyboard to by itself doesn't count.
pub(crate) fn give_back_after_area() {
    start(|directory, request| {
        if !is_last(request) {
            return;
        }
        let before = BEFORE.lock().ok().and_then(|mut before| before.take());
        if let Some(address) = before {
            focus(&directory, &format!("address:{address}"));
        }
    });
}
