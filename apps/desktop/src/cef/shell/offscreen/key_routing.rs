//! The browser side of a windowless page's keys: the element that has GPUI's focus forwards every
//! key down to the page before any Ghostex shortcut runs (app/element/page_keys.rs), notes here the
//! ones a Ghostex shortcut could want, and CEF's `OnKeyEvent` (lifecycle.rs
//! `GhostexGpuiSurfaceKeyboardHandler`), which runs only for keys the page did not take, hands
//! them back so GPUI runs its key bindings for them after all.
//!
//! CDXC:Hotkeys 2026-12-10 DECISION:
//! User, on the windowless browser page: "i think if we focus the page and do the hotkey should apply to that page (like does now)". A focused windowless page gets every key first, as a windowed page's own child view does, and Ghostex's shortcuts run only for a key the page did not take (Chromium reports it unhandled: no `preventDefault`, not an editing command). The shortcuts `on_pre_key_event` catches before the page (history, Find, reload, Annotate, Settings, the question keys, page zoom) work as before. Supersedes the first windowless pages, where GPUI's key bindings ran before the page saw the key.
//! SEE-ALSO: app/element/page_keys.rs (the GPUI side), cef/shell/lifecycle.rs (`GhostexGpuiSurfaceKeyboardHandler`).
use super::*;

/// A key forwarded to a page that comes back if the page leaves it alone.
struct ForwardedKey {
    token: u64,
    browser_id: c_int,
    windows_key_code: i32,
    sent: std::time::Instant,
}

/// How long a forwarded key may wait for the page's answer: a page that takes the key never
/// answers, so older ones are forgotten.
const FORWARDED_KEY_TTL: std::time::Duration = std::time::Duration::from_secs(2);

thread_local! {
    static FORWARDED: RefCell<std::collections::VecDeque<ForwardedKey>> =
        RefCell::new(std::collections::VecDeque::new());
    static NEXT_TOKEN: Cell<u64> = const { Cell::new(1) };
    static UNHANDLED_SINK: RefCell<Option<StdRc<dyn Fn(u64)>>> = RefCell::new(None);
}

/// Where keys the page did not take go (the app's replay, app/element/page_keys.rs).
pub(crate) fn set_unhandled_page_key_sink(sink: StdRc<dyn Fn(u64)>) {
    UNHANDLED_SINK.with(|slot| *slot.borrow_mut() = Some(sink));
}

/// Notes a key down just sent to `browser_id`'s page; the returned token comes back to the sink if
/// the page leaves the key alone.
pub(crate) fn note_forwarded_page_key(browser_id: c_int, windows_key_code: i32) -> u64 {
    let token = NEXT_TOKEN.with(|next| {
        let token = next.get();
        next.set(token.wrapping_add(1).max(1));
        token
    });
    let now = std::time::Instant::now();
    FORWARDED.with(|keys| {
        let mut keys = keys.borrow_mut();
        keys.retain(|key| now.duration_since(key.sent) < FORWARDED_KEY_TTL);
        keys.push_back(ForwardedKey {
            token,
            browser_id,
            windows_key_code,
            sent: now,
        });
    });
    token
}

/// CEF reports a key down the page did not take (`OnKeyEvent`). Keys sent to the same page before
/// it were taken (Chromium answers in order) and are forgotten. One a shortcut could be (noted by
/// `note_forwarded_page_key`) is handed back to GPUI, unless the `menu` takes it.
pub(crate) fn page_key_unhandled(
    browser_id: c_int,
    windows_key_code: i32,
    menu: impl FnOnce() -> bool,
) {
    let token = FORWARDED.with(|keys| {
        let mut keys = keys.borrow_mut();
        let index = keys.iter().position(|key| {
            key.browser_id == browser_id && key.windows_key_code == windows_key_code
        })?;
        let token = keys[index].token;
        let mut position = 0;
        keys.retain(|key| {
            let keep = key.browser_id != browser_id || position > index;
            position += 1;
            keep
        });
        Some(token)
    });
    let Some(token) = token.filter(|_| !menu()) else {
        return;
    };
    let sink = UNHANDLED_SINK.with(|slot| slot.borrow().clone());
    if let Some(sink) = sink {
        sink(token);
    }
}
