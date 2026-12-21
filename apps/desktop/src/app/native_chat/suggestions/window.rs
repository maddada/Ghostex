use super::super::{appearance::ChatAppearance, state::NativeChatView};
use super::layout::{SPEC, suggestion_panel_height};
use gpui::{
    AppContext as _, Bounds, Context, Entity, Pixels, ScrollHandle, Styled as _, Subscription,
    WindowBounds, WindowOptions, point, px, size,
};
use gpui_component::Root;
use serde_json::json;

#[derive(Default)]
pub(in crate::app::native_chat) struct SuggestionWindowState {
    handle: Option<gpui::WindowHandle<Root>>,
    /// The open card in the chat window's content coordinates, on device pixels.
    pub(super) bounds: Option<Bounds<Pixels>>,
    opening: bool,
    /// A sync asked for while `opening`: the step in flight measured an older state.
    stale: bool,
    inline: Option<gpui::WeakEntity<SuggestionPanel>>,
    windowed: Option<gpui::WeakEntity<SuggestionPanel>>,
    /// The row the pointer last moved onto, painted at once while the core is told about it.
    pub(super) hover: Option<usize>,
    /// Rows the pointer moved onto since the last key or edit, whose selection the core echoes.
    pub(super) hovered: Vec<usize>,
}

impl SuggestionWindowState {
    pub(in crate::app::native_chat) fn is_open(&self) -> bool {
        self.bounds.is_some()
    }

    /// Hands the highlight back to the core's selection: a key, an edit or a pick moves it there.
    pub(in crate::app::native_chat) fn clear_hover(&mut self) {
        self.hover = None;
        self.hovered.clear();
    }

    /// The card inside its window, whose frame is `window_frame` of the card.
    pub(super) fn card_in_window(&self) -> Option<Bounds<Pixels>> {
        self.bounds
            .map(|card| Bounds::new(card.origin - window_frame(card).origin, card.size))
    }
}

pub(in crate::app::native_chat) struct SuggestionPanel {
    pub(super) chat: Entity<NativeChatView>,
    pub(super) source: gpui::AnyWindowHandle,
    pub(super) scroll: ScrollHandle,
    pub(super) selected: Option<usize>,
    /// The child window's panel, whose card is inset by `card_in_window`; the maximized
    /// composer's inline panel fills its slot.
    pub(super) windowed: bool,
    _subscription: Subscription,
}

impl NativeChatView {
    pub(in crate::app::native_chat) fn inline_suggestions(
        &mut self,
        window: &gpui::Window,
        cx: &mut Context<Self>,
    ) -> Option<Entity<SuggestionPanel>> {
        if self.snapshot["suggestions"].is_null() {
            return None;
        }
        let source = window.window_handle();
        if let Some(panel) = self
            .suggestions
            .inline
            .as_ref()
            .and_then(gpui::WeakEntity::upgrade)
        {
            panel.update(cx, |panel, _| panel.source = source);
            return Some(panel);
        }
        let chat = cx.entity();
        let panel = cx.new(|cx| {
            let subscription = cx.observe(&chat, |_, _, cx| cx.notify());
            SuggestionPanel {
                chat,
                source,
                scroll: Default::default(),
                selected: None,
                windowed: false,
                _subscription: subscription,
            }
        });
        self.suggestions.inline = Some(panel.downgrade());
        Some(panel)
    }

    pub(in crate::app::native_chat) fn update_suggestion_selection(
        &mut self,
        cx: &mut Context<Self>,
    ) {
        let Some(input) = &self.input else {
            return;
        };
        let text = input.read(cx).value().to_string();
        let caret = super::super::byte_offset_to_utf16_clamped(&text, input.read(cx).cursor());
        if self
            .suggestion_selection
            .as_ref()
            .is_some_and(|old| old.0 == text && old.1 == caret)
        {
            return;
        }
        self.suggestion_selection = Some((text.clone(), caret));
        self.suggestions.clear_hover();
        self.invoke(
            json!({"type":"composerSelection","text":text,"caret":caret}),
            cx,
        );
    }

