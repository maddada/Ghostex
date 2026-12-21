//! A scrolling list's section whose header sticks to the top of the list while its rows scroll
//! under it, until the section's end pushes it up (CSS `position: sticky`, which GPUI lacks). The
//! header is the real header moved in prepaint, so its clicks, hover and hitbox move with it, and it
//! is drawn after the rows so it covers them. The GPUI web build compiles this file too.
//!
//! CDXC:Coordinators 2026-12-09 DECISION:
//! User, of the Inbox's "In progress 5" header: "please make this sticky to the top of inbox when i
//! scroll in it". Every Inbox section header (Pings, Statuses, In progress, Snoozed, Recent) sticks
//! on the chat box's fill; the phone's Inbox does the same (WorkCards.tsx).

use gpui::{
    AnyElement, App, Bounds, Element, GlobalElementId, InspectorElementId, IntoElement, LayoutId,
    Pixels, ScrollHandle, Window, point, px,
};

/// `header` over `body`, stuck to the top of the list that `scroll` tracks.
pub(super) fn sticky_section(
    header: AnyElement,
    body: Vec<AnyElement>,
    scroll: ScrollHandle,
    top_inset: Pixels,
) -> StickySection {
    StickySection {
        header,
        body,
        scroll,
        top_inset,
        header_layout: None,
        body_layouts: Vec::new(),
    }
}

pub(super) struct StickySection {
    header: AnyElement,
    body: Vec<AnyElement>,
    scroll: ScrollHandle,
    /// The list's own top padding: a stuck header stays where it sat at rest, below it.
    top_inset: Pixels,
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
        let room = (bounds.size.height - header_height).max(px(0.0));
        let lift = (self.scroll.bounds().top() + self.top_inset - bounds.top())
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
