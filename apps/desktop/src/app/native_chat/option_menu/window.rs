use super::super::{appearance::ChatAppearance, mode_section, state::NativeChatView};
use crate::app::window::native_modal_kit::{SideListPlace, side_list_place};
use gpui::{
    AppContext as _, Bounds, Context, Entity, FocusHandle, Pixels, Point, ScrollHandle,
    Styled as _, Subscription, Window, WindowBounds, WindowOptions, px, size,
};
use gpui_component::Root;
use serde_json::Value;
use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

/// How many times one menu takes key status back before a key loss closes it after all, so a
/// program that refocuses the main window on every change cannot keep the two fighting.
pub(in crate::app::native_chat) const MAX_REKEYS: u32 = 20;
/// How long after a panel opens its key status is checked once.
const SETTLE_KEY_AFTER: Duration = Duration::from_millis(150);

#[cfg(target_os = "macos")]
unsafe extern "C" {
    fn GhostexGpuiPointerPressedRecently() -> bool;
    fn GhostexGpuiApplicationIsActive() -> bool;
}

/// Whether the key status a menu just lost went where the user sent it: to a pointer press
/// somewhere in the app, or away with the app itself. Anything else took it without the user.
pub(in crate::app::native_chat) fn key_loss_is_dismissal() -> bool {
    #[cfg(target_os = "macos")]
    {
        unsafe { GhostexGpuiPointerPressedRecently() || !GhostexGpuiApplicationIsActive() }
    }
    #[cfg(not(target_os = "macos"))]
    {
        true
    }
}

/// Starts watching for presses before the first menu can lose key status to one.
fn watch_pointer_presses() {
    #[cfg(target_os = "macos")]
    unsafe {
        GhostexGpuiPointerPressedRecently();
    }
}

/// Whether a row's command opens a window that takes the keyboard itself, so closing the menu must
/// not hand key status back to the window it came from.
///
/// CDXC:SessionChat 2026-10-30 WHY:
/// User: "the pop up that appears when i click on reply goes away right away i cant type in it". GPUI's `activate_window` only queues `makeKeyAndOrderFront`, so the main window took key status from the Reply popover a moment after it opened, and a popover closes on key loss. Only macOS queues it that way, which is why the GPUI web build never showed this.
/// CDXC:SessionChat 2026-12-30 WHY:
/// Closing the chat's ⋯ menu also queued `activate_window` on the main window before running `maximizeComposer` (async `SetActiveWindow`/`SetFocus` on Windows, `makeKeyAndOrderFront` on macOS, `_NET_ACTIVE_WINDOW` on Linux X11), which took keyboard focus back from `MaximizedComposer` after it opened so typing was lost until a click.
fn row_opens_key_window(command: &Value) -> bool {
    command["type"] == "replyToSelection"
        || (command["type"] == "composerHost" && command["action"] == "maximizeComposer")
}

/// How far (unscaled) a small button reaches above and below a press on it.
const PRESSED_BUTTON_REACH: f32 = 14.0;

/// The least room above its trigger (unscaled) a composer menu opens into; with less it opens
/// below.
const MIN_ROOM_ABOVE: f32 = 160.0;

/// Which edge of its trigger a composer menu lines up with. Either way it opens 4px above the
/// trigger (below it only when there is no room above) and stays inside the chat.
///
/// CDXC:SessionChat 2026-10-16 DECISION:
/// User: "model/effort picker, mode picker, statusline config all these 3 must show menu aligned to their left edge and menu appearing above. for the other menus in the composer in the chat view it should show aligned to the right side of the button/pill that triggers that menu". So the model picker, the mode and options pills and the context ring (whose tooltip reads "Statusline Config") use `Left`; More actions, Send's menu, Attach (Linux), Files and links and the working-row pills use `Right`. A menu too wide for the room on its side narrows rather than sliding off its trigger's edge; this supersedes the 2026-10-15 rule that only the pills' menus opened above.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(in crate::app::native_chat) enum MenuSide {
    Left,
    Right,
    /// A pill strip menu: above the chat box (the anchor's top), lined up with its pill (the
    /// anchor's sides) and shifted to stay inside the box, these bounds
    /// (`PillsStripCells::menu_anchor` in pills_strip.rs has the user's words).
    Pill(Bounds<Pixels>),
    /// Under the button it opens from (above it when there is no room below), never over that
    /// button's row, and between the left and right edges of these bounds (an ask's Choices,
    /// answers_menu.rs).
    Under(Bounds<Pixels>),
    /// A row of the details panel docked right of the chat (session_details/air.rs): in the chat
    /// beside the row, their tops level, as tall as it needs.
    Row,
}

/// The least room between a `MenuSide::Under` menu and the edges it stays inside (unscaled).
const UNDER_INSET: f32 = 8.0;

/// The left edge of a `MenuSide::Under` menu: its button's, else its right edge on the button's
/// right edge, and inside `within` either way.
fn under_left(
    anchor: Bounds<Pixels>,
    within: Bounds<Pixels>,
    width: Pixels,
    inset: Pixels,
) -> Pixels {
    let left = if anchor.left() + width <= within.right() - inset {
        anchor.left()
    } else {
        anchor.right() - width
    };
    left.min(within.right() - inset - width)
        .max(within.left() + inset)
}

/// How the message was going when a menu opened.
#[derive(Clone, Copy, Debug)]
struct TypingAtOpen {
    at: web_time::Instant,
    /// Opened by a click on one of the chat box's own pills, not by a hotkey.
    from_pill: bool,
    message_started: bool,
}

/// A character this soon after a menu opened was on its way before anyone could read the menu.
const STILL_TYPING: Duration = Duration::from_millis(400);

/// Whether a character typed into a menu that opened `since` ago belongs to the message.
///
/// CDXC:SessionChat 2026-12-25 WHY:
/// The accidental model change of 2026-12-24 came with a message half typed: a trackpad click opened the model list and the next letters pressed its buttons (R, C, F, A and M open lists or flip Fast mode). A pill clicked with a message started keeps the letters going into that message, unless the menu has a search field, which is where a picked model is typed too. Opened by its hotkey, the picker keeps its letters (CDXC:SessionChat 2026-09-24 in model_menu/keys.rs).
fn typing_belongs_to_message(
    from_pill: bool,
    message_started: bool,
    since: Duration,
    has_search: bool,
) -> bool {
    from_pill && (since < STILL_TYPING || (message_started && !has_search))
}

/// The text a key press types, or `None` for a shortcut or a key that types nothing.
pub(super) fn typed_text(key: &gpui::Keystroke) -> Option<String> {
    let modifiers = &key.modifiers;
    if modifiers.control || modifiers.platform || modifiers.function {
        return None;
    }
    key.key_char
        .clone()
        .filter(|text| !text.is_empty() && !text.chars().any(char::is_control))
}

