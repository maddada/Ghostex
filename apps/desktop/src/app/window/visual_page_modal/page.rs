//! What the floating page window adds to its page: one script (`page_script.js`) that opens the
//! page's pictures in a viewer inside the page and remembers where the reader left the page.
//!
//! CDXC:SessionChat 2026-10-23 DECISION:
//! User: "fam can we make the image preview thingy that opens in side the html just a simple js script that we embed in all those?? why we bridging to rust?? do simple thing fam", and for the scroll memory "use js for this too better". The page's own script draws the picture viewer over the page (the chat viewer's look, buttons and zoom, pan and stepping, as far as a sandboxed page allows) and saves and restores its scroll position through its gxserver (server/src/visual_pages/scroll.rs), with nothing sent to the app. This supersedes the 2026-10-22 viewer, which opened the chat's own image viewer over the window through the page bridge, and the window's in-memory scroll memory: the position now outlasts restarts too.
//! SEE-ALSO: apps/mobile/app/src/chat/native/cards/pageSheetScript.ts (the phone's page sheet, which still opens the phone's own viewer through `ReactNativeWebView.postMessage`), apps/desktop/src/app/visual_page_thumbnails.rs (holds the page at its top while the card's picture is taken).

/// Added to every document the page window loads.
pub(super) static PAGE_SCRIPT: &str = include_str!("page_script.js");

/// CDXC:SessionChat 2026-12-08 DECISION:
/// User: "please we should never show this kind of rail for the scrollbar. only show the scroll thumb itself nothing else there. please make the live page's scroll bar work like the one in the chat transcript". On every desktop, macOS included (whose "Show scroll bars: Always" drew a grey rail behind the thumb), the page window's scrollers show only the chat transcript's hairline thumb (`page_scrollbars.js`: its size, colours, widening near the pointer, fade in and out, and the Scrollbars setting), never a track, rail or arrow buttons. Supersedes 2026-12-05, which kept macOS's system scrollbar and gave Windows and Linux a 6px thumb shown while the pointer was over the page. Only this window's pages get it; Files, browser tabs and other CEF pages keep Chromium's scrollbar. A page that styles its own scrollbars keeps them.
///
/// CDXC:LivePages 2026-12-30 DECISION:
/// User: "for the live page specifically the scrollbar should always be visible not hide when i stop scrolling (im talking just about the live page itself not the stuff inside it)". Supersedes the fade and the Scrollbars setting for the page's own thumb; its look and widening stay the chat's.
pub(super) const PAGE_SCROLLBARS_SCRIPT: &str = include_str!("page_scrollbars.js");

/// The page's id when `url` is a page gxserver serves (`…/visual/<32 hex>`).
pub(crate) fn page_id(url: &str) -> Option<String> {
    let path = url.split(['?', '#']).next().unwrap_or_default();
    let id = path.trim_end_matches('/').rsplit_once("/visual/")?.1;
    (id.len() == 32 && id.bytes().all(|byte| byte.is_ascii_hexdigit()))
        .then(|| id.to_ascii_lowercase())
}

/// Says before `PAGE_SCRIPT` that the page `id` shows from its top (page_script.js `fromTop`).
pub(super) fn from_top_script(id: &str) -> String {
    format!("window.__ghostexFromTop={id:?};")
}

/// Takes the page on screen to its top.
pub(super) const TO_TOP: &str =
    "window.__ghostexPageScroll&&__ghostexPageScroll.top&&__ghostexPageScroll.top();";

/// The page a surface opened on `opened` shows now, by the address its browser gives: that page's
/// id and its own address. `None` when it shows something else than a page of the same gxserver.
///
/// CDXC:PendingActions 2026-12-30 WHY:
/// User: "I tried to send it by clicking Submit ... The button went away ... but I still can't submit. The page stays in my view." The page had been replaced by a newer version, and its "Open newest" had taken the window there; the window still held the id it was opened with, so Send on the newer version was dropped without a word and the answers were never stored. Every place that takes a page's Send now asks the browser which page it shows. The page's own word (`path`) is not enough: a page could name another one and have it answered in the user's name.
pub(crate) fn page_shown(opened: &str, address: &str) -> Option<(String, String)> {
    let at = |url: &str| {
        let url = url.split(['?', '#']).next()?;
        let (server, id) = url.trim_end_matches('/').rsplit_once("/visual/")?;
        Some((server.to_ascii_lowercase(), id.to_string()))
    };
    let ((opened_on, was), (shown_on, _)) = (at(opened)?, at(address)?);
    let id = page_id(address).filter(|_| opened_on == shown_on)?;
    Some((id.clone(), opened.replacen(&was, &id, 1)))
}

/// In the address of a page opened from the notice about new answers to its share link: the page
/// goes to them (`__showNew`, server/src/visual_pages/theme.rs).
pub(crate) const NEW_ANSWERS_FRAGMENT: &str = "gx-answers=1";

/// That part of `url`'s fragment, to add to another one.
pub(crate) fn to_new_answers(url: &str) -> &'static str {
    let fragment = url.split_once('#').map_or("", |(_, fragment)| fragment);
    match fragment.split('&').any(|part| part == NEW_ANSWERS_FRAGMENT) {
        true => "&gx-answers=1",
        false => "",
    }
}

/// `url` (no fragment) asking gxserver's page for no Dark / Light switch of its own, because the
/// viewer's ⋯ menu holds it (`?gx-theme-menu=1`, server/src/visual_pages/serve.rs
/// `THEME_MENU_QUERY`, CDXC:SessionChat 2026-12-06 in server/src/visual_pages/kit.rs), and for its
/// large pictures as their own cached files, which `page_script.js`'s viewer takes
/// (`?gx-assets=1`, server/src/visual_pages/assets.rs). A gxserver older than either ignores it.
pub(crate) fn with_theme_menu_query(url: &str) -> String {
    let base = url.split('#').next().unwrap_or(url);
    let (path, query) = base.split_once('?').unwrap_or((base, ""));
    let mut query = query.to_string();
    for wanted in [THEME_MENU_QUERY, ASSETS_QUERY] {
        if !query.split('&').any(|pair| pair == wanted) {
            if !query.is_empty() {
                query.push('&');
            }
            query.push_str(wanted);
        }
    }
    format!("{path}?{query}")
}

const THEME_MENU_QUERY: &str = "gx-theme-menu=1";
const ASSETS_QUERY: &str = "gx-assets=1";

/// Reads the page's theme for the ⋯ menu: `{"theme":"dark"|"light","switchable":bool}`, or `null`
/// when the page's kit is older than the menu's theme row or not loaded.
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