    /// Closes the list's window so the next sync opens a fresh one, attached to the window the chat
    /// is drawn in now (`child_window_parent`).
    pub(in crate::app::native_chat) fn close_suggestion_window(&mut self, cx: &mut Context<Self>) {
        self.suggestions.bounds = None;
        if let Some(handle) = self.suggestions.handle.take() {
            cx.defer(move |cx| {
                let _ = handle.update(cx, |_, window, _| window.remove_window());
            });
        }
        self.sync_suggestion_window(cx);
    }

    /// CDXC:SessionChat 2026-09-19 WHY:
    /// React draws the `@`, `$` and `/` list inside the composer, so nothing outside the composer
    /// can hide it. This one is a child window and two conditions outside the composer used to be
    /// able to: it opened only while the app shell called the whole pane focused, and it opened
    /// without a display. GPUI reads a window's bounds relative to the display it is on but places
    /// a new window relative to `display_id`, falling back to the display that owns the menu bar,
    /// so on a two-display computer the popup landed on the other screen. Both read to the user as
    /// the feature being missing. Every other chat child window passes its display the same way.
    pub(crate) fn sync_suggestion_window(&mut self, cx: &mut Context<Self>) {
        /*
        CDXC:SessionChat 2026-09-27 WHY:
        The window step runs deferred and reads the state captured when it was asked for. A sync asked for while it ran used to be dropped, and the step caught up only when the composer card had moved, so a list the core opened (or a focus change) during that tick was lost: typing `$` sometimes left the list shut, or shut it again right after it showed. The step now runs once more whenever a sync arrived while it was in flight.
        */
        if self.suggestions.opening {
            self.suggestions.stale = true;
            return;
        }
        self.suggestions.stale = false;
        let source = self
            .maximized_window
            .map(|window| window.into())
            .or(self.main_window);
        let Some(source) = source else {
            return;
        };
        let p = ChatAppearance::current(&self.snapshot);
        let anchor = self.composer_bounds.get();
        let projection = &self.snapshot["suggestions"];
        // React shows the picker whenever the trigger sits under the caret, with no pane-level
        // condition of its own. The composer's own keyboard focus is the native equivalent; the
        // app shell's pane-focus flag alone missed every moment it lagged the field (a first
        // responder the shell classifies as `Other`, a companion pane, a pane whose focus border
        // is held elsewhere), which read as the feature being missing.
        let visible = !self.pane_hidden
            && self.maximized_window.is_none()
            && (self.pane_focused || self.composer_focused)
            && projection.is_object()
            && self.snapshot["questionCard"]["visible"] != true
            && anchor.size.width > px(0.0);
        // `anchor` has the composer card's painted left and right edges and, as its top, the top
        // of the panels stacked on the card (composer.rs). React's `inset-x-0 bottom-full mb-2`
        // gives the list those edges and a fixed gap above that top.
        // React draws the picker inside the chat pane, so it can never grow past the pane's top;
        // the window is clamped to the same room.
        let gap = px(SPEC.gap_above_px * p.scale);
        let room = (anchor.top() - gap - self.bounds.get().top()).max(px(0.0));
        let height = suggestion_panel_height(projection, p.scale).min(room);
        let card = Bounds::new(
            point(anchor.left(), anchor.top() - gap - height),
            size(anchor.size.width, height),
        );
        let chat = cx.entity();
        let parent = self.child_window_parent(cx);
        // Under window glass the popup's window blurs what is behind it, rounded to the card.
        let glass = crate::app::helpers::window_glass_active_for(Some(source));
        let corner_radius = SPEC.card_radius(p.scale, glass);
        self.suggestions.opening = true;
        cx.defer(move |cx| {
            let placement = visible
                .then(|| {
                    source
                        .update(cx, |_, window, cx| {
                            let origin = super::super::child_window::content_bounds(window).origin;
                            // A picker floating over an app the user has switched away from is
                            // not what React's in-page list does, so an inactive window keeps it
                            // shut.
                            window.is_window_active().then(|| {
                                (
                                    snap_to_device_pixels(card, window.scale_factor()),
                                    origin,
                                    crate::app::window::popup_frame::PopupOwner::of(window, cx),
                                )
                            })
                        })
                        .ok()
                        .flatten()
                })
                .flatten()
                .filter(|(card, ..)| card.size.height > px(0.0));
            let wanted = placement.map(|(card, ..)| card);
            if chat.read(cx).suggestions.bounds == wanted {
                chat.update(cx, |chat, cx| chat.finish_suggestion_step(anchor, cx));
                return;
            }
            let old = chat.update(cx, |chat, _| {
                chat.suggestions.bounds = wanted;
                chat.suggestions.handle.take()
            });
            // An open popup follows the card in place (pane resize, sidebar toggle, a growing
            // draft) instead of being closed and reopened, which flickered on every step.
            let old = match old {
                Some(handle)
                    if wanted.is_some_and(|card| {
                        super::super::child_window::move_child_window(
                            handle.into(),
                            parent,
                            window_frame(card),
                            cx,
                        )
                    }) =>
                {
                    chat.update(cx, |chat, cx| {
                        chat.suggestions.handle = Some(handle);
                        chat.finish_suggestion_step(anchor, cx);
                    });
                    return;
                }
                old => old,
            };
            if let Some(old) = old {
                let _ = old.update(cx, |_, window, _| window.remove_window());
            }
            let result = placement.map(|(card, origin, owner)| {
                let frame = window_frame(card);
                let display_id =
                    owner.display_for(Bounds::new(origin + frame.origin, frame.size), cx);
                cx.open_window(
                    WindowOptions {
                        window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                            origin + frame.origin,
                            frame.size,
                        ))),
                        display_id,
                        titlebar: None,
                        kind: gpui::WindowKind::PopUp,
                        // Without an owner X11 cannot move the list in place, so it was closed and
                        // opened again on every step (CDXC:PlatformSupport 2026-11-29 in
                        // frosted_overlay_window.rs).
                        #[cfg(target_os = "linux")]
                        x11_parent: Some(source),
                        focus: false,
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
                        let chat = chat.clone();
                        move |window, cx| {
                            crate::app::window::popup_frame::round_popup_window(
                                window,
                                corner_radius,
                                glass,
                            );
                            crate::app::helpers::apply_frosted_menu_blur(window);
                            attach_suggestion_window(window, parent);
                            let panel = cx.new(|cx| {
                                let subscription = cx.observe(&chat, |_, _, cx| cx.notify());
                                SuggestionPanel {
                                    chat: chat.clone(),
                                    source,
                                    scroll: Default::default(),
                                    selected: None,
                                    windowed: true,
                                    _subscription: subscription,
                                }
                            });
                            let weak = panel.downgrade();
                            chat.update(cx, |chat, _| chat.suggestions.windowed = Some(weak));
                            cx.new(|cx| Root::new(panel, window, cx).bg(gpui::transparent_black()))
                        }
                    },
                )
            });
            chat.update(cx, |chat, cx| {
                match result {
                    Some(Ok(handle)) => chat.suggestions.handle = Some(handle),
                    Some(Err(error)) => {
                        chat.error = Some(
                            crate::app::native_chat::child_window::window_open_failed(error),
                        );
                        chat.suggestions.bounds = None;
                    }
                    None => {}
                }
                chat.finish_suggestion_step(anchor, cx);
                cx.notify();
            });
        });
    }

    /// Repaints the open list for a snapshot that only moved its selection (`only_selection_moved`).
    pub(in crate::app::native_chat) fn repaint_suggestions(&self, cx: &mut Context<Self>) {
        for panel in [&self.suggestions.windowed, &self.suggestions.inline]
            .into_iter()
            .flatten()
            .filter_map(gpui::WeakEntity::upgrade)
        {
            panel.update(cx, |_, cx| cx.notify());
        }
    }

    /// Ends the deferred window step, running it again when the composer card moved or a sync was
    /// asked for while it was in flight.
    fn finish_suggestion_step(&mut self, anchor: Bounds<Pixels>, cx: &mut Context<Self>) {
        self.suggestions.opening = false;
        if std::mem::take(&mut self.suggestions.stale) || self.composer_bounds.get() != anchor {
            self.sync_suggestion_window(cx);
        }
    }
}