pub(in crate::app::native_chat) struct ChatOptionMenu {
    pub(super) chat: gpui::WeakEntity<NativeChatView>,
    pub(super) source: gpui::AnyWindowHandle,
    pub(super) source_focus: Option<FocusHandle>,
    pub(super) source_bounds: Bounds<Pixels>,
    /// The window `source_bounds` and every panel's frame are measured in, with its display.
    owner: crate::app::window::popup_frame::PopupOwner,
    pub(super) appearance: ChatAppearance,
    pub(super) windows: Vec<gpui::WindowHandle<Root>>,
    pub(super) opening: bool,
    pub(super) closed: bool,
    /// A panel is being reopened in place (`reopen`): the same panel growing, not an open, so it
    /// does not fade in again.
    reopening: bool,
    /// A side panel is opening (`open_side_panel`): it goes left of the menu when there is room.
    side_left: bool,
    /// The panel being opened goes under, above or over the whole menu (`open_row_hint`,
    /// `open_accounts_panel`).
    side_stacked: bool,
    /// The panel opening is one of the model picker's side lists (`open_side_list`).
    side_list: bool,
    /// Where the open side list (or a plain model menu's mode list) went from the picker, or where
    /// one will go while none is open.
    pub(super) side_list_place: SideListPlace,
    /// Where each depth's panel was anchored, so a panel can reopen in place.
    /// Each open panel's anchor, width, whether it drops below its trigger, and whether a dropped
    /// list lines its right edge up with the trigger's instead of its left, then whether it is a
    /// side list (`side_list`) and whether it is stacked on the menu (`side_stacked`).
    anchors: Vec<(Bounds<Pixels>, f32, bool, bool, bool, bool)>,
    /// The id of the row a reopened mode list or plain model menu keeps highlighted.
    reselect: Option<Value>,
    parent: *mut std::ffi::c_void,
    /// Opened at the pointer (right-click menus), drawn with `MenuMetrics::CONTEXT`.
    compact: bool,
    /// How many times this menu has taken key status back (`retake_key`).
    rekeys: u32,
    /// True for a menu anchored to another surface than the chat's own pane, which today is the
    /// model pop-up over a terminal session's model pill: the chat view behind it is only its host,
    /// so the pane going off screen must not take it down.
    outside_pane: bool,
    /// The model pop-up's reasoning level Left and Right (or the Reasoning list) last moved to this visit.
    /// Kept on the menu so the Reasoning side list, a panel of its own, can set it too.
    pub(super) model_effort: Option<String>,
    /// Keeps the source window's tooltips hidden while the menu is up (`Root::suppress_tooltips`).
    tooltips: Option<gpui::TooltipSuppression>,
    /// Keeps the text selected in the source window's focused box highlighted while the menu is up.
    ///
    /// CDXC:SessionChat 2026-12-28 WHY: User: "when i select text in the chat box in ghostex and then right click the selection looks like its gone". The menu is a window of its own and takes the keyboard, and a text box paints no selection in a window that isn't active. The selection itself was never lost.
    selection_highlight: Option<gpui_base::SelectionHighlightHold>,
    /// The working-row pill this menu belongs to (`chat_pills.rs`), told when the menu goes away.
    pill: Option<&'static str>,
    /// A row opened something and the menu waits for the next pick (`stay_open`).
    stays: bool,
    /// Tells it when the window opened from it comes to the front, to go over it again.
    over: Option<Subscription>,
    /// Whether the text box may still be getting the user's typing; see [`typing_belongs_to_message`].
    typing: TypingAtOpen,
    /// Its first panel opens above the trigger on this side of it (`NativeChatView::menu_side`).
    side: Option<MenuSide>,
}

pub(super) struct ChatOptionMenuPanel {
    pub(super) menu: Entity<ChatOptionMenu>,
    pub(super) depth: usize,
    pub(super) rows: Arc<Vec<Value>>,
    pub(super) heights: Vec<f32>,
    pub(super) focus: FocusHandle,
    pub(super) selected: Option<usize>,
    /// A key moved `selected`, so Enter may run it. A mode list opens on the mode in use without it.
    pub(super) keyed: bool,
    /// The tile the arrow keys are on while the selected row is a quick row.
    pub(super) selected_tile: usize,
    /// The row under the pointer, if its hotkey shows only then.
    pub(super) hovered: Option<usize>,
    pub(super) scroll: ScrollHandle,
    pub(super) child: Option<usize>,
    /// The Switch Account panel's Customize state (`SessionAccountsPanel`'s local `customize`).
    pub(super) accounts_customize: bool,
    /// Screen bounds of the panel's account preference select, where its dropdown opens.
    pub(super) select_bounds: Rc<Cell<Bounds<Pixels>>>,
    /// The model picker's cursor, search field and open side list, when this panel is that picker.
    pub(super) model_menu: Option<super::model_menu::ModelMenuState>,
    /// The card's corner radius, the one its window was rounded to (`popup_card_radius`).
    pub(super) card_radius: Pixels,
    /// It fades in and rises as it opens (`panel_opens_animated`).
    pub(super) opens_animated: bool,
    /// The row that asks "Are you sure?" in its own place (`confirm`) after its first press, and
    /// when (gx-core confirm_in_place.rs).
    pub(super) armed: Option<(usize, web_time::Instant)>,
    /// The (i)'s modes card is open beside this menu (`hover_switch_modes`).
    pub(super) switch_modes_open: bool,
    /// The row whose hint card is open beside this menu, and the wait before one opens
    /// (row_hints.rs).
    pub(super) row_hint: Option<usize>,
    pub(super) row_hint_wait: Option<(usize, gpui::Task<()>)>,
    /// Snooze's Custom… picker, when the panel is that (snooze.rs).
    pub(super) snooze_picker: Option<Entity<crate::app::window::snooze_picker::SnoozePicker>>,
    was_active: bool,
    _activation: Subscription,
    _press: Subscription,
    _chat_subscription: Option<Subscription>,
}

impl ChatOptionMenu {
    pub(super) fn metrics(&self) -> super::geometry::MenuMetrics {
        if self.compact {
            super::geometry::MenuMetrics::CONTEXT
        } else {
            super::geometry::MenuMetrics::REGULAR
        }
    }

    /// True until the menu's first panel is on screen.
    pub(in crate::app::native_chat) fn is_opening(&self) -> bool {
        self.opening
    }

    pub(in crate::app::native_chat) fn is_outside_pane(&self) -> bool {
        self.outside_pane
    }

    /// Whether the menu's trigger is drawn in `window`.
    pub(in crate::app::native_chat) fn opened_from(&self, window: gpui::AnyWindowHandle) -> bool {
        self.source == window
    }

    pub(in crate::app::native_chat) fn set_pill(&mut self, trigger: &'static str) {
        self.pill = Some(trigger);
    }

