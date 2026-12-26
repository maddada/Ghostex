//! The middle button on a pane's bar.
//!
//! CDXC:Islands 2026-12-27 DECISION:
//! User: "make middle click on the titlebar of pane in flow mode close that pane". So it does what the pane's own Close all does, wherever on the bar there is no tab, no button and no address. The stage does it and not the bar, for a pane that is only partly in view hears nothing under its veil and is not to come forward first.
//!
//! SEE-ALSO: tabs.rs (a middle click on a tab closes that tab).

use ghostex_islands_core::{Action, Hit, TileId};
use gpui::{Bounds, Context, Pixels, Point};

use super::stage::{CloseAsked, IslandsStage, on_stage};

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
        position: Point<Pixels>,
    ) -> bool {
        let Some(bare) = self.bare_bar(tile, whole, position) else {
            return false;
        };
        self.middle_pressed = (bare && self.held.is_none()).then_some(tile);
        true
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
