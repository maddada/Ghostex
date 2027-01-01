//! How wide the tabs of a strip are: all the same, as in Chrome (the decision is on
//! `WORKAREA_VIEW_TAB_WIDTH`). Every tab strip of the app asks here.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use gpui::{App, ParentElement, Pixels, ScrollHandle, Styled, px};
use gpui_component::ElementExt as _;

use crate::app::consts::{
    WORKAREA_VIEW_TAB_GAP, WORKAREA_VIEW_TAB_LEAST_WIDTH, WORKAREA_VIEW_TAB_WIDTH,
};

/// How wide each of `count` tabs is in `room` points.
pub(crate) fn even_tab_width(room: f32, count: usize) -> f32 {
    let each = (room + WORKAREA_VIEW_TAB_GAP) / count.max(1) as f32 - WORKAREA_VIEW_TAB_GAP;
    each.clamp(WORKAREA_VIEW_TAB_LEAST_WIDTH, WORKAREA_VIEW_TAB_WIDTH)
}

/// The widths as they were when the mouse closed a tab.
#[derive(Clone, Copy)]
struct Held {
    width: f32,
    count: usize,
    /// It was the last tab: the others grow into its place, which brings the next close button
    /// under the pointer.
    last: bool,
}

/// One strip's widths, kept from frame to frame.
#[derive(Clone, Default)]
pub(crate) struct TabStrip(Rc<Drawn>);

#[derive(Default)]
struct Drawn {
    width: Cell<f32>,
    count: Cell<usize>,
    held: Cell<Option<Held>>,
    /// How wide the row that holds the tabs was last drawn.
    room: Cell<f32>,
}

impl TabStrip {
    /// Call before the tabs are drawn, with how many there are apart from the pinned ones.
    pub(crate) fn begin(&self, count: usize) {
        self.0.count.set(count);
        // Another tab opened, so there is nothing to wait for any more.
        if self.0.held.get().is_some_and(|held| count > held.count) {
            self.0.held.set(None);
        }
    }

    /// The width every tab keeps for now, after the mouse closed one.
    pub(crate) fn held_width(&self) -> Option<f32> {
        let held = self.0.held.get()?;
        let count = self.0.count.get();
        if !held.last || count == held.count {
            return Some(held.width);
        }
        let run = (held.width + WORKAREA_VIEW_TAB_GAP) * held.count as f32 - WORKAREA_VIEW_TAB_GAP;
        Some(even_tab_width(run, count))
    }

    /// The mouse closes one of the tabs: they keep their width until the pointer leaves the strip.
    pub(crate) fn closing(&self, last: bool) {
        let width = self.0.width.get();
        if width > 0.0 {
            let count = self.0.count.get();
            self.0.held.set(Some(Held { width, count, last }));
        }
    }

    /// The pointer left the strip. Returns whether the tabs get another width by that.
    pub(crate) fn left(&self) -> bool {
        self.0.held.take().is_some()
    }

    /// How wide a tab was last drawn.
    pub(crate) fn drawn_width(&self) -> f32 {
        let width = self.0.width.get();
        if width > 0.0 {
            width
        } else {
            WORKAREA_VIEW_TAB_WIDTH
        }
    }

    pub(crate) fn drew(&self, width: f32) {
        self.0.width.set(width);
    }

    /// Notes the width `tab` is drawn with. `border` is how thick its border is.
    pub(crate) fn measured<E: ParentElement>(&self, tab: E, border: f32) -> E {
        let strip = self.clone();
        tab.on_prepaint(move |bounds, _, _| strip.drew(bounds.size.width.as_f32() + 2.0 * border))
    }

    /// Gives `tab` the width all tabs of the strip have. The strip's row shrinks with its parent
    /// and scrolls sideways.
    pub(crate) fn sized<E: Styled + ParentElement>(&self, tab: E, border: f32) -> E {
        let tab = match self.held_width() {
            Some(width) => tab.flex_none().w(px(width)),
            None => tab
                .w(px(WORKAREA_VIEW_TAB_WIDTH))
                .flex_shrink(1.0)
                .min_w(px(WORKAREA_VIEW_TAB_LEAST_WIDTH)),
        };
        self.measured(tab, border)
    }

    /// Scrolls to the shown tab when the row that holds the tabs gets another width, so a narrower
    /// panel still shows that tab whole, with its close button.
    pub(crate) fn keeping_in_view<E: ParentElement>(
        &self,
        row: E,
        scroll: &ScrollHandle,
        shown: Option<usize>,
    ) -> E {
        let (strip, scroll) = (self.clone(), scroll.clone());
        row.on_prepaint(move |bounds, window, _| {
            let room = bounds.size.width.as_f32();
            let before = strip.0.room.replace(room);
            let changed = (room - before).abs() > 0.5;
            if let Some(shown) = shown.filter(|_| changed && strip.held_width().is_none()) {
                // GPUI scrolls by how wide the strip was in the frame before.
                let scroll = scroll.clone();
                window.on_next_frame(move |window, _| {
                    scroll.scroll_to_item(shown);
                    window.refresh();
                });
            }
        })
    }

    /// Whether `title` is cut in a tab that has `others` points for everything else.
    pub(crate) fn cuts(&self, title: &str, size: f32, others: f32, cx: &App) -> bool {
        title_width(title, px(size), cx).as_f32() > self.drawn_width() - others
    }
}

/// About how wide a line of the app's own font is.
pub(crate) fn title_width(title: &str, size: Pixels, cx: &App) -> Pixels {
    let text = cx.text_system();
    let font = text.resolve_font(&gpui::font(crate::ui_fonts::UI_FONT));
    title
        .chars()
        .map(|letter| match text.advance(font, size, letter) {
            Ok(advance) if advance.width > px(0.0) => advance.width,
            // Another font draws it.
            _ => size,
        })
        .fold(px(0.0), |sum, width| sum + width)
}

/// The strips of the window, by name.
#[derive(Default)]
pub(crate) struct TabStrips(RefCell<HashMap<String, TabStrip>>);

impl TabStrips {
    pub(crate) fn get(&self, name: &str) -> TabStrip {
        if let Some(strip) = self.0.borrow().get(name) {
            return strip.clone();
        }
        let strip = TabStrip::default();
        self.0.borrow_mut().insert(name.to_string(), strip.clone());
        strip
    }
}