    /// The working-row pill (or Files and links) this menu belongs to.
    pub(in crate::app::native_chat) fn pill(&self) -> Option<&'static str> {
        self.pill
    }

    /// Whether the panel at `depth`, now at `panel`, hangs above the trigger it opened from, so a
    /// change of height must keep its bottom edge (`refit_panel_height`) rather than its top, which
    /// is the edge `Window::resize` keeps.
    pub(super) fn panel_hangs_above(&self, depth: usize, panel: Bounds<Pixels>) -> bool {
        self.anchors
            .get(depth)
            .is_some_and(|&(anchor, ..)| panel.bottom() <= anchor.top())
    }

    /// The tallest (unscaled) the content of the panel at `depth` can be where it opened.
    pub(super) fn content_room(&self, depth: usize) -> f32 {
        let scale = self.appearance.scale;
        let room = self.anchors.get(depth).map_or(
            self.source_bounds.size.height - px(24.0 * scale),
            |&(anchor, ..)| self.panel_room(depth, anchor),
        );
        (f32::from(room) / scale - self.metrics().chrome()).max(0.0)
    }

    /// The tallest a composer menu's panel anchored at `anchor` can be.
    fn panel_room(&self, depth: usize, anchor: Bounds<Pixels>) -> Pixels {
        let scale = self.appearance.scale;
        let available = self.source_bounds;
        let room = available.size.height - px(24.0 * scale);
        // A menu above its trigger stays above it, as `open_panel_at` placed it.
        let room_above = anchor.top() - px(4.0 * scale) - (available.top() + px(12.0 * scale));
        let above = depth == 0
            && self
                .side
                .is_some_and(|side| !matches!(side, MenuSide::Row | MenuSide::Under(_)))
            && room_above >= px(MIN_ROOM_ABOVE * scale);
        if above { room.min(room_above) } else { room }
    }

    /// Gives the panel at `depth` a new content height, keeping the edge that faces its anchor (a
    /// pill's menu opens above the pill, so its bottom stays put while its rows come and go).
    /// Where a window cannot be moved in place (the web build), the panel reopens instead.
    pub(super) fn refit_panel_height(
        &mut self,
        depth: usize,
        height: Pixels,
        rows: Vec<Value>,
        cx: &mut Context<Self>,
    ) {
        let (Some(&(anchor, ..)), Some(&handle)) =
            (self.anchors.get(depth), self.windows.get(depth))
        else {
            return;
        };
        let scale = self.appearance.scale;
        let available = self.source_bounds;
        let height = height.min(self.panel_room(depth, anchor));
        let (source, parent) = (self.source, self.parent);
        let menu = cx.entity();
        cx.defer(move |cx| {
            let Ok(bounds) = handle.update(cx, |_, window, _| window.bounds()) else {
                return;
            };
            let top = if bounds.bottom() <= anchor.top() {
                (anchor.top() - px(4.0 * scale) - height).max(available.top() + px(12.0 * scale))
            } else {
                bounds.top()
            };
            let screen = Bounds::new(
                Point::new(bounds.left(), top),
                size(bounds.size.width, height),
            );
            let Ok(origin) = source.update(cx, |_, window, _| {
                super::super::child_window::content_bounds(window).origin
            }) else {
                return;
            };
            let frame = Bounds::new(screen.origin - origin, screen.size);
            if !super::super::child_window::move_child_window(handle.into(), parent, frame, cx) {
                menu.update(cx, |menu, cx| menu.reopen(depth, rows, cx));
            }
        });
    }

    pub(in crate::app::native_chat) fn close(
        &mut self,
        command: Option<Value>,
        cx: &mut Context<Self>,
    ) {
        self.close_with_focus(command, true, cx);
    }

    /// Fades the menu's windows out, then closes it as `close` does; at once where a fade can't
    /// run (`popup_frame::fade_out_popup_window`).
    pub(in crate::app::native_chat) fn fade_out_then_close(&mut self, cx: &mut Context<Self>) {
        if self.closed {
            return;
        }
        let reduce_motion = cx.reduce_motion();
        let wait = self
            .windows
            .iter()
            .filter_map(|handle| {
                handle
                    .update(cx, |_, window, _| {
                        crate::app::window::popup_frame::fade_out_popup_window(
                            window,
                            reduce_motion,
                        )
                    })
                    .ok()
                    .flatten()
            })
            .max();
        let Some(wait) = wait else {
            self.close(None, cx);
            return;
        };
        cx.spawn(async move |menu, cx| {
            cx.background_executor().timer(wait).await;
            let _ = menu.update(cx, |menu, cx| menu.close(None, cx));
        })
        .detach();
    }

    pub(in crate::app::native_chat) fn close_with_focus(
        &mut self,
        command: Option<Value>,
        restore_focus: bool,
        cx: &mut Context<Self>,
    ) {
        if self.closed {
            return;
        }
        self.closed = true;
        self.over = None;
        if self.stays {
            crate::app::window::popup_dismissal::set_staying_list(None);
        }
        self.tooltips = None;
        self.selection_highlight = None;
        let restore_focus = restore_focus && !command.as_ref().is_some_and(row_opens_key_window);
        let windows = std::mem::take(&mut self.windows);
        let source = self.source;
        let focus = self.source_focus.clone();
        let chat = self.chat.clone();
        let identity = cx.entity_id();
        let pill = self.pill.take();
        cx.defer(move |cx| {
            let was_frontmost = crate::app::window_activation::may_take_keyboard(cx);
            for handle in windows.into_iter().rev() {
                let _ = handle.update(cx, |_, window, _| window.remove_window());
            }
            let _ = source.update(cx, |_, window, cx| {
                // The window may stay inactive (a click into another app), which draws nothing by
                // itself, and its box shows no selection then.
                window.refresh();
                if restore_focus {
                    crate::app::window_activation::activate_window_if_allowed(
                        window,
                        was_frontmost,
                        "chat option menu closed",
                    );
                    if let Some(focus) = focus {
                        focus.focus(window, cx);
                    }
                }
                let _ = chat.update(cx, |chat, cx| {
                    if chat
                        .option_menu
                        .as_ref()
                        .is_some_and(|menu| menu.entity_id() == identity)
                    {
                        chat.option_menu = None;
                        chat.menu_toggle.note_closed();
                    }
                    if let Some(pill) = pill {
                        chat.pill_menu_closed(pill, cx);
                    }
                    if let Some(command) = command {
                        chat.handle_action(
                            &super::super::actions::NativeChatAction { command },
                            window,
                            cx,
                        );
                    }
                    cx.notify();
                });
            });
        });
    }

    /// CDXC:SessionChat 2026-10-09 WHY:
    /// GPUI reports a window's activation from a task queued after the platform event, so when a press moves key status from a submenu back to its parent panel (clicking View or Switch Account again to close it), the submenu's "inactive" report runs before the parent's "active" one and every panel still read inactive: the whole menu closed as a click-away instead of the row's toggle closing only its submenu. The platform's key window is already the parent by then, so it is asked first.
    fn any_window_active(&self, cx: &mut Context<Self>) -> bool {
        if cx.active_window().is_some_and(|active| {
            self.windows
                .iter()
                .any(|handle| handle.window_id() == active.window_id())
        }) {
            return true;
        }
        self.windows.iter().any(|handle| {
            handle
                .update(cx, |_, window, _| window.is_window_active())
                .unwrap_or(false)
        })
    }

    /// CDXC:SessionChat 2026-09-22 WHY:
    /// A key loss closes the menu only when the user caused it. On one customer's machine every
    /// chat menu (model, mode, options) showed for a frame and closed, on the same code that works
    /// elsewhere: the main window took key status back the moment the menu had it. AppKit does that
    /// on its own when the app's activation is still completing as the menu opens (a press on an
    /// inactive Ghostex both activates it and opens the menu), and window-focus utilities do it on
    /// any focus change. Neither is a press, so unless a mouse button is down, a press was seen
    /// within the last moments, or the app itself is no longer active, the menu takes key status
    /// back instead of closing, up to `MAX_REKEYS` times.
    fn check_active(&mut self, cx: &mut Context<Self>) {
        if self.stays || self.opening || self.closed || self.any_window_active(cx) {
            return;
        }
        if self.retake_key(cx) {
            return;
        }
        self.dismiss(cx);
    }

    /// Closes the menu the user clicked away from, leaving focus where the click put it.
    pub(in crate::app::native_chat) fn dismiss(&mut self, cx: &mut Context<Self>) {
        if self.closed {
            return;
        }
        // The press that took the window away is the one a trigger is about to report as a
        // click, so the trigger it belonged to is remembered before the menu goes (menu_toggle.rs).
        let _ = self
            .chat
            .update(cx, |chat, _| chat.menu_toggle.note_dismissed());
        self.close_with_focus(None, false, cx);
    }

    /// A row of Chat Resources opened something: the list stays for the next pick while the
    /// keyboard goes to what it opened.
    ///
    /// CDXC:SessionChat 2027-01-01 DECISION:
    /// User: "for this one let's keep resources open when i click on one to open it please right now i keep needing to lcick again on it to pick anbother one". The list stays over what a row opened, and the user closes it: its pill, Escape in it or in the chat, or a click in Ghostex beside it. The click that puts the page aside leaves it, so the list is there for the next page; the click after that closes it. The phone's list stays under the page's sheet (ChatPills.tsx).
    pub(in crate::app::native_chat) fn stay_open(&mut self, _cx: &mut Context<Self>) {
        #[cfg(target_os = "linux")]
        if !self.stays
            && let Some(window) = self.windows.first().copied()
        {
            // The click that asks for this is still in that window.
            _cx.defer(move |cx| {
                let _ = window.update(cx, |_, window, _| {
                    window.set_window_title(&crate::linux_hyprland::staying_menu_title())
                });
            });
        }
        self.stays = true;
        crate::app::window::popup_dismissal::set_staying_list(self.first_window());
    }

    pub(in crate::app::native_chat) fn first_window(&self) -> Option<gpui::AnyWindowHandle> {
        self.windows.first().map(|window| (*window).into())
    }

    pub(in crate::app::native_chat) fn stays(&self) -> bool {
        self.stays && !self.closed
    }

    /// `opened` shows what a row opened: the menu stays over it, also after a click in it.
    pub(in crate::app::native_chat) fn stay_over(
        &mut self,
        opened: gpui::AnyWindowHandle,
        cx: &mut Context<Self>,
    ) {
        use crate::app::window::popup_dismissal::raise_staying_list;
        let menu = cx.entity();
        cx.defer(move |cx| {
            let over = opened.update(cx, |_, window, cx| {
                menu.update(cx, |_, cx| {
                    cx.observe_window_activation(window, |_, window, cx| {
                        if window.is_window_active() {
                            raise_staying_list(cx);
                        }
                    })
                })
            });
            menu.update(cx, |menu, cx| {
                menu.over = over.ok();
                raise_staying_list(cx);
            });
        });
    }

    /// A press in Ghostex outside the menu.
    fn pressed_elsewhere(
        &mut self,
        press: crate::app::window::popup_dismissal::MainWindowPointerPress,
        cx: &mut Context<Self>,
    ) {
        if !self.stays {
            // Elsewhere the press takes the keyboard from the menu, which closes it.
            if cfg!(target_os = "linux") {
                self.dismiss(cx);
            }
            return;
        }
        // A press in the page that was opened, or the one that put it aside, leaves the list.
        let put_page_aside = || {
            let chat = self.chat.upgrade()?;
            let app = chat.read(cx).config.app.as_ref()?.upgrade()?;
            Some(app.read(cx).press_put_resources_page_aside(press.at, cx))
        };
        if press.window == self.source.window_id() && !put_page_aside().unwrap_or(false) {
            self.dismiss(cx);
        }
    }

    /// Makes the deepest panel key again when nothing the user did took key status away.
    fn retake_key(&mut self, cx: &mut Context<Self>) -> bool {
        if self.rekeys >= MAX_REKEYS || key_loss_is_dismissal() {
            return false;
        }
        let Some(handle) = self.windows.last().copied() else {
            return false;
        };
        self.rekeys += 1;
        let _ = handle.update(cx, |_, window, cx| {
            crate::app::window_activation::activate_window_if_frontmost(
                window,
                cx,
                "chat option menu",
            );
        });
        true
    }

    /// A panel that opened while the app was still being activated never became key, and so was
    /// never told it lost it: checked once after it opened, it takes key status the same way.
    fn settle_key(&mut self, cx: &mut Context<Self>) {
        if self.opening || self.closed || self.any_window_active(cx) {
            return;
        }
        self.retake_key(cx);
    }

    pub(super) fn typing_belongs_to_message(&self, has_search: bool) -> bool {
        typing_belongs_to_message(
            self.typing.from_pill,
            self.typing.message_started,
            self.typing.at.elapsed(),
            has_search,
        )
    }

    /// Closes the menu with nothing changed and types `text` in the chat box.
    pub(super) fn close_and_type(&mut self, text: String, cx: &mut Context<Self>) {
        if self.closed {
            return;
        }
        let (chat, source) = (self.chat.clone(), self.source);
        self.close(None, cx);
        cx.defer(move |cx| {
            let _ = source.update(cx, |_, window, cx| {
                let _ = chat.update(cx, |chat, cx| {
                    chat.insert_composer_drop_text(&text, window, cx)
                });
            });
        });
    }

    /// Runs a chat command without closing the menu (Switch Account panel controls).
    pub(super) fn dispatch(&mut self, command: Value, cx: &mut Context<Self>) {
        let chat = self.chat.clone();
        cx.defer(move |cx| {
            let _ = chat.update(cx, |chat, cx| chat.invoke(command, cx));
        });
    }

    pub(super) fn truncate(&mut self, depth: usize, focus_parent: bool, cx: &mut Context<Self>) {
        if self.windows.len() <= depth {
            return;
        }
        let windows = self.windows.split_off(depth);
        let parent = self.windows.last().copied();
        cx.defer(move |cx| {
            // CDXC:ContextMenus 2026-11-12 WHY: The parent takes key status before the submenu's window goes. Removing the key window first left no window of the menu active for a moment, and with the press that shut the submenu still recent that read as a click away, closing the whole menu (the dock row's Snooze).
            if focus_parent && let Some(parent) = parent {
                let _ = parent.update(cx, |_, window, cx| {
                    crate::app::window_activation::activate_window_if_frontmost(
                        window,
                        cx,
                        "chat option submenu closed",
                    );
                });
            }
            for handle in windows.into_iter().rev() {
                let _ = handle.update(cx, |_, window, _| window.remove_window());
            }
        });
    }

    pub(super) fn open_panel(
        &mut self,
        rows: Vec<Value>,
        anchor: Bounds<Pixels>,
        width: f32,
        depth: usize,
        cx: &mut Context<Self>,
    ) {
        self.open_panel_at(rows, anchor, width, depth, false, false, cx);
    }

    /// A side panel beside the open menu, one level down (the Boost menu's preview,
    /// native_chat/boosts.rs): left of `anchor` when there is room, else right of it.
    /// CDXC:Boosts 2026-11-20 DECISION: User: the Boost menu's preview card "should appear to the
    /// LEFT of the Boost menu, not the right" (the pill sits at the strip's right end, so the menu
    /// and its preview read right to left toward the chat).
    pub(in crate::app::native_chat) fn open_side_panel(
        &mut self,
        rows: Vec<Value>,
        anchor: Bounds<Pixels>,
        width: f32,
        cx: &mut Context<Self>,
    ) {
        self.side_left = true;
        self.open_panel(rows, anchor, width, 1, cx);
        self.side_left = false;
    }

    /// A row's hint card (row_hints.rs) beside the menu's `panel`, level with its row at `anchor`.
    /// In a chat too narrow for it on either side it opens under the whole menu, or above it, since
    /// clamped beside it the card covered the rows it explains.
    pub(super) fn open_row_hint(
        &mut self,
        rows: Vec<Value>,
        anchor: Bounds<Pixels>,
        panel: Bounds<Pixels>,
        width: f32,
        cx: &mut Context<Self>,
    ) {
        let scale = self.appearance.scale;
        let needed = px((width + 4.0 + 12.0) * scale);
        let available = self.source_bounds;
        self.side_stacked =
            panel.left() - available.left() < needed && available.right() - panel.right() <= needed;
        let anchor = if self.side_stacked { panel } else { anchor };
        self.open_side_panel(rows, anchor, width, cx);
        self.side_stacked = false;
    }

    /// Accounts & limits beside the menu's `panel`, level with its row at `anchor`. With too little
    /// room on both sides it keeps its width and opens under the whole menu, above it, or in its
    /// place, since clamped beside the menu it covered part of it.
    pub(super) fn open_accounts_panel(
        &mut self,
        rows: Vec<Value>,
        anchor: Bounds<Pixels>,
        panel: Bounds<Pixels>,
        depth: usize,
        cx: &mut Context<Self>,
    ) {
        let scale = self.appearance.scale;
        let width = super::accounts::ACCOUNT_PANEL_WIDTH;
        let needed = px((width + 4.0 + 12.0) * scale);
        let available = self.source_bounds;
        self.side_stacked =
            panel.left() - available.left() < needed && available.right() - panel.right() <= needed;
        // In the menu's place it hides all of it.
        let (anchor, width) = if self.side_stacked {
            (panel, width.max(f32::from(panel.size.width) / scale))
        } else {
            (anchor, width)
        };
        self.open_panel(rows, anchor, width, depth, cx);
        self.side_stacked = false;
    }

    /// One of the model picker's side lists, at `depth`: placed by `side_list_place`, and it takes
    /// the keyboard, unlike `open_side_panel`.
    pub(super) fn open_side_list(
        &mut self,
        rows: Vec<Value>,
        anchor: Bounds<Pixels>,
        width: f32,
        depth: usize,
        cx: &mut Context<Self>,
    ) {
        self.side_list = true;
        self.open_panel(rows, anchor, width, depth, cx);
        self.side_list = false;
    }

    /// Whether a side panel is open beside the menu.
    pub(in crate::app::native_chat) fn has_side_panel(&self) -> bool {
        self.windows.len() > 1
    }

    /// Closes the side panel beside the menu, leaving the menu open.
    pub(in crate::app::native_chat) fn close_side_panel(&mut self, cx: &mut Context<Self>) {
        self.truncate(1, false, cx);
    }

    /// A select's list: below its trigger (above when there is no room), left edges aligned.
    pub(super) fn open_dropdown(
        &mut self,
        rows: Vec<Value>,
        anchor: Bounds<Pixels>,
        width: f32,
        depth: usize,
        cx: &mut Context<Self>,
    ) {
        self.open_panel_at(rows, anchor, width, depth, true, false, cx);
    }

    /// A select's list opened from a pill menu's body (the Chat Resources filter), which the
    /// chat draws: below its trigger like `open_dropdown`, but with its right edge on the
    /// trigger's, so a trigger at a panel's right end opens its list leftwards, inside the panel.
    pub(in crate::app::native_chat) fn open_select_list_right_aligned(
        &mut self,
        rows: Vec<Value>,
        anchor: Bounds<Pixels>,
        width: f32,
        depth: usize,
        cx: &mut Context<Self>,
    ) {
        self.open_panel_at(rows, anchor, width, depth, true, true, cx);
    }

    /// Reopens the panel at `depth` with new rows, re-placed against its original anchor.
    /// The Switch Account panel uses this when it grows past the room below its top edge.
    pub(super) fn reopen(&mut self, depth: usize, rows: Vec<Value>, cx: &mut Context<Self>) {
        if let Some(&(anchor, width, below, right, side_list, stacked)) = self.anchors.get(depth) {
            self.reopening = true;
            self.side_list = side_list;
            self.side_stacked = stacked;
            self.open_panel_at(rows, anchor, width, depth, below, right, cx);
            self.side_list = false;
            self.side_stacked = false;
            self.reopening = false;
        }
    }

    fn open_panel_at(
        &mut self,
        mut rows: Vec<Value>,
        anchor: Bounds<Pixels>,
        width: f32,
        depth: usize,
        below: bool,
        right_aligned: bool,
        cx: &mut Context<Self>,
    ) {
        if self.closed || rows.is_empty() {
            return;
        }
        self.anchors.truncate(depth);
        self.anchors.push((
            anchor,
            width,
            below,
            right_aligned,
            self.side_list,
            self.side_stacked,
        ));
        let reselect = self.reselect.take();
        for row in &mut rows {
            if let Some(action) = row["hotkeyAction"].as_str() {
                row["detail"] = crate::app::hotkeys::gpui_configured_hotkey_label(action).into();
            }
        }
        self.truncate(depth, false, cx);
        // CDXC:Boosts 2026-11-27 WHY: the Boost menu's preview (the one side panel) opens on a
        // row's hover or highlight while the menu's filter field is being typed in; taking key
        // status sent the next letters to the preview card, so it opens without it.
        let takes_focus = !self.side_left;
        let scale = self.appearance.scale;
        let available = self.source_bounds;
        let metrics = self.metrics();
        let width = width + super::geometry::letters_width(&rows);
        let width = if self.compact {
            super::geometry::fit_width(&rows, width, &self.appearance, cx)
        } else {
            super::geometry::width_for_details(&rows, width, &self.appearance, cx)
        };
        let width = px(width * scale).min(available.size.width - px(24.0 * scale));
        // A composer menu keeps its edge on its trigger's: when the room on that side is too narrow
        // it narrows instead of sliding past the trigger (the clamp below would otherwise push it).
        let side = self.side.filter(|_| depth == 0 && !below);
        let beside_row = side == Some(MenuSide::Row);
        let side = side.filter(|_| !beside_row);
        let width = match side {
            Some(MenuSide::Right) => {
                width.min(anchor.right() - available.left() - px(12.0 * scale))
            }
            // CDXC:SessionChat 2026-11-09 DECISION: User: the Context window popover's text got the model name's size and "never clip or wrap mid-number": on a narrow chat the room right of the ring is a fraction of the popover, so it keeps its width and slides left to stay inside the chat (the clamp below) instead of narrowing to that room. Every other Left menu still narrows (2026-10-16).
            Some(MenuSide::Left) if rows.first().is_some_and(|row| row["context"].is_object()) => {
                width
            }
            Some(MenuSide::Left) => width.min(available.right() - px(12.0 * scale) - anchor.left()),
            Some(MenuSide::Pill(within)) => width.min(within.size.width),
            Some(MenuSide::Row | MenuSide::Under(_)) | None => width,
        };
        let under = match self.side {
            Some(MenuSide::Under(within)) if depth == 0 && below => Some(within),
            _ => None,
        };
        let width = match under {
            Some(within) => width
                .max(anchor.size.width)
                .min(within.size.width - px(2.0 * UNDER_INSET * scale)),
            None => width,
        };
        // CDXC:ContextMenus 2026-11-29 SEE-ALSO: a quick row's tiles that don't fit this width at
        // their normal size become rows under it (gx-core sidebar_menu/quick_fit.rs), as in the
        // sidebar's menus (native_sidebar/menu_tile_fit.rs); a moved tile shows its hotkey too.
        {
            use ghostex_gx_core::quick_tiles::{fit_quick_rows, quick_tiles_that_fit_at};
            let inner = f32::from(width) / scale - metrics.chrome();
            let min_tile = super::geometry::quick_tile_min_width(&rows, &self.appearance, cx);
            if fit_quick_rows(&mut rows, quick_tiles_that_fit_at(inner, min_tile)) {
                for row in &mut rows {
                    if let Some(action) = row["hotkeyAction"].as_str() {
                        row["detail"] =
                            crate::app::hotkeys::gpui_configured_hotkey_label(action).into();
                    }
                }
            }
        }
        let heights = match super::geometry::measure_rows(
            &rows,
            f32::from(width) / scale,
            metrics,
            &self.appearance,
            cx,
        ) {
            Ok(heights) => heights,
            Err(error) => {
                let _ = self.chat.update(cx, |chat, cx| {
                    chat.error = Some(error.to_string());
                    cx.notify();
                });
                return;
            }
        };
        let preferred_height = px((metrics.chrome()
            + heights.iter().sum::<f32>()
            + metrics.gap * (rows.len().saturating_sub(1)) as f32)
            * scale);
        let height = preferred_height.min(available.size.height - px(24.0 * scale));
        let margin = px(12.0 * scale);
        // A composer menu that opens upward keeps to the room above its trigger, so a tall one
        // (the Approvals menu with a long command) scrolls inside instead of dropping over the
        // chat box and its pills. Only when that room is too small does it open below.
        let room_above = anchor.top() - px(4.0 * scale) - (available.top() + margin);
        // A model picker needs room for its fixed rows plus at least one model. If the
        // space above the composer is smaller, use the same placement as other short panes.
        let min_room = if rows.first().is_some_and(|row| row["modelMenu"].is_object()) {
            (preferred_height - px(super::model_menu::LIST_SHRINK * scale))
                .max(px(MIN_ROOM_ABOVE * scale))
        } else {
            px(MIN_ROOM_ABOVE * scale)
        };
        let height = if side.is_some() && room_above >= min_room {
            height.min(room_above)
        } else {
            height
        };
        let place_beside = |left: Pixels, right: Pixels, width: Pixels| {
            side_list_place(
                left,
                right,
                width,
                available.left() + margin,
                available.right() - margin,
                px(4.0 * scale),
            )
        };
        let side_list = self
            .side_list
            .then(|| place_beside(anchor.left(), anchor.right(), width));
        if let Some(place) = side_list {
            self.side_list_place = place;
        }
        // Over the picker, the list scrolls rather than cover the row it belongs to.
        let height = if side_list == Some(SideListPlace::Over) {
            let above = anchor.top() - px(4.0 * scale) - (available.top() + margin);
            let below = available.bottom() - margin - (anchor.bottom() + px(4.0 * scale));
            height.min(above.max(below))
        } else {
            height
        };
        // Whichever side of the button has more room when neither holds it all: it scrolls there.
        let height = if under.is_some() {
            let room_below = available.bottom() - margin - (anchor.bottom() + px(4.0 * scale));
            height.min(room_above.max(room_below) - px(1.0))
        } else {
            height
        };
        let x = if let Some(within) = under {
            under_left(anchor, within, width, px(UNDER_INSET * scale))
        } else if let Some(place) = side_list {
            match place {
                SideListPlace::Left => anchor.left() - width - px(4.0 * scale),
                SideListPlace::Right => anchor.right() + px(4.0 * scale),
                SideListPlace::Over => anchor.right() - width - px(4.0 * scale),
            }
        } else if below && right_aligned {
            anchor.right() - width
        } else if let Some(MenuSide::Pill(within)) = side {
            super::super::pills_strip::strip_menu_left(anchor, within, width)
        } else if below || side == Some(MenuSide::Left) {
            anchor.left()
        } else if depth == 0 {
            anchor.right() - width
        } else if self.side_stacked {
            anchor.left()
        } else if self.side_left
            && anchor.left() - px(4.0 * scale) - width >= available.left() + margin
        {
            anchor.left() - width - px(4.0 * scale)
        } else if anchor.right() + px(4.0 * scale) + width < available.right() - margin {
            anchor.right() + px(4.0 * scale)
        } else {
            anchor.left() - width - px(4.0 * scale)
        };
        // A plain model menu's mode list is a submenu, not a side list; its arrow keys still need
        // the side it opened on (`on_key_down` in render.rs).
        if side_list.is_none() && depth > 0 && mode_section::is_mode_list(&rows) {
            self.side_list_place = if x < anchor.left() {
                SideListPlace::Left
            } else {
                SideListPlace::Right
            };
        }
        let y = if side_list == Some(SideListPlace::Over) {
            // Over the picker, next to the row it belongs to, so the row stays in view.
            let above = anchor.top() - px(4.0 * scale) - height;
            if above >= available.top() + margin {
                above
            } else {
                anchor.bottom() + px(4.0 * scale)
            }
        } else if beside_row {
            anchor.top()
        } else if side.is_some()
            && anchor.top() - px(4.0 * scale) - height >= available.top() + margin
        {
            anchor.top() - height - px(4.0 * scale)
        } else if depth == 0 || below || self.side_stacked {
            if anchor.bottom() + px(4.0 * scale) + height < available.bottom() - margin {
                anchor.bottom() + px(4.0 * scale)
            } else if self.side_stacked
                && rows.first().is_some_and(|row| row["accounts"].is_object())
                && anchor.top() - px(4.0 * scale) - height < available.top() + margin
            {
                // No room above the menu either: in its place, kept inside the chat below.
                anchor.top()
            } else {
                anchor.top() - height - px(4.0 * scale)
            }
        } else {
            anchor.top()
        };
        let bounds = Bounds::new(
            Point::new(
                x.max(available.left() + margin)
                    .min(available.right() - width - margin),
                y.max(available.top() + margin)
                    .min(available.bottom() - height - margin),
            ),
            size(width, height),
        );
        // The picker's chevrons point at the side its lists will open on.
        if rows.first().is_some_and(|row| row["modelMenu"].is_object()) {
            let list = px(super::model_menu::FLYOUT_WIDTH * scale);
            self.side_list_place = place_beside(bounds.left(), bounds.right(), list);
        }
        let menu = cx.entity();
        let parent = self.parent;
        #[cfg(target_os = "linux")]
        let owner = self.source;
        let accounts_customize = rows.first().is_some_and(|row| row["customize"] == true);
        let fade_in = !self.reopening
            && rows
                .first()
                .is_some_and(|row| panel_opens_animated(row, depth));
        self.opening = true;
        // Under window glass the menu's window blurs what is behind it, rounded to the card.
        let glass = crate::app::helpers::window_glass_active();
        let corner_radius = crate::app::window::popup_frame::popup_card_radius(
            px(
                if rows.first().is_some_and(|row| row["modelMenu"].is_object()) {
                    super::model_menu::CARD_RADIUS
                } else {
                    metrics.radius
                } * scale,
            ),
            glass,
        );
        // The model picker's side list draws the picker's card radius in a window rounded to the
        // menus' own radius, as it always has outside Windows.
        let card_radius = if rows
            .first()
            .is_some_and(|row| row["modelMenuFlyout"].is_object())
        {
            crate::app::window::popup_frame::popup_card_radius(
                px(super::model_menu::CARD_RADIUS * scale),
                glass,
            )
        } else {
            corner_radius
        };
        let display_id = self.owner.display_for(bounds, cx);
        let source = self.source;
        cx.defer(move |cx| {
            // CDXC:SessionChat 2026-11-14 WHY: The menu opens a tick after it was asked for; when the window it was opened from closed in between, it belongs nowhere, and opening it anyway failed on X11 ("X11 transient owner is no longer open" in a failed card). It closes instead.
            if !cx.windows().contains(&source) {
                menu.update(cx, |menu, cx| {
                    menu.opening = false;
                    menu.close(None, cx);
                });
                return;
            }
            let result = cx.open_window(
                WindowOptions {
                    kind: crate::app::window::popup_frame::menu_window_kind(),
                    window_decorations: crate::app::window::popup_frame::child_window_decorations(),
                    #[cfg(target_os = "linux")]
                    x11_parent: Some(owner),
                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                    display_id,
                    titlebar: None,
                    focus: takes_focus,
                    show: true,
                    is_movable: false,
                    is_resizable: false,
                    is_minimizable: false,
                    app_id: crate::gpui_platform_window_app_id(),
                    icon: crate::gpui_platform_window_icon(),
                    window_background: if glass {
                        gpui::WindowBackgroundAppearance::Blurred
                    } else {
                        gpui::WindowBackgroundAppearance::Transparent
                    },
                    ..Default::default()
                },
                {
                    let menu = menu.clone();
                    move |window, cx| {
                        crate::app::window::popup_frame::round_popup_window(
                            window,
                            corner_radius,
                            glass,
                        );
                        crate::app::helpers::apply_frosted_menu_blur(window);
                        crate::app::window::popup_frame::strip_gpui_popup_window_frame(window);
                        crate::app::window::attach_gpui_app_modal_window_to_main_window(
                            window, parent,
                        );
                        if fade_in {
                            crate::app::window::popup_frame::fade_in_popup_window(
                                window,
                                cx.reduce_motion(),
                            );
                        }
                        let panel = cx.new(|cx| {
                            let focus = cx.focus_handle();
                            focus.focus(window, cx);
                            let activation = cx.observe_window_activation(
                                window,
                                |panel: &mut ChatOptionMenuPanel, window, cx| {
                                    if window.is_window_active() {
                                        panel.was_active = true;
                                    } else if panel.was_active {
                                        crate::app::window::popup_dismissal::dismiss_on_focus_loss(
                                            panel,
                                            window,
                                            cx,
                                            |panel, _, cx| {
                                                let menu = panel.menu.clone();
                                                cx.defer(move |cx| {
                                                    menu.update(cx, |menu, cx| {
                                                        menu.check_active(cx)
                                                    })
                                                });
                                            },
                                        );
                                    }
                                },
                            );
                            let press =
                                crate::app::window::popup_dismissal::observe_press_elsewhere(
                                    window,
                                    cx,
                                    |panel: &mut ChatOptionMenuPanel, press, _, cx| {
                                        let menu = panel.menu.clone();
                                        cx.defer(move |cx| {
                                            menu.update(cx, |menu, cx| {
                                                menu.pressed_elsewhere(press, cx)
                                            })
                                        });
                                    },
                                );
                            let chat_subscription = if rows
                                .first()
                                .is_some_and(|row| row["accounts"].is_object())
                            {
                                menu.read(cx).chat.upgrade().map(|chat| {
                                    cx.observe_in(
                                        &chat,
                                        window,
                                        |panel: &mut ChatOptionMenuPanel, chat, window, cx| {
                                            let next = &chat.read(cx).snapshot["accountPanel"];
                                            if !next.is_object()
                                                || panel
                                                    .rows
                                                    .first()
                                                    .is_some_and(|row| &row["accounts"] == next)
                                            {
                                                return;
                                            }
                                            panel.rows = Arc::new(vec![
                                                serde_json::json!({"accounts":next.clone()}),
                                            ]);
                                            panel.refit_accounts(window, cx);
                                        },
                                    )
                                })
                            } else if rows.first().is_some_and(|row| row["context"].is_object()) {
                                menu.read(cx).chat.upgrade().map(|chat| {
                                    cx.observe_in(
                                        &chat,
                                        window,
                                        |panel: &mut ChatOptionMenuPanel, chat, window, cx| {
                                            let next = &chat.read(cx).snapshot["contextMeter"];
                                            if panel
                                                .rows
                                                .first()
                                                .is_some_and(|row| &row["context"] == next)
                                            {
                                                return;
                                            }
                                            let next = next.clone();
                                            panel.rows =
                                                Arc::new(vec![serde_json::json!({"context":next})]);
                                            let appearance = panel.menu.read(cx).appearance.clone();
                                            let height = match super::context::height(
                                                &next,
                                                window.bounds().size.width.as_f32()
                                                    / appearance.scale,
                                                &appearance,
                                                cx,
                                            ) {
                                                Ok(height) => height,
                                                Err(error) => {
                                                    let chat = panel.menu.read(cx).chat.clone();
                                                    cx.defer(move |cx| {
                                                        let _ = chat.update(cx, |chat, cx| {
                                                            chat.error = Some(error.to_string());
                                                            cx.notify();
                                                        });
                                                    });
                                                    return;
                                                }
                                            };
                                            panel.heights = vec![height];
                                            let available = panel.menu.read(cx).source_bounds;
                                            let desired = px((height + 14.0) * appearance.scale);
                                            // The context ring's panel hangs above the ring: its
                                            // bottom stays and its top moves.
                                            let depth = panel.depth;
                                            if panel
                                                .menu
                                                .read(cx)
                                                .panel_hangs_above(depth, window.bounds())
                                            {
                                                let rows =
                                                    vec![serde_json::json!({"context":next})];
                                                panel.menu.update(cx, |menu, cx| {
                                                    menu.refit_panel_height(
                                                        depth, desired, rows, cx,
                                                    )
                                                });
                                                cx.notify();
                                                return;
                                            }
                                            window.resize(size(
                                                window.bounds().size.width,
                                                desired.min(
                                                    available.bottom()
                                                        - window.bounds().top()
                                                        - px(12.0 * appearance.scale),
                                                ),
                                            ));
                                            cx.notify();
                                        },
                                    )
                                })
                            } else if rows.first().is_some_and(|row| row["pillMenu"].is_object()) {
                                menu.read(cx).chat.upgrade().map(|chat| {
                                    cx.observe_in(
                                        &chat,
                                        window,
                                        |panel: &mut ChatOptionMenuPanel, chat, _, cx| {
                                            panel.pill_menu_changed(&chat, cx)
                                        },
                                    )
                                })
                            } else if rows.first().is_some_and(|row| row["modelMenu"].is_object()) {
                                menu.read(cx).chat.upgrade().map(|chat| {
                                    cx.observe(&chat, |panel: &mut ChatOptionMenuPanel, _, cx| {
                                        panel.model_menu_changed(cx)
                                    })
                                })
                            } else if mode_section::is_mode_list(&rows)
                                || mode_section::has_mode_row(&rows)
                            {
                                menu.read(cx).chat.upgrade().map(|chat| {
                                    cx.observe_in(
                                        &chat,
                                        window,
                                        |panel: &mut ChatOptionMenuPanel, chat, window, cx| {
                                            panel.mode_rows_changed(&chat, window, cx)
                                        },
                                    )
                                })
                            } else {
                                None
                            };
                            let model_menu =
                                super::model_menu::ModelMenuState::new(&rows, &menu, window, cx);
                            // Made after the panel took the keyboard, which it hands to its
                            // number field.
                            let snooze_picker = ChatOptionMenu::panel_snooze_picker(
                                &menu, depth, &rows, window, cx,
                            );
                            // A mode list opens on the mode in use, so the arrows start there; one
                            // reopened in place stays on the row it was on.
                            let keyed = reselect.is_some();
                            let selected = reselect
                                .and_then(|id| rows.iter().position(|row| row["id"] == id))
                                .or_else(|| {
                                    mode_section::is_mode_list(&rows)
                                        .then(|| rows.iter().position(|row| row["checked"] == true))
                                        .flatten()
                                });
                            ChatOptionMenuPanel {
                                menu,
                                depth,
                                rows: Arc::new(rows),
                                heights,
                                focus,
                                selected,
                                keyed,
                                selected_tile: 0,
                                hovered: None,
                                scroll: Default::default(),
                                child: None,
                                accounts_customize,
                                select_bounds: Rc::new(Cell::new(Bounds::default())),
                                model_menu,
                                card_radius,
                                opens_animated: fade_in,
                                armed: None,
                                switch_modes_open: false,
                                row_hint: None,
                                row_hint_wait: None,
                                snooze_picker,
                                was_active: window.is_window_active(),
                                _activation: activation,
                                _press: press,
                                _chat_subscription: chat_subscription,
                            }
                        });
                        cx.new(|cx| {
                            Root::new(panel, window, cx)
                                .bordered(false)
                                .bg(gpui::transparent_black())
                        })
                    }
                },
            );
            let settle = menu.clone();
            cx.spawn(async move |cx| {
                cx.background_executor().timer(SETTLE_KEY_AFTER).await;
                cx.update(|cx| settle.update(cx, |menu, cx| menu.settle_key(cx)));
            })
            .detach();
            menu.update(cx, |menu, cx| {
                menu.opening = false;
                match result {
                    Ok(handle) if !menu.closed => menu.windows.push(handle),
                    Ok(handle) => {
                        let _ = handle.update(cx, |_, window, _| window.remove_window());
                    }
                    Err(error) => {
                        let _ = menu.chat.update(cx, |chat, cx| {
                            chat.error = Some(
                                crate::app::native_chat::child_window::window_open_failed(error),
                            );
                            cx.notify();
                        });
                        menu.close(None, cx);
                    }
                }
            });
        });
    }
}

