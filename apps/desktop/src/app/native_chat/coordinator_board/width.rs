//! The docked Work panel's width: a drag of its left edge sets it, a double-click on that edge puts
//! it back, and it is remembered for every chat and the next start.
//!
//! CDXC:Coordinators 2026-12-30 DECISION:
//! The user asked for the Work panel to be resizable by dragging its edge, and for the last width they set to come back whenever Work is opened again, also after a restart. One width for every chat, saved with the sidebar's own width: in this computer's settings file (`workPanelWidth`), or in the browser on the web. A pane too narrow for it shows less without changing what is remembered.

use super::*;
use gpui::{MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent};
use std::cell::Cell;

/// The narrowest the panel gets (unscaled): its top row and an Inbox row still read.
const MIN_WIDTH: f32 = 300.0;
/// The chat keeps at least this much (unscaled) beside the panel, which gets narrower for it in a
/// narrow pane.
const CHAT_KEEPS: f32 = 380.0;
/// The part of the panel's left edge that takes the drag, unscaled.
const EDGE: f32 = 8.0;

thread_local! {
    /// The remembered width (unscaled) for every chat's panel; the outer `None` is not read yet.
    static REMEMBERED: Cell<Option<Option<f32>>> = const { Cell::new(None) };
}

#[cfg(not(ghostex_web))]
const WIDTH_SETTING: &str = "workPanelWidth";

#[cfg(not(ghostex_web))]
fn read() -> Option<f32> {
    crate::app::helpers::native_chrome_width(WIDTH_SETTING)
        .filter(|width| width.is_finite() && *width > 0.0)
}

/// The page keeps it in the browser, as it does the sidebar's width.
#[cfg(ghostex_web)]
const WIDTH_SETTING: &str = "ghostex-web-work-panel-width";

#[cfg(ghostex_web)]
fn read() -> Option<f32> {
    crate::app::web_host::resize::saved_number(WIDTH_SETTING).filter(|width| *width > 0.0)
}

fn remembered() -> Option<f32> {
    REMEMBERED.get().unwrap_or_else(|| {
        let width = read();
        REMEMBERED.set(Some(width));
        width
    })
}

fn remember(width: f32) {
    let width = width.round();
    REMEMBERED.set(Some(Some(width)));
    #[cfg(ghostex_web)]
    crate::app::web_host::resize::save_number(WIDTH_SETTING, width);
    #[cfg(not(ghostex_web))]
    if let Some(number) = serde_json::Number::from_f64(f64::from(width)) {
        crate::app::helpers::write_native_chrome_number_setting(WIDTH_SETTING, number);
    }
}

/// What a pane `pane` wide shows of a panel that wants `wanted` (unscaled, both; `pane` is 0
/// before its first paint).
fn shown(wanted: f32, pane: f32) -> f32 {
    let most = if pane > 0.0 {
        (pane - CHAT_KEEPS).max(MIN_WIDTH)
    } else {
        f32::INFINITY
    };
    wanted.clamp(MIN_WIDTH, most)
}

/// Whether a pane `pane` wide (scaled) has room for a panel docked beside the chat, at its narrowest
/// if need be; in less, Work is the floating card. Session details follows the same rule and width
/// (session_details/mod.rs). One panel holds the spot at a time, so the other's never counts.
///
/// CDXC:Coordinators 2026-12-30 WHY:
/// A thread clicked in the panel opens beside the chat in Flow, which takes half of the chat's
/// width. The panel used to need room for its full width there, so it went away and still looked
/// closed by the click ("keep it open", `invoke_board_jump`), and Work opened in such a half was
/// the floating card, which a click does close.
pub(in crate::app::native_chat) fn side_panel_fits(pane: f32, scale: f32) -> bool {
    pane >= (MIN_WIDTH + CHAT_KEEPS) * scale
}

/// A drag of the panel's edge.
#[derive(Clone, Copy)]
pub(crate) struct WidthDrag {
    /// Where the pointer went down, and the panel's width then (unscaled).
    from: gpui::Pixels,
    before: f32,
    width: f32,
}

impl NativeChatView {
    /// The panel's width this frame, unscaled.
    pub(in crate::app::native_chat) fn board_width(&self) -> f32 {
        if self.board.width > 0.0 {
            self.board.width
        } else {
            BOARD_WIDTH
        }
    }

