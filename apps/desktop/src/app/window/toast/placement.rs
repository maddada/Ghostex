//! Where the toast stacks sit in the window.
//!
//! CDXC:AppModal 2026-12-22 DECISION:
//! User: "i don't like the toasts appearing top side of the window now.. let's please make them appear somewhere better", and on the toast options page they picked "Next to the cause" (Q2221). Toasts draw inside the main window on every platform. A chat list action's Undo (Park, Pin, Snooze, Close) sits beside the sidebar row it was done on; every other toast (the Inbox's Undo, a long paste's Keep inline, finished and failed work, progress) sits just above the controls of the chat it came from or the focused chat (its Inbox bar or chat box), centred on them; with no chat on screen the stack sits at the bottom centre, 47px up. A row that is no longer drawn sends its Undo to that stack. Supersedes the 2026-12-08 decision that drew toasts in a window of their own on macOS and Windows (the Linux in-window stack is now everyone's) and the 2026-12-21 Undo stack under the header (#1974).
//!
//! CDXC:AppModal 2026-12-22 WHY:
//! The stacks are placed while the window prepaints, after the sidebar and the chats laid out this frame, so a chat box that grows or a sidebar that scrolls moves its toast in the same frame. The chats and the sidebar are cached views whose measuring canvases only run when they draw again; a reused frame keeps its bounds, so their last measurement is still where they are. A chat drawn this frame marks itself (`drawn_chat_marker`), so a chat hidden behind another view never anchors a toast.

use std::cell::RefCell;
use std::collections::HashMap;

use gpui::{AvailableSpace, EntityId, WindowId};

use super::*;
use crate::app::native_chat::state::NativeChatView;

/// How far a toast sits from the row or controls it belongs to.
const ANCHOR_GAP: f32 = 12.0;
/// The least room a stack keeps from the window's edges.
const EDGE_MARGIN: f32 = 8.0;

thread_local! {
    /// Each sidebar chat row's frame as the sidebar last laid it out, by window and
    /// `sidebarSessionId`.
    static SIDEBAR_ROWS: RefCell<HashMap<WindowId, HashMap<String, Bounds<Pixels>>>> =
        RefCell::new(HashMap::new());
    /// The chat views drawn in the window's frame so far (`begin_toast_frame`).
    static DRAWN_CHATS: RefCell<Vec<EntityId>> = const { RefCell::new(Vec::new()) };
}

/// The sidebar is laying out its rows again: forget the ones it drew last time in this window.
pub(crate) fn sidebar_rows_start(window: &Window) {
    let id = window.window_handle().window_id();
    SIDEBAR_ROWS.with_borrow_mut(|rows| {
        rows.remove(&id);
    });
}

/// A chat row the sidebar laid out at `bounds`.
pub(crate) fn note_sidebar_row(window: &Window, session_id: &str, bounds: Bounds<Pixels>) {
    let id = window.window_handle().window_id();
    SIDEBAR_ROWS.with_borrow_mut(|rows| {
        rows.entry(id)
            .or_default()
            .insert(session_id.to_owned(), bounds);
    });
}

fn sidebar_row(window: &Window, session_id: &str) -> Option<Bounds<Pixels>> {
    let id = window.window_handle().window_id();
    SIDEBAR_ROWS.with_borrow(|rows| rows.get(&id)?.get(session_id).copied())
}

/// The window's root starts drawing: no chat is drawn yet.
pub(crate) fn begin_toast_frame() {
    DRAWN_CHATS.with_borrow_mut(Vec::clear);
}

/// An invisible mark in a hosted chat that says the chat drew this frame.
pub(crate) fn drawn_chat_marker(chat: EntityId) -> impl IntoElement {
    canvas(
        move |_, _, _| {
            DRAWN_CHATS.with_borrow_mut(|drawn| {
                if !drawn.contains(&chat) {
                    drawn.push(chat);
                }
            });
        },
        |_, _, _, _| {},
    )
    .absolute()
    .size_0()
}