impl ChatOptionMenuPanel {
    /// The chat published a new snapshot while a mode list, or a plain model menu with the Mode row,
    /// is open: the rows follow it in place, and the panel is placed again when their heights changed.
    fn mode_rows_changed(
        &mut self,
        chat: &Entity<NativeChatView>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let snapshot = chat.read(cx).snapshot.clone();
        let next = if mode_section::is_mode_list(&self.rows) {
            // The list under the mode's own button closes on a pick (`show_option_menu`).
            let rows = match self.rows.iter().any(|row| row["keepOpen"] == true) {
                true => mode_section::mode_view(&snapshot)["rows"].clone(),
                false => Value::Array(mode_section::mode_button_rows(&snapshot)),
            };
            rows.as_array().cloned().unwrap_or_default()
        } else {
            mode_section::model_rows_with_mode(&snapshot)
        };
        if next == *self.rows {
            return;
        }
        let depth = self.depth;
        if next.is_empty() {
            self.menu
                .update(cx, |menu, cx| menu.truncate(depth, true, cx));
            return;
        }
        let (appearance, metrics) = {
            let menu = self.menu.read(cx);
            (menu.appearance.clone(), menu.metrics())
        };
        let width = window.bounds().size.width.as_f32() / appearance.scale;
        match super::geometry::measure_rows(&next, width, metrics, &appearance, cx) {
            Ok(heights) if heights == self.heights => {
                self.rows = Arc::new(next);
                cx.notify();
            }
            _ => {
                let highlighted = self
                    .selected
                    .filter(|_| self.keyed)
                    .and_then(|index| self.rows.get(index))
                    .map(|row| row["id"].clone())
                    .filter(Value::is_string);
                self.menu.update(cx, |menu, cx| {
                    menu.reselect = highlighted;
                    menu.reopen(depth, next, cx);
                    menu.reselect = None;
                })
            }
        }
    }
}

