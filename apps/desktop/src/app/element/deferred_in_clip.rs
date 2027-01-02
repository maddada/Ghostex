use gpui::{
    AnyElement, App, Bounds, Element, GlobalElementId, InspectorElementId, IntoElement, LayoutId,
    Pixels, Window,
};

/// `gpui::deferred` for a piece that belongs to a scrolling list: drawn over the rows after it, but
/// cut off at the list's edges like they are, so it never lies over what is above or below the
/// list once it is scrolled. Plain `deferred` draws outside every clip.
pub(crate) fn deferred_in_clip(child: impl IntoElement, priority: usize) -> DeferredInClip {
    DeferredInClip {
        child: Some(child.into_any_element()),
        priority,
    }
}

pub(crate) struct DeferredInClip {
    child: Option<AnyElement>,
    priority: usize,
}

impl Element for DeferredInClip {
    type RequestLayoutState = ();
    type PrepaintState = ();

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
        let layout = self
            .child
            .as_mut()
            .expect("laid out before it is drawn")
            .request_layout(window, cx);
        (layout, ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        _cx: &mut App,
    ) {
        if let Some(child) = self.child.take() {
            let offset = window.element_offset();
            let clip = window.content_mask();
            window.defer_draw(child, offset, self.priority, Some(clip));
        }
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        _prepaint: &mut Self::PrepaintState,
        _window: &mut Window,
        _cx: &mut App,
    ) {
    }
}

impl IntoElement for DeferredInClip {
    type Element = Self;

    fn into_element(self) -> Self::Element {
        self
    }
}
