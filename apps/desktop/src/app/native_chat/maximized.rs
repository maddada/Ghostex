use super::composer_rows::BOX_BOTTOM;
use super::edit_shortcuts::ChatEditMenuActions as _;
use super::keyboard::ComposerInputActions as _;
use super::{appearance::ChatAppearance, state::NativeChatView};
use gpui::{
    AppContext as _, Context, Entity, Focusable as _, InteractiveElement as _, IntoElement,
    MouseButton, ParentElement as _, Render, Styled as _, Subscription, Window, WindowBounds,
    WindowOptions, div, px,
};
use gpui_component::Root;

/// CDXC:SessionChat 2026-09-16 DECISION:
/// User: never show the working indicator, task list, or subagents above the maximized composer. This supersedes the maximized status placement from 2026-09-12; otherwise the working indicator stays above all component cards. `render_composer` leaves the working strip, the agent tasks and the agent fleet out while `maximized_window` is set.
struct MaximizedComposer {
    chat: Entity<NativeChatView>,
    _subscriptions: Vec<Subscription>,
}

impl Render for MaximizedComposer {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.chat.update(cx, |chat, cx| {
            chat.ensure_input(window, cx);
            /*
            CDXC:SessionChat 2026-09-26 DECISION:
            User, of the maximized composer under window glass (an opaque theme-coloured box on a near-black backdrop): "please make it look better (should match the look of the composer in the gpui app please". This window is transparent and sits exactly over the chat pane, which paints nothing but its glass while the composer is maximized (render.rs), so the composer takes the pane's glass appearance and is the same frosted card as the inline one. The scrim is only a faint dim under glass: the 55% black it keeps off glass turned the empty glass pane into a dark slab, and there is no conversation behind it left to hold back.
            */
            let glass = crate::app::helpers::window_glass_active_for(chat.main_window);
            let p = ChatAppearance::current(&chat.snapshot).on_window_glass(glass);
            let scrim = match (glass, p.light) {
                (false, _) => gpui::black().opacity(0.55),
                (true, false) => gpui::black().opacity(0.16),
                (true, true) => gpui::black().opacity(0.05),
            };
            let composer = chat.render_composer(&p, window, cx);
            let edit_menu = chat.edit_menu(window, cx);
            let available = window.viewport_size();
            // The box grows up from where it stands in the chat, in the same column, so its row of
            // buttons stays on the same spot and a second click on Maximize's place undoes the first
            // (CDXC:SessionChat 2026-12-31 in toolbar.rs).
            let bottom = BOX_BOTTOM * p.scale;
            let height = (available.height.as_f32() - 24.0 * p.scale - bottom)
                .min(720.0 * p.scale)
                .max(1.0);
            let column = chat.composer_column(&p, false);
            div()
                .size_full()
                .min_h_0()
                .flex()
                .items_end()
                .justify_center()
                .pb(px(bottom))
                .bg(scrim)
                .child(crate::app::window::menu_press::watch_presses())
                .child(chat.watch_composer_menu_presses(cx))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|chat, _, window, cx| {
                        // A press that closed the chat box's menu does only that.
                        if !window.default_prevented() {
                            chat.close_maximized(cx);
                        }
                    }),
                )
                .font_family(p.font)
                .text_color(p.primary)
                .text_size(px(14.0 * p.scale))
                .line_height(px(24.0 * p.scale))
                .on_action(cx.listener(NativeChatView::handle_action))
                .on_action(cx.listener(
                    |chat, action: &crate::app::hotkeys::RunConfiguredGhostexHotkey, _, cx| {
                        if hotkey_restores_maximized_composer(&action.action_id) {
                            chat.close_maximized(cx);
                        } else {
                            cx.propagate();
                        }
                    },
                ))
                // The maximized composer scales with the pane, so it answers the zoom chords too.
                .capture_action(cx.listener(NativeChatView::chat_zoom_in_action))
                .capture_action(cx.listener(NativeChatView::chat_zoom_out_action))
                .capture_action(cx.listener(NativeChatView::chat_zoom_reset_action))
                .capture_key_down(cx.listener(|chat, event, window, cx| {
                    #[cfg(not(ghostex_web))]
                    if let Some(main) = chat.main_window
                        && crate::app::islands::overview_key_over_the_strip(event, main, cx)
                    {
                        cx.stop_propagation();
                        return;
                    }
                    chat.composer_key_down(event, window, cx);
                }))
                .composer_input_actions(cx)
                .capture_key_up(cx.listener(|chat, _, _, _| chat.composer_held_key = None))
                .on_modifiers_changed(
                    cx.listener(|chat, _, _, _| chat.composer_chord_let_go = true),
                )
                .capture_action(cx.listener(NativeChatView::composer_copy))
                .capture_action(cx.listener(NativeChatView::composer_cut))
                .capture_action(cx.listener(NativeChatView::composer_undo))
                .capture_action(cx.listener(NativeChatView::composer_redo))
                .capture_action(cx.listener(NativeChatView::note_paste_started))
                .chat_edit_menu_actions(edit_menu)
                .on_drop(cx.listener(NativeChatView::drop_composer_files))
                .child(
                    column.child(
                        div()
                            .w_full()
                            .h(px(height))
                            .min_h_0()
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .child(composer),
                    ),
                )
        })
    }
}

