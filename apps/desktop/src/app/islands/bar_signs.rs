//! What Ghostex tells the user of in the bar of the pane they are in, left of its three dots:
//! Classic's Update button (titlebar/titlebar_buttons_misc.rs), the same with its list and moment,
//! and right of it What's New after an update (whats_new_lifecycle.rs).
//!
//! CDXC:Updates 2026-12-30 DECISION:
//! User: "Please add back the update button. It should show up at the top of the focused chat, in almost the same spot that we had before. I think the right side of the currently active chat is good." So it is in the bar of the pane the user is in and in no other, and first of the buttons there: the three dots and what is right of them keep their places when it comes and goes, and only the title or the tabs get shorter. No control makes room for it either (`bar` works out what fits as if there were none), and it is not there in a pane too narrow for both.

use ghostex_islands_core::Tile;
use gpui::{AnyElement, App, Context, Window};

use super::bar::{GAP, NAME_LEAST, TITLE_BESIDE_SIGNS, text_width};
use super::stage::IslandsStage;
use crate::app::consts::{TITLEBAR_BUTTON_HORIZONTAL_PADDING, TITLEBAR_CONTROL_HEIGHT};
use crate::app::titlebar::titlebar_buttons_misc::UpdateButtonLook;
use crate::app::whats_new_lifecycle::{
    WHATS_NEW_WORD_SIZE, whats_new_button_width, whats_new_word,
};

/// The Update button's icon at its widest, a downloaded release's with its dot.
const UPDATE_ICON: f32 = 18.0;
/// The size of the count beside it, and the space before that.
const UPDATE_COUNT: (f32, f32) = (11.0, 3.0);

/// How wide the button is at 100% zoom, with the space after it and never less than drawn.
fn update_width(look: &UpdateButtonLook, window: &Window) -> f32 {
    let (size, space) = UPDATE_COUNT;
    let count = match look.badge {
        0 => 0.0,
        badge => space + text_width(&badge.to_string().into(), size, window),
    };
    2.0 * TITLEBAR_BUTTON_HORIZONTAL_PADDING + UPDATE_ICON + count + GAP
}

impl IslandsStage {
    pub(super) fn bar_update_look(&self, tile: &Tile, cx: &App) -> Option<UpdateButtonLook> {
        let app = self.app.upgrade().filter(|_| self.is_current(tile))?;
        app.read(cx).update_button_look()
    }

    pub(super) fn bar_whats_new(&self, tile: &Tile) -> bool {
        self.is_current(tile) && crate::whats_new::seen::button_due()
    }

    /// Those that fit into `room`, left to right, and how wide they are together with the space
    /// after each, at 100% zoom. `room` is all that the bar's title or tabs can do without.
    pub(super) fn bar_signs(
        &self,
        tile: &Tile,
        room: f32,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> (Vec<AnyElement>, f32) {
        let mut signs = (Vec::new(), 0.0);
        if !self.is_current(tile) {
            return signs;
        }
        let scale = self.scale;
        let update = self.app.update(cx, |app, cx| {
            let width = update_width(&app.update_button_look()?, window);
            (width <= room).then(|| {
                let button = app.render_update_button(TITLEBAR_CONTROL_HEIGHT, scale, cx);
                (button, width)
            })
        });
        if let Ok(Some((button, width))) = update {
            signs.0.push(button);
            signs.1 += width;
        }
        if self.bar_whats_new(tile) {
            let left = room - signs.1;
            let word = text_width(&whats_new_word(), WHATS_NEW_WORD_SIZE, window);
            // With its word only where the title or the tabs keep their room beside it.
            let wide = whats_new_button_width(Some(word)) + GAP;
            // Of that room, `room` left them `TITLE_BESIDE_SIGNS` before.
            let with_word = left - wide >= NAME_LEAST - TITLE_BESIDE_SIGNS;
            let width = match with_word {
                true => wide,
                false => whats_new_button_width(None) + GAP,
            };
            if width <= left {
                let button = self.app.update(cx, |app, cx| {
                    app.render_whats_new_button(with_word, scale, cx)
                });
                if let Ok(button) = button {
                    signs.0.push(button);
                    signs.1 += width;
                }
            }
        }
        signs
    }
}
