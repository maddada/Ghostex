//! The list of every Space the row's dots open (space_row_fit.rs `spaces_menu`, with the user's
//! decision): it stays open while its rows are dragged up and down into the user's own order.

use gpui::{
    AppContext as _, Bounds, DragMoveEvent, IntoElement, ParentElement, Pixels, Point, Render,
    Size, Styled, Window, div, px,
};
use gpui_component::scroll::ScrollbarMode;
use serde_json::{Value, json};

use super::{SidebarMenuOpener, SidebarMenuPanel};
use crate::GhostexGpuiApp;
use crate::app::helpers::{
    titlebar_popup_menu_background, titlebar_popup_menu_border_color,
    titlebar_popup_menu_foreground,
};

/// The key of a row that can be dragged: the id of its Space.
pub(crate) const DRAG_SPACE: &str = "dragSpace";
/// The tallest the list gets, before the zoom.
const SPACES_MENU_HEIGHT: f32 = 460.0;
/// Under the list's last row, before the zoom (panels.rs).
const LIST_PADDING: f32 = 6.0;
/// How near the list's end the pointer scrolls it, and by how much a move does.
const SCROLL_EDGE: f32 = 24.0;
const SCROLL_STEP: f32 = 10.0;

/// A Space's row on its way to another place in the list.
#[derive(Clone)]
pub(super) struct SpaceRowDrag {
    id: String,
    name: String,
    scale: f32,
}

impl Render for SpaceRowDrag {
    fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        let scale = self.scale;
        div()
            .px(px(10.0 * scale))
            .py(px(6.0 * scale))
            .rounded(px(6.0 * scale))
            .border_1()
            .border_color(titlebar_popup_menu_border_color())
            .bg(titlebar_popup_menu_background())
            .text_color(titlebar_popup_menu_foreground())
            .text_size(px(13.0 * scale))
            .child(self.name.clone())
    }
}

impl SidebarMenuPanel {
    /// When the scrollbar of the menu, drawn at `size`, shows: only while the rows scroll, like the
    /// agent picker's (new_thread_picker.rs), but always in a list of Spaces that has more of them.
    ///
    /// CDXC:Spaces 2026-12-30 DECISION:
    /// User: "when we open them the first time, we cannot see the scroll and that can confuse users so they think they don't have any more spaces Let's just add a scrollbar, turned on by default, on the new dropdown". A list that fits has no bar, and the other menus keep theirs.
    pub(super) fn scrollbar_mode(&self, size: Size<Pixels>, scale: f32) -> ScrollbarMode {
        let spaces = self.items.iter().any(|item| item[DRAG_SPACE].is_string());
        // Rounding the rows to whole pixels can leave the list a little short at some zooms; up to
        // the padding under its last row that hides nothing.
        let hidden = self.wanted_height(size.width, scale) - size.height;
        if spaces && hidden > px(LIST_PADDING * scale) {
            ScrollbarMode::Always
        } else {
            ScrollbarMode::Scrolling
        }
    }
}

impl GhostexGpuiApp {
    /// Hangs the list from the row's dots, which stand at `button`.
    pub(crate) fn show_native_spaces_menu(
        items: &Value,
        button: Option<Bounds<Pixels>>,
        trigger: Option<(String, Option<Point<Pixels>>)>,
        fallback: Point<Pixels>,
        scale: f32,
        window: &mut Window,
        cx: &mut gpui::App,
    ) {
        let button = button.unwrap_or_else(|| Bounds::new(fallback, Default::default()));
        let mut opener = SidebarMenuOpener::below(button)
            .from_button(button)
            .capped(SPACES_MENU_HEIGHT);
        if let Some((trigger, press)) = trigger {
            opener = opener.toggled_by(trigger, press);
        }
        Self::show_native_sidebar_menu_from(items, opener, scale, window, cx);
    }