/// The hotkeys that restore the chat box from its maximized window, which is a window of its own
/// that the main window's hotkey router never sees.
///
/// CDXC:Hotkeys 2026-10-25 DECISION:
/// User (Q573): in a chat box, the Prompt Editor shortcut (Ctrl+G by default, or whatever key is bound to it) opens the chat box's own maximized editor, the same as its Maximize button, and pressing it again restores the chat box. In the terminal view it still opens the Prompt Editor window. Maximize Chat Box restores from here too.
pub(crate) fn hotkey_restores_maximized_composer(action_id: &str) -> bool {
    matches!(action_id, "promptEditor" | "toggleChatComposerMaximized")
}

impl NativeChatView {
    pub(crate) fn toggle_maximized(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        if self.maximized_wanted {
            self.close_maximized(cx);
            return;
        }
        self.maximized_wanted = true;
        self.sync_maximized_window_with_focus(true, cx);
    }

    /// CDXC:SessionChat 2026-09-24 DECISION:
    /// User: the chat's modals must not stay on screen over the session shown next, and they come back sized to the pane when the user returns to their own session. Maximize is therefore a per-session state: its window closes with the pane and reopens on the pane's current frame.
    pub(in crate::app::native_chat) fn sync_maximized_window(&mut self, cx: &mut Context<Self>) {
        let take_focus = crate::app::window_activation::may_take_keyboard(cx);
        self.sync_maximized_window_with_focus(take_focus, cx);
    }

