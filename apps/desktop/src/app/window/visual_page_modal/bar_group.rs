//! What stands at the outer end of a Live page's bar, across from the window's round buttons: what
//! its send bar says (`send_bar.rs`), such as "4 suggested". It fades in once the page handed it
//! over.

use std::time::{Duration, Instant};

use gpui::{AnyElement, Context, Task, Window, prelude::*};
use serde_json::Value;

use super::super::page_band_geometry::CONTROL_INSET;
use super::{ControlGlass, GpuiVisualPageModalWindow, send_bar};

const FADE: Duration = Duration::from_millis(180);
/// How long after the page was read its bar may still arrive; a page without one never says so.
const BAR_AFTER_PAGE: Duration = Duration::from_millis(250);

/// When the page's bar came in.
#[derive(Default)]
pub(super) struct BarGroup {
    count_since: Option<Instant>,
    _bar_check: Option<Task<()>>,
}

impl GpuiVisualPageModalWindow {
    /// The page's bar changed, or a new document began (`Null`). A page that loads again keeps what
    /// its bar said until it says something new, so the count does not blink.
    pub(super) fn send_bar_changed(&mut self, state: &Value, cx: &mut Context<Self>) {
        self.send_bar.read(state);
        // The menu's rows depend on it (Ask for changes).
        if self.more_menu.is_some() {
            self.refresh_more_menu(cx);
        }
        if !state.is_null() && self.send_bar.page_has_bar() {
            self.bar_group.count_since.get_or_insert_with(Instant::now);
        }
        cx.notify();
    }

    /// The page was read: one that has not handed over a bar a moment later has none.
    pub(super) fn expect_send_bar(&mut self, cx: &mut Context<Self>) {
        self.bar_group._bar_check = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(BAR_AFTER_PAGE).await;
            let _ = this.update(cx, |this, cx| {
                if this.send_bar.forget_last_page() {
                    cx.notify();
                }
            });
        }));
    }

    /// The count for a bar where the window's controls take `taken` points.
    pub(super) fn bar_group(
        &mut self,
        taken: f32,
        glass: ControlGlass,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let shows = shown(self.bar_group.count_since, window, cx)?;
        let room = f32::from(self.page_area(window).size.width)
            - taken
            - send_bar::DRAG_ROOM
            - 2.0 * CONTROL_INSET;
        let bar = self.send_bar(room, glass, window, cx)?;
        let bar = gpui::div().flex_none().opacity(shows).child(bar);
        Some(bar.into_any_element())
    }
}

/// How far something that came in at `since` has faded in, or `None` before that.
fn shown(since: Option<Instant>, window: &Window, cx: &gpui::App) -> Option<f32> {
    let part = since?.elapsed().as_secs_f32() / FADE.as_secs_f32();
    let still = cx.reduce_motion() || crate::app::panel_motion::panel_motion_duration().is_zero();
    if part >= 1.0 || still {
        return Some(1.0);
    }
    window.request_animation_frame();
    Some(gpui::ease_in_out(part))
}
