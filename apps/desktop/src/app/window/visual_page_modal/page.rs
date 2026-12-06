//! What the floating page window adds to its page: one script (`page_script.js`) that opens the
//! page's pictures in a viewer inside the page and remembers where the reader left the page.
//!
//! CDXC:SessionChat 2026-10-23 DECISION:
//! User: "fam can we make the image preview thingy that opens in side the html just a simple js script that we embed in all those?? why we bridging to rust?? do simple thing fam", and for the scroll memory "use js for this too better". The page's own script draws the picture viewer over the page (the chat viewer's look, buttons and zoom, pan and stepping, as far as a sandboxed page allows) and saves and restores its scroll position through its gxserver (server/src/visual_pages/scroll.rs), with nothing sent to the app. This supersedes the 2026-10-22 viewer, which opened the chat's own image viewer over the window through the page bridge, and the window's in-memory scroll memory: the position now outlasts restarts too.
//! SEE-ALSO: apps/mobile/app/src/chat/native/cards/pageSheetScript.ts (the phone's page sheet, which still opens the phone's own viewer through `ReactNativeWebView.postMessage`), apps/desktop/src/app/visual_page_thumbnails.rs (holds the page at its top while the card's picture is taken).

/// Added to every document the page window loads.
pub(super) const PAGE_SCRIPT: &str = include_str!("page_script.js");

/// CDXC:SessionChat 2026-12-05 DECISION:
/// User: "i really hate the scroll bar showing this kind of background behind it and showing the arrows up at the top and bottom please don't show these when i hover over the scorllbar (im seeing them on windows inside the live page pop up basically) ... i want the scrollbar to just show the bar i can drag itself". On Windows and Linux the page window's scrollers show only the app's rounded thumb (`page_scrollbars.js`), at rest and on hover, instead of Chromium's overlay scrollbar (cef/windows.rs, cef/linux_x11.rs), which grows into a track with arrow buttons under the pointer. No track or arrows anywhere in the page: the page's own scroller, whether the window or a `<body>` that scrolls itself, gets a thumb drawn over the page: a scrollbar that takes room showed a strip of the page's background colour beside the glass picture. Only this window's pages get it; Files, browser tabs and other CEF pages keep the overlay scrollbar. macOS keeps its system overlay scrollbar, which never shows a track or arrows. A page that styles its own scrollbars keeps them.
#[cfg(not(target_os = "macos"))]
pub(super) const PAGE_SCROLLBARS_SCRIPT: &str = include_str!("page_scrollbars.js");

/// The page's id when `url` is a page gxserver serves (`…/visual/<32 hex>`).
pub(crate) fn page_id(url: &str) -> Option<String> {
    let path = url.split(['?', '#']).next().unwrap_or_default();
    let id = path.trim_end_matches('/').rsplit_once("/visual/")?.1;
    (id.len() == 32 && id.bytes().all(|byte| byte.is_ascii_hexdigit()))
        .then(|| id.to_ascii_lowercase())
}

/// `url` (no fragment) asking gxserver's page for no Dark / Light switch of its own, because the
/// viewer's ⋯ menu holds it (`?gx-theme-menu=1`, server/src/visual_pages/serve.rs
/// `THEME_MENU_QUERY`, CDXC:SessionChat 2026-12-06 in server/src/visual_pages/kit.rs).
pub(crate) fn with_theme_menu_query(url: &str) -> String {
    let base = url.split('#').next().unwrap_or(url);
    let (path, query) = base.split_once('?').unwrap_or((base, ""));
    if query.split('&').any(|pair| pair == THEME_MENU_QUERY) {
        return base.to_string();
    }
    if query.is_empty() {
        format!("{path}?{THEME_MENU_QUERY}")
    } else {
        format!("{path}?{query}&{THEME_MENU_QUERY}")
    }
}

const THEME_MENU_QUERY: &str = "gx-theme-menu=1";

/// Reads the page's theme for the ⋯ menu: `{"theme":"dark"|"light","switchable":bool}`, or `null`
/// when the page's kit is older than the menu's theme rows or not loaded.
pub(crate) const READ_PAGE_THEME: &str = "(()=>{try{var t=window.__ghostexTheme;return JSON.stringify(t&&typeof t.state===\"function\"?t.state():null);}catch(e){return \"null\";}})()";

/// Sets the page's theme from the ⋯ menu (`window.__ghostexTheme`, kit.rs).
pub(crate) fn set_page_theme_script(theme: &str) -> String {
    let theme = if theme == "light" { "light" } else { "dark" };
    format!("try{{window.__ghostexTheme&&window.__ghostexTheme.set(\"{theme}\");}}catch(e){{}}")
}

/// The page's answer to [`READ_PAGE_THEME`]: its theme when the reader may switch it.
pub(crate) fn switchable_theme(answer: &str) -> Option<&'static str> {
    let value: serde_json::Value = serde_json::from_str(answer).ok()?;
    if value["switchable"].as_bool() != Some(true) {
        return None;
    }
    Some(if value["theme"].as_str() == Some("light") {
        "light"
    } else {
        "dark"
    })
}
