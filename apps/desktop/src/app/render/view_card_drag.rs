//! The cards of `Open a view` (view_picker.rs): dragging one to another place, and the pin.
//!
//! CDXC:Workarea 2027-01-01 DECISION:
//! User, of the cards of `Open a view`: "right now i just see x button but i want pin to pin to the top bar and i want to drag to arrange any of these please". Any card can be dragged, Ghostex's own too, which supersedes that those can't be arranged (2026-12-31). Each group keeps its own cards: a letter moves with its view, and 1 to 9 stay with the places. The other cards make room while one is dragged. The pin is the one of New pane's menu, so only a pane in Ghostex Flow has it.

use std::rc::Rc;
use std::sync::Arc;

use gpui::{
    AnyElement, AppContext as _, Context, DragMoveEvent, InteractiveElement as _, IntoElement,
    MouseButton, ParentElement as _, Pixels, Point, Render, SharedString, Stateful,
    StatefulInteractiveElement as _, Styled as _, Window, div, prelude::FluentBuilder as _, px,
};

use super::view_picker::{ViewPickerCards, ViewPickerGroup, pane_choice_icon, pane_choice_label};
use crate::GhostexGpuiApp;
use crate::app::helpers::{
    titlebar_active_text_color, titlebar_button_hover_color, titlebar_icon_color,
    titlebar_popup_menu_background, titlebar_svg_icon, titlebar_tooltip,
};
use crate::app::islands::{set_view_pinned_in_settings, view_pinned};
use crate::app::model::{TitlebarMode, TitlebarModeSwitcherItem};
use crate::app::render::workarea_header::header_pins::header_pin_label;
use crate::app::window::settings_modal::tabs::extensions::ViewOrder;
use crate::shared_settings;

/// How near an end of the list a card has to be for the list to scroll, and how far each time.
const SCROLL_EDGE: f32 = 36.0;
const SCROLL_STEP: f32 = 12.0;

/// A card in the hand. `pane` is the picker it is of, as in `view_picker_key`.
#[derive(Clone)]
pub(super) struct ViewCardDrag {
    pub(super) mode: TitlebarMode,
    pub(super) pane: Option<u64>,
    pub(super) image: Option<Arc<gpui::Image>>,
    grab: Point<Pixels>,
}

impl Render for ViewCardDrag {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let icon = match &self.image {
            Some(image) => gpui::img(image.clone()).size(px(15.0)).into_any_element(),
            None => titlebar_svg_icon(pane_choice_icon(self.mode), 15.0, titlebar_icon_color())
                .into_any_element(),
        };
        // Under the pointer, wherever on the card it was taken.
        div()
            .pl((self.grab.x - px(24.0)).max(px(0.0)))
            .pt((self.grab.y - px(18.0)).max(px(0.0)))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .px(px(14.0))
                    .py(px(10.0))
                    .rounded(px(12.0))
                    .border_1()
                    .border_color(titlebar_button_hover_color())
                    .bg(gpui::Hsla::from(titlebar_popup_menu_background()).opacity(1.0))
                    .font_family(crate::ui_fonts::UI_FONT)
                    .text_size(px(13.0))
                    .text_color(titlebar_active_text_color())
                    .child(icon)
                    .child(pane_choice_label(self.mode)),
            )
    }
}

/// `items` with the card in the hand where it would land.
pub(super) fn with_dragged_card(
    items: &mut Vec<TitlebarModeSwitcherItem>,
    (mode, to): (TitlebarMode, usize),
) {
    if let Some(from) = items.iter().position(|item| item.mode == mode) {
        let item = items.remove(from);
        items.insert(to.min(items.len()), item);
    }
}

impl GhostexGpuiApp {
    /// Lets `card`, the one at `place` of its group, be taken, and others land in its place.
    pub(super) fn draggable_view_card(
        &self,
        card: Stateful<gpui::Div>,
        mode: TitlebarMode,
        place: usize,
        pane: Option<u64>,
        image: Option<Arc<gpui::Image>>,
        cards: &Rc<ViewPickerCards>,
        cx: &mut Context<Self>,
    ) -> Stateful<gpui::Div> {
        let held = cards.dragged.get().is_some_and(|(held, _)| held == mode);
        let drag = ViewCardDrag {
            mode,
            pane,
            image,
            grab: Point::default(),
        };
        let cards = cards.clone();
        card.when(held, |card| card.opacity(0.35))
            .on_drag(drag, |drag, grab, _, cx| {
                cx.new(|_| ViewCardDrag {
                    grab,
                    ..drag.clone()
                })
            })
            .on_drag_move::<ViewCardDrag>(cx.listener(
                move |_, event: &DragMoveEvent<ViewCardDrag>, _, cx| {
                    let pointer = event.event.position;
                    let drag = event.drag(cx);
                    let (held, from) = (drag.mode, drag.pane);
                    let over = from == pane
                        && event.bounds.contains(&pointer)
                        && cards.scroll.bounds().contains(&pointer);
                    let lands = ViewPickerGroup::of(held) == ViewPickerGroup::of(mode);
                    // Over a card of the other group it goes back to where it was.
                    if over && !lands && cards.dragged.take().is_some() {
                        cx.notify();
                    }
                    // Over itself it stays where it is, also once the others made room.
                    if over && lands && (held != mode || cards.dragged.get().is_none()) {
                        cards.dragged.set(Some((held, place)));
                        cards.armed.set(None);
                        cx.notify();
                    }
                },
            ))
    }