fn chat_drawn(chat: EntityId) -> bool {
    DRAWN_CHATS.with_borrow(|drawn| drawn.contains(&chat))
}

/// The toast stacks of one window and what they sit next to.
pub(crate) struct ToastPlacement {
    /// The stack above a chat's controls.
    pub(crate) main: Option<gpui::Entity<GpuiAppToastWindow>>,
    /// The stack beside a sidebar row, with the row's `sidebarSessionId` while the sidebar shows,
    /// and how wide its cards may get for a long title.
    pub(crate) beside: Option<(gpui::Entity<GpuiAppToastWindow>, Option<String>, f32)>,
    /// The chats whose controls the main stack may sit above, best first.
    pub(crate) chats: Vec<gpui::Entity<NativeChatView>>,
    /// Only a chat marked drawn this frame counts (`drawn_chat_marker`); the web build passes the
    /// one chat it shows.
    pub(crate) drawn_only: bool,
}

impl ToastPlacement {
    pub(crate) fn into_overlay(self) -> Option<AnyElement> {
        if self.main.is_none() && self.beside.is_none() {
            return None;
        }
        Some(
            gpui::deferred(
                canvas(
                    move |area, window, cx| self.prepaint(area, window, cx),
                    |_, mut stacks, window, cx| {
                        for stack in &mut stacks {
                            stack.paint(window, cx);
                        }
                    },
                )
                .absolute()
                .top_0()
                .left_0()
                .size_full(),
            )
            // A header menu or a chat box menu opens over the toasts and must stay clickable
            // (in_window_popup.rs, 25).
            .with_priority(24)
            .into_any_element(),
        )
    }

    fn prepaint(self, area: Bounds<Pixels>, window: &mut Window, cx: &mut App) -> Vec<AnyElement> {
        let outset = px(GPUI_APP_TOAST_CLOSE_OUTSET);
        // The × hangs over the card's left corner on macOS, so a stack's cards start one outset in.
        let card_shift = if super::super::round_close_button::close_buttons_on_left() {
            outset
        } else {
            px(0.0)
        };
        let gap = px(ANCHOR_GAP);
        let margin = px(EDGE_MARGIN);
        let controls = self.chats.iter().find_map(|chat| {
            if self.drawn_only && !chat_drawn(chat.entity_id()) {
                return None;
            }
            chat.read(cx).toast_anchor_bounds()
        });
        // The cards' centre line, the stack's bottom edge and the cards' width.
        let (centre_x, bottom, card_width) = match controls {
            Some(controls) => (
                controls.center().x,
                controls.top() - px(2.0),
                controls.size.width - px(32.0),
            ),
            None => (
                area.center().x,
                area.bottom() - px(GPUI_APP_TOAST_BOTTOM_MARGIN),
                area.size.width - margin * 2.0,
            ),
        };
        // As wide as the chat box allows, up to the usual width, never narrower than 240px.
        let card_width = card_width
            .min(px(GPUI_APP_TOAST_WIDTH))
            .max(px(240.0))
            .min(area.size.width - margin * 2.0 - outset);
        let centred_x = |stack_width: Pixels| {
            (centre_x - (stack_width - outset) / 2.0 - card_shift)
                .max(area.left() + margin)
                .min(area.right() - margin - stack_width)
        };
        let mut stacks = Vec::new();
        let mut main_top = bottom;
        if let Some(main) = self.main {
            let (mut stack, size) = Self::laid_out(main, card_width, window, cx);
            let origin = gpui::point(centred_x(size.width), bottom - size.height);
            stack.prepaint_at(origin, window, cx);
            main_top = origin.y;
            stacks.push(stack);
        }
        if let Some((beside, row, widest)) = self.beside {
            let row = row.and_then(|row| sidebar_row(window, &row));
            let width = match row {
                Some(row) => {
                    let room = area.right() - row.right() - gap - margin - outset;
                    let widest = px(widest).min(room).max(px(GPUI_APP_TOAST_WIDTH));
                    title_width(&beside, window, cx).clamp(px(GPUI_APP_TOAST_WIDTH), widest)
                }
                None => card_width,
            };
            let (mut stack, size) = Self::laid_out(beside, width, window, cx);
            let origin = match row {
                Some(row) => {
                    let right = row.right() + gap - card_shift;
                    let x = if right + size.width <= area.right() - margin {
                        right
                    } else {
                        // A sidebar on the window's right: the toast goes on the row's left.
                        row.left() - gap - size.width + (outset - card_shift)
                    };
                    // The cards' middle on the row's middle, kept inside the window.
                    let y = (row.center().y - (size.height + outset) / 2.0)
                        .min(area.bottom() - margin - size.height)
                        .max(area.top() + margin);
                    gpui::point(x, y)
                }
                // The row is not drawn (closed, scrolled away, the sidebar hidden): above the
                // other stack.
                None => gpui::point(centred_x(size.width), main_top - size.height),
            };
            stack.prepaint_at(origin, window, cx);
            stacks.push(stack);
        }
        stacks
    }

