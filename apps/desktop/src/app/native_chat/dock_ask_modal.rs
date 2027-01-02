//! The card a row of the Inbox opens: a question, a to-do or a status from its own row here, a notice
//! (an approval, a secret request, a pairing: notice_card.rs) and a question form
//! (resource_modal.rs) in the same window, all drawn on one frame (floating_card.rs) with the same
//! keys (card_keys.rs).
//!
//! A dock row's ask in a floating panel over the chat (work_cards/ `dock_row`), opened the way a
//! Ghostex page opens from the chat: a window of its own over the main window, with the page
//! window's look (window/visual_page_modal.rs): its 36pt top band that moves the window with the
//! round glass controls in its corners, and edges that resize it. Its surface is the frosted glass
//! of the form dialogs under window glass (the Rename dialog's), the page's top colour without. The chat stays drawn behind it, whole.
//!
//! In it: the row's mark, status pill and age in the band, its title whole, the work it belongs to, its whole Markdown
//! description and where it stands, then its item pills and threads at the left of its answers
//! (the recommended one starred) and Reply after a divider, or its Open / Reply when it has no
//! answers. The ⋯ in the band holds the row's other actions (Show in chat, Dismiss, Snooze, Copy
//! as Markdown, Mention in chat box), as the row's ⋯ does.
//!
//! An answer, Open, a link to the work or a pick in the ⋯ closes it as it goes, back to the dock;
//! a Reply sent closes it once the row says it was replied to (the reply box opens over the panel,
//! so the panel stays while it is typed). Escape and the X close it; Enter picks nothing. It closes
//! by itself, whole (its glass goes with its ask), when its row leaves the dock (answered or
//! withdrawn elsewhere, dismissed, snoozed, its item dropped or done) and when the chat is put away
//! for another session; an ask settled elsewhere while it was open says so in a toast, "Answered"
//! or "Withdrawn". It opens over the chat at the ask's own height (it fits itself
//! to its text, up to most of the main window, until the reader resizes it).
//!
//! CDXC:Coordinators 2026-11-14 DECISION:
//! User, of an ask row in the dock opening in place: "i want when i click on a thing like this one
//! to open modal instead of expanding like accordion because accordion is annoying pls fix". Then,
//! of the first modal (drawn inside the chat pane, which stopped painting the chat under glass):
//! "when i said make these appear not as expanded in accordion, then we should do this just like
//! inline html panel that appears, and not hide the chat that's already there. fix pls". The ask
//! is a floating panel like a Ghostex page's, with the chat fully visible behind it. The phone shows
//! the same ask in a sheet (apps/mobile/app/src/chat/native/cards/WorkCards.tsx `DockRow`).
//!
//! CDXC:Coordinators 2026-11-16 DECISION:
//! User, of the dock's question pop-up drawn as a near-opaque black panel: "make this more transparent like we did for other parts of the app pls it's not good now. the rename one is good example". Under window glass the panel takes the Rename dialog's material: its window blurs what is behind it and it paints only the app's frosted fill (`card_glass`, helpers/frozen_glass.rs, the same `frosted_menu_fill` coverage the form dialogs use) over that blur, in dark and light. On Linux and Windows the blur is a picture of the app taken as the panel opens (CDXC:AppModal 2026-12-26 there). It no longer paints the opaque page-top colour with the wallpaper and tint over it, which hid the blur. Glass off keeps the solid page colour.

use super::chat_text_look::{PROSE_LINE_HEIGHT, PROSE_SIZE};
use super::floating_card::{
    CARD_MARGIN, CARD_MAX_SHARE, CARD_PAD_X, CARD_RADIUS, CARD_TITLE_LINE, CARD_WIDTH, CardFrame,
    CardHeights, band_height, card_band,
};
use super::work_cards::OPENED_ROW_GAP;
use super::{appearance::ChatAppearance, state::NativeChatView, transcript::text};
use crate::app::helpers::CardGlass;
use crate::app::native_chat::cursor::ChatCursor as _;
use crate::app::window::page_controls::{ControlGlass, control_button};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, AppContext as _, Context, Entity, FocusHandle, InteractiveElement as _,
    IntoElement, ParentElement as _, Render, StatefulInteractiveElement as _, Styled as _,
    Subscription, Window, WindowBounds, WindowOptions, div, px, svg,
};
use gpui_component::Root;
use serde_json::{Value, json};
use std::cell::Cell;
use std::rc::Rc;

/// The command a pick in the panel's ⋯ menu is wrapped in, so the panel closes as it goes
/// (`unwrap_dock_ask_command`, from `invoke`).
pub(super) const THEN_CLOSE: &str = "dockAskModalThen";

/// The height the panel opens at before it has measured its text.
const PANEL_OPEN_HEIGHT: f32 = 420.0;
/// The shortest it fits itself to.
const PANEL_MIN_HEIGHT: f32 = 120.0;
/// The text a panel shows at least once it moved on to the next suggestion (`fit_tracker`).
const MOVED_ON_TEXT: f32 = 60.0;

/// The panel's colours with window glass off (window/visual_page_modal/glass.rs).
#[cfg(not(ghostex_web))]
use crate::app::window::visual_page_modal::{PAGE_TOP_DARK, PAGE_TOP_LIGHT};
#[cfg(ghostex_web)]
const PAGE_TOP_DARK: u32 = 0x131313;
#[cfg(ghostex_web)]
const PAGE_TOP_LIGHT: u32 = 0xf0f0f0;

/// A menu's rows with each command wrapped in `THEN_CLOSE`, a submenu's (Snooze's lengths) too. For
/// agents shows its text on the panel, which stays; so it does under the reply box ("Dismiss and
/// say why…"), as with the panel's own Reply: closed first, it took the box's place with it.
pub(super) fn wrap_menu_rows(rows: Vec<Value>) -> Vec<Value> {
    let stays = |command: &Value| {
        command["type"] == super::work_cards::FOR_AGENTS || command["type"] == "replyToSelection"
    };
    rows.into_iter()
        .map(|mut row| {
            if row["command"].is_object() && !stays(&row["command"]) {
                row["command"] = json!({ "type": THEN_CLOSE, "command": row["command"].take() });
            }
            if let Some(children) = row["children"].as_array().cloned() {
                row["children"] = Value::Array(wrap_menu_rows(children));
            }
            row
        })
        .collect()
}

/// The height the panel fits itself to: what it measured of its band, title, text and foot, kept
/// between `PANEL_MIN_HEIGHT` and `CARD_MAX_SHARE` of the main window's height.
fn fitted_height(natural: f32, main_height: f32) -> f32 {
    let most = (main_height * CARD_MAX_SHARE).max(PANEL_MIN_HEIGHT);
    natural.clamp(PANEL_MIN_HEIGHT, most)
}

