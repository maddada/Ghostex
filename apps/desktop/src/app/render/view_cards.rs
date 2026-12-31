//! The cards of `Open a view` (view_picker.rs): the x that turns a view off, and the keyboard.
//!
//! CDXC:Workarea 2026-12-28 DECISION:
//! User, of the cards of `Open a view`: "when i hover on those view cards show an x button on the top right of each one that if i click twice u disable it (2nd click to confirm, like we have in rail's menu". It is that x (native_sidebar/menus/turn_off.rs): red after the first click, and the second counts from 200 ms on. Chat has none, so a pane always has something to open. The arrow keys go from card to card, Enter opens one, and Delete and then Enter turn it off.

use std::rc::Rc;

use ghostex_gx_core::confirm_in_place::{CONFIRM_IN_PLACE_TIMEOUT, ConfirmPress, confirm_press};
use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement as _, MouseButton,
    StatefulInteractiveElement as _, Styled as _, Window, px,
};
use web_time::Instant;

use super::view_picker::{ViewPickerCards, pane_choice_label};
use crate::GhostexGpuiApp;
use crate::app::helpers::{titlebar_button_hover_color, titlebar_icon_color, titlebar_tooltip};
use crate::app::model::{TitlebarMode, TitlebarModeSwitcherItem};
use crate::app::native_sidebar::menus::{turn_off_name, turn_off_x};
use crate::app::workarea::view_switch::{ViewSwitch, view_turn_off_hint};

/// The card that `key` leads to from `chosen`.
fn next_card(
    rows: &[Vec<TitlebarModeSwitcherItem>],
    chosen: Option<TitlebarMode>,
    key: &str,
) -> Option<TitlebarMode> {
    let cards: Vec<TitlebarMode> = rows.iter().flatten().map(|item| item.mode).collect();
    let at = |mode| {
        let row_of =
            |row: &Vec<TitlebarModeSwitcherItem>| row.iter().position(|it| it.mode == mode);
        let mut rows = rows.iter().enumerate();
        rows.find_map(|(at, row)| Some((at, row_of(row)?)))
    };
    let Some((mode, (row, column))) = chosen.and_then(|mode| Some((mode, at(mode)?))) else {
        return match key {
            "up" | "left" | "end" => cards.last().copied(),
            _ => cards.first().copied(),
        };
    };
    let below = |row: usize| {
        let row = rows.get(row)?;
        Some(row.get(column).or(row.last())?.mode)
    };
    let place = cards.iter().position(|card| *card == mode)?;
    let next = match key {
        "home" => cards.first().copied(),
        "end" => cards.last().copied(),
        "left" => place.checked_sub(1).map(|place| cards[place]),
        "right" => cards.get(place + 1).copied(),
        "up" => row.checked_sub(1).and_then(below),
        _ => below(row + 1),
    };
    next.or(chosen)
}

impl GhostexGpuiApp {
    /// The x at the top right of the card `card`, when its view can be turned off.
    pub(super) fn view_card_x(
        &self,
        card: &str,
        mode: TitlebarMode,
        in_flow: bool,
        cards: &Rc<ViewPickerCards>,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        ViewSwitch::of(mode)?;
        let armed = cards.armed.get().is_some_and(|(armed, _)| armed == mode);
        let lit = cards.chosen.get() == Some(mode);
        let name = turn_off_name(&pane_choice_label(mode), armed);
        let hint = ghostex_i18n::tr(view_turn_off_hint(mode));
        let colors = (
            titlebar_icon_color().into(),
            titlebar_button_hover_color().into(),
        );
        let cards = cards.clone();
        let id = format!("{card}-off");
        let x = turn_off_x(id, name, (lit, armed), card.to_string(), colors, 1.0)
            .absolute()
            .top(px(8.0))
            .right(px(8.0))
            .tooltip(move |window, cx| titlebar_tooltip(hint, window, cx))
            // The card opens its view as a press goes down on it.
            .on_mouse_down(MouseButton::Left, |_, window, cx| {
                window.prevent_default();
                cx.stop_propagation();
            })
            .on_click(cx.listener(move |app, _, _, cx| {
                cx.stop_propagation();
                app.press_view_card_x(mode, in_flow, false, &cards, cx);
            }));
        Some(x.into_any_element())
    }

    fn view_card_rows(&mut self, in_flow: bool) -> Vec<Vec<TitlebarModeSwitcherItem>> {
        if in_flow {
            // What a project offers is asked for the strip's.
            self.in_view_scope(Some(&Default::default()), |app| app.view_picker_rows(true))
        } else {
            self.view_picker_rows(false)
        }
    }