impl NativeChatView {
    pub(crate) fn active_option_menu_source(&self, cx: &gpui::App) -> Option<gpui::WindowId> {
        let active = cx.active_window()?.window_id();
        let menu = self.option_menu.as_ref()?.read(cx);
        (!menu.closed
            && menu
                .windows
                .iter()
                .any(|handle| handle.window_id() == active))
        .then_some(menu.source.window_id())
    }

    pub(in crate::app::native_chat) fn show_option_menu(
        &mut self,
        kind: &str,
        trigger: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let rows = if kind == "model" {
            mode_section::model_rows_with_mode(&self.snapshot)
        } else if kind == "mode" {
            // One pick closes this list, unlike the one beside the model list (`keepOpen`).
            mode_section::mode_button_rows(&self.snapshot)
        } else {
            self.snapshot["optionMenus"][kind]
                .as_array()
                .cloned()
                .unwrap_or_default()
        };
        if rows.is_empty() {
            return;
        }
        if self.chat_menu_toggled_shut(super::super::menu_toggle::option_pill_trigger_id(kind), cx)
        {
            return;
        }
        self.menu_side = Some(MenuSide::Left);
        let width = match kind {
            "model" => 256.0,
            "mode" => mode_section::mode_list_width(&rows),
            _ => 240.0,
        };
        self.show_chat_menu(rows, trigger, width, window, cx);
    }