/// Rough upfront height for `row` at `width` (scaled px), so the window opens already close to (or
/// at) its fitted height and vertically centred before the first prepaint measures it exactly.
pub(super) fn estimated_panel_height(row: &Value, width: f32, scale: f32, main_height: f32) -> f32 {
    let wrapped_lines = |content: &str, char_width: f32, col_width: f32| -> f32 {
        let col = col_width.max(120.0);
        content
            .split('\n')
            .map(|line| {
                let count = line.chars().count();
                if count == 0 {
                    0.6
                } else {
                    (count as f32 * char_width / col).ceil().max(1.0)
                }
            })
            .sum::<f32>()
    };
    let unscaled_width = (width / scale).max(320.0);
    let title_line = CARD_TITLE_LINE;
    // The title and the text share the panel's full width.
    let body_col = unscaled_width - 2.0 * CARD_PAD_X;
    let title_lines = wrapped_lines(&text(row, "title"), 7.8, body_col).max(1.0);
    // It names its sender under the title.
    let from = if row["sender"].is_object() {
        PROSE_LINE_HEIGHT + 4.0
    } else {
        0.0
    };
    let head = band_height(scale) + (title_lines * title_line + from + 10.0) * scale;

    let mut body_unscaled = 0.0;
    let has_chips = row["waitedBy"].is_array()
        || row["chips"]
            .as_array()
            .is_some_and(|chips| chips.iter().any(|chip| chip["kind"] != "thread"));
    if has_chips {
        body_unscaled += 22.0;
    }
    // An approval's path and command block (`approval_command_column`), as its preview draws.
    if row["commandLines"] == true {
        let shown = row["commandDisplay"]["previewText"]
            .as_str()
            .map(str::to_string)
            .unwrap_or_else(|| text(row, "command"));
        let extra_lines = [
            !text(row, "path").is_empty(),
            row["commandDisplay"]["omittedChars"].as_u64().unwrap_or(0) > 0,
            !text(row, "commandCut").is_empty(),
        ]
        .iter()
        .filter(|shown| **shown)
        .count() as f32;
        body_unscaled +=
            (wrapped_lines(&shown, 7.4, body_col) + extra_lines) * PROSE_LINE_HEIGHT + 16.0;
    }
    // A to-do's command of several lines, all of it.
    let command = text(row, "command");
    if row["commandLines"] != true
        && ghostex_gx_chat_core::extras::needs_you_command::first_line(&command).is_some()
    {
        body_unscaled += wrapped_lines(&command, 7.4, body_col) * PROSE_LINE_HEIGHT + 16.0;
    }
    let detail_body = text(row, "body");
    if !detail_body.is_empty() {
        if has_chips {
            body_unscaled += OPENED_ROW_GAP;
        }
        body_unscaled += wrapped_lines(&detail_body, 6.8, body_col) * PROSE_LINE_HEIGHT;
    }
    // An approval's reason line, or the notice its button opened (approval_why.rs).
    let why = &row["approvalWhy"];
    if why["notice"].is_object() {
        body_unscaled += 8.0 + 20.0 + 17.0 + 8.0 + 30.0;
        body_unscaled += wrapped_lines(&text(&why["notice"], "text"), 6.4, body_col - 24.0) * 17.0;
    } else if !text(why, "text").is_empty() {
        body_unscaled += 16.0 + wrapped_lines(&text(why, "text"), 6.4, body_col - 20.0) * 17.0;
    }
    let what = text(&row["review"], "what");
    if !what.is_empty() {
        body_unscaled += 12.0 + (1.0 + wrapped_lines(&what, 6.8, body_col)) * PROSE_LINE_HEIGHT;
    }
    for line in row["detail"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .filter(|line| !line.is_empty())
    {
        body_unscaled += 2.0 + wrapped_lines(line, 6.8, body_col) * PROSE_LINE_HEIGHT;
    }
    // "Came up 3 times" and what belongs with it (suggestion_reports.rs).
    if row["reports"].is_object() {
        if !text(&row["reports"], "label").is_empty() {
            body_unscaled += 34.0;
        }
        let related: Vec<&Value> = (row["reports"]["related"].as_array().into_iter())
            .flatten()
            .collect();
        if !related.is_empty() {
            body_unscaled += 34.0;
        }
        for one in related {
            let lines = wrapped_lines(&text(one, "title"), 7.4, body_col)
                + wrapped_lines(&text(one, "detail"), 6.8, body_col);
            body_unscaled += 24.0 + lines * PROSE_LINE_HEIGHT;
        }
    }
    // Read message's pictures, one strip per line of them (being_built_panel.rs).
    body_unscaled += row["pictureLines"].as_f64().unwrap_or(0.0) as f32 * 290.0;
    let text_height = if body_unscaled > 0.0 {
        (body_unscaled + 16.0) * scale
    } else {
        0.0
    };

    let has_answers = row["buttons"].as_array().is_some_and(|b| !b.is_empty());
    let has_action = !has_answers && row["needs"] == true;
    let has_reply = row["reply"].is_object()
        || row["replyTo"].is_object()
        || row["readOnly"].is_object() && row["showInChat"].is_object();
    let has_pills = row["itemPills"].as_array().is_some_and(|p| !p.is_empty());
    let has_status_action = row["statusAction"].is_object();
    let has_threads = !row["waitedBy"].is_array()
        && row["chips"]
            .as_array()
            .is_some_and(|chips| chips.iter().any(|chip| chip["kind"] == "thread"));
    let foot = if has_answers
        || has_action
        || has_reply
        || has_pills
        || has_threads
        || has_status_action
    {
        (24.0 + 30.0 + 1.0) * scale
    } else {
        0.0
    };
    fitted_height(head + text_height + foot, main_height)
}

/// The toast an ask settled while its panel was open shows (`sync_dock_ask_modal`), from how
/// the core says it went (`workAsksSettled`): its level and title.
fn settled_toast(how: &str) -> Option<(&'static str, &'static str)> {
    match how {
        "answered" => Some(("success", "Question answered")),
        "withdrawn" => Some(("info", "Question withdrawn")),
        _ => None,
    }
}

/// Gives the panel's window the height `want` about its middle, so a long card stays inside the main
/// window: about `centre` (in the main window's content) while it is not shown yet, else about where
/// it is now, or up from its bottom edge (`moved_on`). Where a window cannot be placed (Wayland, the
/// web build) it only takes the height.
#[cfg(not(all(target_os = "macos", not(ghostex_web))))]
fn fit_window(
    handle: gpui::AnyWindowHandle,
    chat: &Entity<NativeChatView>,
    at: gpui::Bounds<gpui::Pixels>,
    centre: Option<gpui::Point<gpui::Pixels>>,
    want: f32,
    moved_on: bool,
    cx: &mut gpui::App,
) {
    let size = gpui::size(at.size.width, px(want));
    let main = chat.update(cx, |chat, cx| {
        let parent = chat.child_window_parent(cx);
        chat.open_main_window(cx).map(|main| (main, parent))
    });
    let moved = main.is_some_and(|(main, parent)| {
        let content = main.update(cx, |_, window, _| {
            super::child_window::content_bounds(window)
        });
        content.is_ok_and(|content| {
            let top = match centre {
                Some(centre) => centre.y - size.height / 2.0,
                None if moved_on => at.bottom() - content.origin.y - size.height,
                None => at.center().y - content.origin.y - size.height / 2.0,
            };
            let left = centre.map_or(at.origin.x - content.origin.x, |centre| {
                centre.x - size.width / 2.0
            });
            let frame = gpui::Bounds::new(gpui::point(left, top), size);
            super::child_window::move_child_window(handle, parent, frame, cx)
        })
    });
    if !moved {
        let _ = handle.update(cx, |_, window, _| window.resize(size));
    }
}

/// The panel window's view: the chat draws what is in it (`dock_ask_panel`).
struct DockAskPanel {
    chat: Entity<NativeChatView>,
    focus: FocusHandle,
    /// The natural heights measured at the last prepaint: band and title, the text, the foot.
    measured: Rc<Cell<(f32, f32, f32)>>,
    /// Held transparent until first layout fits the window to its measured height, then shown
    /// atomically at its final size so the reader never sees a size flash.
    hold: crate::app::window::popup_frame::PopupHoldState,
    /// The height the panel last fitted itself to; once the reader resizes it, it stops fitting.
    fitted: Rc<Cell<Option<f32>>>,
    /// Target height of an in-flight resize, preventing duplicate resize triggers while waiting for
    /// the platform resize callback (e.g. `ResizeObserver` on `gpui-web`).
    resizing_to: Rc<Cell<Option<f32>>>,
    /// Number of initial fit resizes issued while held; caps retries if the OS clamps the height.
    fit_attempts: Rc<Cell<u8>>,
    /// The Windows DWM border colour applied when the panel reveals.
    border: gpui::Rgba,
    /// The app behind the panel, blurred as it opened; none where the system blurs behind it.
    frozen: Option<crate::app::helpers::FrozenGlass>,
    /// The middle of the chat's pane in the main window's content, which the panel opens around.
    #[cfg_attr(all(target_os = "macos", not(ghostex_web)), allow(dead_code))]
    centre: gpui::Point<gpui::Pixels>,
    /// The main window's height when the panel opened, which caps how tall it fits itself.
    main_height: f32,
    /// The room a suggestion's panel keeps for the longer ones after it, and the row it was worked
    /// out for (suggestion_queue.rs `queue_room`).
    room: (String, f32),
    _chat: Subscription,
}

impl DockAskPanel {
    /// Trailing prepaint hook that runs after all three measured sections have laid out: resizes
    /// the window if needed, and reveals a held panel once its window matches its measured height.
    /// `moved_on`: Queue it put the next suggestion in the panel, which then keeps its size and
    /// scrolls a longer text, so the button stays under the pointer (`queue_room`).
    fn fit_tracker(&self, moved_on: bool) -> AnyElement {
        let room = self.room.1;
        let measured = self.measured.clone();
        let hold = self.hold.clone();
        let fitted = self.fitted.clone();
        let resizing_to = self.resizing_to.clone();
        let fit_attempts = self.fit_attempts.clone();
        let border = self.border;
        let main_height = self.main_height;
        #[cfg(not(all(target_os = "macos", not(ghostex_web))))]
        let (chat, centre) = (self.chat.clone(), Some(self.centre));
        gpui::canvas(
            move |_, window, cx| {
                let (head, text, foot) = measured.get();
                if head <= 0.0 {
                    return;
                }
                let current = f32::from(window.bounds().size.height);
                let current_hold = hold.get();
                if current_hold == crate::app::window::popup_frame::PopupHold::Shown
                    && fitted.get().is_some_and(|f| (f - current).abs() > 1.0)
                    && resizing_to.get().is_none()
                {
                    // The reader resized it: their height stands.
                    return;
                }
                let want = if moved_on {
                    // Only a two line title or the reply box makes it taller.
                    fitted_height(head + text.min(MOVED_ON_TEXT) + foot, main_height).max(current)
                } else {
                    fitted_height(head + text + foot + room, main_height)
                };
                let is_held = current_hold == crate::app::window::popup_frame::PopupHold::Held;
                if (want - current).abs() > 1.0 && (!is_held || fit_attempts.get() < 2) {
                    if resizing_to.get().is_some_and(|t| (t - want).abs() <= 0.5) {
                        return;
                    }
                    resizing_to.set(Some(want));
                    fitted.set(Some(want));
                    if is_held {
                        fit_attempts.set(fit_attempts.get().saturating_add(1));
                    }
                    let width = window.bounds().size.width;
                    // Moved outside the update, as the page window's settle is: AppKit reports the
                    // new frame synchronously, and GPUI drops that report while the app is borrowed.
                    #[cfg(all(target_os = "macos", not(ghostex_web)))]
                    {
                        let Ok(native) = crate::app::helpers::cef_parent_native_view(window) else {
                            return;
                        };
                        let native = native as usize;
                        let frame =
                            crate::app::window::visual_page_modal::frame::shared_frame(window);
                        // About the centre it opened at, over the chat.
                        let top = if moved_on {
                            frame.bottom() - px(want)
                        } else {
                            frame.center().y - px(want / 2.0)
                        };
                        let to = gpui::Bounds::new(
                            gpui::point(frame.origin.x, top),
                            gpui::size(width, px(want)),
                        );
                        let scale = window.scale_factor();
                        let handle = window.window_handle();
                        let resizing_done = resizing_to.clone();
                        cx.spawn(async move |cx| {
                            crate::app::ghostex_capture::platform::set_window_frame(
                                native, to, scale,
                            );
                            let _ = handle.update(cx, |_, window, _| {
                                // AppKit applied the frame synchronously; if the display clamped
                                // the height, clear the in-flight target and refresh so the next
                                // prepaint can still reveal instead of waiting forever.
                                if (f32::from(window.bounds().size.height) - want).abs() > 1.0 {
                                    resizing_done.set(None);
                                }
                                window.refresh();
                            });
                        })
                        .detach();
                    }
                    #[cfg(not(all(target_os = "macos", not(ghostex_web))))]
                    {
                        let handle = window.window_handle();
                        let at = window.bounds();
                        let centre = centre.filter(|_| is_held);
                        let chat = chat.clone();
                        cx.defer(move |cx| {
                            fit_window(handle, &chat, at, centre, want, moved_on, cx);
                        });
                    }
                    return;
                }
                resizing_to.set(None);
                fitted.set(Some(current));
                if is_held {
                    hold.set(crate::app::window::popup_frame::PopupHold::Revealing);
                    let hold = hold.clone();
                    let handle = window.window_handle();
                    cx.defer(move |cx| {
                        hold.set(crate::app::window::popup_frame::PopupHold::Shown);
                        let _ = handle.update(cx, |_, window, _| {
                            window.refresh();
                            window.on_next_frame(move |window, _| {
                                crate::app::window::popup_frame::reveal_held_panel_window(
                                    window, border,
                                );
                            });
                        });
                    });
                }
            },
            |_, _, _, _| {},
        )
        .absolute()
        .inset_0()
        .into_any_element()
    }
}

impl Render for DockAskPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let held = self.hold.get() == crate::app::window::popup_frame::PopupHold::Held;
        #[cfg(all(target_os = "macos", not(ghostex_web)))]
        if !held {
            crate::app::helpers::apply_card_blur(window);
        }
        let measured = self.measured.clone();
        let content = self.chat.update(cx, |chat, cx| {
            let glass = crate::app::helpers::window_glass_active_for(chat.main_window);
            let mut p = ChatAppearance::current(&chat.snapshot)
                .on_window_glass(glass)
                .on_floating_card();
            if glass {
                p.muted = crate::app::window::native_modal_kit::card_grey_text(
                    p.muted.into(),
                    p.menu_opaque().into(),
                    p.light,
                )
                .into();
            }
            chat.dock_ask_panel(&p, held, measured, window, cx)
                .map(|content| {
                    (
                        content,
                        p.light,
                        p.font.clone(),
                        glass.then(|| p.menu_opaque()),
                    )
                })
        });
        let Some((content, light, font, color)) = content else {
            // Its row left the dock, or the panel is closing: nothing is left to show, so the
            // window goes with it. The backdrop is this window's own (its blur and picture), so a
            // panel with no ask removes itself here instead of waiting on the chat to close it;
            // an empty glass window must never stay over the chat.
            window.remove_window();
            return div().size_full().into_any_element();
        };
        // Under window glass the panel is the one card surface (helpers/frozen_glass.rs).
        let glass = match color {
            // The browser page keeps its solid menu colour.
            Some(color) if cfg!(ghostex_web) => CardGlass::solid(color),
            Some(color) => crate::app::helpers::card_glass(
                self.frozen.as_ref(),
                color,
                px(CARD_RADIUS),
                light,
                crate::app::helpers::CardPlace::OwnWindow,
            ),
            None => CardGlass::solid(
                gpui::rgb(if light { PAGE_TOP_LIGHT } else { PAGE_TOP_DARK }).into(),
            ),
        };
        let chat = self.chat.clone();
        let press = self.chat.read(cx).board.dock_modal_press.clone();
        let board = &self.chat.read(cx).board;
        let moved_on = board.dock_modal_moved_on;
        if !moved_on && board.dock_modal.as_deref() != Some(self.room.0.as_str()) {
            let key = board.dock_modal.clone().unwrap_or_default();
            let width = f32::from(window.bounds().size.width);
            let room = self.chat.read(cx).queue_room(width, self.main_height);
            self.room = (key, room);
        }
        let focus = self.focus.clone();
        let pressed = self.chat.downgrade();
        let released = self.chat.downgrade();
        let panel = div()
            .id("dock-ask-panel")
            .child(crate::app::window::menu_press::watch_presses())
            // Its copy keys beyond Ctrl+C / Cmd+C (main.rs: Ctrl+Insert, and Ctrl+Shift+C on
            // Linux, which Omarchy's Super+C sends), answered by `Root`'s copy.
            .key_context("DockAskPanel")
            .track_focus(&self.focus)
            .capture_any_mouse_down(move |_, window, cx| {
                // Every press starts as one on no control (`closes_panel` marks its own after this).
                press.set(false);
                // A press in the panel gives it the keyboard, so Cmd+C (Ctrl+C off macOS) copies
                // what is selected in it rather than reaching the chat (voice_agent/panel_copy.rs
                // `take_keyboard` does the same for its non-activating panel).
                if !window.is_window_active() {
                    window.activate_window();
                }
                focus.focus(window, cx);
                let _ = pressed.update(cx, |chat, _| chat.note_card_press());
            })
            .capture_any_mouse_up(move |_, window, cx| {
                let _ = released.update(cx, |chat, cx| chat.settle_secret_panel_keys(window, cx));
            });
        // A selection Broadcast mode masks copies its real text, mapped inside the ask on show;
        // anything else is left to `Root`'s copy.
        let copy_chat = self.chat.clone();
        let panel = panel.capture_action(move |_: &gpui_component::input::Copy, window, cx| {
            let row = copy_chat.read(cx).dock_ask_row();
            if let Some(row) = row {
                if crate::app::screenshot_mode::copy_real_selection_in(&row, window, cx) {
                    cx.stop_propagation();
                }
            }
        });
        // The question keys (issue #1069) step the form this card shows, in the chat it belongs to:
        // another chat of the window may have the keyboard by now.
        let step_chat = self.chat.clone();
        let panel = panel.on_action(
            move |action: &crate::app::hotkeys::RunConfiguredGhostexHotkey, _, cx| {
                let step = crate::app::hotkeys::gpui_question_step_for_action(&action.action_id);
                let main = step_chat.read(cx).main_window;
                let (Some(step), Some(main)) = (step, main) else {
                    cx.propagate();
                    return;
                };
                let chat = step_chat.clone();
                cx.defer(move |cx| {
                    let _ = main.update(cx, |_, window, cx| {
                        chat.update(cx, |chat, cx| {
                            chat.question_step_from_hotkey(step, window, cx)
                        })
                    });
                });
            },
        );
        // Edit › Copy (Cmd+C on macOS goes through the app menu) copies the panel's selection, as
        // Cmd+C does through `Root`.
        #[cfg(not(ghostex_web))]
        let panel = panel.on_action(|_: &crate::app::actions::GpuiEditMenuCopy, window, cx| {
            window.dispatch_action(Box::new(gpui_component::input::Copy), cx);
        });
        panel
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            .font_family(font)
            .rounded(glass.radius)
            .bg(if held {
                gpui::transparent_black()
            } else {
                glass.fill
            })
            .children(glass.backdrop.filter(|_| !held))
            .when(held, |panel| panel.opacity(0.0))
            .on_key_down(move |event: &gpui::KeyDownEvent, window, cx| {
                if chat.update(cx, |chat, cx| chat.floating_card_key(event, window, cx)) {
                    cx.stop_propagation();
                }
            })
            .child(content)
            .when(cfg!(not(ghostex_web)) && !held, |panel| {
                panel.child(super::floating_card::card_rim(
                    crate::app::helpers::own_window_corners(glass.radius),
                    light,
                ))
            })
            .child(self.fit_tracker(moved_on))
            .into_any_element()
    }
}

