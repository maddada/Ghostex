use gpui::Focusable as _;
use gpui::InteractiveElement as _;
use gpui::IntoElement;
use gpui::KeyDownEvent;
use gpui::MouseButton;
use gpui::MouseDownEvent;
use gpui::MouseMoveEvent;
use gpui::MouseUpEvent;
use gpui::ParentElement as _;
#[cfg(target_os = "linux")]
use gpui::Pixels;
use gpui::Render;
use gpui::Styled as _;
use gpui::Window;
use gpui::div;
use gpui::prelude::FluentBuilder as _;
use gpui::px;
#[cfg(target_os = "linux")]
use gpui::{CursorStyle, Decorations, ResizeEdge};
use gpui_component::h_flex;
use gpui_component::v_flex;

#[allow(unused_imports)]
use crate::app::actions::*;
use crate::app::consts::*;
use crate::app::helpers::*;
#[allow(unused_imports)]
use crate::app::hotkeys::*;
use crate::app::model::*;
use crate::app::window::*;
use crate::*;

#[cfg(target_os = "linux")]
const GPUI_LINUX_CLIENT_FRAME_WIDTH: Pixels = px(4.0);

#[cfg(target_os = "linux")]
#[derive(Clone, Copy)]
enum GpuiLinuxResizeRegionShape {
    Horizontal,
    Vertical,
    Corner,
}

#[cfg(target_os = "linux")]
fn gpui_linux_resize_region(
    edge: ResizeEdge,
    shape: GpuiLinuxResizeRegionShape,
) -> gpui::AnyElement {
    let cursor = match edge {
        ResizeEdge::Top | ResizeEdge::Bottom => CursorStyle::ResizeUpDown,
        ResizeEdge::Left | ResizeEdge::Right => CursorStyle::ResizeLeftRight,
        ResizeEdge::TopLeft | ResizeEdge::BottomRight => CursorStyle::ResizeUpLeftDownRight,
        ResizeEdge::TopRight | ResizeEdge::BottomLeft => CursorStyle::ResizeUpRightDownLeft,
    };
    div()
        .flex()
        .flex_shrink_0()
        // The window's own edge, so it takes the frame's one line colour.
        .bg(work_area_frame_border_color())
        .cursor(cursor)
        .when(
            matches!(shape, GpuiLinuxResizeRegionShape::Horizontal),
            |this| this.h(GPUI_LINUX_CLIENT_FRAME_WIDTH).flex_1(),
        )
        .when(
            matches!(shape, GpuiLinuxResizeRegionShape::Vertical),
            |this| this.w(GPUI_LINUX_CLIENT_FRAME_WIDTH).h_full(),
        )
        .when(
            matches!(shape, GpuiLinuxResizeRegionShape::Corner),
            |this| this.size(GPUI_LINUX_CLIENT_FRAME_WIDTH),
        )
        .on_mouse_down(MouseButton::Left, move |_, window, cx| {
            window.prevent_default();
            cx.stop_propagation();
            window.start_window_resize(edge);
        })
        .into_any_element()
}

#[cfg(target_os = "linux")]
fn gpui_linux_client_window_frame(
    content: gpui::AnyElement,
    window: &mut Window,
) -> gpui::AnyElement {
    let Decorations::Client { tiling } = window.window_decorations() else {
        return content;
    };

    /*
    Keep resize ownership in eight exact, non-overlapping layout regions. The
    visible four-pixel frame is itself the grab target; no transparent view or
    full-window hit-test layer extends across app or CEF content. Tiled edges
    leave the layout entirely, matching the compositor's edge constraints.
    */
    window.set_client_inset(GPUI_LINUX_CLIENT_FRAME_WIDTH);
    v_flex()
        .size_full()
        .min_w_0()
        .min_h_0()
        .when(!tiling.top, |this| {
            this.child(
                h_flex()
                    .w_full()
                    .h(GPUI_LINUX_CLIENT_FRAME_WIDTH)
                    .when(!tiling.left, |this| {
                        this.child(gpui_linux_resize_region(
                            ResizeEdge::TopLeft,
                            GpuiLinuxResizeRegionShape::Corner,
                        ))
                    })
                    .child(gpui_linux_resize_region(
                        ResizeEdge::Top,
                        GpuiLinuxResizeRegionShape::Horizontal,
                    ))
                    .when(!tiling.right, |this| {
                        this.child(gpui_linux_resize_region(
                            ResizeEdge::TopRight,
                            GpuiLinuxResizeRegionShape::Corner,
                        ))
                    }),
            )
        })
        .child(
            h_flex()
                .w_full()
                .flex_1()
                .min_w_0()
                .min_h_0()
                .when(!tiling.left, |this| {
                    this.child(gpui_linux_resize_region(
                        ResizeEdge::Left,
                        GpuiLinuxResizeRegionShape::Vertical,
                    ))
                })
                .child(
                    div()
                        .h_full()
                        .flex_1()
                        .min_w_0()
                        .min_h_0()
                        .overflow_hidden()
                        .child(content),
                )
                .when(!tiling.right, |this| {
                    this.child(gpui_linux_resize_region(
                        ResizeEdge::Right,
                        GpuiLinuxResizeRegionShape::Vertical,
                    ))
                }),
        )
        .when(!tiling.bottom, |this| {
            this.child(
                h_flex()
                    .w_full()
                    .h(GPUI_LINUX_CLIENT_FRAME_WIDTH)
                    .when(!tiling.left, |this| {
                        this.child(gpui_linux_resize_region(
                            ResizeEdge::BottomLeft,
                            GpuiLinuxResizeRegionShape::Corner,
                        ))
                    })
                    .child(gpui_linux_resize_region(
                        ResizeEdge::Bottom,
                        GpuiLinuxResizeRegionShape::Horizontal,
                    ))
                    .when(!tiling.right, |this| {
                        this.child(gpui_linux_resize_region(
                            ResizeEdge::BottomRight,
                            GpuiLinuxResizeRegionShape::Corner,
                        ))
                    }),
            )
        })
        .into_any_element()
}

