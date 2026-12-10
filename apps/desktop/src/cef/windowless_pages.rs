//! Settings > Extensions > Experimental > Windowless web views (`windowlessWebViews`): which way
//! the app's web pages are made. Off, every page is a windowed CEF child view placed over the GPUI
//! window, as before; on, every page (the Browser view and its side panel, work area pages, Files,
//! extension pages and modals, sidebar and Live pages, docked DevTools) renders windowless and
//! GPUI draws its frames in paint order (`shell/offscreen/`, `app/element/page_frame.rs`). Chat
//! extension slots are windowless either way.
//!
//! CDXC:CefRuntime 2026-12-10 DECISION:
//! User, on the "Windowless browser: what works today" page: "add a toggle that i can enable somewhere in the app in experimental place called "windowless web views" / I wanna test this for a while before I enable it for everyone". Off by default until they have tested it, and off keeps today's windowed pages exactly. The choice is read once when the app starts: CEF's GPU frame switches and every page's kind are fixed before the first page is made, so turning it on or off takes effect after a restart (the setting's subtitle says so).
//! SEE-ALSO: packages/settings-catalog/src/data/official_extensions.rs (the row), main.rs (where it is read), cef/shell/offscreen/mod.rs (CDXC:CefRuntime 2026-12-09, what the windowless path is).

use std::sync::OnceLock;

static WINDOWLESS_PAGES: OnceLock<bool> = OnceLock::new();

/// The setting's key in the shared settings.
pub(crate) const WINDOWLESS_WEB_VIEWS_KEY: &str = "windowlessWebViews";

/// Fixes the choice for this run. Called once in `main`, before CEF starts; later calls are ignored.
pub(crate) fn set_windowless_pages(enabled: bool) {
    let _ = WINDOWLESS_PAGES.set(enabled);
}

/// Whether every web page renders windowless this run (Windowless web views on at start).
pub(crate) fn windowless_pages() -> bool {
    WINDOWLESS_PAGES.get().copied().unwrap_or(false)
}
