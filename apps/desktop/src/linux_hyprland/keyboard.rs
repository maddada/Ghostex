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
use crate::app::ghostex_capture::platform::BUTTON_TITLE;
use crate::app::hey_ghostex::floating::{CARD_TITLE, TITLES};

/// The address of the window that had the keyboard before the card.
static BEFORE: Mutex<Option<String>> = Mutex::new(None);
/// The same for an area picture, which can open over the card.
static BEFORE_AREA: Mutex<Option<String>> = Mutex::new(None);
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

/// Hey Ghostex's windows, Capture's button and its area pictures, whose titles begin with the button's.
fn takes_no_typing(title: &str) -> bool {
    TITLES.contains(&title) || title.starts_with(BUTTON_TITLE)
}

/// The address of the window used last of those that take typing, on a workspace that is shown, a
/// scratchpad too.
fn last_used(directory: &PathBuf) -> Option<String> {
    let read = |what: &str| -> Option<Value> {
        serde_json::from_str(&send_request(directory, what).ok()?).ok()
    };
    let (clients, monitors) = (read("j/clients")?, read("j/monitors")?);
    let shown: Vec<_> = monitors
        .as_array()?
        .iter()
        .flat_map(|monitor| {
            ["activeWorkspace", "specialWorkspace"].map(|kind| &monitor[kind]["id"])
        })
        .collect();
    clients
        .as_array()?
        .iter()
        .filter(|window| {
            window["mapped"] == true
                && window["hidden"] == false
                && shown.contains(&&window["workspace"]["id"])
                && !window["title"].as_str().is_some_and(takes_no_typing)
        })
        .filter_map(|window| {
            let used = window["focusHistoryID"]
                .as_i64()
                .filter(|used| *used >= 0)?;
            Some((used, window["address"].as_str()?))
        })
        .min_by_key(|(used, _)| *used)
        .map(|(_, address)| address.to_string())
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
    start(move |directory, request| {
        take_for(
            &directory,
            request,
            CARD_TITLE,
            if once { 1 } else { TRIES },
            &BEFORE,
            |title| !takes_no_typing(title),
        );
    });
}

/// Gives the window of an area picture the keyboard, and the mouse that rests over it.
pub(crate) fn take_for_area(title: String) {
    start(move |directory, request| {
        // Hey Ghostex's card can be typed in, so it is one to go back to.
        let typed_in = |title: &str| title == CARD_TITLE || !takes_no_typing(title);
        take_for(&directory, request, &title, TRIES, &BEFORE_AREA, typed_in);
        look_under_mouse(&directory, request);
    });
}

/// Gives the window `title` the keyboard and keeps in `before` which one had it, of those `typed_in`.
fn take_for(
    directory: &PathBuf,
    request: u64,
    title: &str,
    tries: u32,
    before: &Mutex<Option<String>>,
    typed_in: impl Fn(&str) -> bool,
) {
    for _ in 0..tries {
        let front = active(directory);
        if !is_last(request) || matches!(&front, Some((front, _)) if front == title) {
            return;
        }
        // A click on one of the pen's pictures of the screens gave it to that.
        if let Some((_, address)) = front.filter(|(title, _)| typed_in(title))
            && let Ok(mut before) = before.lock()
        {
            *before = Some(address);
        }
        focus(directory, &format!("title:^({title})$"));
        std::thread::sleep(BETWEEN);
    }
}

/// Has Hyprland look anew which window is under the mouse.
///
/// CDXC:GhostexCapture 2026-12-30 WHY:
/// Hyprland looks only when the mouse moves. A window that opened under a mouse at rest, on the other monitor first, was not the one a press went to: that went to the window behind the area picture, which got the keyboard and came to the front, and Escape did nothing. Hyprland's request to move the mouse makes it look, also to where the mouse is. More than once, because the window takes a moment to its place, and not while the mouse moves.
fn look_under_mouse(directory: &PathBuf, request: u64) {
    let mouse = || send_request(directory, "cursorpos").ok();
    let mut before = mouse();
    for wait in [150, 350, 500] {
        std::thread::sleep(Duration::from_millis(wait));
        let now = mouse();
        if !is_last(request) {
            return;
        }
        if now == before
            && let Some((x, y)) = now.as_deref().and_then(|now| now.trim().split_once(','))
            && let (Ok(x), Ok(y)) = (x.trim().parse::<i32>(), y.trim().parse::<i32>())
        {
            let lua = format!("eval hl.dispatch(hl.dsp.cursor.move({{ x = {x}, y = {y} }}))");
            if !send_request(directory, &lua).is_ok_and(|answer| answer.trim() == "ok") {
                let _ = send_request(directory, &format!("dispatch movecursor {x} {y}"));
            }
        }
        before = now;
    }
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
///
/// CDXC:GhostexCapture 2026-12-30 WHY:
/// The app from before can have closed while the picture was open. Hyprland then chooses, and with the mouse over Capture's button it chose that, where typing went nowhere. The window used last gets it then.
pub(crate) fn give_back_after_area() {
    start(|directory, request| {
        if !is_last(request) {
            return;
        }
        let before = BEFORE_AREA.lock().ok().and_then(|mut before| before.take());
        if let Some(address) = before {
            focus(&directory, &format!("address:{address}"));
        }
        for wait in [100, 300] {
            std::thread::sleep(Duration::from_millis(wait));
            if !is_last(request) {
                return;
            }
            if active(&directory).is_some_and(|(title, _)| title.starts_with(BUTTON_TITLE))
                && let Some(address) = last_used(&directory)
            {
                focus(&directory, &format!("address:{address}"));
            }
        }
    });
}