    /// A menu opened at the pointer instead of under a trigger.
    ///
    /// React's context menus drop down and to the right of the press, which is
    /// the placement a select's list uses, not the right-aligned placement a
    /// toolbar button's menu uses.
    pub(in crate::app::native_chat) fn show_chat_menu_at(
        &mut self,
        rows: Vec<Value>,
        at: Point<Pixels>,
        width: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_chat_menu(
            rows,
            Bounds::new(at, size(px(0.0), px(0.0))),
            width,
            true,
            false,
            window,
            cx,
        );
    }

    /// A menu at the pointer inside one of the chat's own child windows (the image preview), kept
    /// inside that window rather than the pane's frame, which is measured in the main window.
    pub(in crate::app::native_chat) fn show_chat_menu_in_window_at(
        &mut self,
        rows: Vec<Value>,
        at: Point<Pixels>,
        width: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_chat_menu(
            rows,
            Bounds::new(at, size(px(0.0), px(0.0))),
            width,
            true,
            true,
            window,
            cx,
        );
    }

    /// A menu that opens from `trigger` and stays between the sides of `within`
    /// (`MenuSide::Under`), both in the content of `window`, which is one of the chat's own child
    /// windows with `within_window`.
    pub(in crate::app::native_chat) fn show_chat_menu_under(
        &mut self,
        rows: Vec<Value>,
        trigger: Bounds<Pixels>,
        within: Bounds<Pixels>,
        width: f32,
        within_window: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.menu_side = Some(MenuSide::Under(within));
        self.open_chat_menu(rows, trigger, width, true, within_window, window, cx);
    }