/// The middle of a form's card `width` wide beside the Chat Resources list it was opened from, on
/// the side with more room, as far as the main window goes: the form is answered with the list in
/// sight. What still overlaps is the card's.
fn beside_list(
    width: gpui::Pixels,
    main: gpui::Bounds<gpui::Pixels>,
    list: gpui::Bounds<gpui::Pixels>,
) -> gpui::Pixels {
    let (half, margin) = (width / 2.0, px(CARD_MARGIN));
    if list.left() - main.left() >= main.right() - list.right() {
        (list.left() - margin - half).max(main.left() + margin + half)
    } else {
        (list.right() + margin + half).min(main.right() - margin - half)
    }
}

impl NativeChatView {
    /// Snapshot of an open floating Inbox card window on this chat (`row_key`, `for_agents`,
    /// `scroll_y`) for reopening at the same spot after a restart. Excludes transient panels
    /// (Recent history, Being built, Queued prompt, read-only answered cards).
    #[cfg(not(ghostex_web))]
    pub(crate) fn open_dock_modal_snapshot(&self) -> Option<(String, bool, f32)> {
        if self.pane_hidden || self.board.dock_modal_window.is_none() {
            return None;
        }
        let key = self.board.dock_modal.as_ref()?;
        if key == super::recent_panel::RECENT_HISTORY_KEY
            || key.starts_with(super::queued_prompt_panel::QUEUED_PANEL_PREFIX)
            || key.starts_with(super::being_built_panel::BEING_BUILT_PANEL_PREFIX)
            || key.starts_with(super::resource_modal::RESOURCE_PREFIX)
        {
            return None;
        }
        // Only reopen cards that are still active in the open Inbox dock (not read-only Recent).
        let row = self.open_dock_row_of(key)?;
        if row["readOnly"].is_object() {
            return None;
        }
        let scroll_y = (-f32::from(self.board.dock_modal_scroll.offset().y)).max(0.0);
        Some((key.clone(), self.board.dock_modal_for_agents, scroll_y))
    }

