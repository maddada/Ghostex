//! Where GPUI draws something over a web page this frame, so the page can step aside for it.
//!
//! A web page is a native child view (an NSView, an X11 child window, a child HWND) that the
//! system always stacks above what GPUI draws, so a menu, popover or dialog drawn inside the
//! window over a page would be hidden under it. Each such piece puts a `page_cover()` marker in
//! its frame; every page (`CefElement`) checks, when it paints, whether a marker it overlaps was
//! laid out this frame, and while one does the page is hidden and its latest picture is drawn in
//! its place (`cef_surface_picture.rs`).
//!
//! CDXC:CefRuntime 2026-11-29 DECISION:
//! Floating-windows survey Q229 "picture": when a floating piece overlaps a web page, the page is hidden behind a recent picture of itself until the piece closes, as VS Code's built-in browser does. Pieces opt in with `page_cover()`; a piece in a window of its own (a frosted host) needs none.
//!
//! CDXC:CefRuntime 2026-12-17 WHY:
//! The marks are gpui's (`Window::cover_native_views`), kept with each element's prepaint records like its hitboxes, so a cached view reused from the last frame keeps covering the pages under its menus and popovers. Supersedes the 2026-11-29 app-side list, which a reused view never filled: the page showed again over the menu on every frame the view around it was not redrawn (#1692, Catch up over a Files page).
use gpui::{Bounds, IntoElement, Pixels, Styled, Window};

/// An invisible child that marks its parent's frame as covering any page under it. Put it in the
/// root of a piece drawn over the window's content (a menu panel, a dialog's backdrop).
pub(crate) fn page_cover() -> impl IntoElement {
    gpui::canvas(
        |bounds, window, _| {
            // Only the part a clip lets show covers anything (a menu clipped to its pane).
            let bounds = bounds.intersect(&window.content_mask().bounds);
            window.cover_native_views(bounds);
        },
        |_, _, _, _| {},
    )
    .absolute()
    // Without a corner it would be laid out below the parent's other children.
    .top_0()
    .left_0()
    .size_full()
}

/// Lets an in-window tooltip that has no room beside a page cover it (the rail's tooltips with
/// the sidebar collapsed beside a page; CDXC:Tooltips 2026-12-05 on gpui's `NativeViewCover`):
/// the page shows its picture under the tooltip while it is up.
pub(crate) fn install_tooltip_cover(cx: &mut gpui::App) {
    gpui::NativeViewCover::new(|bounds, window| window.cover_native_views(bounds)).install(cx);
}

/// A page's paint: whether a piece laid out this frame overlaps `page`.
pub(super) fn covered(page: Bounds<Pixels>, window: &Window) -> bool {
    window.native_view_covers().iter().any(|cover| {
        let overlap = cover.intersect(&page);
        overlap.size.width > Pixels::ZERO && overlap.size.height > Pixels::ZERO
    })
}
