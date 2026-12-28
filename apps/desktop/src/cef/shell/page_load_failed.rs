//! Pages that show Chromium's own "This site can't be reached". Scripts do nothing there and say
//! nothing, so a tool that works in the page has to ask first.

use super::*;

thread_local! {
    static FAILED: std::cell::RefCell<HashSet<c_int>> = Default::default();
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