impl GhostexGpuiApp {
    /// What a crash report says was on screen (crash_report/context.rs): the view and where the
    /// keyboard is, as fixed labels. Nothing happens when they did not change.
    fn note_screen_for_crash_report(&self) {
        let view = match self.active_mode {
            TitlebarMode::Extension(_) => "Extension",
            mode => mode.display_label(),
        };
        let focus = match self.shell_focus {
            ShellFocusTarget::AgentsPane(_) => "an agent pane",
            ShellFocusTarget::CommandPane => "the commands pane",
            ShellFocusTarget::BrowserSurface | ShellFocusTarget::BrowserPane(_) => "a browser page",
            ShellFocusTarget::ProjectEditorSurface(_) => "the view",
        };
        crate::crash_report::note_screen(view, focus);
    }
}

impl Render for GhostexGpuiApp {
    fn render(&mut self, window: &mut Window, cx: &mut gpui::Context<Self>) -> impl IntoElement {
        self.fit_open_notifications_dropdown(window, cx);
        let _profile = crate::profiling::span(crate::profiling::Metric::AppRender);
        // Only the main workspace window renders this entity, so this keeps
        // the authoritative frame and display every child popup anchors against.
        #[cfg(target_os = "macos")]
        self.sync_terminal_model_picker_keyboard_scope();
        self.main_window_bounds = window.bounds();
        // No chat has drawn in this frame yet (window/toast/placement.rs).
        crate::app::window::toast::begin_toast_frame(cx.entity_id());
        // Broadcast mode's private values, when settings or accounts changed (broadcast_known_values.rs).
        self.refresh_broadcast_known_values_from_app();
        // This window's Space colour, before anything paints (helpers/space_tint.rs).
        self.sync_space_tint();
        // Broadcast mode turning on or off covers or uncovers web pages at once, in this app's
        // window whichever it is (app/broadcast_cover.rs).
        self.sync_broadcast_cover(cx);
        // A popped-out side panel's own app draws only that panel (app/side_panel_window/instance.rs).
        if self.is_side_panel_instance() {
            self.main_window_handle = Some(gpui::Window::window_handle(window));
            self.main_window_display_id = window.display(cx).map(|display| display.id());
            return self.render_side_panel_instance(window, cx);
        }
        self.voice_agent_follow_main_window(cx);
        self.note_voice_agent_space_free(window, cx);
        self.sync_read_aloud_on_screen(window, cx);
        self.main_window_handle = Some(gpui::Window::window_handle(window));
        // The side panel's own window follows the project on screen (app/side_panel_window/).
        self.sync_side_panel_window(cx);
        self.gx_air_show_one_chat(cx);
        self.sync_browser_tab_window(cx);
        self.note_screen_for_crash_report();
        // The Focus Sidebar hotkey's entry ends at once when its sidebar is no longer drawn.
        self.check_native_sidebar_keyboard_entry(cx);
        // Native mode announcement, once after updating on desktop (app/native_mode_intro.rs).
        self.maybe_open_native_mode_intro(cx);
        // After onboarding: the How Ghostex works window (app/onboarding_wrap_up.rs).
        self.maybe_run_onboarding_wrap_up(cx);
        // "Say hello to Ghostex Flow", once after updating (app/flow_hello.rs).
        self.maybe_open_flow_hello(window, cx);
        let lane = self.islands_window_name(cx);
        let name = lane.as_deref().unwrap_or(&self.project_name);
        crate::app::workspace_windows::sync_workspace_window_title(window, name, cx);
        self.sync_main_window_glass(window, cx);
        crate::app::window::frosted_host::sync_frosted_tooltip_presenter(window, cx);
        crate::app::render::terminal_agent_action_bar::drop_unseen_terminal_bar_hosts(window, cx);
        #[cfg(not(ghostex_web))]
        let files_in_pane = self.files_pane_on_screen();
        #[cfg(ghostex_web)]
        let files_in_pane = false;
        if !files_in_pane {
            self.native_docs_drop_unseen_drawer(cx);
            self.native_docs_drop_unseen_format_bar(cx);
            self.native_docs_drop_unseen_notes_windows(cx);
        }
        self.main_window_display_id = window.display(cx).map(|display| display.id());
        crate::app::app_zoom::set_display_scale(window);
        self.background_page_frame = Some((
            self.background_browser_page_bounds(window),
            window.scale_factor(),
        ));
        #[cfg(target_os = "windows")]
        if self.windows_first_run_setup_state != GpuiWindowsFirstRunSetupState::Ready {
            return self.render_windows_first_run_setup(cx);
        }
        /*
        CDXC:CefRuntime 2026-06-14-12:06:
        GPUI must prove the macOS sidebar React UI and normal browser surfaces can run as CEF children inside the shell. Keep the CEF child views as exact GPUI layout siblings, with the address-bar chrome owned by GPUI above only the main browser area, so future Linux and Windows backends can replace the macOS FFI without changing the app layout contract.

        CDXC:Sidebar 2026-06-21-18:34:
        The GPUI sidebar must match native macOS sidebar resizing: start from the persisted native sidebarWidth, reserve a real two-pixel divider rail between the sidebar and browser siblings, clamp drag/reset width to 150px..520px while preserving the active view's workspace minimum, and use the Settings-owned sidebarDefaultWidthPx only for double-click reset.

        CDXC:Sidebar 2026-06-21-22:17:
        The GPUI divider rail must behave like the native sidebar divider without AppKit dependencies: the rail stays a real GPUI sibling, keeps the sidebar background color, uses the ew-resize cursor over the rail, and reveals the white hover line after the same short delay/fade from pointer hover instead of requiring a click.

        CDXC:Workarea 2026-06-22-13:36:
        The main workspace column must own the full height available below the titlebar. The body row top-aligns its full-height workspace column and uses a black shell background so GPUI's h_flex center alignment or any late child surface cannot expose a white window fill above or below the workspace.

        CDXC:Sidebar 2026-06-26-23:35:
        Sidebar layout is normal sibling order, never overlays or hit-test rerouting: expanded is sidebar/divider/workspace, and collapsed mode removes sidebar/divider while preserving the saved expanded width.
        */
        self.sidebar_width =
            clamp_sidebar_width(self.sidebar_wanted_width(), self.sidebar_max_width(window));
        // Before anything lays out from the sidebar: a window too narrow for it beside an open view
        // leaves it out of this frame (sidebar_dispatch/sidebar_divider.rs).
        self.sync_sidebar_hidden_for_narrow_window(window, cx);
        self.sample_panel_motion(window, cx);
        self.sync_client_viewed_sessions(window, cx);
        // The shown sessions are reported to gxserver's Auto Sleep; while the selection is still moving that would happen once per tab step. The settle repaints, so the set is reported for the tab the user landed on.
        if !self.gx_store_selection_is_settling() {
            self.gx_store_report_shown_sessions(cx);
            self.gx_store_report_chat_grid_claims(cx);
        }
        self.prepare_focus_bounds_for_render(cx);
        #[cfg(target_os = "macos")]
        self.sync_terminal_close_confirm_dialog(window, cx);
        self.sync_terminal_search_inputs(window, cx);
        self.sync_composited_terminal_keyboard_owner(window, cx);
        self.sync_browser_page_row_focus(window, cx);
        self.islands_release_keyboard(window, cx);
        self.drain_pending_keyboard_handoff_in_render(window, cx);
        self.sync_session_chat_pane_focus(window, cx);
        self.refresh_zmx_persistence_focused_terminal_if_changed(cx);
        let sidebar_chrome_visible = gpui_sidebar_chrome_visible(self.sidebar_layout_collapsed());
        // The sidebar's peeking usage strip draws in a frosted window of its own, which outlives a
        // docked sidebar that is no longer drawn unless it is taken down here.
        if !sidebar_chrome_visible {
            crate::app::window::frosted_host::hide_frosted_host_over(
                crate::app::window::frosted_host::FrostedHostKind::SidebarUsage,
                gpui::Window::window_handle(window),
                cx,
            );
        }
        // Collapsing or expanding, the sidebar and its divider slide at their full width inside a
        // clip that tweens (panel_motion.rs).
        // Where the lights are, before the rail, the card's step and the header lay out from it.
        #[cfg(target_os = "macos")]
        self.refresh_window_lights_span();
        let sidebar_frame = self.panel_motion.sidebar.frame();
        self.note_sidebar_leaves_column(cx);
        let sidebar_in_column =
            self.sidebar_closes_to_column() && (sidebar_frame.animating || !sidebar_chrome_visible);
        let rail = (!self.gx_air_on()).then(|| self.render_sidebar_rail(window, cx));
        let card_left_gutter = self.work_area_gutter_now();
        // The card steps around the macOS lights while its edge is left of theirs.
        let card_notch = self.work_area_card_notch();
        // Read before the header and the floating sidebar lay out from `window_controls_shown`.
        self.main_window_fullscreen = window.is_fullscreen();
        #[cfg(target_os = "macos")]
        self.sync_window_controls_visibility();
        let titlebar_popup_dismissal_active =
            self.titlebar_popup_menu.is_some() || self.titlebar_extension_popup.is_some();

        // An art theme's artwork, under everything else in the window (helpers/window_art.rs).
        let art_backdrop = window_art_backdrop(cx);
        let root = self.with_root_action_handlers(v_flex(), cx);
        let content = self
            .with_islands_keys(root, cx)
            // CDXC:Hotkeys 2026-09-25 DECISION:
            // User: hotkeys go to the Code editor only while it is focused, not whenever it is open. A CEF page keeps AppKit's first responder until something takes it, so clicking the sidebar, a header or the tab strip left Code (or a browser page) receiving every chord. Clicks inside a CEF page never reach GPUI, so a GPUI mouse-down is always a click outside it and hands the keyboard back to the window.
            .capture_any_mouse_down(cx.listener(|app, _: &MouseDownEvent, _, cx| {
                crate::app::gx_store::client_presence::note_user_interaction(cx);
                app.reclaim_gpui_root_for_chrome_input_focus();
            }))
            .relative()
            .size_full()
            .bg(window_shell_background())
            .child(crate::app::window::menu_press::watch_main_window_presses())
            .children(art_backdrop)
            .when(
                self.titlebar_popup_menu.as_ref().is_some_and(|state| {
                    matches!(state.kind, GpuiTitlebarPopupKind::AccountUsage(_))
                }),
                |this| {
                    this.track_focus(&self.titlebar_dropdown_focus_handle)
                        .capture_key_down(cx.listener(|app, event: &gpui::KeyDownEvent, _, cx| {
                            app.forward_account_usage_key(event, cx);
                        }))
                },
            )
            // In Islands each page has the Browser's keys for itself (islands/page_pane.rs).
            .when(
                self.active_mode == TitlebarMode::Browser && !self.islands_on(),
                |this| this.key_context(BROWSER_KEY_CONTEXT),
            )
            .when(titlebar_popup_dismissal_active, |this| {
                /*
                Native titlebar dropdowns live in non-activating panels, while
                extension popups are anchored in this main window. Close either
                popup on a main-window mouse-down outside both its content and
                trigger button (a mouse-down on the trigger itself is left to
                the button's own toggle handler), and put the dropdown key
                context on the root so the existing
                Escape -> TitlebarDropdownCancel binding dispatches from
                wherever focus currently is.
                */
                let this = this.key_context(TITLEBAR_DROPDOWN_KEY_CONTEXT);
                let dismiss = cx.listener(|app, event: &MouseDownEvent, window, cx| {
                    // A press on a dropdown drawn in this window is its own
                    // (titlebar/in_window_popup.rs); the bell's window-wide listener below
                    // sees it too.
                    if app.in_window_popup_contains(event.position) {
                        return;
                    }
                    let outside_popup_menu_trigger = app
                        .titlebar_popup_menu
                        .as_ref()
                        .is_some_and(|state| !state.trigger_bounds.contains(&event.position));
                    let outside_extension_trigger = app
                        .titlebar_extension_popup
                        .as_ref()
                        .is_some_and(|state| !state.trigger_bounds.contains(&event.position));
                    let outside_extension_popup = app
                        .titlebar_extension_popup_bounds(window)
                        .is_some_and(|bounds| !bounds.contains(&event.position));
                    if outside_popup_menu_trigger {
                        app.close_gpui_titlebar_popup(None, window, cx);
                    } else if outside_extension_trigger && outside_extension_popup {
                        app.close_titlebar_extension_popup(window, cx);
                    }
                });
                if self.titlebar_popup_menu_open(GpuiTitlebarPopupKind::Notifications) {
                    // CDXC:Notifications 2026-12-13 WHY: capture_any_mouse_down still requires
                    // root hover. The chat input and other occluding children hide that hitbox.
                    // Listen in window capture before the chat handles the same press. The bell
                    // keeps its toggle, and the dropdown's own window never enters this path.
                    this.child(
                        gpui::canvas(
                            |_, _, _| {},
                            move |_, _, window, _| {
                                window.on_mouse_event(
                                    move |event: &MouseDownEvent, phase, window, cx| {
                                        if phase == gpui::DispatchPhase::Capture {
                                            dismiss(event, window, cx);
                                        }
                                    },
                                );
                            },
                        )
                        .absolute()
                        .size_0(),
                    )
                } else {
                    this.capture_any_mouse_down(dismiss)
                }
            })
            .when(
                self.sidebar_drag.is_some()
                    || self.command_split_drag.is_some()
                    || self
                        .browser_split_drag
                        .is_some_and(|drag| drag.axis == WorkspaceSplitAxis::Horizontal)
                    || self.workarea_split_drag.is_some()
                    || self
                        .workspace_split_drag
                        .is_some_and(|drag| drag.axis == WorkspaceSplitAxis::Horizontal),
                |this| this.cursor_ew_resize(),
            )
            .when(
                self.command_pane.resize_drag.is_some()
                    || self
                        .browser_split_drag
                        .is_some_and(|drag| drag.axis == WorkspaceSplitAxis::Vertical)
                    || self
                        .workspace_split_drag
                        .is_some_and(|drag| drag.axis == WorkspaceSplitAxis::Vertical),
                |this| this.cursor_ns_resize(),
            )
            /*
            CDXC:Terminal 2026-07-10:
            Root committed-text forwarding is only for GPUI-composited engine terminals. Native libghostty surfaces own keyDown and NSTextInputClient directly on their exact AppKit host NSView; routing their ordinary text through this GPUI listener would recreate the competing committed-text-only path that loses physical keys and modifiers.
            CDXC:SessionSleep 2026-06-25-14:49:
            Focused sleeping command placeholders consume plain alphanumeric key-downs to wake before terminal text delivery. This matches native "Press Any Key to Wake" behavior without forwarding the wake key to Ghostty or creating a broad keyboard fallback for non-terminal surfaces.
            CDXC:Terminal 2026-07-04-08:20:
            Root key-down forwarding derives its terminal target from app-level shell focus, which intentionally stays on the terminal pane while the Cmd+F search bar is open. If a terminal search input holds GPUI keyboard focus, forwarding here would write every typed character into the focused terminal PTY and consume the event, so macOS never runs the insertText path that feeds the focused input. Keyboard focus on a search input therefore ends root terminal key forwarding (and placeholder wake) for the keystroke; the search input's own dispatch path owns it.
            */
            // Space holds Talk in a voice call while nothing has the keyboard, and the hold's key coming
            // up ends it (voice_agent/hold_to_talk.rs); both run before any field or terminal sees the key.
            .capture_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                if this.cancel_native_sidebar_drag(event, window, cx) {
                    window.prevent_default();
                    cx.stop_propagation();
                    return;
                }
                let voice = this.voice_agent_space_down(event, window, cx);
                let islands = !voice && this.islands_key_down(event, window, cx);
                // A key that walks Flow's islands types nothing.
                if !islands {
                    this.sidebar_undo_note_key(event);
                }
                if voice || islands {
                    window.prevent_default();
                    cx.stop_propagation();
                }
            }))
            .capture_key_up(cx.listener(|this, event: &gpui::KeyUpEvent, window, cx| {
                // The Dictate hotkey's key coming up ends a hold (voice_agent/dictate_hotkey.rs).
                if this.dictate_hotkey_key_up(event, window, cx) {
                    window.prevent_default();
                    cx.stop_propagation();
                    return;
                }
                if this.voice_agent_key_up(event, cx) {
                    window.prevent_default();
                    cx.stop_propagation();
                }
            }))
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                // While the Focus Sidebar hotkey's entry waits for its row, the keyboard is parked here but is the sidebar's: nothing is typed anywhere, and Escape gives it back (native_sidebar/keyboard.rs).
                if this.native_sidebar.focus_stops.entry_pending() {
                    if event.keystroke.key == "escape" {
                        this.sidebar_keyboard_give_back(window, cx);
                    }
                    window.prevent_default();
                    cx.stop_propagation();
                    return;
                }
                // A focused sidebar control takes Enter and Space as its click (native_sidebar/focus_order.rs), and so does the mark of a part that loads on first use; nothing here may also type them into a terminal or the chat.
                if crate::app::window::native_modal_kit::part_mark_has_keyboard(window)
                    || this.native_sidebar_input_owns_focus(window, cx)
                    || this.native_sidebar_stop_focused(window)
                    || this.terminal_search_input_owns_keyboard_focus(window, cx)
                    || this.browser_find_input_owns_keyboard_focus(window, cx)
                {
                    return;
                }
                // A dropdown drawn in the window has the keyboard (titlebar/in_window_popup.rs):
                // its keys neither wake a sleeping terminal under it nor type into one.
                if this.in_window_popup_has_keyboard(window, cx) {
                    return;
                }
                // Ghostex Flow is in place of every pane: a session asleep in one behind it would wake
                // and take the letter typed in an island.
                let panes_hear = !this.islands_on();
                if panes_hear
                    && this.wake_focused_sleeping_command_placeholder_from_keystroke(
                        &event.keystroke,
                        cx,
                    )
                {
                    window.prevent_default();
                    cx.stop_propagation();
                    return;
                }
                // So is a page in the sessions column's place, such as the Agents Hub's search.
                if panes_hear
                    && this.takeover_page_on().is_none()
                    && this.wake_focused_sleeping_agents_placeholder_from_keystroke(
                        &event.keystroke,
                        cx,
                    )
                {
                    window.prevent_default();
                    cx.stop_propagation();
                    return;
                }
                if panes_hear
                    && this.open_view_from_view_picker_keystroke(&event.keystroke, window, cx)
                {
                    window.prevent_default();
                    cx.stop_propagation();
                    return;
                }
                /*
                CDXC:FocusRouting 2026-09-22 WHY:
                A native chat pane has no child NSView, so a click on pane chrome or a blurred window leaves GPUI focus outside the chat while shell focus still names the chat pane.
                Route the key to that chat's background typing so it lands in the composer, the way the composited terminal gets its committed text below. The chat's own fields already see keys through the pane's capture listener and are skipped.
                CDXC:FocusRouting 2026-09-27 WHY:
                Only when nothing in the window holds GPUI focus. A focused field elsewhere (the Docs "Add a comment" box, a view's own inputs) also bubbles its key-downs here, and routing them to the chat stole every keystroke typed into it. The root's own handle, where the keyboard is parked while nothing owns it (`hold_unfocused_keyboard_on_root`), counts as nothing.
                */
                let focused = window.focused(cx);
                let target_chat_unpainted_composer = match this.shell_keyboard_owner() {
                    ShellKeyboardOwner::ChatComposer(session_id) => this
                        .native_chat_view_for_shell_session(session_id)
                        .is_some_and(|chat| {
                            let chat = chat.read(cx);
                            !chat.composer_painted_focused()
                                && chat
                                    .composer_focus_handle(cx)
                                    .is_some_and(|handle| focused.as_ref() == Some(&handle))
                        }),
                    _ => false,
                };
                if (focused.is_none_or(|focused| focused == this.root_action_focus_handle)
                    || target_chat_unpainted_composer)
                    && let ShellKeyboardOwner::ChatComposer(session_id) =
                        this.shell_keyboard_owner()
                {
                    if let Some(chat) = this.native_chat_view_for_shell_session(session_id) {
                        if target_chat_unpainted_composer
                            || !chat.read(cx).chat_text_field_focused(window, cx)
                        {
                            this.note_chat_key_route_after_handoff(session_id, "chatBackground");
                            this.flush_pending_session_chat_typed_keys(session_id, window, cx);
                            chat.update(cx, |chat, cx| chat.composer_key_down(event, window, cx));
                            return;
                        }
                    } else if !this.claude_cloud_chat_page_expected(session_id)
                        && this.buffer_pending_session_chat_key(session_id, event)
                    {
                        this.note_chat_key_route_after_handoff(session_id, "buffered");
                        window.prevent_default();
                        cx.stop_propagation();
                        return;
                    }
                } else if this
                    .keyboard_handoff_requested_at
                    .is_some_and(|at| at.elapsed().as_secs() < 3)
                    && let ShellKeyboardOwner::ChatComposer(session_id) =
                        this.shell_keyboard_owner()
                {
                    let in_chat_field = this
                        .native_chat_view_for_shell_session(session_id)
                        .is_some_and(|chat| chat.read(cx).chat_text_field_focused(window, cx));
                    this.note_chat_key_route_after_handoff(
                        session_id,
                        if in_chat_field {
                            "chatField"
                        } else {
                            "otherFocus"
                        },
                    );
                }
                let Some(terminal) = this.focused_gpui_engine_terminal_view() else {
                    return;
                };
                // A focused terminal deliberately lets composition keys reach the platform
                // text input handler. Forwarding them again here would commit the accent early.
                if terminal.read(cx).focus_handle(cx).is_focused(window)
                    && !this.island_terminal_hears_no_letters(cx)
                {
                    return;
                }
                let Some(text) = committed_terminal_text_from_key_down_event(event) else {
                    return;
                };
                if this.send_text_to_focused_terminal_surface(text, cx) {
                    window.prevent_default();
                    cx.stop_propagation();
                }
            }))
            .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, window, cx| {
                this.handle_sidebar_root_mouse_move(event, window, cx);
                this.handle_command_pane_resize_drag_move(event, window, cx);
                this.handle_workspace_split_resize_drag_move(event, window, cx);
                this.handle_command_split_resize_drag_move(event, window, cx);
                this.handle_browser_split_resize_drag_move(event, window, cx);
                this.handle_workarea_split_resize_drag_move(event, window, cx);
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, event: &MouseUpEvent, window, cx| {
                    this.handle_sidebar_drag_mouse_up(event, window, cx);
                    this.handle_command_pane_resize_mouse_up(event, window, cx);
                    this.handle_workspace_split_resize_mouse_up(event, window, cx);
                    this.handle_command_split_resize_mouse_up(event, window, cx);
                    this.handle_browser_split_resize_mouse_up(event, window, cx);
                    this.handle_workarea_split_resize_mouse_up(event, window, cx);
                    this.finish_workspace_tab_drag(cx);
                    this.finish_command_tab_drag(cx);
                    this.finish_browser_tab_drag(cx);
                    this.cancel_view_tab_drag(cx);
                }),
            )
            // First, so it hears a scroll before anything else in the window.
            .child(self.swipe_keys_listener(cx))
            // Starts the frame's list of the sidebar extensions' web blocks on screen
            // (extensions/web_blocks.rs); before anything that can draw one.
            .child(self.extension_web_blocks_frame_start())
            // While someone sees this computer's screen, a thin bar above everything else with
            // Stop sharing (app/remote_screen_state.rs); the body row below shrinks to fit.
            .children(self.render_remote_screen_shared_bar(cx))
            .child(
                /*
                CDXC:Titlebar 2026-09-20 WHY:
                The body row used to start one pixel above its own origin so a pane's top edge
                could paint over the titlebar's bottom hairline, and the sidebar column drew that
                hairline itself to keep it continuous. With the titlebar row deleted there is no
                hairline above the body, so both are gone: the row starts at the window's top edge
                and nothing is drawn across it.
                */
                h_flex()
                    .flex_1()
                    .w_full()
                    .min_h_0()
                    .items_start()
                    .relative()
                    .overflow_hidden()
                    .map(|row| {
                        if window_glass_active() {
                            row.bg(window_body_row_background())
                        } else {
                            row.bg(work_area_frame_gutter_fill())
                        }
                    })
                    // The work area frame's gutter runs above the sidebar too, so the sidebar's
                    // top row stays level with the card's header (helpers/work_area_frame.rs).
                    .pt(px(WORK_AREA_FRAME_MARGIN))
                    /*
                    CDXC:FocusRouting 2026-09-28 WHY:
                    GPUI focuses a `track_focus` element on every mouse-down no child claims, so tracking the context menus' fallback handle on the whole body row took keyboard focus from a terminal on any click beside or around it (its margins, the agent bar). Keys then went through the root fallback, which forwards only committed text: Backspace did nothing and Pinyin never composed (reported on 10.5.0). The handle only has to be drawn inside the root that owns the app's `on_action` listeners, so it sits on a zero-size child that can never be hovered or clicked.
                    */
                    .child(
                        div()
                            .absolute()
                            .size_0()
                            .track_focus(&self.root_action_focus_handle),
                    )
                    // The rail, left of the sidebar; it stays when the sidebar hides
                    // (app/sidebar_rail/).
                    .children(rail)
                    .when(sidebar_in_column, |this| {
                        this.child(self.render_sidebar_with_column(sidebar_frame, window, cx))
                    })
                    .when(sidebar_frame.animating && !sidebar_in_column, |this| {
                        // Its rows move while it is pinned (floating_reveal/pin.rs).
                        if self.floating_sidebar_drawn_docked()
                            && let Some(host) = &self.native_sidebar.host
                        {
                            window.render_view_this_frame(host.entity_id());
                        }
                        this.child(crate::app::panel_motion::clip_panel_horizontally(
                            sidebar_frame,
                            false,
                            h_flex()
                                .h_full()
                                .items_stretch()
                                .child(
                                    // The same id as at rest, so the sidebar's element state
                                    // carries through the slide.
                                    div()
                                        .id("ghostex-gpui-docked-sidebar")
                                        .w(px(self.sidebar_width))
                                        .h_full()
                                        .child(self.render_docked_native_sidebar(cx)),
                                )
                                .child(self.render_sidebar_resize_divider(cx))
                                .into_any_element(),
                        ))
                        // The glass ring starts at the moving edge, or at the sidebar's own while
                        // that is further left: the divider in the clip has no tint of its own.
                        .child(
                            div().relative().flex_none().w_0().h_full().child(
                                div()
                                    .absolute()
                                    .top_0()
                                    .right_0()
                                    .h_full()
                                    .w(px((sidebar_frame.extent - self.sidebar_width).max(0.0)))
                                    .child(
                                        crate::app::element::work_area_frame_sidebar_edge_marker(),
                                    ),
                            ),
                        )
                    })
                    .when(sidebar_chrome_visible && !sidebar_frame.animating, |this| {
                        this.child(
                            /*
                            CDXC:Sidebar 2026-06-26-10:04:
                            Sidebar collapse is real layout ownership in GPUI: the sidebar CEF child and divider are removed as body-row siblings instead of being covered, overlapped, or resized to zero. Keep `sidebar_width` untouched so expand restores the previous user width.
                            */
                            div()
                                .id("ghostex-gpui-docked-sidebar")
                                .w(px(self.sidebar_width))
                                .h_full()
                                .on_mouse_move(cx.listener(
                                    |this, event: &MouseMoveEvent, _window, _cx| {
                                        this.handle_floating_reveal_sidebar_edge_move(
                                            event.position.x.as_f32(),
                                        );
                                    },
                                ))
                                .on_hover(cx.listener(|this, hovered: &bool, _window, _cx| {
                                    #[cfg(not(target_os = "macos"))]
                                    {
                                        this.floating_reveal.sidebar_hovered = *hovered;
                                    }
                                    if !*hovered && !this.sidebar_layout_collapsed() {
                                        this.disarm_floating_reveal_edge();
                                    }
                                }))
                                .child(self.render_docked_native_sidebar(cx)),
                        )
                    })
                    .when(sidebar_chrome_visible && !sidebar_frame.animating, |this| {
                        this.child(self.render_sidebar_resize_divider(cx))
                    })
                    // Under glass the frame's gutter is a ring the card sits in, painted before it.
                    .when(window_glass_active() && !self.islands_on(), |this| {
                        this.child(crate::app::element::work_area_frame_glass_gutter(
                            card_left_gutter == 0.0,
                            card_notch,
                        ))
                    })
                    .map(|row| {
                        // Islands has no card and no header (app/islands/): the strip has the
                        // whole of the card's place, and starts past the macOS lights.
                        if self.islands_on() {
                            let beside_rail =
                                (card_left_gutter == 0.0).then(|| self.sidebar_rail_width());
                            let islands = self.render_islands(card_left_gutter, window, cx);
                            return row
                                .child(crate::app::element::work_area_frame_glass_ground(
                                    beside_rail,
                                    self.islands_ground_cards(cx),
                                ))
                                .child(div().flex_1().h_full().min_w_0().child(islands));
                        }
                        /*
                        CDXC:Titlebar 2026-09-20 WHY:
                        The header floats (the decision is on it, in
                        render/workarea_header/shell.rs), so the workspace owns the whole column
                        height and starts at the window's top edge. The header is the column's last
                        child because paint order is what puts it over the content it floats above;
                        every column that cannot let its content pass under it starts one header
                        height down instead (`workarea_header_column_top_inset`).
                        */
                        let column =
                            v_flex()
                                .id("ghostex-gpui-workspace-column")
                                .relative()
                                .flex_1()
                                .h_full()
                                .min_w_0()
                                .min_h_0()
                                .overflow_hidden()
                                .map(|this| {
                                    // Terminals cut out of the tint paint their own share of it
                                    // (helpers/terminal_glass.rs). Stepping around the macOS lights
                                    // under glass, the card leaves its tab out of its tint
                                    // (CDXC:Titlebar 2026-12-07 in app/element/work_area_frame.rs).
                                    match card_notch {
                                    Some(notch) if terminal_glass_cutout_active() => this
                                        .child(workspace_column_glass_tint())
                                        .child(crate::app::element::work_area_card_notch_tint_holes(
                                            notch,
                                        )),
                                    Some(notch) if window_glass_active() => this.child(
                                        crate::app::element::work_area_card_notched_fill(notch),
                                    ),
                                    _ if terminal_glass_cutout_active() => {
                                        this.child(workspace_column_glass_tint())
                                    }
                                    _ => this.bg(workspace_column_background()),
                                }
                                })
                                .child(self.render_workspace_with_command_pane(window, cx))
                                .child(self.render_workarea_header(window, cx));
                        // The gutter between the card and the window: the body row holds the top one,
                        // this wrapper the others, the divider's 1pt counting toward it beside the
                        // sidebar, and none beside the rail (`work_area_frame_left_gutter`).
                        let margin = px(WORK_AREA_FRAME_MARGIN);
                        let left = px(card_left_gutter);
                        // Stepping around the lights, the card keeps its border's room and paints
                        // the line itself, around the step (`work_area_card_notch_overlay`).
                        let card = if card_notch.is_some() {
                            column
                                .border(px(WORK_AREA_FRAME_BORDER))
                                .border_color(gpui::transparent_black())
                                .rounded(px(WORK_AREA_FRAME_RADIUS))
                        } else {
                            column
                                .border(px(WORK_AREA_FRAME_BORDER))
                                .border_color(work_area_frame_border_color())
                                .rounded(px(WORK_AREA_FRAME_RADIUS))
                                .shadow(work_area_frame_shadow())
                        };
                        row.child(
                            h_flex()
                                .id("ghostex-gpui-work-area-frame-gutter")
                                .flex_1()
                                .h_full()
                                .min_w_0()
                                .min_h_0()
                                .items_stretch()
                                .pr(margin)
                                .pb(margin)
                                .pl(left)
                                .child(crate::app::element::work_area_frame_card(card))
                                .children(self.render_gx_air_page(window, cx)),
                        )
                        // The tab keeps the rail's colour with a floating panel open too, which steps
                        // around it (CDXC:Titlebar 2026-12-08 on `floating_reveal_lights_tab`).
                        .when_some(card_notch, |row, notch| {
                            row.child(crate::app::element::work_area_card_notch_overlay(
                                notch,
                                work_area_card_notch_tab_color(),
                                work_area_frame_border_color(),
                            ))
                        })
                    })
                    // The sidebar's menu, opened from the header's copy of the sidebar's top row
                    // while Claude has the sidebar hidden (app/claude_web/header.rs).
                    .children(self.render_claude_sidebar_menu(window, cx))
                    // Collapsed, the reveal's hot zone lies over the workarea's left edge (the
                    // decision is on `floating_reveal_edge_want`); last child so it paints above.
                    // macOS keeps it as a native view instead, above the CEF pages too.
                    .map(|this| {
                        #[cfg(not(target_os = "macos"))]
                        if self.floating_reveal_edge_strip_visible() {
                            return this.child(self.render_floating_reveal_edge_strip(cx));
                        }
                        this
                    }),
            )
            // Under the light line macOS draws round the window's edge (top, left, right and
            // bottom), so the two mix to the frame's line colour (`FRAME_LINE_MAC_TOP_UNDERLAY_RGB`).
            // Painted chrome only: no id and no listener, so they take no clicks from the drag
            // region, the lights' row or the panes beside them.
            .when(
                cfg!(all(target_os = "macos", not(ghostex_web)))
                    && !self.main_window_fullscreen
                    && !chrome_uses_light_appearance(),
                |this| {
                    let underlay = || {
                        div()
                            .absolute()
                            .bg(gpui::rgb(FRAME_LINE_MAC_TOP_UNDERLAY_RGB))
                    };
                    this.child(underlay().top_0().left_0().right_0().h(px(1.0)))
                        .child(underlay().bottom_0().left_0().right_0().h(px(1.0)))
                        .child(underlay().top_0().bottom_0().left_0().w(px(1.0)))
                        .child(underlay().top_0().bottom_0().right_0().w(px(1.0)))
                },
            )
            // Hides the sidebar extensions' web pages whose block this frame did not paint whole
            // (extensions/web_blocks.rs); after everything that can draw one.
            .child(self.extension_web_blocks_frame_end(cx))
            // A dropdown (menu or popover panel) drawn in the window with Windowless web views on
            // (titlebar/in_window_popup.rs).
            .children(self.render_in_window_titlebar_popup(window, cx))
            // Under the button that opens a page of another computer outside.
            .children(self.render_outside_notice(window, cx))
            // Toasts beside a sidebar row or above the chat's controls (window/toast/placement.rs).
            .children(self.render_in_window_app_toasts(cx))
            // Freefall's panel while it is on (freefall/panel.rs), under the work area header.
            .children(self.render_freefall_panel(window, cx))
            // Last child, so a resize drag in progress sees each mouse move
            // before the panes it is dragged across do.
            .child(self.render_resize_drag_pointer_tracker(cx))
            .into_any_element();

        #[cfg(target_os = "linux")]
        let content = gpui_linux_client_window_frame(content, window);

        content
    }
}