    /// A press on the x of a card. `keyboard`: Delete, which only ever turns it red; Enter answers.
    fn press_view_card_x(
        &mut self,
        mode: TitlebarMode,
        in_flow: bool,
        keyboard: bool,
        cards: &Rc<ViewPickerCards>,
        cx: &mut Context<Self>,
    ) {
        if ViewSwitch::of(mode).is_none() {
            return;
        }
        let armed = cards.armed.get().filter(|(armed, _)| *armed == mode);
        if keyboard && armed.is_some() {
            return;
        }
        match confirm_press(armed.map(|(_, at)| at.elapsed())) {
            ConfirmPress::Arm => {
                let arming = Some((mode, Instant::now()));
                cards.armed.set(arming);
                let cards = cards.clone();
                cx.spawn(async move |app, cx| {
                    let timer = cx.background_executor().timer(CONFIRM_IN_PLACE_TIMEOUT);
                    timer.await;
                    let _ = app.update(cx, |app, cx| {
                        if cards.armed.get() == arming {
                            app.stand_view_card_down(&cards, cx);
                        }
                    });
                })
                .detach();
            }
            ConfirmPress::Ignore => {}
            ConfirmPress::Run => {
                cards.armed.set(None);
                let listed = self.view_card_rows(in_flow).into_iter().flatten();
                let place = listed.map(|item| item.mode).position(|it| it == mode);
                let height = cards.least_height.get().max(cards.height.get());
                cards.least_height.set(height);
                self.turn_view_off(mode, cx);
                if cards.chosen.get() == Some(mode) {
                    let rows = self.view_card_rows(in_flow);
                    let left: Vec<_> = rows.iter().flatten().map(|item| item.mode).collect();
                    let next = place.and_then(|place| left.get(place)).or(left.last());
                    cards.chosen.set(next.copied());
                }
            }
        }
        cx.notify();
    }

    /// The red x of these cards waits no longer.
    pub(super) fn stand_view_card_down(
        &mut self,
        cards: &Rc<ViewPickerCards>,
        cx: &mut Context<Self>,
    ) {
        if cards.armed.take().is_some() {
            cx.notify();
        }
    }

    /// A key pressed in a picker: `pane` is the one of a pane in Ghostex Flow, else it is the view
    /// panel's. Returns whether it was one of its keys.
    pub(crate) fn view_picker_key(
        &mut self,
        pane: Option<u64>,
        key: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let in_flow = pane.is_some();
        let cards = match pane {
            Some(pane) => self.island_view_cards(ghostex_islands_core::ContentId(pane), cx),
            None => Some(self.view_picker_cards.clone()),
        };
        let Some(cards) = cards else {
            return false;
        };
        let chosen = cards.chosen.get();
        let armed = cards.armed.get().map(|(mode, _)| mode);
        match key {
            "left" | "right" | "up" | "down" | "home" | "end" => {
                let rows = self.view_card_rows(in_flow);
                cards.armed.set(None);
                cards.chosen.set(next_card(&rows, chosen, key));
                cards.reveal.set(true);
                cx.notify();
            }
            "enter" if armed.is_some() && armed == chosen => {
                if let Some(mode) = armed {
                    self.press_view_card_x(mode, in_flow, false, &cards, cx);
                }
            }
            "enter" => {
                let rows = self.view_card_rows(in_flow);
                let mut listed = rows.iter().flatten();
                let item = listed.find(|item| Some(item.mode) == chosen);
                let Some(item) = item else {
                    return false;
                };
                if item.is_available {
                    self.open_view_card(pane, item.mode, window, cx);
                }
            }
            "delete" | "backspace" => {
                let Some(mode) = chosen else {
                    return false;
                };
                self.press_view_card_x(mode, in_flow, true, &cards, cx);
            }
            // First the red x, then the mark.
            "escape" if armed.is_some() => self.stand_view_card_down(&cards, cx),
            "escape" if chosen.is_some() => {
                cards.chosen.set(None);
                cx.notify();
            }
            _ => {
                let mode = if in_flow {
                    self.in_view_scope(Some(&Default::default()), |app| {
                        app.view_picker_mode_for_key(true, key)
                    })
                } else {
                    self.view_picker_mode_for_key(false, key)
                };
                let Some(mode) = mode else {
                    return false;
                };
                self.open_view_card(pane, mode, window, cx);
            }
        }
        true
    }
}