    /// Reopens a saved floating Inbox card on this chat ONLY if `row_key` is still open in
    /// `workDock.rows` or `workDock.statuses.rows` (never pops up answered/withdrawn/snoozed rows).
    #[cfg(not(ghostex_web))]
    pub(crate) fn restore_dock_modal_snapshot(
        &mut self,
        row_key: &str,
        for_agents: bool,
        scroll_y: f32,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.board.dock_modal.is_some() || self.board.dock_modal_opening {
            return false;
        }
        let Some(row) = self.open_dock_row_of(row_key) else {
            return false;
        };
        if row["readOnly"].is_object() {
            return false;
        }
        self.open_dock_ask_modal_cx(row_key, cx);
        self.board.dock_modal_for_agents = for_agents;
        if scroll_y.is_finite() && scroll_y > 0.5 {
            self.board.dock_modal_restore_scroll_y.set(Some(scroll_y));
        }
        true
    }

    /// Open (unanswered, active) dock row `key` from `workDock.rows` or `workDock.statuses.rows`.
    #[cfg(not(ghostex_web))]
    fn open_dock_row_of(&self, key: &str) -> Option<Value> {
        let dock = &self.snapshot["workDock"];
        dock["rows"]
            .as_array()
            .into_iter()
            .flatten()
            .chain(dock["statuses"]["rows"].as_array().into_iter().flatten())
            .find(|row| row["key"].as_str() == Some(key))
            .cloned()
    }

    /// The row the panel shows, as the dock has it now, or `None` when it has left the dock.
    pub(super) fn dock_ask_row(&self) -> Option<Value> {
        self.dock_row_of(self.board.dock_modal.as_deref()?)
    }

    /// The key of the Inbox's row for the status, question or to-do `item` (`S12`, `Q61`).
    pub(super) fn dock_key_of_item(&self, item: &str) -> Option<String> {
        let dock = &self.snapshot["workDock"];
        ["rows", "snoozed", "recent", "done"]
            .into_iter()
            .flat_map(|list| dock[list].as_array().into_iter().flatten())
            .chain(dock["statuses"]["rows"].as_array().into_iter().flatten())
            .find(|row| {
                [
                    &row["statusId"],
                    &row["markUnread"]["statusId"],
                    &row["tag"],
                ]
                .into_iter()
                .any(|known| {
                    known
                        .as_str()
                        .is_some_and(|known| known.eq_ignore_ascii_case(item))
                })
            })
            .and_then(|row| row["key"].as_str().map(str::to_string))
    }

    /// The Inbox's row `key`, whichever of its lists it stands in.
    pub(super) fn dock_row_of(&self, key: &str) -> Option<Value> {
        // Snoozed and Recent drawer rows open it too (with legacy "done" fallback), and the
        // Statuses section's to-do style statuses (inbox_statuses.rs).
        let dock = &self.snapshot["workDock"];
        // `older` holds what the Inbox's search finds past Recent's day (inbox_search.rs).
        let recent = ["recent", "older"]
            .into_iter()
            .flat_map(|list| dock[list].as_array().into_iter().flatten())
            .find(|row| row["key"].as_str() == Some(key));
        // A finished row under Recent is drawn gray (work_cards/recent.rs `recent_row_look`), and its
        // card takes the same mark (`dock_row_mark`).
        if let Some(row) = recent.filter(|row| text(row, "kind") == "finished") {
            return Some(super::work_cards::recent_row_look(row));
        }
        ["rows", "snoozed", "recent", "done", "older"]
            .into_iter()
            .flat_map(|list| dock[list].as_array().into_iter().flatten())
            .chain(dock["statuses"]["rows"].as_array().into_iter().flatten())
            // The card a message's chip opened, which Recent may have let go (reply_chip.rs).
            .chain(
                self.snapshot["replyCards"]
                    .as_object()
                    .into_iter()
                    .flat_map(|cards| cards.values())
                    .filter(|card| card["readOnly"].is_object()),
            )
            .find(|row| row["key"].as_str() == Some(key))
            .cloned()
    }

    /// The open ask row in `workDock.rows` whose details show when a notification or the Inbox
    /// opens this session (`request_open_ask_details`): `item`, or without one the first with any.
    fn ask_details_key(&self, item: Option<&str>) -> Option<String> {
        self.snapshot["workDock"]["rows"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|row| {
                (row["notice"].is_object()
                    || matches!(row["kind"].as_str(), Some("ask" | "question"))
                        && (row["details"] == true || !text(row, "body").trim().is_empty()))
                    && row["settled"] != true
                    && item.is_none_or(|item| row["key"] == item)
            })
            .and_then(|row| row["key"].as_str().map(str::to_string))
    }

    /// Opens the first open ask's details panel right away when its dock row is already loaded,
    /// or arms a short-lived pending request so it opens as soon as the session's snapshot arrives
    /// (called when clicking a desktop notification for a session that needs input). The Inbox of
    /// every project names the `item` that was clicked: only that one opens, if it has details.
    pub(crate) fn request_open_ask_details(
        &mut self,
        item: Option<String>,
        cx: &mut Context<Self>,
    ) {
        if self.board.dock_modal.is_some() {
            return;
        }
        if let Some(key) = self.ask_details_key(item.as_deref()) {
            self.board.pending_open_ask_details = None;
            self.open_dock_ask_modal_cx(&key, cx);
        } else {
            self.board.pending_open_ask_details = Some((web_time::Instant::now(), item));
        }
    }

    /// Closes the panel once its ask has left the dock or a Reply sent from it was taken, as soon
    /// as the chat's snapshot says so (`NativeChatView::apply_output`), whether or not the panel's
    /// own window draws again. An ask the coordinator, the phone or another computer settled while
    /// it was open says how it went in a toast: "Answered" (an answer, a Reply or Mark done) or
    /// "Withdrawn". A row that left for another reason (snoozed elsewhere, a refresh) closes it
    /// quietly.
    pub(super) fn sync_dock_ask_modal(&mut self, cx: &mut Context<Self>) {
        if let Some((at, item)) = self.board.pending_open_ask_details.clone() {
            if at.elapsed().as_secs() > 8 || self.board.dock_modal.is_some() {
                self.board.pending_open_ask_details = None;
            } else if let Some(key) = self.ask_details_key(item.as_deref())
                && crate::app::window_activation::may_take_keyboard(cx)
            {
                self.board.pending_open_ask_details = None;
                self.open_dock_ask_modal_cx(&key, cx);
            }
        }
        self.open_asked_being_built_panel(cx);
        self.sync_notice_card(cx);
        self.sync_resource_card(cx);
        #[cfg(not(ghostex_web))]
        if self.board.dock_modal.is_none()
            && self.snapshot["workDock"].is_object()
            && let Some(app) = self.config.app.clone()
        {
            let chat = cx.entity();
            cx.defer(move |cx| {
                let _ = app.update(cx, |app, cx| {
                    app.try_restore_open_chat_dock_card(&chat, cx);
                });
            });
        }
        let Some(key) = self.board.dock_modal.clone() else {
            return;
        };
        // A queued message's popup goes, quietly, once the message has gone out or was deleted.
        if let Some(prompt_id) = key.strip_prefix(super::queued_prompt_panel::QUEUED_PANEL_PREFIX) {
            if self.queued_prompt_row(prompt_id).is_none() {
                self.close_dock_ask_modal(cx);
            }
            return;
        }
        // A form's or chart's card is the core's to close (resource_modal.rs).
        if key.starts_with(super::resource_modal::RESOURCE_PREFIX) {
            return;
        }
        // The history window stays while Recent changes under it (recent_panel.rs).
        if key == super::recent_panel::RECENT_HISTORY_KEY {
            return;
        }
        // A page's message goes, quietly, once the core closed it (Mention sent, Jump to message)
        // or the page left Being built.
        if let Some(id) = key.strip_prefix(super::being_built_panel::BEING_BUILT_PANEL_PREFIX) {
            if self.being_built_reading(id).is_none() {
                self.close_dock_ask_modal(cx);
            }
            return;
        }
        match self.dock_ask_row() {
            Some(row) if text(&row, "replied") == self.board.dock_modal_replied => {}
            // The Reply sent from the panel was taken: the reader did it, no toast.
            Some(_) => self.close_dock_ask_modal(cx),
            None => self.close_settled_ask(cx),
        }
    }

