//! Where the toast stacks sit in the window.
//!
//! CDXC:AppModal 2026-12-22 DECISION:
//! User: "i don't like the toasts appearing top side of the window now.. let's please make them appear somewhere better", and on the toast options page they picked "Next to the cause" (Q2221). Toasts draw inside the main window on every platform. A chat list action's Undo (Park, Pin, Snooze, Close) sits at the height of the sidebar row it was done on; every other toast (the Inbox's Undo, a long paste's Keep inline, finished and failed work, progress) sits just above the controls of the chat it came from or the focused chat (its Inbox bar or chat box), centred on them; with no chat on screen the stack sits at the bottom centre, 47px up. Supersedes the 2026-12-08 decision that drew toasts in a window of their own on macOS and Windows (the Linux in-window stack is now everyone's) and the 2026-12-21 Undo stack under the header (#1974).
//!
//! CDXC:AppModal 2026-12-24 DECISION:
//! User, of the Undo starting over the sidebar's right edge: "this is overlapping here wish it wasn't overlapping and it was always anchoreed to be outside of the sidebar". A sidebar action's notice starts a small gap right of the sidebar's outer edge, which is the work area card's left edge, never of the row, whose right end is inset by an amount each layout picks for itself. Its shadow is cut at that edge. It follows the sidebar as it is resized or slides, sits beside the rail while the sidebar is hidden, and beside the floating sidebar while that is out. A row that is no longer drawn leaves its notice at the height it was last drawn at, superseding the 2026-12-22 rule that sent it above the chat's controls. In a narrow window the card narrows and its title ends in ….
//!
//! CDXC:AppModal 2026-12-22 WHY:
//! The stacks are placed while the window prepaints, after the sidebar and the chats laid out this frame, so a chat box that grows or a sidebar that scrolls moves its toast in the same frame. The chats and the sidebar are cached views whose measuring canvases only run when they draw again; a reused frame keeps its bounds, so their last measurement is still where they are. A chat drawn this frame marks itself (`drawn_marker`), so a chat hidden behind another view never anchors a toast.
//!
//! CDXC:AppModal 2026-12-24 DECISION:
//! User, of a toast above the Inbox: "I see it flicker between this position and this position at the bottom center of the app. We need it to stay above the inbox and not flicker between two positions." A mark belongs to the view that drew it and lasts until that view draws again: Ghostex Flow's strip is a cached view, so in a frame that reuses it no chat marks itself, and marks cleared by every frame of the window sent the toast to the bottom centre for that frame. A stack also stays above the chat it first sat above while that chat is drawn, when the focus goes elsewhere too; only a toast that came from another chat moves it.

use std::cell::RefCell;
use std::collections::HashMap;

use gpui::{AvailableSpace, EntityId, WindowId};

use super::*;
use crate::app::native_chat::state::NativeChatView;

/// How far a notice sits from the sidebar's outer edge. On macOS its × hangs over the card's left
/// corner by `GPUI_APP_TOAST_CLOSE_OUTSET`, which this has to hold.
const ANCHOR_GAP: f32 = 12.0;
/// The least room a stack keeps from the window's edges.
const EDGE_MARGIN: f32 = 8.0;
/// The narrowest a notice beside the sidebar gets: its dot, a few letters and a whole Undo.
const BESIDE_MIN_WIDTH: f32 = 160.0;

