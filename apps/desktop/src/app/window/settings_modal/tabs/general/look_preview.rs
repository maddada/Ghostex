//! The drawn preview of the Sidebar, Chat Box and Chat Transcript pages, beside the whole page:
//! its rows, the Power User Flags fold and the rows in it. While the page scrolls the preview stays
//! in view at the top of the page, then stops at the bottom of the column.
//!
//! CDXC:Settings 2026-12-10 DECISION:
//! Coordinator, for the user: "keep the drawn preview in view (sticky) while the Power User Flags fold scrolls on Sidebar/Chat Box/Chat Transcript pages". Most of those pages' rows are Power User Flags, so before this the fold's rows sat below the preview and scrolled it away; now the fold opens beside it and the preview follows the scroll.
//!
//! CDXC:Settings 2026-12-10 WHY:
//! GPUI has no `position: sticky`, so the preview is moved down by the scroll offset itself. The column's top in the page's own coordinates does not change with scrolling, so it is measured once a frame (`on_children_prepainted`) and the offset is worked out at render time from the scroll handle, which a wheel scroll has already moved: the preview never lags a frame behind.
use super::super::super::model::SettingsTabId;
use super::super::super::page::PageBlock;
use super::super::super::store::SettingsStore;
use gpui::{
    AnyElement, App, Bounds, Entity, IntoElement, ParentElement as _, Pixels, Styled as _, Window,
    div, px,
};
use gpui_component::{h_flex, v_flex};
use std::cell::Cell;
use std::rc::Rc;

/// The gap between the preview and the rows beside it.
const GAP: f32 = 16.0;
/// How far below the top of the scrolled page the preview stays.
const TOP: f32 = 12.0;
/// The gap between the page's blocks (`settings_page`).
const BLOCK_GAP: f32 = 24.0;

/// Where the preview's column was laid out last frame, in the page's own coordinates.
#[derive(Clone, Copy, Default)]
struct Measure {
    /// The column's top below the page's top, unscrolled.
    top: f32,
    /// The column's height (the rows beside the preview).
    column: f32,
    /// The preview's own height.
    preview: f32,
    known: bool,
}

/// The preview a page drew this frame, and where its column sat last frame.
#[derive(Default)]
pub(crate) struct LookPreview {
    pub(super) element: Option<AnyElement>,
    measure: Rc<Cell<Measure>>,
}

impl LookPreview {
    /// Puts `blocks` (the page's rows, its fold and the rows in it) beside the preview the page
    /// drew this frame, as one block anchored at `anchor`. Without a preview the blocks stay as
    /// they are.
    pub(super) fn wrap(
        &mut self,
        store: &Entity<SettingsStore>,
        tab: SettingsTabId,
        anchor: &str,
        blocks: Vec<PageBlock>,
        cx: &mut App,
    ) -> Vec<PageBlock> {
        let Some(preview) = self.element.take() else {
            return blocks;
        };
        if blocks.is_empty() {
            return blocks;
        }
        let handle = store.update(cx, |store, _| store.scroll_handle(tab));
        let scroll_top = (-f32::from(handle.offset().y)).max(0.0);
        let measure = self.measure.get();
        let shift = if measure.known {
            (scroll_top + TOP - measure.top)
                .min(measure.column - measure.preview)
                .max(0.0)
        } else {
            0.0
        };
        let mut first = true;
        let column = v_flex()
            .flex_1()
            .min_w_0()
            .children(blocks.into_iter().map(|block| {
                // The page's own spacing: 24px between blocks plus a section's 12px above it; the
                // first block's top is the row's.
                let above = if first {
                    0.0
                } else {
                    BLOCK_GAP + block.margin_top
                };
                first = false;
                div().w_full().mt(px(above)).child(block.element)
            }));
        let cell = self.measure.clone();
        let viewport_handle = handle.clone();
        let row = h_flex()
            .w_full()
            .items_start()
            .gap(px(GAP))
            .on_children_prepainted(
                move |bounds: Vec<Bounds<Pixels>>, _window: &mut Window, _cx: &mut App| {
                    let [preview, column] = bounds.as_slice() else {
                        return;
                    };
                    let viewport = viewport_handle.bounds();
                    let scrolled = (-f32::from(viewport_handle.offset().y)).max(0.0);
                    cell.set(Measure {
                        // The column is never moved, so its top is the row's.
                        top: f32::from(column.origin.y) - f32::from(viewport.origin.y) + scrolled,
                        column: f32::from(column.size.height),
                        preview: f32::from(preview.size.height),
                        known: true,
                    });
                },
            )
            .child(
                div()
                    .flex_shrink_0()
                    .relative()
                    .top(px(shift))
                    .child(preview),
            )
            .child(column);
        vec![PageBlock::section(
            anchor.to_string(),
            row.into_any_element(),
        )]
    }
}
