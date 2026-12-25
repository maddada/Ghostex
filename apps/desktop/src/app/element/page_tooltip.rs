//! A windowless page's own tooltips (`title="…"`): Chromium only says what the text is
//! (`on_tooltip`, kept in `OffscreenView`), so the element that draws the page shows it, in the
//! app's tooltip look.
//!
//! SEE-ALSO: page_frame.rs (the pointer), cef/shell/offscreen/render_handler.rs (`set_tooltip`).

use super::page_frame::SharedPageFrame;
use gpui::{AnyTooltip, AnyView, App, Pixels, Point, Task, Window, px};
use std::rc::Rc;
use std::time::Duration;

/// How long the pointer rests before the tooltip shows, as GPUI's own tooltips wait.
const SHOW_DELAY: Duration = Duration::from_millis(500);
/// The widest a tooltip gets before its text wraps.
const MAX_WIDTH: f32 = 340.0;
/// A text this short stays on one line.
const ONE_LINE_CHARS: usize = 36;

/// One page's tooltip between frames.
#[derive(Default)]
pub(super) struct PageTooltip {
    /// What the page last asked for.
    text: Option<String>,
    /// The wait is over: the tooltip shows from the next frame.
    due: bool,
    wait: Option<Task<()>>,
    /// The tooltip on screen and where the pointer was when it came up.
    shown: Option<(AnyView, Point<Pixels>)>,
}

impl PageTooltip {
    /// Takes the tooltip down until the page asks for another (a press, a scroll, the
    /// pointer leaving the page).
    pub(super) fn dismiss(&mut self) {
        self.due = false;
        self.wait = None;
        self.shown = None;
    }
}

/// Shows the page's tooltip in this frame. Call from the element's prepaint.
pub(crate) fn prepaint_page_tooltip(frame: &SharedPageFrame, window: &mut Window, cx: &mut App) {
    let build = {
        let mut state = frame.borrow_mut();
        // No tooltips while text is selected or something is dragged.
        if state.pressed() {
            return;
        }
        let text = state.page_tooltip_text();
        let tooltip = &mut state.tooltip;
        if tooltip.text != text {
            tooltip.dismiss();
            tooltip.text = text;
            if tooltip.text.is_some() {
                let view = window.current_view();
                let frame = Rc::downgrade(frame);
                tooltip.wait = Some(cx.spawn(async move |cx| {
                    cx.background_executor().timer(SHOW_DELAY).await;
                    let Some(frame) = frame.upgrade() else {
                        return;
                    };
                    frame.borrow_mut().tooltip.due = true;
                    let _ = cx.update(|cx| cx.notify(view));
                }));
            }
        }
        (tooltip.due && tooltip.shown.is_none())
            .then(|| tooltip.text.clone())
            .flatten()
    };
    // Built outside the borrow: a tooltip's view is made with the whole app.
    if let Some(text) = build {
        use crate::app::native_sidebar::tooltips::{compact_card_tooltip, sidebar_style_tooltip};
        // The card wraps but never gets narrower than its minimum: a short line takes the app's
        // plain tooltip, which fits it.
        let view = if text.contains('\n') || text.chars().count() > ONE_LINE_CHARS {
            compact_card_tooltip(text, MAX_WIDTH, window, cx)
        } else {
            sidebar_style_tooltip(text, window, cx)
        };
        frame.borrow_mut().tooltip.shown = Some((view, window.mouse_position()));
    }
    let shown = frame.borrow().tooltip.shown.clone();
    if let Some((view, mouse_position)) = shown {
        // Below the pointer, not under it.
        let mouse_position = gpui::point(mouse_position.x, mouse_position.y + px(14.0));
        let frame = Rc::downgrade(frame);
        window.set_tooltip(AnyTooltip {
            view,
            mouse_position,
            check_visible_and_update: Rc::new(move |_, _, _| {
                frame
                    .upgrade()
                    .is_some_and(|frame| frame.borrow().tooltip.shown.is_some())
            }),
        });
    }
}