    /// Closes the panel of an ask that is over, and says how it went.
    pub(super) fn close_settled_ask(&mut self, cx: &mut Context<Self>) {
        let how = self
            .board
            .dock_modal
            .as_deref()
            .and_then(|key| self.snapshot["workAsksSettled"][key].as_str())
            .and_then(settled_toast);
        self.close_dock_ask_modal(cx);
        if let Some((level, title)) = how {
            cx.emit(super::state::NativeChatEvent::Host(
                json!({ "type": "toast", "level": level, "title": title }),
            ));
        }
    }

    /// Shows the row `key`'s ask in the panel, opening the panel over the chat when it is not up.
    pub(super) fn open_dock_ask_modal(
        &mut self,
        key: &str,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_dock_ask_modal_cx(key, cx);
    }

    pub(super) fn open_dock_ask_modal_cx(&mut self, key: &str, cx: &mut Context<Self>) {
        self.board.dock_modal_moved_on = false;
        // A notice opens its floating card (gx-chat-core extras/notice_rows.rs), whichever way its
        // row was opened.
        let row = self.snapshot["workDock"]["rows"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|row| row["key"] == key && row["notice"]["open"].is_object());
        if let Some(row) = row {
            let open = row["notice"]["open"].clone();
            let secret = (row["kind"] == "secret").then(|| text(row, "requestId"));
            self.note_notice_opening(secret);
            self.invoke(open, cx);
            return;
        }
        self.open_dock_ask_panel(key, cx);
    }

    /// Opens the panel itself, for a notice too: Catch up's Pop out.
    pub(super) fn open_dock_ask_panel(&mut self, key: &str, cx: &mut Context<Self>) {
        // A secret request has only its notice's card (secret_panel.rs).
        let notice = self.floating_notice()["ask"]["key"] == key;
        if !notice && key.starts_with(ghostex_gx_chat_core::extras::secret_requests::ROW_KEY) {
            return;
        }
        // Another card takes the window over: the notice it showed is left as it is.
        if self.board.notice.shown && !notice {
            self.leave_notice(cx);
        }
        let form = |key: &str| key.starts_with(super::resource_modal::RESOURCE_PREFIX);
        if self.board.dock_modal.as_deref().is_some_and(form) && !form(key) {
            self.leave_resource(cx);
        }
        if self.board.dock_modal.as_deref() != Some(key) {
            self.board.dock_modal_for_agents = false;
            self.board
                .dock_modal_scroll
                .set_offset(gpui::point(px(0.0), px(0.0)));
            self.board.dock_modal_restore_scroll_y.set(None);
        }
        self.board.dock_modal = Some(key.to_owned());
        self.board.dock_modal_replied = self
            .dock_ask_row()
            .map(|row| text(&row, "replied"))
            .unwrap_or_default();
        cx.notify();
        if let Some(handle) = self.board.dock_modal_window {
            let _ = handle.update(cx, |_, window, cx| {
                crate::app::window_activation::activate_window_if_frontmost(
                    window,
                    cx,
                    "dock ask panel",
                );
            });
            return;
        }
        if self.board.dock_modal_opening {
            return;
        }
        let Some(main) = self.open_main_window(cx) else {
            return;
        };
        self.board.dock_modal_opening = true;
        let pane = self.bounds.get();
        let scale = ChatAppearance::current(&self.snapshot).scale;
        let initial_row = self.dock_ask_row().or_else(|| {
            key.strip_prefix(super::being_built_panel::BEING_BUILT_PANEL_PREFIX)
                .and_then(|id| self.being_built_estimate_row(id))
        });
        // An estimate, as the height below is: the panel fits itself before it shows.
        let queue_room = self.queue_room(CARD_WIDTH * scale, PANEL_OPEN_HEIGHT * scale * 2.0);
        let parent_native_view = self.child_window_parent(cx);
        let chat = cx.entity();
        #[cfg(target_os = "linux")]
        let owner = main;
        // The click arrives while the main window is mid-update: its frame is read in the deferred
        // pass (maximized.rs `sync_maximized_window`).
        cx.defer(move |cx| {
            let list = chat.update(cx, |this, cx| this.staying_list_bounds(cx));
            let Ok((bounds, centre, popup_owner, main_height, frozen)) =
                main.update(cx, |_, window, cx| {
                    let content = super::child_window::content_bounds(window);
                    let area = if pane.size.width > px(0.0) {
                        gpui::Bounds::new(content.origin + pane.origin, pane.size)
                    } else {
                        content
                    };
                    let main_height = f32::from(content.size.height);
                    let width = px(CARD_WIDTH * scale).min(area.size.width - px(2.0 * CARD_MARGIN));
                    let open_height = initial_row
                        .as_ref()
                        .map(|row| {
                            estimated_panel_height(row, f32::from(width), scale, main_height)
                                + queue_room
                        })
                        .unwrap_or(PANEL_OPEN_HEIGHT * scale);
                    let height = px(open_height).min(area.size.height - px(2.0 * CARD_MARGIN));
                    let mut centre = area.center();
                    if let Some(list) = list {
                        centre.x = beside_list(width, content, list);
                    }
                    (
                        gpui::Bounds::centered_at(centre, gpui::size(width, height)),
                        centre - content.origin,
                        crate::app::window::popup_frame::PopupOwner::of(window, cx),
                        main_height,
                        #[cfg(not(ghostex_web))]
                        crate::app::ghostex_capture::own_window::freeze_behind_card_over(
                            window, cx,
                        ),
                        #[cfg(ghostex_web)]
                        None,
                    )
                })
            else {
                chat.update(cx, |this, _| this.board.dock_modal_opening = false);
                return;
            };
            let display_id = popup_owner.display_for(bounds, cx);
            let take_focus = crate::app::window_activation::may_take_keyboard(cx);
            let result = cx.open_window(
                WindowOptions {
                    kind: crate::app::window::popup_frame::child_window_kind(),
                    window_decorations: crate::app::window::popup_frame::child_window_decorations(),
                    #[cfg(target_os = "linux")]
                    x11_parent: Some(owner),
                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                    display_id,
                    app_id: crate::gpui_platform_window_app_id(),
                    icon: crate::gpui_platform_window_icon(),
                    focus: take_focus,
                    show: true,
                    is_resizable: true,
                    window_min_size: Some(gpui::size(px(360.0), px(PANEL_MIN_HEIGHT))),
                    is_minimizable: false,
                    titlebar: None,
                    // Opened transparent (no blur/opaque fill, no macOS shadow/rim) while the
                    // first prepaint measures and settles its height; `reveal_held_panel_window`
                    // turns on glass/opaque and shadow atomically on the first visible frame.
                    window_background: gpui::WindowBackgroundAppearance::Transparent,
                    ..Default::default()
                },
                {
                    let chat = chat.clone();
                    move |window, cx| {
                        // Windows draws this border around the window once revealed: 16% ink over
                        // the page's colour, as the app modals' `window_border`.
                        let border =
                            gpui::rgb(if crate::app::helpers::chrome_uses_light_appearance() {
                                0xcacaca
                            } else {
                                0x3a3a3a
                            });
                        crate::app::window::popup_frame::hide_held_panel_window(window);
                        crate::app::window::attach_gpui_app_modal_window_to_main_window(
                            window,
                            parent_native_view,
                        );
                        #[cfg(all(target_os = "macos", not(ghostex_web)))]
                        if let Ok(native) = crate::app::helpers::cef_parent_native_view(window) {
                            crate::app::ghostex_capture::platform::make_resizable(
                                native as usize,
                                gpui::size(px(360.0), px(PANEL_MIN_HEIGHT)),
                            );
                        }
                        crate::app::window_activation::activate_window_if_frontmost(
                            window,
                            cx,
                            "dock ask panel",
                        );
                        let hold: crate::app::window::popup_frame::PopupHoldState =
                            Default::default();
                        let fallback_hold = hold.clone();
                        let handle = window.window_handle();
                        cx.spawn(async move |cx| {
                            cx.background_executor()
                                .timer(std::time::Duration::from_millis(180))
                                .await;
                            if fallback_hold.get()
                                == crate::app::window::popup_frame::PopupHold::Held
                            {
                                fallback_hold
                                    .set(crate::app::window::popup_frame::PopupHold::Shown);
                                let _ = handle.update(cx, |_, window, _| {
                                    window.refresh();
                                    window.on_next_frame(move |window, _| {
                                        crate::app::window::popup_frame::reveal_held_panel_window(
                                            window, border,
                                        );
                                    });
                                });
                            }
                        })
                        .detach();
                        let chat_view = chat.clone();
                        let view = cx.new(|cx| {
                            let observed = cx.observe(&chat, |_, _, cx| cx.notify());
                            let focus = cx.focus_handle();
                            focus.focus(window, cx);
                            chat_view.update(cx, |chat, _| {
                                chat.board.dock_modal_focus = Some(focus.clone())
                            });
                            DockAskPanel {
                                chat,
                                focus,
                                measured: Rc::new(Cell::new((0.0, 0.0, 0.0))),
                                hold,
                                fitted: Rc::new(Cell::new(None)),
                                resizing_to: Rc::new(Cell::new(None)),
                                fit_attempts: Rc::new(Cell::new(0)),
                                border,
                                frozen,
                                centre,
                                main_height,
                                room: Default::default(),
                                _chat: observed,
                            }
                        });
                        cx.new(|cx| {
                            Root::new(view, window, cx)
                                .bordered(false)
                                .bg(gpui::transparent_black())
                        })
                    }
                },
            );
            chat.update(cx, |this, cx| {
                this.board.dock_modal_opening = false;
                match result {
                    // Closed while the window was opening.
                    Ok(handle) if this.board.dock_modal.is_none() => {
                        cx.defer(move |cx| {
                            let _ = handle.update(cx, |_, window, _| window.remove_window());
                        });
                    }
                    Ok(handle) => {
                        let handle: gpui::AnyWindowHandle = handle.into();
                        this.board.dock_modal_window = Some(handle);
                        cx.notify();
                        let chat = cx.weak_entity();
                        this.board.dock_modal_closed = Some(cx.on_window_closed(move |cx, id| {
                            let _ = chat.update(cx, |chat, cx| {
                                if chat
                                    .board
                                    .dock_modal_window
                                    .is_some_and(|handle| handle.window_id() == id)
                                {
                                    chat.board.dock_modal_window = None;
                                    chat.close_dock_ask_modal(cx);
                                }
                            });
                        }));
                    }
                    Err(error) => {
                        this.board.dock_modal = None;
                        this.leave_notice(cx);
                        this.error = Some(
                            crate::app::native_chat::child_window::window_open_failed(error),
                        );
                        cx.notify();
                    }
                }
            });
        });
    }

