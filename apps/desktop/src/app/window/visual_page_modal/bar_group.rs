//! What stands at the outer end of a Live page's bar, across from the window's round buttons: who
//! sent the page (`sender.rs`), then what its send bar says (`send_bar.rs`), such as "4 suggested".
//!
//! CDXC:LivePages 2026-12-28 DECISION:
//! User, with a picture of "4 suggested" before the agent's name: "pleas swap these so the name of the agent appears on the most right or the most left depending on how we set the button placement in the app", and "also pelase make this and the number of questions fade in together right no they load different rate". So the name is always the outermost: at the left end while the window's buttons are at the right, at the right end while they are at the left, with the count further in. Both fade in at once.
//! WHY: gxserver names the sender and the page itself hands over the count, each when it is ready, so the first of them waits for the other, but never longer than `WAIT`.

use std::time::{Duration, Instant};

use gpui::{AnyElement, Context, Task, Window, prelude::*, px};
use gpui_component::h_flex;
use serde_json::Value;

use super::super::page_band_geometry::CONTROL_INSET;
use super::{ControlGlass, GpuiVisualPageModalWindow, send_bar};

const FADE: Duration = Duration::from_millis(180);
/// How long the name or the count waits for the other one.
const WAIT: Duration = Duration::from_millis(1200);
/// How long after the page was read its bar may still arrive; a page without one never says so.
const BAR_AFTER_PAGE: Duration = Duration::from_millis(250);
/// Between the name's button and the count.
const GAP: f32 = 4.0;
/// What the name leaves free for a count that is still to come, so it need not shorten then.
const COUNT_TO_COME: f32 = 116.0;

/// When the name and the count came in.
#[derive(Default)]
pub(super) struct BarGroup {
    /// gxserver answered, with a sender or without one.
    sender_known: bool,
    /// The page handed over its bar, or is there without one.
    count_known: bool,
    waited: bool,
    sender_since: Option<Instant>,
    count_since: Option<Instant>,
    _wait: Option<Task<()>>,
    _bar_check: Option<Task<()>>,
}

impl GpuiVisualPageModalWindow {
    /// gxserver answered who sent the page.
    pub(super) fn sender_settled(&mut self, cx: &mut Context<Self>) {
        if !self.bar_group.sender_known {
            self.bar_group.sender_known = true;
            self.show_bar_group(cx);
        }
    }

    fn count_settled(&mut self, cx: &mut Context<Self>) {
        if !self.bar_group.count_known {
            self.bar_group.count_known = true;
            self.show_bar_group(cx);
        }
    }

    /// The page's bar changed, or a new document began (`Null`). A page that loads again keeps what
    /// its bar said until it says something new, so the count does not blink.
    pub(super) fn send_bar_changed(&mut self, state: &Value, cx: &mut Context<Self>) {
        self.send_bar.read(state);
        // The menu's rows depend on it (Ask for changes).
        if self.more_menu.is_some() {
            self.refresh_more_menu(cx);
        }
        if !state.is_null() && self.send_bar.page_has_bar() {
            self.count_settled(cx);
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
                this.count_settled(cx);
            });
        }));
    }

    fn show_bar_group(&mut self, cx: &mut Context<Self>) {
        let has_sender = self.sender.is_some();
        let group = &mut self.bar_group;
        if !group.waited && !(group.sender_known && group.count_known) {
            group._wait = Some(cx.spawn(async move |this, cx| {
                cx.background_executor().timer(WAIT).await;
                let _ = this.update(cx, |this, cx| {
                    this.bar_group.waited = true;
                    this.show_bar_group(cx);
                });
            }));
            return;
        }
        group._wait = None;
        let now = Instant::now();
        if group.sender_known && group.sender_since.is_none() {
            group.sender_since = Some(now);
            // A name that comes last takes the count's place, so both come in again.
            if has_sender {
                group.count_since = None;
            }
        }
        if group.count_known && group.count_since.is_none() {
            group.count_since = Some(now);
        }
        cx.notify();
    }

    /// The name and the count for a bar where the window's controls take `taken` points.
    pub(super) fn bar_group(
        &mut self,
        taken: f32,
        buttons_on_left: bool,
        glass: ControlGlass,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let sender_shows = shown(self.bar_group.sender_since, window, cx);
        let count_shows = shown(self.bar_group.count_since, window, cx);
        let room = f32::from(self.page_area(window).size.width)
            - taken
            - send_bar::DRAG_ROOM
            - 2.0 * CONTROL_INSET;
        let logo = sender_shows.map_or(0.0, |_| self.sender_least_room());
        let count = count_shows.and_then(|shows| {
            let (bar, width) = self.send_bar(room - logo - GAP, glass, window, cx)?;
            Some((shows, bar, width))
        });
        let beside = match &count {
            Some((_, _, width)) => width + GAP,
            None if self.bar_group.count_known => 0.0,
            None => COUNT_TO_COME,
        };
        // A notice stands after them in the same bar.
        let room = if self.notice.is_some() {
            room / 2.0
        } else {
            room
        };
        let sender = sender_shows.and_then(|shows| {
            let button = self.sender_button(room - beside, glass, cx)?;
            Some(gpui::div().flex_none().opacity(shows).child(button))
        });
        let count = count.map(|(shows, bar, _)| gpui::div().flex_none().opacity(shows).child(bar));
        if sender.is_none() && count.is_none() {
            return None;
        }
        let group = h_flex().flex_none().gap(px(GAP));
        Some(if buttons_on_left {
            group.children(count).children(sender).into_any_element()
        } else {
            group.children(sender).children(count).into_any_element()
        })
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
