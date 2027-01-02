//! A scrolling list's section whose header sticks to the top of the list while its rows scroll
//! under it, until the section's end pushes it up (CSS `position: sticky`, which GPUI lacks). The
//! header is the real header moved in prepaint, so its clicks, hover and hitbox move with it, and it
//! is drawn after the rows so it covers them. The GPUI web build compiles this file too.
//!
//! CDXC:Coordinators 2026-12-09 DECISION:
//! User, of the Inbox's "In progress 5" header: "please make this sticky to the top of inbox when i
//! scroll in it". Every Inbox section header (Pings, Statuses, In progress, Snoozed, Recent) sticks
//! on the chat box's fill; the phone's Inbox does the same (WorkCards.tsx).
//!
//! CDXC:Inbox 2026-12-31 DECISION:
//! User, of the phone's Inbox at its end, where the titles below had pushed "Review" half out: "see how it's cutting off review when I scroll", "When I reach the bottom in this case, I think we need to fix it so it doesn't keep scrolling me." The list never ends with a header half pushed out: under its rows it gets just the room for that section to leave whole (`StickyEnd`). The phone: apps/mobile/app/src/chat/native/cards/dockEnd.ts.

use std::{cell::RefCell, rc::Rc};

use gpui::{
    AnyElement, App, Bounds, Element, GlobalElementId, InspectorElementId, IntoElement, LayoutId,
    Pixels, ScrollHandle, Styled as _, Window, canvas, point, px,
};

/// Where a section's header starts to be pushed out, and where it is gone, in the window as laid out
/// in this frame.
type Leaves = (f32, f32);

/// Layouts come rounded to the screen's pixels.
const ROUNDING: f32 = 0.5;

/// The room to add under a list that scrolls, whose top edge stands at `end` once it is scrolled to
/// its end. `end` and the sections are measured from the same place, wherever that is.
fn room_at_end(end: f32, sections: &[Leaves]) -> f32 {
    sections
        .iter()
        .find(|(pushed, gone)| end > pushed + ROUNDING && end < gone - ROUNDING)
        .map_or(0.0, |(_, gone)| gone - end)
}

/// The end of one list of sticky sections, kept between frames.
#[derive(Clone, Default)]
pub(in crate::app::native_chat) struct StickyEnd(Rc<RefCell<EndState>>);

#[derive(Default)]
struct EndState {
    sections: Vec<Leaves>,
    room: f32,
    /// The list stood at its end when the room there grew, and goes on into it.
    follows: bool,
}

impl EndState {
    /// Takes in the `room` the end needs while `drawn` of it is laid out, and says where the list
    /// scrolled to `at` of `most` goes, or `None` to stay. A fold shortens the list first, so it
    /// ends up at its last row, and the room comes a frame later. Until the room is laid out GPUI
    /// may hold the list to its old end again, so the move counts only once the list is there.
    fn settle(&mut self, room: f32, drawn: f32, at: f32, most: f32) -> Option<f32> {
        self.room = room;
        // At its top it was never scrolled, even if its end is less than a pixel away.
        let at_end = at > ROUNDING && at > most - 1.0;
        let more = room - drawn;
        if more > ROUNDING {
            self.follows |= at_end;
            return self.follows.then_some(most + more);
        }
        let goes_on = self.follows && !at_end && room > 0.0;
        self.follows = goes_on;
        goes_on.then_some(most)
    }
}

impl StickyEnd {
    /// The user scrolls the list: it stays where they take it.
    pub(super) fn scrolled_by_hand(&self) {
        self.0.borrow_mut().follows = false;
    }

    /// Goes under the list's last row, with `padding` the list's own under that. The sections
    /// before it say where they are as they are laid out, so a change of the room is drawn one
    /// frame later.
    pub(super) fn element(&self, scroll: &ScrollHandle, padding: f32) -> AnyElement {
        let (state, scroll) = (self.0.clone(), scroll.clone());
        let drawn = state.borrow().room;
        canvas(
            move |bounds, window, _| {
                let mut state = state.borrow_mut();
                let sections = std::mem::take(&mut state.sections);
                // Never by the scroll's offset: what scrolls the list in this same prepaint
                // (opened_into_view.rs) has already moved it on, while the bounds have not.
                let scrolls = scroll.max_offset().y.as_f32() - drawn > ROUNDING;
                let end = (bounds.top() - scroll.bounds().size.height).as_f32() + padding;
                let room = if scrolls {
                    room_at_end(end, &sections)
                } else {
                    0.0
                };
                let room = match (room - drawn).abs() > ROUNDING {
                    true => room,
                    false => drawn,
                };
                let (offset, most) = (scroll.offset(), scroll.max_offset().y.as_f32());
                let goes_to = state.settle(room, drawn, -offset.y.as_f32(), most);
                if let Some(at) = goes_to {
                    scroll.set_offset(point(offset.x, px(-at)));
                }
                if room != drawn || goes_to.is_some() {
                    window.request_animation_frame();
                }
            },
            |_, _, _, _| {},
        )
        .w_full()
        .h(px(drawn))
        .flex_shrink_0()
        .into_any_element()
    }
}