thread_local! {
    /// Each sidebar row's frame as the sidebar last laid it out, by window and `sidebarSessionId`.
    /// A row that is gone keeps its last one, so the notice about it stays where it was.
    static SIDEBAR_ROWS: RefCell<HashMap<WindowId, HashMap<String, Bounds<Pixels>>>> =
        RefCell::new(HashMap::new());
    /// What each view drew when it last drew: chats, and views that draw chats themselves, each
    /// with how far from its own place it was shown (`begin_toast_frame`).
    static DRAWN: RefCell<HashMap<EntityId, Vec<(EntityId, gpui::Point<Pixels>)>>> =
        RefCell::new(HashMap::new());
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

fn sidebar_row(window: WindowId, session_id: &str) -> Option<Bounds<Pixels>> {
    SIDEBAR_ROWS.with_borrow(|rows| rows.get(&window)?.get(session_id).copied())
}

/// The notices about sidebar rows and where the sidebar ends.
pub(crate) struct BesideSidebar {
    pub(crate) view: gpui::Entity<GpuiAppToastWindow>,
    /// The row's `sidebarSessionId`, for the notice's height.
    pub(crate) row: Option<String>,
    /// The floating sidebar's window and how far its top is below this window's, while it is out:
    /// it draws the rows then.
    pub(crate) floating: Option<(WindowId, Pixels)>,
    /// The sidebar's outer edge, from the window content's left.
    pub(crate) edge: f32,
    /// How wide the cards may get for a long title.
    pub(crate) widest: f32,
}

impl BesideSidebar {
    /// The row's middle in the main window, where it was last drawn.
    fn row_middle(&self, window: &Window) -> Option<Pixels> {
        let row = self.row.as_deref()?;
        let floating = self
            .floating
            .and_then(|(panel, top)| sidebar_row(panel, row).map(|bounds| bounds.center().y + top));
        floating.or_else(|| {
            sidebar_row(window.window_handle().window_id(), row).map(|bounds| bounds.center().y)
        })
    }
}

/// A notice card's width beside the sidebar's `edge`: `wanted`, or what the window leaves.
fn beside_width(area: Bounds<Pixels>, edge: Pixels, wanted: Pixels) -> Pixels {
    let outset = px(GPUI_APP_TOAST_CLOSE_OUTSET);
    let room = area.right() - edge - px(ANCHOR_GAP) - px(EDGE_MARGIN) - outset;
    wanted.min(room).max(px(BESIDE_MIN_WIDTH))
}

/// Where a stack of `size` goes beside the sidebar's `edge`: its cards' middle on `middle`, or at
/// the bottom without one, inside the window. `card_shift` is how far its cards start in from the
/// stack's left.
fn beside_origin(
    area: Bounds<Pixels>,
    edge: Pixels,
    middle: Option<Pixels>,
    size: gpui::Size<Pixels>,
    card_shift: Pixels,
) -> gpui::Point<Pixels> {
    let outset = px(GPUI_APP_TOAST_CLOSE_OUTSET);
    let margin = px(EDGE_MARGIN);
    let y = match middle {
        Some(middle) => (middle - (size.height + outset) / 2.0)
            .min(area.bottom() - margin - size.height)
            .max(area.top() + margin),
        None => area.bottom() - px(GPUI_APP_TOAST_BOTTOM_MARGIN) - size.height,
    };
    gpui::point(edge + px(ANCHOR_GAP) - card_shift, y)
}

/// `view`, the window's root or a view that draws chats itself, starts drawing: it has drawn no
/// chat yet.
pub(crate) fn begin_toast_frame(view: EntityId) {
    DRAWN.with_borrow_mut(|drawn| drawn.entry(view).or_default().clear());
}

/// An invisible mark beside `what`, a hosted chat or a view that draws chats itself, that says the
/// view around it drew it, `moved` from its own place.
pub(crate) fn drawn_marker(what: EntityId, moved: gpui::Point<Pixels>) -> impl IntoElement {
    canvas(
        move |_, window, _| {
            let by = window.current_view();
            DRAWN.with_borrow_mut(|drawn| {
                let drawn = drawn.entry(by).or_default();
                drawn.retain(|(known, _)| *known != what);
                drawn.push((what, moved));
            });
        },
        |_, _, _, _| {},
    )
    .absolute()
    .size_0()
}

/// How far from its own place `chat` is shown in the frame of the window whose root is `root`, or
/// `None` when it isn't in it.
fn chat_drawn(root: EntityId, chat: EntityId) -> Option<gpui::Point<Pixels>> {
    DRAWN.with_borrow(|drawn| {
        let shown_by = |view: EntityId| {
            let shown = drawn.get(&view)?.iter().find(|(what, _)| *what == chat);
            shown.map(|(_, moved)| *moved)
        };
        shown_by(root).or_else(|| {
            drawn
                .get(&root)?
                .iter()
                .find_map(|(view, _)| shown_by(*view))
        })
    })
}

/// The toast stacks of one window and what they sit next to.
pub(crate) struct ToastPlacement {
    /// The stack above a chat's controls.
    pub(crate) main: Option<gpui::Entity<GpuiAppToastWindow>>,
    /// The stack beside the sidebar.
    pub(crate) beside: Option<BesideSidebar>,
    /// The chats whose controls the main stack may sit above, best first after the ones its toasts
    /// came from and the one it already sits above. Only a chat in this frame counts
    /// (`drawn_marker`).
    pub(crate) chats: Vec<gpui::Entity<NativeChatView>>,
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
                    |_, stacks, window, cx| {
                        for (mut stack, mask) in stacks {
                            // Without a mask of its own a stack keeps the window's.
                            let mask = mask.map(|bounds| gpui::ContentMask { bounds });
                            window.with_content_mask(mask, |window| stack.paint(window, cx));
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

    /// The stacks to paint, each with the part of the window it may paint in when not all of it.
    fn prepaint(
        self,
        area: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut App,
    ) -> Vec<(AnyElement, Option<Bounds<Pixels>>)> {
        let outset = px(GPUI_APP_TOAST_CLOSE_OUTSET);
        // The × hangs over the card's left corner on macOS, so a stack's cards start one outset in.
        let card_shift = if super::super::round_close_button::close_buttons_on_left() {
            outset
        } else {
            px(0.0)
        };
        let margin = px(EDGE_MARGIN);
        let controls = self.main.as_ref().and_then(|main| {
            let stack = main.read(cx);
            let above = stack.above.get();
            let stays = self
                .chats
                .iter()
                .find(|chat| Some(chat.entity_id()) == above);
            let came_from: Vec<_> = stack.source_chats().collect();
            let mut chats = came_from.iter().chain(stays).chain(&self.chats);
            let root = window.current_view();
            let (chat, controls) = chats.find_map(|chat| {
                let moved = chat_drawn(root, chat.entity_id())?;
                let controls = chat.read(cx).toast_anchor_bounds()?;
                Some((chat.entity_id(), controls + moved))
            })?;
            stack.above.set(Some(chat));
            Some(controls)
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
        let mut main_bounds = None;
        if let Some(main) = self.main {
            let (mut stack, size) = Self::laid_out(main, card_width, window, cx);
            let origin = gpui::point(centred_x(size.width), bottom - size.height);
            stack.prepaint_at(origin, window, cx);
            main_bounds = Some(Bounds { origin, size });
            stacks.push((stack, None));
        }
        if let Some(beside) = self.beside {
            let edge = area.left() + px(beside.edge);
            let usual = px(GPUI_APP_TOAST_WIDTH);
            let wanted =
                title_width(&beside.view, window, cx).clamp(usual, px(beside.widest).max(usual));
            let width = beside_width(area, edge, wanted);
            let middle = beside.row_middle(window);
            let (mut stack, size) = Self::laid_out(beside.view, width, window, cx);
            let mut origin = beside_origin(area, edge, middle, size, card_shift);
            // Never over the chat's own toasts.
            if let Some(main) = main_bounds
                && main.intersects(&Bounds { origin, size })
            {
                origin.y = (main.top() - size.height).max(area.top() + margin);
            }
            stack.prepaint_at(origin, window, cx);
            // The card's shadow ends where the sidebar does.
            let outside = Bounds::from_corners(gpui::point(edge, area.top()), area.bottom_right());
            stacks.push((stack, Some(outside)));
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
                above: Default::default(),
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

#[cfg(test)]
mod beside_tests {
    use super::*;

    fn area(width: f32) -> Bounds<Pixels> {
        Bounds {
            origin: gpui::point(px(0.0), px(0.0)),
            size: gpui::size(px(width), px(900.0)),
        }
    }

    /// The card's left and right edges beside a sidebar that ends at `edge`, with the × on the
    /// left (macOS) or the right.
    fn card(width: f32, edge: f32, close_on_left: bool) -> (f32, f32) {
        let outset = px(GPUI_APP_TOAST_CLOSE_OUTSET);
        let shift = if close_on_left { outset } else { px(0.0) };
        let card = beside_width(area(width), px(edge), px(GPUI_APP_TOAST_WIDTH));
        let size = gpui::size(card + outset, px(60.0));
        let origin = beside_origin(area(width), px(edge), Some(px(500.0)), size, shift);
        // The × itself stays off the sidebar too.
        assert!(origin.x >= px(edge));
        let left = origin.x + shift;
        (left.as_f32(), (left + card).as_f32())
    }

    #[test]
    fn the_notice_starts_the_same_gap_outside_the_sidebar_at_any_width() {
        // The rail alone, a narrow and a wide sidebar.
        for edge in [48.0, 220.0, 389.5, 560.0] {
            for close_on_left in [true, false] {
                let (left, right) = card(1650.0, edge, close_on_left);
                assert_eq!(left, edge + ANCHOR_GAP);
                assert_eq!(right - left, GPUI_APP_TOAST_WIDTH);
            }
        }
    }

    #[test]
    fn a_narrow_window_narrows_the_notice_instead_of_moving_it_over_the_sidebar() {
        for close_on_left in [true, false] {
            let (left, right) = card(640.0, 389.5, close_on_left);
            assert_eq!(left, 389.5 + ANCHOR_GAP);
            assert!(right <= 640.0 - EDGE_MARGIN);
            assert!(right - left >= BESIDE_MIN_WIDTH);
        }
    }

    #[test]
    fn the_notice_keeps_its_rows_height_inside_the_window() {
        let size = gpui::size(px(366.0), px(60.0));
        let y = |middle: Option<f32>| {
            let origin = beside_origin(area(1650.0), px(389.5), middle.map(px), size, px(0.0));
            origin.y.as_f32()
        };
        let card_middle = (60.0 + GPUI_APP_TOAST_CLOSE_OUTSET) / 2.0;
        assert_eq!(y(Some(500.0)), 500.0 - card_middle);
        assert_eq!(y(Some(-300.0)), EDGE_MARGIN);
        assert_eq!(y(Some(2000.0)), 900.0 - EDGE_MARGIN - 60.0);
        assert_eq!(y(None), 900.0 - GPUI_APP_TOAST_BOTTOM_MARGIN - 60.0);
    }
}
