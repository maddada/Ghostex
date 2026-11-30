use super::*;

/// CDXC:Browser 2026-11-30 DECISION:
/// User (Q5577, of the colour under pages that set no background): "do D but we do black page if dark mode enabled. and white page if light mode enabled.", then, shown the pictures (Q296): "the bg color for dark one should be #121212 not black". Dark mode: #121212 while a page loads; after that a page that sets no background gets light text on #121212, and one that sets its own dark text but no background gets white under it so the text stays readable. Light mode: white while loading and white under such pages, as in any browser. A site that sets its own background is left alone in both. The mode is the one the Browser already tells pages (System, Light or Dark in the Browser's menu), not the app's theme, so a Browser set to Light inside a dark app loads white. Supersedes the 2026-09-09 decision that the loading colour and the colour under a page are black in every mode.
pub(crate) const BROWSER_PAGE_DARK_BACKGROUND: u32 = 0xFF12_1212;

/// CDXC:Browser 2026-11-30 WHY:
/// The colour under a page cannot do this alone: black under a page with default (black) text hid the text, and Chromium has no setting that turns an unstyled page dark. `browser_page_colours.js` decides per page from what the page ended up with and adds one rule on the root at the lowest author priority (a cascade layer and `:where`), so anything the page sets itself wins. It runs in an isolated world, where a page's own scripts cannot reach it, and only in the page itself, never in a frame: a frame shows through to the page around it. It colours the root instead of asking this side for a different colour under the page, so the colour changes in the same frame as the page's own styles and nothing flashes between pages.
/// SEE-ALSO: apps/desktop/src/cef/shell/browser_page_colours.js, apps/desktop/src/cef/shell/browser_appearance.rs (the mode), apps/desktop/src/app/browser_pane.rs (the colour GPUI paints under the page's view, `browser_pane_background`).
pub(crate) fn browser_page_background_color() -> u32 {
    if browser_pages_use_dark_mode() {
        BROWSER_PAGE_DARK_BACKGROUND
    } else {
        0xFFFF_FFFF
    }
}

/// The colour GPUI paints under a Browser page's view (`CefSurface`'s background): the Browser's
/// mode, like the page's own loading colour, not the app's theme, so the two never disagree.
pub(crate) fn browser_pane_background() -> gpui::Hsla {
    gpui::rgb(if browser_pages_use_dark_mode() {
        0x0d0d0d
    } else {
        0xffffff
    })
    .into()
}

const BROWSER_PAGE_COLOURS_WORLD: &str = "ghostexPageColours";
const BROWSER_PAGE_COLOURS_SOURCE: &str = include_str!("browser_page_colours.js");

/// What a browser's pages were last told.
#[derive(Clone, Copy, PartialEq)]
struct BrowserPageColours {
    /// The Browser's mode.
    dark: bool,
    /// The mode the browser was made in: its loading colour, fixed for its lifetime.
    made_dark: bool,
}

thread_local! {
    static BROWSER_PAGE_COLOURS: RefCell<HashMap<c_int, BrowserPageColours>> = RefCell::new(HashMap::new());
}