impl SuggestionPanel {
    pub(super) fn choose(&mut self, command: serde_json::Value, cx: &mut Context<Self>) {
        let source = self.source;
        let chat = self.chat.clone();
        let picking = command.get("type").and_then(|v| v.as_str()) == Some("suggestionPick");
        chat.update(cx, |chat, _| {
            chat.suggestions.clear_hover();
            if picking {
                chat.pending_suggestion_pick = true;
                chat.send_after_suggestion_pick = None;
            }
        });
        cx.defer(move |cx| {
            let _ = source.update(cx, |_, window, cx| {
                chat.update(cx, |chat, cx| {
                    chat.invoke(command, cx);
                    chat.focus_requested = true;
                    chat.ensure_input(window, cx);
                });
            });
        });
    }
}

/// CDXC:SessionChat 2026-10-06 WHY:
/// Hovering a row tells the core, whose answer is a whole new snapshot. Adopting it like any other repainted the chat window (at most every 50ms, `notify_if_shown`) and only then the list, so the highlight trailed the pointer and every hovered row redrew the main window under the frosted popup. A snapshot that differs only in the list's selection now repaints just the list.
pub(in crate::app::native_chat) fn only_selection_moved(
    old: &serde_json::Value,
    new: &serde_json::Value,
) -> bool {
    const SELECTION: [&str; 2] = ["selected", "sendOnEnter"];
    let (Some(old), Some(new)) = (old.as_object(), new.as_object()) else {
        return false;
    };
    let (Some(old_list), Some(new_list)) = (
        old.get("suggestions")
            .and_then(serde_json::Value::as_object),
        new.get("suggestions")
            .and_then(serde_json::Value::as_object),
    ) else {
        return false;
    };
    SELECTION
        .iter()
        .any(|key| old_list.get(*key) != new_list.get(*key))
        && old_list.len() == new_list.len()
        && new_list.iter().all(|(key, value)| {
            SELECTION.contains(&key.as_str()) || old_list.get(key) == Some(value)
        })
        && old.len() == new.len()
        && new
            .iter()
            .all(|(key, value)| key == "suggestions" || old.get(key) == Some(value))
}