    /// Makes `row` draggable when it is a Space's in a list nothing is typed into.
    pub(super) fn native_space_menu_row(
        &self,
        row: gpui::Stateful<gpui::Div>,
        panel_index: usize,
        panel: &SidebarMenuPanel,
        item: &Value,
        scale: f32,
        cx: &mut gpui::Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        use gpui::{InteractiveElement as _, StatefulInteractiveElement as _};
        let Some(id) = item[DRAG_SPACE].as_str().filter(|_| !panel.is_typed_into()) else {
            return row;
        };
        let line = panel
            .space_drop
            .as_ref()
            .filter(|(target, _)| target == id)
            .map(|(_, after)| *after);
        let drag = SpaceRowDrag {
            id: id.to_owned(),
            name: item["label"].as_str().unwrap_or_default().to_owned(),
            scale,
        };
        let target = id.to_owned();
        row.relative()
            .on_drag(drag, |drag, _, _, cx| cx.new(|_| drag.clone()))
            .on_drag_move::<SpaceRowDrag>(cx.listener(
                move |app, event: &DragMoveEvent<SpaceRowDrag>, _, cx| {
                    let pointer = event.event.position;
                    let menu = app.native_sidebar.menu.as_mut();
                    let Some(panel) = menu.and_then(|menu| menu.panels.get_mut(panel_index)) else {
                        return;
                    };
                    let list = panel.scroll.bounds();
                    if event.bounds.contains(&pointer) && list.contains(&pointer) {
                        let spot = (target.clone(), pointer.y > event.bounds.center().y);
                        if panel.space_drop.as_ref() != Some(&spot) {
                            panel.space_drop = Some(spot);
                            cx.notify();
                        }
                    } else if !list.contains(&pointer) && panel.space_drop.take().is_some() {
                        cx.notify();
                    }
                },
            ))
            .children(line.map(|after| {
                let line = div()
                    .absolute()
                    .left(px(6.0 * scale))
                    .right(px(6.0 * scale))
                    .h(px(2.0 * scale))
                    .rounded_full()
                    .bg(titlebar_popup_menu_foreground().opacity(0.6));
                if after { line.bottom_0() } else { line.top_0() }
            }))
    }

    /// The scrolling list itself: it takes the drop, and scrolls while a row is held near its end.
    pub(super) fn native_space_menu_list(
        &self,
        list: gpui::Stateful<gpui::Div>,
        panel_index: usize,
        scale: f32,
        cx: &mut gpui::Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        use gpui::InteractiveElement as _;
        list.on_drag_move::<SpaceRowDrag>(cx.listener(
            move |app, event: &DragMoveEvent<SpaceRowDrag>, _, cx| {
                let pointer = event.event.position;
                let menu = app.native_sidebar.menu.as_ref();
                let Some(panel) = menu.and_then(|menu| menu.panels.get(panel_index)) else {
                    return;
                };
                if !event.bounds.contains(&pointer) {
                    return;
                }
                let (edge, step) = (px(SCROLL_EDGE * scale), px(SCROLL_STEP * scale));
                let mut offset = panel.scroll.offset();
                if pointer.y < event.bounds.top() + edge {
                    offset.y = (offset.y + step).min(px(0.0));
                } else if pointer.y > event.bounds.bottom() - edge {
                    offset.y = (offset.y - step).max(-panel.scroll.max_offset().y);
                } else {
                    return;
                }
                panel.scroll.set_offset(offset);
                cx.notify();
            },
        ))
        .on_drop(cx.listener(move |app, drag: &SpaceRowDrag, _, cx| {
            let menu = app.native_sidebar.menu.as_mut();
            let Some(panel) = menu.and_then(|menu| menu.panels.get_mut(panel_index)) else {
                return;
            };
            let Some((target, after)) = panel.space_drop.take() else {
                return;
            };
            cx.notify();
            let Some(order) = panel.move_space_row(&drag.id, &target, after) else {
                return;
            };
            app.dispatch_native_sidebar_ui(
                json!({"type": "moveSpace", "spaceId": drag.id, "targetSpaceId": target,
                    "visibleSpaceIds": order, "position": if after { "after" } else { "before" }}),
                cx,
            );
        }))
    }
}