/// Sets the colour under the browser's pages and tells its page script the mode, for the page on
/// screen (no reload) and every page it loads from now on.
///
/// CDXC:Browser 2026-11-30 WHY:
/// The colour under a page (`Emulation.setDefaultBackgroundColorOverride`) lasts only until the next navigation: CEF then paints the new page on the browser's creation colour again, which cannot change after the browser is made, while Chromium still remembers the colour it was given and ignores the same one sent again. So a tab opened before the mode was switched would show its old colour under every page it loads next. Three things keep it right: `set_browser_page_backdrop` clears the colour before setting it, so the set always counts; `reapply_browser_page_backdrop_after_navigation` does that as each page of a Browser tab commits; and the page script is told the tab's creation colour (`__gxPageBaseDark`), so a page with no background gets its backdrop from the script's own rule whenever the two modes differ, whatever is under it. What is left for such a tab is the moment between a page committing and that call landing, in its old colour, until the tab is opened again.
pub(crate) fn apply_browser_page_colours(browser: &cef::Browser) {
    let Some(host) = browser.host() else {
        return;
    };
    let dark = browser_pages_use_dark_mode();
    set_browser_page_backdrop(&host);
    let known =
        BROWSER_PAGE_COLOURS.with(|colours| colours.borrow().get(&browser.identifier()).copied());
    let next = BrowserPageColours {
        dark,
        // The first call is the one `CefBrowser::new` makes right after the browser is created.
        made_dark: known.map_or(dark, |known| known.made_dark),
    };
    if known == Some(next) {
        return;
    }
    BROWSER_PAGE_COLOURS.with(|colours| colours.borrow_mut().insert(browser.identifier(), next));
    // Scripts for new documents run in the order they were added: the mode first, the page script
    // after it, and each later mode change after both, so the newest mode is the one that stands.
    add_browser_page_colours_script(
        &host,
        &format!(
            "globalThis.__gxPageDarkBackground='#{:06x}';globalThis.__gxPageDark={dark};globalThis.__gxPageBaseDark={};globalThis.__gxPageColoursRefresh&&globalThis.__gxPageColoursRefresh();",
            BROWSER_PAGE_DARK_BACKGROUND & 0x00ff_ffff,
            next.made_dark
        ),
    );
    if known.is_none() {
        add_browser_page_colours_script(&host, BROWSER_PAGE_COLOURS_SOURCE);
    }
}

/// The page that just committed in a Browser tab gets the mode's colour under it again.
pub(crate) fn reapply_browser_page_backdrop_after_navigation(browser: &cef::Browser) {
    let known =
        BROWSER_PAGE_COLOURS.with(|colours| colours.borrow().contains_key(&browser.identifier()));
    if known && let Some(host) = browser.host() {
        set_browser_page_backdrop(&host);
    }
}

fn set_browser_page_backdrop(host: &cef::BrowserHost) {
    let background = browser_page_background_color();
    let (Some(mut params), Some(mut color)) = (
        cef::dictionary_value_create(),
        cef::dictionary_value_create(),
    ) else {
        return;
    };
    for (key, shift) in [("r", 16), ("g", 8), ("b", 0)] {
        color.set_int(
            Some(&CefString::from(key)),
            ((background >> shift) & 0xff) as c_int,
        );
    }
    color.set_double(Some(&CefString::from("a")), 1.0);
    params.set_dictionary(Some(&CefString::from("color")), Some(&mut color));
    // Without a colour the call clears the one Chromium remembers, so the next one is applied
    // even when it is the same colour as before the navigation.
    host.execute_dev_tools_method(
        next_page_appearance_devtools_message_id(),
        Some(&CefString::from(
            "Emulation.setDefaultBackgroundColorOverride",
        )),
        None,
    );
    host.execute_dev_tools_method(
        next_page_appearance_devtools_message_id(),
        Some(&CefString::from(
            "Emulation.setDefaultBackgroundColorOverride",
        )),
        Some(&mut params),
    );
}

/// `Page.enable`, which scripts for new documents need, is on for every browser
/// (`install_page_input_tracker`).
fn add_browser_page_colours_script(host: &cef::BrowserHost, source: &str) {
    let Some(mut params) = cef::dictionary_value_create() else {
        return;
    };
    params.set_string(
        Some(&CefString::from("source")),
        Some(&CefString::from(source)),
    );
    params.set_string(
        Some(&CefString::from("worldName")),
        Some(&CefString::from(BROWSER_PAGE_COLOURS_WORLD)),
    );
    params.set_bool(Some(&CefString::from("runImmediately")), 1);
    host.execute_dev_tools_method(
        next_page_appearance_devtools_message_id(),
        Some(&CefString::from("Page.addScriptToEvaluateOnNewDocument")),
        Some(&mut params),
    );
}

pub(crate) fn forget_browser_page_colours(browser_id: c_int) {
    BROWSER_PAGE_COLOURS.with(|colours| {
        colours.borrow_mut().remove(&browser_id);
    });
}
