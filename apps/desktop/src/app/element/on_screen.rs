//! A row of a scrolled list that is built only while it is on screen. Off screen it is empty room of
//! the same height, so the list keeps its length and its scroll bar.
//!
//! CDXC:DesignSystem 2026-12-27 WHY: gpui builds, measures and paints every child of a scrolled
//! column on every frame of a scroll, also the ones far off screen, so a list of 160 rows cost several
//! frames of time for each one it showed. Whether a row is seen is decided where it is placed, not
//! from where it stood a frame ago: a list that changes or jumps never shows an empty row.

use std::cell::RefCell;
use std::rc::Rc;

use gpui::{
    AnyElement, App, Bounds, Element, ElementId, FocusHandle, GlobalElementId, InspectorElementId,
    IntoElement, LayoutId, Pixels, ScrollHandle, Style, WeakFocusHandle, Window, px, relative,
    size,
};

type Build = Box<dyn FnOnce(&mut Window, &mut App) -> AnyElement>;

/// How far past what is on screen rows are built, so Tab always finds the next one.
pub(super) const PAST: Pixels = px(72.0);

/// The scroll whose rows follow the keyboard, kept by the view that draws the list.
#[derive(Clone, Default)]
pub(crate) struct FollowsFocus(Rc<RefCell<Option<WeakFocusHandle>>>);

/// `build` makes the row, which is `height` high and as wide as its column.
pub(crate) fn on_screen(
    height: Pixels,
    build: impl FnOnce(&mut Window, &mut App) -> AnyElement + 'static,
) -> OnScreen {
    OnScreen {
        height,
        always: false,
        follows: None,
        build: Some(Box::new(build)),
    }
}

pub(crate) struct OnScreen {
    height: Pixels,
    always: bool,
    follows: Option<(ScrollHandle, FollowsFocus)>,
    build: Option<Build>,
}

impl OnScreen {
    /// Builds the row wherever it is, for one that has to know its own place.
    pub(crate) fn always(mut self, always: bool) -> Self {
        self.always = always;
        self
    }

    /// Scrolls the list to the row when the keyboard goes into it.
    pub(crate) fn follows_focus(mut self, scroll: &ScrollHandle, follows: &FollowsFocus) -> Self {
        self.follows = Some((scroll.clone(), follows.clone()));
        self
    }
}

/// Scrolls the list to `row` when the keyboard went into it.
pub(super) fn follow_focus(
    scroll: &ScrollHandle,
    follows: &FollowsFocus,
    focus: &FocusHandle,
    row: Bounds<Pixels>,
    window: &Window,
) {
    if !window.last_input_was_keyboard() {
        return;
    }
    let before = follows.0.replace(Some(focus.downgrade()));
    if before.is_some_and(|before| before == *focus) {
        return;
    }
    let view = scroll.bounds();
    let mut offset = scroll.offset();
    if row.top() < view.top() {
        offset.y += view.top() - row.top();
    } else if row.bottom() > view.bottom() {
        offset.y -= row.bottom() - view.bottom();
    } else {
        return;
    }
    offset.y = offset.y.clamp(-scroll.max_offset().y, px(0.0));
    scroll.set_offset(offset);
    window.request_animation_frame();
}

impl IntoElement for OnScreen {
    type Element = Self;

    fn into_element(self) -> Self {
        self
    }
}

impl Element for OnScreen {
    type RequestLayoutState = ();
    /// The row, while it is on screen.
    type PrepaintState = Option<AnyElement>;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        let style = Style {
            size: size(relative(1.0).into(), self.height.into()),
            flex_shrink: 0.0,
            ..Default::default()
        };
        (window.request_layout(style, None, cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> Option<AnyElement> {
        let seen = window.content_mask().bounds;
        let near = bounds.bottom() + PAST > seen.top() && bounds.top() - PAST < seen.bottom();
        if !near && !self.always {
            return None;
        }
        let mut row = (self.build.take()?)(window, cx);
        row.layout_as_root(bounds.size.into(), window, cx);
        let focus = row.prepaint_at(bounds.origin, window, cx);
        if let (Some(focus), Some((scroll, follows))) = (focus, &self.follows) {
            follow_focus(scroll, follows, &focus, bounds, window);
        }
        Some(row)
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        row: &mut Option<AnyElement>,
        window: &mut Window,
        cx: &mut App,
    ) {
        if let Some(row) = row {
            row.paint(window, cx);
        }
    }
}