    /// The list of cards: it takes the drop, and scrolls while a card is held near its end.
    pub(super) fn view_card_list(
        &self,
        list: Stateful<gpui::Div>,
        pane: Option<u64>,
        cards: &Rc<ViewPickerCards>,
        cx: &mut Context<Self>,
    ) -> Stateful<gpui::Div> {
        let scrolled = cards.clone();
        let cards = cards.clone();
        list.on_drag_move::<ViewCardDrag>(cx.listener(
            move |_, event: &DragMoveEvent<ViewCardDrag>, _, cx| {
                let pointer = event.event.position;
                if !event.bounds.contains(&pointer) || event.drag(cx).pane != pane {
                    return;
                }
                let mut offset = scrolled.scroll.offset();
                if pointer.y < event.bounds.top() + px(SCROLL_EDGE) {
                    offset.y = (offset.y + px(SCROLL_STEP)).min(px(0.0));
                } else if pointer.y > event.bounds.bottom() - px(SCROLL_EDGE) {
                    offset.y = (offset.y - px(SCROLL_STEP)).max(-scrolled.scroll.max_offset().y);
                } else {
                    return;
                }
                scrolled.scroll.set_offset(offset);
                cx.notify();
            },
        ))
        .on_drop(cx.listener(move |app, drag: &ViewCardDrag, _, cx| {
            let landed = cards.dragged.take();
            if let Some((mode, to)) = landed
                && drag.pane == pane
                && drag.mode == mode
            {
                app.place_view_card(pane.is_some(), mode, to, cx);
            }
            cx.notify();
        }))
    }

    /// Saves that the card `mode` is the one at `to` of its group.
    fn place_view_card(
        &mut self,
        in_flow: bool,
        mode: TitlebarMode,
        to: usize,
        cx: &mut Context<Self>,
    ) {
        let mut items: Vec<_> = self.view_card_rows(in_flow).into_iter().flatten().collect();
        items.retain(|item| ViewPickerGroup::of(item.mode) == ViewPickerGroup::of(mode));
        with_dragged_card(&mut items, (mode, to));
        let shown: Vec<String> = items.iter().map(|item| item.mode.element_slug()).collect();
        let mut settings = shared_settings::shared_sidebar_settings_snapshot()
            .object()
            .clone();
        let (key, order) = ViewOrder::saved().reordered(&shown);
        settings.insert(key.to_string(), order);
        if let Err(error) = shared_settings::write_shared_sidebar_settings_object(settings) {
            log::error!("Open a view: could not save the order: {error:?}");
        }
        cx.notify();
    }

    /// The pin left of a card's x: whether its view is an icon in the top bar of every pane.
    pub(super) fn view_card_pin(
        &self,
        card: &str,
        mode: TitlebarMode,
        cards: &Rc<ViewPickerCards>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let pinned = view_pinned(mode);
        let shown = pinned || cards.chosen.get() == Some(mode);
        let label = header_pin_label(pinned, false);
        let icon = match pinned {
            true => "titlebar/pin-filled.svg",
            false => "titlebar/pin-outline.svg",
        };
        div()
            .id(SharedString::from(format!("{card}-pin")))
            .role(gpui::Role::Button)
            .aria_label(label)
            .absolute()
            .top(px(8.0))
            .right(px(32.0))
            .size(px(22.0))
            .rounded(px(4.0))
            .flex()
            .items_center()
            .justify_center()
            .hover(|pin| pin.bg(titlebar_button_hover_color()))
            // What is pinned can be seen without the pointer.
            .when(!shown, |pin| {
                pin.opacity(0.0)
                    .group_hover(SharedString::from(card.to_string()), |pin| pin.opacity(1.0))
            })
            .tooltip(move |window, cx| titlebar_tooltip(label, window, cx))
            // A press on it takes no card.
            .on_mouse_down(MouseButton::Left, |_, window, cx| {
                window.prevent_default();
                cx.stop_propagation();
            })
            .on_click(cx.listener(move |app, _, _, cx| {
                cx.stop_propagation();
                set_view_pinned_in_settings(mode, !pinned);
                app.refresh_new_pane_menu(cx);
                cx.notify();
            }))
            .child(titlebar_svg_icon(icon, 14.0, titlebar_icon_color()))
            .into_any_element()
    }
}