    fn sync_maximized_window_with_focus(&mut self, take_focus: bool, cx: &mut Context<Self>) {
        if !self.maximized_wanted || self.pane_hidden {
            self.take_down_maximized_window(!self.pane_hidden, cx);
            return;
        }
        if self.maximized_window.is_some() || self.maximized_opening {
            return;
        }
        let Some(main) = self.open_main_window(cx) else {
            return;
        };
        self.maximized_opening = true;
        let pane = self.bounds.get();
        let parent_native_view = self.child_window_parent(cx);
        let chat = cx.entity();
        #[cfg(target_os = "linux")]
        let owner = main;
        // WHY: the Maximize click arrives while the main window is mid-update, so reading its
        // frame has to wait for the deferred pass; updating it re-entrantly fails and nothing opens.
        cx.defer(move |cx| {
            let Ok((bounds, popup_owner)) = main.update(cx, |_, window, cx| {
                (
                    gpui::Bounds::new(
                        super::child_window::content_bounds(window).origin + pane.origin,
                        pane.size,
                    ),
                    crate::app::window::popup_frame::PopupOwner::of(window, cx),
                )
            }) else {
                chat.update(cx, |this, _| this.maximized_opening = false);
                return;
            };
            let display_id = popup_owner.display_for(bounds, cx);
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
                    is_resizable: false,
                    is_minimizable: false,
                    is_movable: false,
                    titlebar: None,
                    window_background: gpui::WindowBackgroundAppearance::Transparent,
                    ..Default::default()
                },
                {
                    let chat = chat.clone();
                    move |window, cx| {
                        crate::app::window::popup_frame::strip_gpui_popup_window_frame(window);
                        crate::app::window::window_name::name_window(window, "Message", cx);
                        crate::app::window::attach_gpui_app_modal_window_to_main_window(
                            window,
                            parent_native_view,
                        );
                        // CDXC:SessionChat 2026-12-30 WHY:
                        // `MaximizedComposer` reuses the chat's `TextareaState` (created in the main window) in its own child window. On Linux X11, `open_window` maps a Floating child without calling `activate`, so X11 input focus stayed on the main window even when the WM showed `Message` active; calling `activate_window_if_allowed` requests WM activation and arms X11's `activation_focus_pending` for the keyboard-focus child. Focusing the input inside `open_window` (and restarting its blink cursor on activation, since `TextareaState` only observes the window it was created in) ensures the first keystroke lands immediately with a visible caret on all OSes.
                        crate::app::window_activation::activate_window_if_allowed(
                            window,
                            take_focus,
                            "maximized composer",
                        );
                        let view = cx.new(|cx| {
                            let chat_activation = chat.clone();
                            let subscriptions = vec![
                                cx.observe(&chat, |_, _, cx| cx.notify()),
                                cx.observe_window_activation(window, move |_, window, cx| {
                                    if window.is_window_active() {
                                        chat_activation.update(cx, |chat, cx| {
                                            if let Some(input) = chat.input.clone()
                                                && input
                                                    .read(cx)
                                                    .focus_handle(cx)
                                                    .is_focused(window)
                                            {
                                                input.update(cx, |input, cx| {
                                                    input.focus(window, cx)
                                                });
                                            }
                                        });
                                    }
                                }),
                            ];
                            MaximizedComposer {
                                chat: chat.clone(),
                                _subscriptions: subscriptions,
                            }
                        });
                        chat.update(cx, |chat, cx| {
                            if chat.maximized_wanted && !chat.pane_hidden {
                                chat.focus_requested = true;
                                chat.ensure_input(window, cx);
                                if let Some(input) = chat.input.clone()
                                    && input.read(cx).focus_handle(cx).is_focused(window)
                                {
                                    input.update(cx, |input, cx| input.focus(window, cx));
                                    if take_focus {
                                        super::focus::reclaim_keyboard_focus(window);
                                    }
                                }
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
                this.maximized_opening = false;
                match result {
                    // The pane left the screen while the window was opening.
                    Ok(handle) if !this.maximized_wanted || this.pane_hidden => {
                        cx.defer(move |cx| {
                            let _ = handle.update(cx, |_, window, _| window.remove_window());
                        });
                    }
                    Ok(handle) => {
                        this.maximized_window = Some(handle);
                        cx.notify();
                        let chat = cx.weak_entity();
                        this.window_subscription = Some(cx.on_window_closed(move |cx, id| {
                            let _ = chat.update(cx, |chat, cx| {
                                if chat
                                    .maximized_window
                                    .is_some_and(|handle| handle.window_id() == id)
                                {
                                    chat.close_maximized(cx);
                                }
                            });
                        }));
                        this.focus_requested = true;
                        cx.notify();
                    }
                    Err(error) => {
                        this.error = Some(
                            crate::app::native_chat::child_window::window_open_failed(error),
                        );
                        cx.notify();
                    }
                }
            });
        });
    }

    pub(crate) fn close_maximized(&mut self, cx: &mut Context<Self>) {
        self.maximized_wanted = false;
        self.take_down_maximized_window(true, cx);
    }

    /// Removes the window itself. The composer takes the keyboard back only when the pane is still
    /// on screen; a pane that is going away would be taking focus from the session shown next.
    fn take_down_maximized_window(&mut self, focus_composer: bool, cx: &mut Context<Self>) {
        let Some(handle) = self.maximized_window.take() else {
            return;
        };
        let main_window = self.main_window.filter(|_| focus_composer);
        let chat = cx.weak_entity();
        cx.defer(move |cx| {
            let was_frontmost = crate::app::window_activation::may_take_keyboard(cx);
            let _ = handle.update(cx, |_, window, _| window.remove_window());
            if let Some(main_window) = main_window {
                let _ = main_window.update(cx, |_, window, cx| {
                    crate::app::window_activation::activate_window_if_allowed(
                        window,
                        was_frontmost,
                        "maximized composer closed",
                    );
                    let _ = chat.update(cx, |chat, cx| {
                        chat.focus_requested = true;
                        chat.ensure_input(window, cx);
                        if let Some(input) = chat.input.clone()
                            && input.read(cx).focus_handle(cx).is_focused(window)
                        {
                            input.update(cx, |input, cx| input.focus(window, cx));
                            chat.invalidate_composer_for_focus(window, cx);
                        }
                        cx.notify();
                    });
                });
            }
        });
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::hotkey_restores_maximized_composer;

    #[test]
    fn prompt_editor_and_maximize_chat_box_restore_the_maximized_composer() {
        assert!(hotkey_restores_maximized_composer("promptEditor"));
        assert!(hotkey_restores_maximized_composer(
            "toggleChatComposerMaximized"
        ));
        assert!(!hotkey_restores_maximized_composer("focusChatComposer"));
        assert!(!hotkey_restores_maximized_composer("attachFileOrFolder"));
    }
}