    /// `view`'s stack with cards `card_width` wide, laid out at its natural height.
    fn laid_out(
        view: gpui::Entity<GpuiAppToastWindow>,
        card_width: Pixels,
        window: &mut Window,
        cx: &mut App,
    ) -> (AnyElement, gpui::Size<Pixels>) {
        let width = card_width + px(GPUI_APP_TOAST_CLOSE_OUTSET);
        let mut stack = div().w(width).child(view).into_any_element();
        let size = stack.layout_as_root(
            gpui::Size {
                width: AvailableSpace::Definite(width),
                height: AvailableSpace::MinContent,
            },
            window,
            cx,
        );
        (stack, size)
    }
}

/// How wide the cards of `view` have to be to show their titles whole beside an Undo button.
fn title_width(view: &gpui::Entity<GpuiAppToastWindow>, window: &Window, cx: &App) -> Pixels {
    let text = |text: &str, size: f32| {
        let run = gpui::TextRun {
            len: text.len(),
            // The one the cards inherit from the window.
            font: gpui::Font {
                weight: FontWeight::SEMIBOLD,
                ..window.text_style().font()
            },
            ..Default::default()
        };
        let line = text.replace('\n', " ").into();
        let line = window
            .text_system()
            .shape_line(line, px(size), &[run], None);
        line.width.ceil()
    };
    let titles = view.read(cx).toasts.iter().map(|toast| {
        let title = crate::app::screenshot_mode::masked_string(toast.title.to_string());
        text(&title, 13.0)
    });
    // The card's padding and border, the dot with its gap, the button with its.
    let around = GPUI_APP_TOAST_HORIZONTAL_PADDING * 2.0 + 2.0;
    let around = around + GPUI_APP_TOAST_DOT_SIZE + 10.0 + 10.0 + 19.0;
    titles.fold(px(0.0), Pixels::max) + px(around) + text("Undo", 12.0) + px(1.0)
}

impl GpuiAppToastWindow {
    pub(crate) fn sync_view(
        view: &mut Option<gpui::Entity<Self>>,
        toasts: Vec<GpuiAppToast>,
        cx: &mut gpui::Context<GhostexGpuiApp>,
    ) {
        if toasts.is_empty() {
            *view = None;
        } else if let Some(view) = view {
            view.update(cx, |view, cx| view.set_toasts(toasts, cx));
        } else {
            let app = cx.weak_entity();
            *view = Some(cx.new(|_| Self {
                app,
                toasts,
                hovered_toast_id: None,
                hovered_switch_button: None,
            }));
        }
        cx.notify();
    }

    /// The chats a toast in this stack came from (an Inbox Undo), newest first.
    pub(crate) fn source_chats(&self) -> impl Iterator<Item = gpui::Entity<NativeChatView>> + '_ {
        self.toasts
            .iter()
            .rev()
            .filter_map(|toast| match &toast.action {
                Some(GpuiAppToastAction::ChatUndo(undo)) => undo.chat.upgrade(),
                _ => None,
            })
    }
}