    /// Closes the panel, back to the dock; the chat box takes the keyboard back.
    pub(super) fn close_dock_ask_modal(&mut self, cx: &mut Context<Self>) {
        let shown = self.board.dock_modal.take();
        self.leave_notice(cx);
        if (shown.as_deref())
            .is_some_and(|key| key.starts_with(super::resource_modal::RESOURCE_PREFIX))
        {
            self.leave_resource(cx);
        }
        self.board.dock_modal_focus = None;
        if let Some(id) = shown
            .as_deref()
            .and_then(|key| key.strip_prefix(super::being_built_panel::BEING_BUILT_PANEL_PREFIX))
        {
            self.close_being_built_reading(id, cx);
        }
        let shown = shown.is_some();
        self.board.recent_search = None;
        self.board.recent_back = false;
        self.board.dock_modal_for_agents = false;
        self.board.dock_modal_moved_on = false;
        self.board.dock_modal_closed = None;
        let Some(handle) = self.board.dock_modal_window.take() else {
            if shown {
                cx.notify();
            }
            return;
        };
        // The panel's ⋯ menu goes first: left open, it took the keyboard back over a closed panel.
        if let Some(menu) = self
            .option_menu
            .take_if(|menu| menu.read(cx).opened_from(handle))
        {
            menu.update(cx, |menu, cx| menu.close_with_focus(None, false, cx));
        }
        let main_window = self.main_window.filter(|_| !self.pane_hidden);
        let chat = cx.weak_entity();
        cx.defer(move |cx| {
            let was_frontmost = crate::app::window_activation::may_take_keyboard(cx);
            let _ = handle.update(cx, |_, window, _| window.remove_window());
            if let Some(main_window) = main_window {
                let _ = main_window.update(cx, |_, window, cx| {
                    // The panel also closes on its own when its ask leaves the dock (answered or
                    // withdrawn elsewhere), which must not pull Ghostex in front of another app.
                    crate::app::window_activation::activate_window_if_allowed(
                        window,
                        was_frontmost,
                        "dock ask panel closed",
                    );
                    let _ = chat.update(cx, |chat, cx| {
                        chat.focus_requested = true;
                        cx.notify();
                    });
                });
            }
        });
        cx.notify();
    }

    /// The panel's own ⋯ menu: its row's, with For agents ticked while that text shows.
    pub(super) fn opened_row_menu(&self, row: &Value) -> Vec<Value> {
        let mut row = row.clone();
        // A finished item has Seen and Reply on the card itself. Without them the menu fits a short
        // card, which it cannot reach past, and For agents is in sight at once.
        if row["seen"].is_object() && !row["review"].is_object() {
            if let Some(entries) = row["menu"].as_array_mut() {
                entries.retain(|entry| {
                    entry["heading"] != true
                        && entry["action"] != "seen"
                        && entry["action"] != "reply"
                });
            }
        }
        // An answered one has Reply and Show in chat on the card.
        if row["readOnly"].is_object() {
            if let Some(entries) = row["menu"].as_array_mut() {
                entries.retain(|entry| {
                    entry["heading"] != true
                        && entry["action"] != "replyTo"
                        && entry["action"] != "showInChat"
                });
            }
        }
        let mut rows = wrap_menu_rows(Self::row_menu(&row));
        for row in &mut rows {
            if row["command"]["type"] == super::work_cards::FOR_AGENTS {
                row["checked"] = json!(self.board.dock_modal_for_agents);
            }
        }
        rows
    }

    /// A command from the panel's ⋯ menu closes the panel and goes on as the command it wraps; any
    /// other passes as it is.
    pub(super) fn unwrap_dock_ask_command(
        &mut self,
        action: Value,
        cx: &mut Context<Self>,
    ) -> Value {
        if action["type"] != THEN_CLOSE {
            return action;
        }
        self.close_dock_ask_modal(cx);
        action["command"].clone()
    }

    /// `element`, closing the panel once a click on it has done what it does (an answer, Open, a
    /// link to the work): the press is seen on its way in and the close runs after it.
    pub(super) fn closes_panel(&self, element: AnyElement, cx: &Context<Self>) -> AnyElement {
        let pressed = self.board.dock_modal_press.clone();
        let released = pressed.clone();
        div()
            .flex_shrink_0()
            // Only a press that began here closes it: a drag across the text to select it that
            // ends on an answer or a link leaves the panel as it is (the panel's own press, in
            // `DockAskPanel::render`, clears this first).
            .capture_any_mouse_down(move |event: &gpui::MouseDownEvent, _, _| {
                if event.button == gpui::MouseButton::Left {
                    pressed.set(true);
                }
            })
            .capture_any_mouse_up(cx.listener(move |_, _: &gpui::MouseUpEvent, window, cx| {
                if !released.replace(false) {
                    return;
                }
                cx.defer_in(window, |this, _, cx| this.close_dock_ask_modal(cx));
            }))
            .child(element)
            .into_any_element()
    }

    /// A right press on the panel's title or text: Copy for what is selected in it, as the
    /// transcript's menu has it (transcript_menu.rs). Its Add to Chat and Reply are left out:
    /// the panel is about its ask, and the chat box is behind it.
    pub(super) fn panel_text_menu(
        &mut self,
        event: &gpui::MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let selection = gpui_component::TextSelection::selected_text(window, cx)
            .trim()
            .to_owned();
        if selection.is_empty() {
            return;
        }
        // The real text behind it, mapped inside the ask on show (Broadcast mode masks only what
        // is drawn).
        let real = match self.dock_ask_row() {
            Some(row) => crate::app::screenshot_mode::real_selection_in(&row, &selection),
            None => selection.clone(),
        };
        let rows: Vec<Value> = self
            .transcript_menu_rows(None, &selection, &real)
            .into_iter()
            .filter(|row| row["command"]["type"] == "copyText")
            .collect();
        if rows.is_empty() {
            return;
        }
        cx.stop_propagation();
        self.show_chat_menu_in_window_at(rows, event.position, 180.0, window, cx);
    }

    /// A panel's icon and, when it has one, its status pill, for the left of its band.
    ///
    /// CDXC:Coordinators 2026-12-24 DECISION:
    /// User, of a Finished card whose icon and pill had a row of their own under the band: "please let's put the icon and "Live in your app now" pil both to be on the same row as the close and 3 dots button". Every floating card does it, with or without a pill, and its text starts at the title's left edge. A long pill is cut with an ellipsis and never moves the age or the buttons.
    pub(super) fn panel_mark(
        icon: impl Into<gpui::SharedString>,
        color: gpui::Hsla,
        availability: &str,
        p: &ChatAppearance,
    ) -> AnyElement {
        let s = p.scale;
        div()
            .flex()
            .items_center()
            .min_w_0()
            .gap(px(10.0 * s))
            .child(
                svg()
                    .path(icon)
                    .flex_shrink_0()
                    .size(px(14.0 * s))
                    .text_color(color),
            )
            .when(!availability.is_empty(), |mark| {
                mark.child(Self::status_availability_badge(availability, p))
            })
            .into_any_element()
    }

