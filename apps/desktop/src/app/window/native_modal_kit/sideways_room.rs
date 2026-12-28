//! What scrolls sideways under the pointer, for who would otherwise take a swipe to the side: Flow's
//! strip of panes (islands/page_swipe.rs) hears a swipe before the views in its panes do.

use std::cell::RefCell;
use std::rc::{Rc, Weak};

use gpui::{
    Hitbox, HitboxBehavior, IntoElement, ScrollEvent, ScrollHandle, Styled as _, Window, WindowId,
    canvas,
};

/// Less than this, in points, is no room: an edge is rarely reached to the last fraction.
const LEAST: f32 = 1.0;

struct Scroller {
    window: WindowId,
    hitbox: Hitbox,
    handle: ScrollHandle,
}

thread_local! {
    static ON_SCREEN: RefCell<Vec<Weak<Scroller>>> = const { RefCell::new(Vec::new()) };
}

/// Which ways something can still scroll.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct SidewaysRoom {
    pub(crate) to_start: bool,
    pub(crate) to_end: bool,
}

/// An invisible sibling laid over the sideways scroller `handle` tracks, inside a `relative()`
/// parent, by which `sideways_room` finds it.
///
/// A view drawn from its cache draws none of its elements again but keeps their listeners. So the
/// listener holds the scroller, and it is forgotten with the last frame it was in.
pub(crate) fn sideways_scroller(handle: &ScrollHandle) -> impl IntoElement + use<> {
    let handle = handle.clone();
    canvas(
        move |bounds, window, _| {
            Rc::new(Scroller {
                window: window.window_handle().window_id(),
                hitbox: window.insert_hitbox(bounds, HitboxBehavior::Normal),
                handle,
            })
        },
        |_, scroller, window, _| {
            ON_SCREEN.with_borrow_mut(|all| {
                all.retain(|other| other.strong_count() > 0);
                all.push(Rc::downgrade(&scroller));
            });
            window.on_mouse_event(move |_: &ScrollEvent, _, _, _| {
                let _in_this_frame = &scroller;
            });
        },
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
}

/// The room of the sideways scrollers under the pointer; `None` when there are none.
#[cfg_attr(ghostex_web, allow(dead_code))]
pub(crate) fn sideways_room(window: &Window) -> Option<SidewaysRoom> {
    let here = window.window_handle().window_id();
    ON_SCREEN.with_borrow(|all| {
        let under = all
            .iter()
            .filter_map(Weak::upgrade)
            .filter(|of| of.window == here && of.hitbox.should_handle_scroll(window));
        under.fold(None, |room: Option<SidewaysRoom>, scroller| {
            let room = room.unwrap_or_default();
            let gone = -scroller.handle.offset().x.as_f32();
            let most = scroller.handle.max_offset().x.as_f32();
            Some(SidewaysRoom {
                to_start: room.to_start || gone > LEAST,
                to_end: room.to_end || most - gone > LEAST,
            })
        })
    })
}
