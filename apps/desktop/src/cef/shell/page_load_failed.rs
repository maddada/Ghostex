//! Pages that show Chromium's own "This site can't be reached". Scripts do nothing there and say
//! nothing, so a tool that works in the page has to ask first.

use super::*;

thread_local! {
    static FAILED: std::cell::RefCell<HashSet<c_int>> = Default::default();
    /// Extension pages whose own server did not answer, and since when.
    static SERVER_GONE: std::cell::RefCell<HashMap<c_int, std::time::Instant>> = Default::default();
}

/// Returns whether nothing answered at its address: its server has ended.
pub(super) fn note_extension_server_gone(browser_id: c_int, error: cef::Errorcode) -> bool {
    use cef::sys::cef_errorcode_t::*;
    let gone = [
        ERR_CONNECTION_REFUSED,
        ERR_CONNECTION_RESET,
        ERR_CONNECTION_CLOSED,
        ERR_CONNECTION_FAILED,
        ERR_EMPTY_RESPONSE,
    ]
    .into_iter()
    .any(|gone| error == gone.into());
    if gone {
        SERVER_GONE.with(|since| {
            let mut since = since.borrow_mut();
            since
                .entry(browser_id)
                .or_insert_with(std::time::Instant::now);
        });
    }
    gone
}

pub(super) fn forget_extension_server_gone(browser_id: c_int) {
    SERVER_GONE.with(|since| since.borrow_mut().remove(&browser_id));
}

pub(super) fn extension_server_gone_for(browser_id: c_int) -> Option<std::time::Duration> {
    SERVER_GONE.with(|since| Some(since.borrow().get(&browser_id)?.elapsed()))
}

pub(super) fn extension_server_gone_within(time: std::time::Duration) -> bool {
    SERVER_GONE.with(|since| since.borrow().values().any(|gone| gone.elapsed() < time))
}

pub(super) fn note_page_load_failed(browser_id: c_int, error: cef::Errorcode) {
    // Stopped, or it turned into a download: the page that was there stays.
    if error != cef::sys::cef_errorcode_t::ERR_ABORTED.into() {
        FAILED.with(|failed| failed.borrow_mut().insert(browser_id));
    }
}

pub(super) fn forget_page_load_failed(browser_id: c_int) {
    FAILED.with(|failed| failed.borrow_mut().remove(&browser_id));
}

pub(super) fn page_load_failed(browser_id: c_int) -> bool {
    FAILED.with(|failed| failed.borrow().contains(&browser_id))
}