    pub(in crate::app::native_chat) fn show_chat_menu(
        &mut self,
        rows: Vec<Value>,
        trigger: Bounds<Pixels>,
        width: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_chat_menu(rows, trigger, width, false, false, window, cx);
    }

    /// Another menu of the app opens over this chat: what floats here makes way for it, leaving
    /// focus to that menu.
    pub(crate) fn close_floating_menu(&mut self, cx: &mut Context<Self>) {
        if let Some(menu) = self.option_menu.take() {
            self.menu_toggle.note_closed();
            menu.update(cx, |menu, cx| menu.close_with_focus(None, false, cx));
            cx.notify();
        }
    }

    fn open_chat_menu(
        &mut self,
        rows: Vec<Value>,
        trigger: Bounds<Pixels>,
        width: f32,
        below: bool,
        within_window: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Taken first, so a side set for a menu that does not open never reaches the next one.
        let mut side = self.menu_side.take();
        if self.air_row_menu(trigger) {
            side = Some(MenuSide::Row);
        }
        if rows.is_empty() {
            self.menu_from_pill = false;
            return;
        }
        if self.menu_toggle.reopens_by_same_click(&rows) {
            self.menu_from_pill = false;
            self.menu_outside_pane = false;
            return;
        }
        // A button that opens its menu at the pointer: the menu leaves the button free, or its
        // second click would land on the menu and not close it (window/menu_press.rs).
        let trigger = if trigger.size.height == px(0.0)
            && crate::app::window::menu_press::left_press()
        {
            let clear = px(PRESSED_BUTTON_REACH * ChatAppearance::current(&self.snapshot).scale);
            Bounds::new(
                trigger.origin - gpui::point(px(0.0), clear),
                size(px(0.0), clear * 2.0),
            )
        } else {
            trigger
        };
        let toggle_rows = super::super::menu_toggle::ChatMenuToggle::rows_of(&rows);
        watch_pointer_presses();
        if let Some(menu) = self.option_menu.take() {
            menu.update(cx, |menu, cx| menu.close_with_focus(None, false, cx));
        }
        let appearance = ChatAppearance::current(&self.snapshot);
        // `trigger` is in content coordinates; a window frame with a titlebar (Chat Lab) put every
        // menu that titlebar's height above its trigger or the pointer.
        let content_bounds = super::super::child_window::content_bounds(window);
        let (anchor, side) = on_screen(trigger, side, content_bounds.origin);
        // Menus are kept inside the chat itself. On the desktop it fills its own window, so this is
        // that window's content; in a page it is one pane beside the sidebar, and clamping to the
        // page let a menu opened from the model pill cover the sidebar. A button in a panel beside
        // the chat (Work, Session details) has the whole pane.
        let chat_only = self.bounds.get();
        let pane = self.session_details_pane_bounds().get();
        let at = trigger.center();
        let view = if !chat_only.contains(&at) && pane.contains(&at) {
            pane
        } else {
            chat_only
        };
        let source_bounds =
            if !within_window && view.size.width > px(0.0) && view.size.height > px(0.0) {
                Bounds::new(content_bounds.origin + view.origin, view.size)
            } else {
                content_bounds
            };
        let chat = cx.weak_entity();
        let source = window.window_handle();
        let source_focus = window.focused(cx);
        // Attached to the window the trigger is drawn in, whose content `trigger` is measured in.
        let parent = super::super::child_window::window_native_view(window)
            .unwrap_or(self.config.parent_native_view);
        let outside_pane = std::mem::take(&mut self.menu_outside_pane);
        let typing = TypingAtOpen {
            at: web_time::Instant::now(),
            from_pill: std::mem::take(&mut self.menu_from_pill) && !outside_pane,
            message_started: !self.draft.trim().is_empty(),
        };
        let tooltips = Some(Root::suppress_tooltips(window, cx));
        let selection_highlight =
            Some(gpui_base::GlobalState::hold_selection_highlight(window, cx));
        let owner = crate::app::window::popup_frame::PopupOwner::of(window, cx);
        let menu = cx.new(|_| ChatOptionMenu {
            chat,
            source,
            source_focus,
            source_bounds,
            owner,
            appearance,
            windows: vec![],
            opening: false,
            closed: false,
            reopening: false,
            side_left: false,
            side_stacked: false,
            side_list: false,
            side_list_place: SideListPlace::Right,
            anchors: vec![],
            reselect: None,
            parent,
            compact: below,
            rekeys: 0,
            outside_pane,
            model_effort: None,
            tooltips,
            selection_highlight,
            pill: None,
            stays: false,
            over: None,
            typing,
            side,
        });
        menu.update(cx, |menu, cx| {
            if below {
                menu.open_dropdown(rows, anchor, width, 0, cx);
            } else {
                menu.open_panel(rows, anchor, width, 0, cx);
            }
        });
        self.option_menu = Some(menu);
        self.menu_toggle.note_opened(toggle_rows);
        cx.notify();
    }
}

