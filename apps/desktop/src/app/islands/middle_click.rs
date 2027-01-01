//! The middle button on a pane's bar.
//!
//! CDXC:Islands 2026-12-27 DECISION:
//! User: "make middle click on the titlebar of pane in flow mode close that pane". So it does what the pane's own Close all does, wherever on the bar there is no tab, no button and no address. The stage does it and not the bar, for a pane that is only partly in view hears nothing under its veil and is not to come forward first.
//!
//! CDXC:Islands 2026-12-27 WHY:
//! A pane goes only by a first click, and not where a tab was just closed until the pointer has moved. Behind the last tab of several there is bare bar once it is gone, so middle clicks in a row on tabs would close the pane with all that are left. The narrow gaps between tabs close nothing either.
//!
//! SEE-ALSO: tabs.rs (a middle click on a tab closes that tab).

use ghostex_islands_core::{Action, Hit, TileId};
use gpui::{Bounds, Context, MouseDownEvent, Pixels, Point};

use super::stage::{CloseAsked, IslandsStage, on_stage};

/// How far a hand that only clicks moves the pointer.
const STILL: f64 = 4.0;

/// Something in a bar that is no part of its empty space.
#[derive(Clone, Copy)]
pub(super) struct BarButton {
    pub(super) at: Bounds<Pixels>,
    /// It only shows while the pointer is on the bar.
    pub(super) hides: bool,
}

impl IslandsStage {
    /// The middle button went down on `tile`, past its tabs. Returns whether that was on its bar.
    pub(super) fn middle_press(
        &mut self,
        tile: TileId,
        whole: bool,
        event: &MouseDownEvent,
    ) -> bool {
        let Some(bare) = self.bare_bar(tile, whole, event.position) else {
            return false;
        };
        self.middle_moved(event.position);
        let meant = event.click_count == 1 && self.middle_closed_tab.is_none();
        self.middle_pressed = (bare && meant && self.held.is_none()).then_some(tile);
        true
    }

    /// The pointer is there now, so what it is over isn't there only because a tab went.
    pub(super) fn middle_moved(&mut self, position: Point<Pixels>) {
        let away = |at: &Point<Pixels>| (position - *at).magnitude() > STILL;
        if self.middle_closed_tab.as_ref().is_some_and(away) {
            self.middle_closed_tab = None;
        }
    }

    /// Let go on the bar it was pressed on, it closes the pane. Returns whether it was pressed on one.
    pub(super) fn middle_release(
        &mut self,
        position: Point<Pixels>,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(pressed) = self.middle_pressed.take() else {
            return false;
        };
        self.catch_up();
        let hit = self.scene.hit(on_stage(position, self.origin));
        if let Hit::Island { tile, whole, .. } = hit
            && tile == pressed
            && self.tab_at(tile, position).is_none()
            && self.bare_bar(tile, whole, position) == Some(true)
        {
            cx.emit(CloseAsked(Action::CloseTile(tile)));
        }
        true
    }

    /// Nothing when this is not on the bar of `tile`, else whether there is only the bar.
    fn bare_bar(&self, tile: TileId, whole: bool, position: Point<Pixels>) -> Option<bool> {
        // On its way out of the overview a bar is a picture, and its buttons are elsewhere.
        if self.scene.frame().overview != 0.0 {
            return None;
        }
        let bars = self.bars.borrow();
        let bar = bars.get(&tile)?;
        bar.place.get().filter(|at| at.contains(&position))?;
        // Under its veil a pane that is partly in view never shows what waits for the pointer.
        let seen = |button: &BarButton| whole || !button.hides;
        let on = |button: &BarButton| seen(button) && button.at.contains(&position);
        Some(!bar.buttons.borrow().iter().any(on))
    }
}