/// `header` over `body`, stuck to the top of the list that `scroll` tracks.
pub(super) fn sticky_section(
    header: AnyElement,
    body: Vec<AnyElement>,
    scroll: ScrollHandle,
    end: StickyEnd,
) -> StickySection {
    StickySection {
        header,
        body,
        scroll,
        end,
        header_layout: None,
        body_layouts: Vec::new(),
    }
}

pub(super) struct StickySection {
    header: AnyElement,
    body: Vec<AnyElement>,
    scroll: ScrollHandle,
    end: StickyEnd,
    header_layout: Option<LayoutId>,
    body_layouts: Vec<LayoutId>,
}

impl IntoElement for StickySection {
    type Element = Self;

    fn into_element(self) -> Self::Element {
        self
    }
}

impl Element for StickySection {
    type RequestLayoutState = ();
    type PrepaintState = (Vec<bool>, Option<gpui::ContentMask<Pixels>>);

    fn id(&self) -> Option<gpui::ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        let header = self.header.request_layout(window, cx);
        self.header_layout = Some(header);
        self.body_layouts.clear();
        self.body_layouts.reserve(self.body.len());
        let mut children = Vec::with_capacity(self.body.len() + 1);
        children.push(header);
        for row in &mut self.body {
            let layout = row.request_layout(window, cx);
            self.body_layouts.push(layout);
            children.push(layout);
        }
        let mut style = gpui::Style {
            display: gpui::Display::Flex,
            flex_direction: gpui::FlexDirection::Column,
            ..Default::default()
        };
        style.size.width = gpui::relative(1.0).into();
        (window.request_layout(style, children, cx), ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let header_height = self
            .header_layout
            .map_or(px(0.0), |id| window.layout_bounds(id).size.height);
        let gone = bounds.bottom();
        (self.end.0.borrow_mut().sections).push(((gone - header_height).as_f32(), gone.as_f32()));
        let room = (bounds.size.height - header_height).max(px(0.0));
        let lift = (self.scroll.bounds().top() - bounds.top())
            .max(px(0.0))
            .min(room);
        // CDXC:Coordinators 2026-12-10 WHY: the header has no fill of its own (the user's
        // "make them like the items below them"), so the rows are clipped below the stuck header
        // instead of being covered; otherwise they show through it while the list scrolls.
        let rows_mask = (lift > px(0.0)).then(|| {
            let mut clip = window.content_mask().bounds;
            let top = bounds.top() + lift + header_height;
            let bottom = clip.bottom();
            clip.origin.y = top.max(clip.origin.y);
            clip.size.height = (bottom - clip.origin.y).max(px(0.0));
            gpui::ContentMask { bounds: clip }
        });
        let visible = window.with_content_mask(rows_mask.clone(), |window| {
            let mask = window.content_mask().bounds;
            let mut visible = Vec::with_capacity(self.body.len());
            for (row, layout_id) in self.body.iter_mut().zip(self.body_layouts.iter().copied()) {
                // `layout_bounds` already carries the scroll's element offset; adding it again
                // judged rows of a scrolled Inbox off screen and left their sections blank.
                let row_bounds = window.layout_bounds(layout_id);
                let in_view =
                    row_bounds.bottom() >= mask.top() && row_bounds.top() <= mask.bottom();
                visible.push(in_view);
                if in_view {
                    row.prepaint(window, cx);
                }
            }
            visible
        });
        window.with_element_offset(point(px(0.0), lift), |window| {
            self.header.prepaint(window, cx)
        });
        (visible, rows_mask)
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: Bounds<Pixels>,
        _request_layout: &mut (),
        (visible, rows_mask): &mut (Vec<bool>, Option<gpui::ContentMask<Pixels>>),
        window: &mut Window,
        cx: &mut App,
    ) {
        window.with_content_mask(rows_mask.clone(), |window| {
            for (row, &in_view) in self.body.iter_mut().zip(visible.iter()) {
                if in_view {
                    row.paint(window, cx);
                }
            }
        });
        self.header.paint(window, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Sections one after the other, each a header `title` tall over its rows (0: folded).
    fn list(title: f32, rows: &[f32]) -> (Vec<Leaves>, f32) {
        let mut y = 4.0;
        let mut sections = Vec::new();
        for height in rows {
            y += title + height;
            sections.push((y - title, y));
        }
        (sections, y + 4.0)
    }

    #[test]
    fn the_list_never_ends_with_a_header_half_pushed_out() {
        for title in [21.0, 42.0, 63.0] {
            for rows in [0.0, 30.0, 420.0, 4200.0] {
                for open in 0..6 {
                    let heights: Vec<f32> = (0..6)
                        .map(|at| if at == open { rows } else { 0.0 })
                        .collect();
                    let (sections, content) = list(title, &heights);
                    for view in (40..900).step_by(7) {
                        let end = content - view as f32;
                        if end <= 0.0 {
                            continue;
                        }
                        let room = room_at_end(end, &sections);
                        assert!((0.0..title).contains(&room));
                        let end = end + room;
                        let cut = (sections.iter())
                            .any(|(pushed, gone)| end > pushed + ROUNDING && end < gone - ROUNDING);
                        assert!(!cut, "{title} {rows} {open} {view}");
                    }
                }
            }
        }
    }

    #[test]
    fn a_list_that_ends_with_its_header_whole_gets_no_room() {
        let (sections, _) = list(42.0, &[84.0, 0.0, 0.0]);
        assert_eq!(room_at_end(80.0, &sections), 0.0);
        // Half of the first header is out: the room that takes it away whole.
        assert_eq!(room_at_end(109.0, &sections), 21.0);
        assert_eq!(room_at_end(100.0, &[]), 0.0);
    }

    /// Pings with one row, Review folding, Finished with two rows, in a list `view` tall that stands
    /// at its end. Each frame draws the room the frame before found and holds the list to its end;
    /// `again` holds it there once more before the room is laid out. Says where the list ends up,
    /// where Pings is gone, and how much of Pings showed on the way.
    fn fold(view: f32, again: bool) -> (f32, f32, f32) {
        let mut state = EndState::default();
        let (mut at, mut dip) = (f32::MAX, 0.0_f32);
        for frame in 0..45 {
            let drawn = state.room;
            let review = 420.0 * (1.0 - frame as f32 / 30.0).max(0.0).powi(3);
            let (sections, content) = list(36.0, &[34.0, review, 140.0]);
            let end = content - view;
            let most = end + drawn;
            for _ in 0..if again { 2 } else { 1 } {
                at = at.min(most);
                dip = dip.max(sections[0].1 - at);
                let room = room_at_end(end, &sections);
                at = state.settle(room, drawn, at, most).unwrap_or(at);
            }
            if again {
                at = at.min(most);
            }
        }
        assert!(!state.follows);
        (at, list(36.0, &[34.0, 0.0, 140.0]).0[0].1, dip)
    }

    #[test]
    fn a_list_folded_at_its_very_end_goes_on_until_the_next_header_is_whole() {
        for view in [222.0, 232.0, 240.0, 248.0] {
            for again in [false, true] {
                let (at, gone, dip) = fold(view, again);
                assert!((at - gone).abs() < 1.0, "{view} {again}: {at} of {gone}");
                // A frame's step of the fold or, held back, at most the room itself.
                assert!(
                    dip < if again { 36.0 } else { 8.0 },
                    "{view} {again}: {dip}"
                );
            }
        }
    }

    #[test]
    fn a_list_goes_on_only_from_its_end() {
        // Someone reading further up stays, and so does a list whose room gets smaller.
        assert_eq!(EndState::default().settle(12.0, 0.0, 80.0, 100.0), None);
        assert_eq!(EndState::default().settle(0.0, 12.0, 100.0, 100.0), None);
        // At its top, overflowing by less than a pixel: nobody scrolled it.
        assert_eq!(EndState::default().settle(35.0, 0.0, 0.0, 0.67), None);
        // Scrolled by hand before the room is there.
        let end = StickyEnd::default();
        assert_eq!(
            end.0.borrow_mut().settle(12.0, 0.0, 100.0, 100.0),
            Some(112.0)
        );
        end.scrolled_by_hand();
        assert_eq!(end.0.borrow_mut().settle(12.0, 12.0, 60.0, 112.0), None);
    }

    #[test]
    fn the_room_is_the_same_wherever_the_list_is_scrolled_to() {
        let (sections, _) = list(42.0, &[84.0, 0.0, 0.0]);
        for moved in [-3000.0, -109.0, -17.0, 0.0, 260.0] {
            let sections: Vec<Leaves> = (sections.iter())
                .map(|(pushed, gone)| (pushed + moved, gone + moved))
                .collect();
            assert_eq!(room_at_end(109.0 + moved, &sections), 21.0);
            assert_eq!(room_at_end(80.0 + moved, &sections), 0.0);
        }
    }
}
