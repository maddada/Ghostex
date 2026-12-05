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
//! CDXC:CefRuntime 2026-11-29 WHY:
//! The registry is the app's, not gpui's: markers are laid out in prepaint (overlays in the deferred pass, after every page's own prepaint) and pages read them in paint, which gpui runs only after all prepaint. A page's prepaint opens a new frame's list (`begin_frame`), a page's paint closes it (`covered`), and a marker after a closed list starts the next one, so no frame hook in gpui is needed.
use gpui::{Bounds, IntoElement, Pixels, Styled, Window, WindowId};
use std::cell::RefCell;
use std::collections::HashMap;

/// The pieces drawn over pages in one window this frame.
#[derive(Default)]
struct FrameCovers {
    /// A page already read this list, so the next marker or page prepaint starts a new frame's.
    read: bool,
    bounds: Vec<Bounds<Pixels>>,
}

/// More markers than any frame lays out: a window whose pages are gone stops reading its list,
/// which this keeps from growing.
const MAX_COVERS: usize = 64;

thread_local! {
    static COVERS: RefCell<HashMap<WindowId, FrameCovers>> = RefCell::new(HashMap::new());
}

fn with_covers<R>(window: &Window, f: impl FnOnce(&mut FrameCovers) -> R) -> R {
    let id = window.window_handle().window_id();
    COVERS.with(|covers| f(covers.borrow_mut().entry(id).or_default()))
}

/// An invisible child that marks its parent's frame as covering any page under it. Put it in the
/// root of a piece drawn over the window's content (a menu panel, a dialog's backdrop).
pub(crate) fn page_cover() -> impl IntoElement {
    gpui::canvas(
        |bounds, window, _| {
            // Only the part a clip lets show covers anything (a menu clipped to its pane).
            cover(bounds.intersect(&window.content_mask().bounds), window)
        },
        |_, _, _, _| {},
    )
    .absolute()
    .size_full()
}

/// Marks `bounds` (window coordinates) as drawn over any page under it this frame. Called from
/// prepaint, like the `page_cover()` marker.
fn cover(bounds: Bounds<Pixels>, window: &Window) {
    with_covers(window, |covers| {
        if covers.read || covers.bounds.len() >= MAX_COVERS {
            covers.read = false;
            covers.bounds.clear();
        }
        covers.bounds.push(bounds);
    })
}

/// Lets an in-window tooltip that has no room beside a page cover it (the rail's tooltips with
/// the sidebar collapsed beside a page; CDXC:Tooltips 2026-12-05 on gpui-component's
/// `TooltipNativeCover`): the page shows its picture under the tooltip while it is up.
pub(crate) fn install_tooltip_cover(cx: &mut gpui::App) {
    gpui_component::tooltip::TooltipNativeCover::new(|bounds, window| cover(bounds, window))
        .install(cx);
}

/// A page's prepaint: a list a page already read belonged to the last frame.
pub(super) fn begin_frame(window: &Window) {
    with_covers(window, |covers| {
        if covers.read {
            covers.read = false;
            covers.bounds.clear();
        }
    })
}

/// A page's paint: whether a piece laid out this frame overlaps `page`.
pub(super) fn covered(page: Bounds<Pixels>, window: &Window) -> bool {
    with_covers(window, |covers| {
        covers.read = true;
        covers.bounds.iter().any(|cover| {
            let overlap = cover.intersect(&page);
            overlap.size.width > Pixels::ZERO && overlap.size.height > Pixels::ZERO
        })
    })
}
