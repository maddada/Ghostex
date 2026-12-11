use super::*;

/// CDXC:Browser 2026-12-11 DECISION:
/// User, of LinkedIn in the side-panel Browser with Ghostex dark: "it should be white, even if the browser is set to dark mode in the sidepanel browser it should show the bg correctly". A Browser page draws on an opaque white canvas in every mode, as in Chrome: a page that sets no background of its own (LinkedIn's profile body, most plain pages) gets white under its own dark text. Dark comes only from the page itself: one that asks for it with `color-scheme: dark` (CSS or `<meta name="color-scheme">`) gets Chromium's own dark canvas, and one that styles itself from `prefers-color-scheme` (the Browser's Appearance, browser_appearance.rs) paints its own dark background. Supersedes the 2026-11-30 decision (Q5577/Q296) that turned unstyled pages #121212 in dark mode with a per-page script guessing from the page's text colour, which guessed wrong on LinkedIn and left dark text on a dark backdrop.
/// The same colour serves windowed and windowless pages on every OS: both are made by `CefBrowser::new`, which passes it as the browser's `background_color` (and, on Windows, paints the host window with it). Ghostex's own pages (Live pages, Files, extension views, slot pages) bring their own colour and are not affected.
pub(crate) fn browser_page_background_color() -> u32 {
    0xFFFF_FFFF
}

/// The colour GPUI paints under a Browser page's view (`CefSurface`'s background): shown only
/// while the page's view is parked or has not drawn yet, so it follows the Browser's mode and a
/// Space switch in dark mode does not flash white.
pub(crate) fn browser_pane_background() -> gpui::Hsla {
    gpui::rgb(if browser_pages_use_dark_mode() {
        0x0d0d0d
    } else {
        0xffffff
    })
    .into()
}