    /// The band's ⋯, with what `row` has in its menu.
    pub(super) fn panel_more(
        &self,
        row: &Value,
        p: &ChatAppearance,
        cx: &Context<Self>,
    ) -> AnyElement {
        let row = row.clone();
        control_button(
            "dock-ask-more",
            "titlebar/dots.svg",
            "More actions",
            ControlGlass::for_theme(p.light),
        )
        .on_click(
            cx.listener(move |this, event: &gpui::ClickEvent, window, cx| {
                cx.stop_propagation();
                let rows = this.opened_row_menu(&row);
                this.show_dock_row_menu(rows, event.position(), window, cx);
            }),
        )
        .into_any_element()
    }

    /// The card's band (floating_card.rs `card_band`) in the panel's window: its middle moves the
    /// window and its X closes it.
    pub(super) fn panel_band(
        &self,
        mark: Option<AnyElement>,
        age: String,
        more: Option<AnyElement>,
        p: &ChatAppearance,
        cx: &Context<Self>,
    ) -> gpui::Div {
        let controls = ControlGlass::for_theme(p.light);
        let close = control_button("dock-ask-close", "titlebar/x.svg", "Close", controls).on_click(
            cx.listener(|this, _, _, cx| {
                cx.stop_propagation();
                this.close_dock_ask_modal(cx);
            }),
        );
        card_band(mark, age, more, close.into_any_element(), true, p)
    }

    /// The panel's content, drawn in its window (`DockAskPanel`): the band with the controls, the
    /// title, the text and the foot. `None` closes the panel: its row left the dock, or a Reply sent
    /// from it was taken.
    fn dock_ask_panel(
        &mut self,
        p: &ChatAppearance,
        held: bool,
        measured: CardHeights,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let key = self.board.dock_modal.clone()?;
        self.note_card_seen(held);
        if let Some(prompt_id) = key.strip_prefix(super::queued_prompt_panel::QUEUED_PANEL_PREFIX) {
            crate::app::window::window_name::name_window(window, "Queued prompt", cx);
            return self.queued_prompt_panel(prompt_id, p, measured, cx);
        }
        if key == super::recent_panel::RECENT_HISTORY_KEY {
            crate::app::window::window_name::name_window(window, "Recent", cx);
            return self.recent_history_panel(p, measured, window, cx);
        }
        if let Some(id) = key.strip_prefix(super::being_built_panel::BEING_BUILT_PANEL_PREFIX) {
            crate::app::window::window_name::name_window(window, "Being built", cx);
            return self.being_built_panel(id, p, measured, cx);
        }
        if let Some(id) = key.strip_prefix(super::resource_modal::RESOURCE_PREFIX) {
            let title = text(&self.snapshot["resourceModal"], "title");
            crate::app::window::window_name::name_window(window, &title, cx);
            return self.resource_card(id, p, measured, window, cx);
        }
        let row = self.dock_ask_row();
        let replied = row.as_ref().map(|row| text(row, "replied"));
        if row.is_none() || replied.is_some_and(|now| now != self.board.dock_modal_replied) {
            // The snapshot's own check (`sync_dock_ask_modal`) normally closes it first; this one
            // covers a row that went without a new snapshot, with the same toast.
            let chat = cx.weak_entity();
            cx.defer(move |cx| {
                let _ = chat.update(cx, |chat, cx| chat.sync_dock_ask_modal(cx));
            });
            return None;
        }
        let row = row?;
        crate::app::window::window_name::name_window(window, &text(&row, "title"), cx);
        // An answered row of the Recent drawer: its read-only view (recent_panel.rs).
        if row["readOnly"].is_object() {
            return self.recent_answer_panel(&row, p, measured, cx);
        }
        if self.board.notice.shown {
            return self.notice_card(p, measured, window, cx);
        }
        let title = text(&row, "title");
        let age = text(&row, "age");
        let more = self.panel_more(&row, p, cx);
        let super::dock_row_card::RowCardParts {
            mark,
            head,
            column,
            has_body,
            lead,
            buttons,
        } = self.dock_row_card_parts(&row, super::dock_row_card::RowCardLook::PANEL, p, cx);
        let band = self.panel_band(mark, age, Some(more), p, cx);
        let head = self.head_with_sender(head, &row, p, cx);
        // Seen, a divider and Reply, or a couple of answers: never wrapped.
        let wraps = buttons.len() > 4;
        let mut frame = CardFrame::new("dock-ask-content", title, band, head)
            .track_scroll(self.board.dock_modal_scroll.clone())
            .on_text_menu(cx.listener(Self::panel_text_menu))
            .foot(lead, buttons, wraps);
        if has_body {
            frame = frame.body(column);
        }
        let restore_scroll = {
            let handle = self.board.dock_modal_scroll.clone();
            let pending = self.board.dock_modal_restore_scroll_y.clone();
            let chat = cx.weak_entity();
            gpui::canvas(
                move |_, _, cx| {
                    if let Some(target) = pending.get() {
                        let max_y = f32::from(handle.max_offset().y);
                        if max_y > 0.5 {
                            pending.set(None);
                            let current_y = (-f32::from(handle.offset().y)).max(0.0);
                            if current_y < 1.0 {
                                let y = target.min(max_y).max(0.0);
                                handle.set_offset(gpui::point(px(0.0), px(-y)));
                                let chat = chat.clone();
                                cx.defer(move |cx| {
                                    let _ = chat.update(cx, |_, cx| cx.notify());
                                });
                            }
                        }
                    }
                },
                |_, _, _, _| {},
            )
            .absolute()
            .size_0()
        };
        Some(
            frame
                .draw(Some(measured), p)
                .child(restore_scroll)
                .into_any_element(),
        )
    }

    /// Quiet neutral availability pill on a Done status card (Q1088 `plain-pill`), cut with an
    /// ellipsis when it is longer than its room.
    pub(super) fn status_availability_badge(availability: &str, p: &ChatAppearance) -> AnyElement {
        let s = p.scale;
        div()
            .flex()
            .items_center()
            .min_w_0()
            .child(
                div()
                    .flex()
                    .items_center()
                    .min_w_0()
                    .gap(px(6.0 * s))
                    .px(px(8.0 * s))
                    .py(px(2.5 * s))
                    .rounded(px(6.0 * s))
                    .bg(p.foreground.opacity(0.06))
                    .text_size(px(12.0 * s))
                    .line_height(px(16.0 * s))
                    .text_color(p.muted)
                    .child(
                        div()
                            .size(px(5.0 * s))
                            .rounded_full()
                            .bg(p.muted.opacity(0.85))
                            .flex_shrink_0(),
                    )
                    .child(div().min_w_0().truncate().child(availability.to_string())),
            )
            .into_any_element()
    }

    /// A finished item's links and numbers under a small label, shown by its ⋯ menu's For agents
    /// (gx-chat-core `extras/inbox_statuses.rs` `words_of` has the user's decision).
    pub(super) fn for_agents_box(
        &self,
        key: &str,
        details: &str,
        real_details: Option<&str>,
        p: &ChatAppearance,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let s = p.scale;
        div()
            .w_full()
            .min_w_0()
            .px(px(10.0 * s))
            .py(px(8.0 * s))
            .rounded(px(8.0 * s))
            .bg(p.foreground.opacity(0.04))
            .border_1()
            .border_color(p.foreground.opacity(0.08))
            .flex()
            .flex_col()
            .gap(px(2.0 * s))
            .child(
                div()
                    .text_size(px(12.0 * s))
                    .line_height(px(17.0 * s))
                    .text_color(p.muted)
                    .child("For agents"),
            )
            .child(self.ask_markdown(
                &format!("status-details:{key}"),
                details,
                real_details,
                p.muted,
                12.5,
                18.0,
                p,
                cx,
            ))
            .into_any_element()
    }

    /// Quiet single primary action link at the left of a Done status card's footer (Q1089). A
    /// Live page's (`page`, gx-chat-core `inbox_statuses::status_action`) opens where Settings >
    /// Chat > Open Live pages in says, and a right-click offers Open in Side Panel and the core's
    /// `menu` (Open in Default Browser) in the chat's context menu.
    pub(super) fn status_action_button(
        &self,
        id: &str,
        action: &Value,
        p: &ChatAppearance,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        let label = text(action, "label");
        let command = action.get("command").filter(|c| c.is_object())?.clone();
        if label.is_empty() {
            return None;
        }
        let s = p.scale;
        let menu_rows = link_menu(action);
        Some(
            div()
                .id(gpui::SharedString::from(id.to_string()))
                .role(gpui::Role::Button)
                .flex()
                .items_center()
                .px(px(6.0 * s))
                .py(px(4.0 * s))
                .rounded(px(7.0 * s))
                .text_size(px(PROSE_SIZE * s))
                .line_height(px(PROSE_LINE_HEIGHT * s))
                .font_weight(gpui::FontWeight::MEDIUM)
                .text_color(p.accent)
                .chat_cursor_pointer()
                .hover(|style| style.bg(p.foreground.opacity(0.06)))
                .child(label)
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.invoke(command.clone(), cx);
                }))
                .when(!menu_rows.is_empty(), |this| {
                    this.on_mouse_down(
                        gpui::MouseButton::Right,
                        cx.listener(move |chat, event: &gpui::MouseDownEvent, window, cx| {
                            cx.stop_propagation();
                            chat.show_page_card_menu(menu_rows.clone(), event.position, window, cx);
                        }),
                    )
                })
                .into_any_element(),
        )
    }
}