/// A menu's `trigger` and, for a pill strip menu, the chat box it stays inside, both measured in
/// the chat window's content, moved onto the screen whose content starts at `origin`: the menu's
/// own window is placed in screen coordinates.
fn on_screen(
    trigger: Bounds<Pixels>,
    side: Option<MenuSide>,
    origin: Point<Pixels>,
) -> (Bounds<Pixels>, Option<MenuSide>) {
    let moved = |bounds: Bounds<Pixels>| Bounds::new(origin + bounds.origin, bounds.size);
    let side = side.map(|side| match side {
        MenuSide::Pill(within) => MenuSide::Pill(moved(within)),
        MenuSide::Under(within) => MenuSide::Under(moved(within)),
        side => side,
    });
    (moved(trigger), side)
}

#[cfg(test)]
mod tests {
    use super::{MenuSide, on_screen, row_opens_key_window};
    use gpui::{Bounds, point, px, size};
    use serde_json::json;

    /// The main window's activation lands after the popover opens, so it took key status from it.
    #[test]
    fn reply_row_leaves_key_status_for_its_popover() {
        assert!(row_opens_key_window(
            &json!({"type":"replyToSelection","quote":"> words\n\n"})
        ));
    }

    /// Maximize chat box opens `MaximizedComposer`, so closing the menu must not re-activate the
    /// main window over it.
    #[test]
    fn maximize_composer_row_leaves_key_status_for_its_window() {
        assert!(row_opens_key_window(
            &json!({"type":"composerHost","action":"maximizeComposer"})
        ));
        assert!(!row_opens_key_window(
            &json!({"type":"composerHost","action":"filesLinks"})
        ));
    }

    #[test]
    fn other_rows_still_give_the_keyboard_back() {
        for kind in ["copyText", "appendToDraft", "host", "submit"] {
            assert!(!row_opens_key_window(&json!({ "type": kind })));
        }
    }

    /// A strip pill's menu in a chat window whose content starts at screen x 1000: the Tasks pill
    /// at content x 760..840 in a chat box from 100 to 900 sits at screen x 1760..1840, and its
    /// 360-wide menu ends there. Kept inside the box in content coordinates instead, the menu was
    /// pushed back to start at screen x 540, left of the chat window's own content.
    #[test]
    fn a_strip_pill_s_menu_opens_under_its_pill_wherever_the_window_stands() {
        let chat_box = Bounds::new(point(px(100.0), px(499.0)), size(px(800.0), px(33.0)));
        // What `PillsStripCells::menu_anchor` hands the menu: the pill's sides at the box's top.
        let pill = Bounds::new(point(px(760.0), px(499.0)), size(px(80.0), px(1.0)));
        let (anchor, side) = on_screen(
            pill,
            Some(MenuSide::Pill(chat_box)),
            point(px(1000.0), px(300.0)),
        );
        let Some(MenuSide::Pill(within)) = side else {
            panic!("the strip menu keeps its box");
        };
        let width = px(360.0);
        let left = super::super::super::pills_strip::strip_menu_left(anchor, within, width);
        assert_eq!(left, px(1480.0));
        assert_eq!(left + width, anchor.right());
        // A pill in the box's left half lines its left edge up with the menu's instead.
        let pill = Bounds::new(point(px(200.0), px(499.0)), size(px(80.0), px(1.0)));
        let (anchor, _) = on_screen(pill, None, point(px(1000.0), px(300.0)));
        assert_eq!(
            super::super::super::pills_strip::strip_menu_left(anchor, within, width),
            px(1200.0)
        );
    }
}

/// The chat box's popover panels fade in when they open, each already at its measured height
/// (CDXC:AppModal 2026-11-13 in popup_frame.rs): Accounts & limits, and the context ring's,
/// a pill's and the model picker's panels. Menus of rows and their side lists open at once.
/// `refit_accounts` reopening Accounts & limits taller carries `customize` in its row, and that is
/// the same panel growing, not an open.
pub(super) fn panel_opens_animated(row: &Value, depth: usize) -> bool {
    if row["accounts"].is_object() {
        return row.get("customize").is_none();
    }
    depth == 0
        && (row["context"].is_object()
            || row["pillMenu"].is_object()
            || row["modelMenu"].is_object())
}