#[cfg(all(target_os = "macos", not(ghostex_web)))]
fn attach_suggestion_window(window: &mut gpui::Window, parent: *mut std::ffi::c_void) {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    unsafe extern "C" {
        fn GhostexGpuiAttachComposerSuggestionsWindow(
            view: *mut std::ffi::c_void,
            parent: *mut std::ffi::c_void,
        );
    }
    if let Ok(handle) = HasWindowHandle::window_handle(window)
        && let RawWindowHandle::AppKit(handle) = handle.as_raw()
    {
        unsafe {
            GhostexGpuiAttachComposerSuggestionsWindow(handle.ns_view.as_ptr(), parent);
        }
    }
}

#[cfg(not(all(target_os = "macos", not(ghostex_web))))]
fn attach_suggestion_window(_: &mut gpui::Window, _: *mut std::ffi::c_void) {}

/// Each edge on its nearest device pixel, all four taken from the same rect.
fn snap_to_device_pixels(bounds: Bounds<Pixels>, scale: f32) -> Bounds<Pixels> {
    let snap = |value: Pixels| px((value.as_f32() * scale).round() / scale);
    Bounds::from_corners(
        point(snap(bounds.left()), snap(bounds.top())),
        point(snap(bounds.right()), snap(bounds.bottom())),
    )
}

/// CDXC:SessionChat 2026-09-19 WHY:
/// AppKit places a window on whole points, so at a fractional zoom a card edge on a half point landed one device pixel off whichever edge the frame's rounding moved. The window takes the whole points around the card and the card is inset inside it by the remainder, so both edges sit on the composer card's own device pixels.
fn window_frame(card: Bounds<Pixels>) -> Bounds<Pixels> {
    Bounds::from_corners(
        point(card.left().floor(), card.top().floor()),
        point(card.right().ceil(), card.bottom().ceil()),
    )
}