/// The other ways to open a row's link, on a right-click. A Live page adds Open in Side Panel before
/// the core's `menu`; a web link has the core's Open in Default Browser alone.
pub(super) fn link_menu(action: &Value) -> Vec<Value> {
    let side_panel = if action["page"] == true {
        super::page_card::side_panel_row(&text(action, "url"))
    } else {
        None
    };
    side_panel
        .into_iter()
        .chain(action["menu"].as_array().into_iter().flatten().cloned())
        .collect()
}

/// What the row's link opens (an issue, a pull request, a page: the foot's `statusAction`, which
/// `status_action_button` draws), for the Open Link keys; `None` when the row has no link or its
/// foot is a coordinator's suggestion instead (`dock_row_card_parts`).
pub(super) fn row_link_command(row: &Value) -> Option<Value> {
    if !row["suggestion"].is_null() || text(&row["statusAction"], "label").is_empty() {
        return None;
    }
    row["statusAction"]
        .get("command")
        .filter(|command| command.is_object())
        .cloned()
}

/// The ask's title (or a line of where it stands) as Markdown for the chat's selectable text view: its words as written (every
/// Markdown character escaped, so `*`, `_` or a leading `1.` show as they are, the way the dock
/// row's words do), its links (the core's `titleRuns`) as links, and a `#562` left for the view to
/// link to the project's GitHub (`issue_linked`).
///
/// CDXC:Coordinators 2026-11-19 DECISION:
/// User, of a to-do whose title held an IP address in this panel: they could not select its text
/// to copy it. The panel's title and text are selectable the way a chat message's are, with
/// Cmd+C, Edit › Copy and a right-click Copy; its title is drawn by the chat's Markdown view
/// rather than word by word (link_words.rs), so its links are underlined in the title's own colour
/// there instead of dotted. A press that ends on an answer or a link closes the panel only when it
/// began there, so a drag to select never does.
pub(super) fn title_markdown(title: &str, runs: &Value) -> String {
    /// `words` with every Markdown character escaped, except its code spans (`` `npm test` ``),
    /// kept whole so the chat's view draws them as code, a command among them with its Copy and
    /// Paste in terminal (`ask_markdown` below).
    fn escape(words: &str, out: &mut String) {
        let mut rest = words;
        while let Some(start) = rest.find('`') {
            escape_plain(&rest[..start], out);
            let ticks = rest[start..].len() - rest[start..].trim_start_matches('`').len();
            let after = start + ticks;
            match closing_ticks(&rest[after..], ticks) {
                Some(close) => {
                    let end = after + close + ticks;
                    out.push_str(&rest[start..end].replace('\n', " "));
                    rest = &rest[end..];
                }
                None => {
                    for _ in 0..ticks {
                        out.push_str("\\`");
                    }
                    rest = &rest[after..];
                }
            }
        }
        escape_plain(rest, out);
    }
    /// Where a run of exactly `ticks` backticks starts in `text`.
    fn closing_ticks(text: &str, ticks: usize) -> Option<usize> {
        let mut at = 0;
        while let Some(found) = text[at..].find('`') {
            let start = at + found;
            let run = text[start..].len() - text[start..].trim_start_matches('`').len();
            if run == ticks {
                return Some(start);
            }
            at = start + run;
        }
        None
    }
    fn escape_plain(words: &str, out: &mut String) {
        for c in words.chars() {
            // `:` too, so words the core left plain never become an address the view links
            // itself with the escapes kept in it.
            if c.is_ascii_punctuation() && c != '#' && c != '/' {
                out.push('\\');
            }
            if c == '\n' {
                out.push(' ');
            } else {
                out.push(c);
            }
        }
    }
    let mut out = String::new();
    // A row with no runs of its own (a to-do, a blocked or finished row, a form or page) gets
    // them from the core here, so a bare `http://…` in it is a link as an ask title's is.
    let found;
    let runs = if runs.is_array() {
        runs
    } else {
        found = ghostex_gx_chat_core::questions::form_links::word_runs(title).unwrap_or_default();
        &found
    };
    match runs.as_array() {
        None => escape(title, &mut out),
        Some(runs) => {
            for run in runs {
                let words = run["text"].as_str().unwrap_or_default();
                match run["href"].as_str() {
                    Some(href) => {
                        out.push('[');
                        escape(words, &mut out);
                        out.push_str("](<");
                        out.push_str(&href.replace('<', "%3C").replace('>', "%3E"));
                        out.push_str(">)");
                    }
                    None => escape(words, &mut out),
                }
            }
        }
    }
    // A `#` that starts the title is a heading unless a number follows it (an issue).
    if out.starts_with('#') && !out[1..].starts_with(|c: char| c.is_ascii_digit()) {
        out.insert(0, '\\');
    }
    // The core's marks for an ask's text, as its description gets them: a command in a code span
    // becomes the chat's command chip, a file in one its pill.
    ghostex_gx_chat_core::transcript::native_markdown::ask_title_markdown(&out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_form_opens_beside_the_list_it_was_picked_in() {
        let at = |x: f32, width: f32| {
            gpui::Bounds::new(
                gpui::point(px(x), px(0.0)),
                gpui::size(px(width), px(400.0)),
            )
        };
        let margin = px(CARD_MARGIN);
        let left = beside_list(px(680.0), at(0.0, 1650.0), at(734.0, 520.0));
        assert_eq!(left + px(340.0) + margin, px(734.0));
        let right = beside_list(px(680.0), at(0.0, 1650.0), at(300.0, 520.0));
        assert_eq!(right - px(340.0) - margin, px(820.0));
        // Too narrow for both: at the window's edge, over the list.
        let over = beside_list(px(680.0), at(0.0, 1000.0), at(400.0, 520.0));
        assert_eq!(over - px(340.0), margin);
    }

    #[test]
    fn a_menu_pick_closes_the_panel_snooze_lengths_included() {
        let rows = wrap_menu_rows(vec![
            json!({ "label": "Dismiss", "command": { "type": "dismiss" } }),
            json!({ "label": "Snooze", "children": [
                { "label": "1 hour", "command": { "type": "snooze", "for": 3600 } },
            ] }),
        ]);
        assert_eq!(rows[0]["command"]["type"], THEN_CLOSE);
        assert_eq!(rows[0]["command"]["command"]["type"], "dismiss");
        assert_eq!(rows[1]["children"][0]["command"]["type"], THEN_CLOSE);
        assert_eq!(rows[1]["children"][0]["command"]["command"]["for"], 3600);
        assert!(rows[1]["command"].is_null());
    }

    #[test]
    fn the_panel_fits_its_ask_between_its_shortest_and_most_of_the_main_window() {
        assert_eq!(fitted_height(80.0, 900.0), PANEL_MIN_HEIGHT);
        assert_eq!(fitted_height(480.0, 900.0), 480.0);
        assert_eq!(fitted_height(2000.0, 900.0), 900.0 * CARD_MAX_SHARE);
    }

    #[test]
    fn the_title_is_its_words_as_written_with_its_links_as_links() {
        assert_eq!(
            title_markdown("1. enter 192.168.1.177 *now*", &Value::Null),
            r"1\. enter 192\.168\.1\.177 \*now\*"
        );
        assert_eq!(
            title_markdown("# not a heading", &Value::Null),
            r"\# not a heading"
        );
        assert_eq!(
            title_markdown("#562 stays an issue", &Value::Null),
            "#562 stays an issue"
        );
        // A bare address in a row with no runs is a link, its address whole.
        assert_eq!(
            title_markdown("Open http://192.168.1.177:8080/admin now", &Value::Null),
            r"Open [http\://192\.168\.1\.177\:8080/admin](<http://192.168.1.177:8080/admin>) now"
        );
        assert_eq!(title_markdown("note: done", &Value::Null), r"note\: done");
        // A code span stays code, unescaped; a command in one is the chat's command chip.
        assert_eq!(
            title_markdown("Set `a.b` to 1.", &Value::Null),
            r"Set `a.b` to 1\."
        );
        let command = title_markdown("Run `npm install` then", &Value::Null);
        assert!(command.contains("](ghostex-run:"), "{command}");
        assert_eq!(title_markdown("a ` tick", &Value::Null), r"a \` tick");
        let runs = json!([
            { "text": "see " },
            { "text": "the [docs]", "href": "https://example.com/a>b" },
            { "text": " and " },
            { "text": "#7", "issue": "7" },
        ]);
        assert_eq!(
            title_markdown("ignored", &runs),
            r"see [the \[docs\]](<https://example.com/a%3Eb>) and #7"
        );
    }
}