    /// Decides this frame's width, for both panels that dock beside the chat; called before anything
    /// measures the transcript's.
    pub(in crate::app::native_chat) fn sync_board_width(&mut self, p: &ChatAppearance) {
        let wanted = match self.board.width_drag {
            Some(drag) => {
                // The edge is under the pointer already: no slide towards it.
                self.board.motion.reset();
                drag.width
            }
            None => remembered().unwrap_or(BOARD_WIDTH),
        };
        self.board.width = if self.work_card_open() && !self.board_fits(p) {
            let pane = self.session_details_pane_bounds().get().size.width.as_f32();
            over_chat::card_width(pane / p.scale)
        } else {
            self.width_shown(wanted, p.scale)
        };
    }

    fn width_shown(&self, wanted: f32, scale: f32) -> f32 {
        let pane = self.session_details_pane_bounds().get().size.width.as_f32();
        shown(wanted, pane / scale)
    }

    /// Saves where the drag got to, which no frame may have drawn yet.
    fn end_width_drag(&mut self, scale: f32, cx: &mut Context<Self>) {
        let Some(drag) = self.board.width_drag.take() else {
            return;
        };
        let width = self.width_shown(drag.width, scale);
        self.board.width = width;
        self.board.motion.reset();
        if (width - drag.before).abs() >= 1.0 {
            remember(width);
        }
        cx.notify();
    }

    /// The panel's left edge: a drag resizes it, and a line shows while the pointer is on it.
    pub(super) fn board_width_edge(
        &self,
        p: &ChatAppearance,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let s = p.scale;
        let dragging = self.board.width_drag;
        let line = p.foreground.opacity(0.2);
        let chat = cx.weak_entity();
        div()
            .id("chat-work-panel-edge")
            .group("chat-work-panel-edge")
            .absolute()
            .top_0()
            .bottom_0()
            .left(px(-2.0 * s))
            .w(px(EDGE * s))
            .cursor_col_resize()
            .child(
                div()
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .left(px(1.0 * s))
                    .w(px(2.0 * s))
                    .when(dragging.is_some(), |edge| edge.bg(line))
                    .group_hover("chat-work-panel-edge", move |edge| edge.bg(line)),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, event: &MouseDownEvent, window, cx| {
                    window.prevent_default();
                    cx.stop_propagation();
                    let width = this.board_width();
                    if event.click_count >= 2 {
                        this.board.width_drag = None;
                        this.board.motion.reset();
                        remember(BOARD_WIDTH);
                    } else {
                        this.board.width_drag = Some(WidthDrag {
                            from: event.position.x,
                            before: width,
                            width,
                        });
                    }
                    cx.notify();
                }),
            )
            // The pointer leaves the edge while it is dragged, so the moves are the window's.
            .children(dragging.map(|_| {
                let done = chat.clone();
                gpui::canvas(
                    |_, _, _| {},
                    move |_, _, window, _| {
                        window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
                            if !phase.capture() {
                                return;
                            }
                            let _ = chat.update(cx, |chat, cx| {
                                if !event.dragging() {
                                    chat.end_width_drag(s, cx);
                                } else if let Some(drag) = chat.board.width_drag.as_mut() {
                                    let moved = (drag.from - event.position.x).as_f32() / s;
                                    drag.width = drag.before + moved;
                                    cx.notify();
                                }
                            });
                        });
                        window.on_mouse_event(move |event: &MouseUpEvent, phase, _, cx| {
                            if phase.capture() && event.button == MouseButton::Left {
                                let _ = done.update(cx, |chat, cx| chat.end_width_drag(s, cx));
                            }
                        });
                    },
                )
                .absolute()
                .size_0()
            }))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_narrow_pane_shows_less_of_the_remembered_width() {
        assert_eq!(shown(560.0, 1400.0), 560.0);
        assert_eq!(shown(560.0, 900.0), 520.0);
        assert_eq!(shown(120.0, 1400.0), MIN_WIDTH);
        // Never wider than the chat can spare, and never a clamp whose ends cross.
        assert_eq!(shown(560.0, 500.0), MIN_WIDTH);
        // Before the pane's first paint.
        assert_eq!(shown(560.0, 0.0), 560.0);
    }
}
