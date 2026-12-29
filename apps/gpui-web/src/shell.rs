//! The page's root view, laid out as the desktop's window (render/root.rs): the rail, the docked sidebar and the work area card in the frame's gutter, and the hidden sidebar floating out over the work area (app/floating_reveal/). The header is web_host/header.rs, the side panel beside it web_host/side_panel.rs. Chat and terminal switch through the surfaces' own buttons, as on the desktop (the composer's Terminal View, the terminal bar's Chat View); the header carries no toggle.
//!
//! CDXC:WebGpui 2026-12-08 DECISION: User: "make the web build draw just like the dekstop app in terms of the layout of stuff please so we can use it for testing later". The page draws the desktop's frame with the desktop's own pieces (helpers/work_area_frame.rs, element/work_area_frame.rs, native_sidebar/host.rs, app/sidebar_rail/), so a change to the card, the gutter or the sidebar's forms shows here the same way; what still differs is listed in apps/gpui-web/README.md (Known gaps).
//!
//! CDXC:WebGpui 2026-12-25 DECISION: User: "we're only keeping browser one matching the real one so when agents test in the browser app instead of launching separate app they get sort of similar view. it's not really about fully compat and users never actually use the web version". So the page follows the desktop's look and leaves out what needs a large port; the views a page cannot draw (Code, Browser, Docs, Automate) are not offered, as the user asked on 2026-09-22.
use gpui::{
    AnyElement, Context, Hsla, IntoElement, Render, SharedString, Window, div, prelude::*, px, rgb,
};
use gpui_component::ElementExt as _;
use gpui_component::tooltip::Tooltip;
use gpui_component::{h_flex, v_flex};

use crate::GhostexGpuiApp;
use crate::app::consts::*;
use crate::app::helpers::*;
use crate::app::native_sidebar::actions::NativeSidebarAction;

impl GhostexGpuiApp {
    /// Whether the work area draws `session`'s terminal: the page's Chat/Terminal choice, unless
    /// gx-core rules Chat View out for the session.
    pub(crate) fn web_shows_terminal(&self, session: &ghostex_gx_core::SessionKey) -> bool {
        self.show_terminal
            || ghostex_gx_core::session_chat_view_unavailable(&self.gx_store.core, session)
    }

    pub(crate) fn web_show_terminal(&mut self, terminal: bool, cx: &mut Context<Self>) {
        // A terminal-only session has no choice to carry over to the next agent.
        if self.open_session.as_ref().is_some_and(|session| {
            ghostex_gx_core::session_chat_view_unavailable(&self.gx_store.core, session)
        }) {
            return;
        }
        self.show_terminal = terminal;
        if let Some(session) = self.web_visible_session().cloned() {
            if let Some((_, view)) = self.native_chats.get(&session).cloned() {
                view.update(cx, |view, cx| {
                    if terminal {
                        view.dismiss_windows_for_hidden_pane(cx);
                    } else {
                        view.restore_windows_for_shown_pane(cx);
                    }
                });
            }
            if terminal {
                self.web_wake_shown_terminal(&session, cx);
                self.ensure_terminal(&session, cx);
            }
        }
        self.web_remember_open_session();
        cx.notify();
    }
}

impl GhostexGpuiApp {
    /// Only the visible session can claim a grid, keep a terminal displayed or suppress a
    /// notification.
    pub(crate) fn web_visible_session(&self) -> Option<&ghostex_gx_core::SessionKey> {
        self.open_session.as_ref()
    }

    /// Reports whether this GPUI web window is focused and which sessions it currently shows so
    /// gxserver stays quiet for finished replies in the open chat (GitHub #1312). While the Inbox,
    /// Storage or Media Gen fills the work area, no chat is on screen.
    pub(crate) fn web_sync_client_viewed_sessions(&self, window: &Window, cx: &gpui::App) {
        let window_id = gpui::Window::window_handle(window).window_id();
        if !window.is_window_active() {
            crate::app::gx_store::client_presence::clear_window_viewed_sessions(window_id, cx);
            return;
        }
        let mut visible = std::collections::BTreeSet::new();
        if !self.web_hub_page_open() {
            // A side panel that is expanded, or has no room beside the chat, covers it.
            visible.extend(
                self.web_visible_session()
                    .filter(|_| !self.web_side_panel_expanded())
                    .cloned(),
            );
            visible.extend(self.web_side_chat_shown().cloned());
        }
        crate::app::gx_store::client_presence::update_window_viewed_sessions(
            window_id, true, visible, cx,
        );
    }
}

impl Render for GhostexGpuiApp {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // No chat has drawn in this frame yet (window/toast/placement.rs).
        crate::app::window::toast::begin_toast_frame(cx.entity_id());
        if crate::app::collab_guest::guest().is_some() {
            return self.render_collab_guest_shell(window, cx);
        }
        // CDXC:ScreenshotMode 2026-12-16 WHY: the page draws nothing but its background until the
        // computer's settings first arrive, so with Broadcast mode on its first frame never shows
        // an unmasked email, key or page (the Broadcast mode plan: "the web app must wait for its
        // settings before drawing anything"). A gxserver that has no settings to give hands the
        // page an empty object (gx_store/shared_settings_sync.rs), so this never waits for good.
        if crate::shared_settings::shared_sidebar_settings_snapshot().revision() == 0 {
            return div()
                .size_full()
                .bg(workspace_background_color())
                .into_any_element();
        }
        // The selected Space's colour, before anything paints (helpers/space_tint.rs).
        self.sync_space_tint();
        // With nothing focused the key path misses the root that binds Tab; park it on the root's
        // handle, as the desktop's `hold_unfocused_keyboard_on_root` does.
        if window.focused(cx).is_none() {
            window.focus(&self.root_action_focus_handle, cx);
        }
        // What fits this window: the docked sidebar, then the side panel beside the chat.
        self.sync_web_narrow_window(window.bounds().size.width.as_f32());
        self.web_sync_panel_room(window);
        self.web_fit_sidebar_width(window);
        self.web_sync_client_viewed_sessions(window, cx);
        self.web_sync_terminal_zmx_visibility(cx);
        self.web_report_chat_grid_claims(cx);
        // An entry waiting in a sidebar that was just hidden ends at once (native_sidebar/keyboard.rs).
        self.check_native_sidebar_keyboard_entry(cx);
        // The docked sidebar as the desktop's body row draws it: its cached view (native_sidebar/host.rs).
        let sidebar =
            (!self.sidebar_layout_collapsed()).then(|| self.render_docked_native_sidebar(cx));
        // The rail, left of the sidebar; it stays when the sidebar hides (app/sidebar_rail/).
        let rail = self.render_sidebar_rail(window, cx);
        let status = self.gx_store.status.clone();
        let open = self.web_visible_session().cloned();
        let shows_terminal = open
            .as_ref()
            .is_some_and(|session| self.web_shows_terminal(session));
        // Read aloud's chat on screen: the chat the page shows (contract section 5).
        crate::app::gx_chat::read_aloud_on_screen(
            open.as_ref()
                .filter(|_| !shows_terminal)
                .and_then(|session| self.native_chats.get(session))
                .and_then(|(_, view)| view.read(cx).runtime.as_ref().map(|runtime| runtime.key())),
        );
        let surface: Option<AnyElement> = open.as_ref().and_then(|session| {
            if shows_terminal {
                // The desktop's Agents pane frame (render/terminal_body_slot.rs): the terminal
                // padding and Terminal width (Full, Custom, Match chat width) from Settings.
                let (horizontal_padding, vertical_padding, width) =
                    crate::shared_settings::shared_sidebar_settings_snapshot()
                        .terminal_pane_layout(true);
                let notice = self.render_web_terminal_notice(session, window, cx);
                self.terminals.get(session).map(|view| {
                    crate::app::render::terminal_content_layout::terminal_content_frame(
                        div()
                            .relative()
                            .size_full()
                            .child(view.clone())
                            .children(notice),
                        horizontal_padding,
                        vertical_padding,
                        width,
                    )
                })
            } else {
                // The chat's repeating indicators are drawn over it here, as the desktop's pane
                // does (native_chat/indicator_overlay.rs).
                self.native_chats.get(session).map(|(_, view)| {
                    self.web_chat_with_composer_drop(
                        session,
                        crate::app::native_chat::indicator_overlay::hosted_chat(
                            view.entity_id(),
                            view.clone().into_any_element(),
                        ),
                        cx,
                    )
                })
            }
        });
        // CDXC:Notifications 2026-11-01 DECISION: User (Q929): the finished-work border is a setting, "disabled by default for new users too", with its own colour; off, the edge stays transparent (the desktop's rule is `show_finished_work_border` in helpers/project/colors.rs). This supersedes the 2026-10-09 Workarea decision that always drew the 1px attention line; when on, the work area's top edge takes the chosen colour while the open session has attention, and the 1px edge is always there, transparent otherwise, so the line never moves the header.
        let settings = crate::shared_settings::shared_sidebar_settings_snapshot();
        let border_rgb = (settings.object().get("showFinishedWorkBorder")
            == Some(&serde_json::Value::Bool(true)))
        .then(|| {
            settings
                .object()
                .get("finishedWorkBorderColor")
                .and_then(serde_json::Value::as_str)
                .map(|value| value.trim().trim_start_matches('#'))
                .filter(|hex| hex.len() == 6)
                .and_then(|hex| u32::from_str_radix(hex, 16).ok())
                .unwrap_or(0x95d7f6)
        });
        let attention = border_rgb.is_some()
            && open.as_ref().is_some_and(|session| {
                self.gx_store
                    .core
                    .presentation()
                    .session(session)
                    .is_some_and(|session| session.activity.as_str() == "attention")
            });
        // Each chat keeps its Session details panel as it was left; the button serves the one shown.
        let anchor = self.session_details_button_bounds.clone();
        for (key, (_, view)) in &self.native_chats {
            let focused =
                !shows_terminal && open.as_ref() == Some(key) && window.is_window_active();
            let served = !shows_terminal && open.as_ref() == Some(key);
            let wanted = self
                .session_details_choices
                .is_open(&key.to_sidebar_session_id());
            let work_anchor = self.work_button_bounds.clone();
            view.update(cx, |view, cx| {
                view.set_pane_focused(focused);
                view.set_session_details_wanted(wanted, served, Some(anchor.clone()), cx);
                view.set_work_header_anchor(Some(work_anchor));
            });
        }
        let header = self.render_workarea_header(window, cx);
        let side_panel = self.render_web_side_panel(window, cx);
        let inbox = self.render_web_inbox_page(window, cx);
        let storage = self.render_web_storage_page(window, cx);
        let media_gen = self.render_web_media_gen_page(window, cx);
        let achievements = self.render_web_achievements_page(window, cx);
        let live_pages = self.render_web_live_pages(window, cx);
        let terminal_bar = (shows_terminal
            && surface.is_some()
            && open.as_ref().is_some_and(|session| {
                !ghostex_gx_core::session_chat_view_unavailable(&self.gx_store.core, session)
            }))
        .then(|| self.render_terminal_action_bar(cx));
        // An art theme's artwork, under everything else on the page (helpers/window_art.rs).
        let art_backdrop = crate::app::helpers::window_art_backdrop(cx);
        let sidebar_shown = sidebar.is_some();
        let card_left_gutter = self.work_area_frame_left_gutter(sidebar_shown);
        let floating_sidebar = self.render_web_floating_reveal(window, cx);
        let edge_strip = self.render_web_floating_reveal_edge_strip(cx);
        let narrow_sidebar_dim = self.render_web_narrow_sidebar_dim(cx);
        // The work area column: the desktop's card (render/root.rs), its header in the card's top.
        let column = v_flex()
            .id("ghostex-gpui-workspace-column")
            .relative()
            .flex_1()
            .h_full()
            .min_w_0()
            .min_h_0()
            .overflow_hidden()
            .bg(crate::app::helpers::workspace_column_background())
            .border_t_1()
            .border_color(if let Some(border_rgb) = border_rgb.filter(|_| attention) {
                rgb(border_rgb).into()
            } else {
                gpui::transparent_black()
            });
        // The Inbox, or the rail's Storage or Media Gen page, takes the whole column while open.
        let column = if let Some(inbox) = inbox {
            column.child(inbox)
        } else if let Some(media_gen) = media_gen {
            column.child(media_gen)
        } else if let Some(achievements) = achievements {
            column.child(achievements)
        } else if let Some(live_pages) = live_pages {
            column.child(live_pages)
        } else if let Some(storage) = storage {
            column.child(storage)
        } else {
            let surface = match surface {
                Some(surface) => div().size_full().overflow_hidden().child(surface),
                None => div()
                    .size_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_color(rgb(0x8a8a8a))
                    .child(status.unwrap_or_else(|| "Select a session".to_string())),
            };
            let chat = v_flex()
                .size_full()
                .min_h_0()
                .child(div().flex_1().min_h_0().child(surface))
                .children(terminal_bar);
            // The desktop's band over its body (render/workarea_header/band.rs): the header above
            // the chat, the tab strip above the side panel, both rows split alike.
            let (strip, panel) = side_panel.unzip();
            let expanded = panel.is_some() && self.web_side_panel_expanded();
            // With no room for the chat there is none for its header either; the strip ends with
            // the side panel's button, which brings both back.
            let covered = self.web_side_panel_covers_chat();
            column
                .child(self.web_workarea_split_row("header", header, strip, covered, window, cx))
                .child(
                    self.web_workarea_split_row(
                        "body",
                        chat.into_any_element(),
                        panel,
                        expanded,
                        window,
                        cx,
                    )
                    .flex_1()
                    .min_h_0(),
                )
        };
        // The gutter between the card and the page's edges.
        let margin = px(WORK_AREA_FRAME_MARGIN);
        let card = column
            .rounded(px(WORK_AREA_FRAME_RADIUS))
            .border(px(WORK_AREA_FRAME_BORDER))
            .border_color(work_area_frame_border_color());
        let glass = window_glass_active();
        div()
            .id("ghostex-web-shell")
            .size_full()
            .relative()
            .flex()
            .flex_col()
            .bg(window_shell_background())
            // First, so it hears a scroll before anything else in the page.
            .child(self.swipe_keys_listener(cx))
            .children(art_backdrop)
            // Zero-size and never hovered, so a click on it can't take focus from a field (the
            // desktop's handle, render/root.rs).
            .child(
                div()
                    .absolute()
                    .size_0()
                    .track_focus(&self.root_action_focus_handle),
            )
            .on_action(
                cx.listener(|app, action: &NativeSidebarAction, window, cx| {
                    app.handle_native_sidebar_action(action, window, cx)
                }),
            )
            .on_action(cx.listener(
                |app, action: &crate::app::hotkeys::RunConfiguredGhostexHotkey, window, cx| {
                    if !app.web_run_pressed_hotkey(&action.action_id, window, cx) {
                        cx.propagate();
                    }
                },
            ))
            .on_key_down(cx.listener(|app, event: &gpui::KeyDownEvent, window, cx| {
                let picked = app.root_action_focus_handle.is_focused(window)
                    && app.open_view_from_view_picker_keystroke(&event.keystroke, window, cx);
                if picked || app.handle_web_switch_request_key_down(event, cx) {
                    window.prevent_default();
                    cx.stop_propagation();
                }
            }))
            .child(crate::app::window::menu_press::watch_presses())
            .capture_any_mouse_down(cx.listener(|_, _: &gpui::MouseDownEvent, _, cx| {
                if crate::app::collab_guest::guest().is_none() {
                    crate::app::gx_store::client_presence::note_user_interaction(cx);
                }
            }))
            .capture_key_down(cx.listener(|app, event: &gpui::KeyDownEvent, window, cx| {
                if app.cancel_native_sidebar_drag(event, window, cx) {
                    cx.stop_propagation();
                    return;
                }
                if crate::app::collab_guest::guest().is_none() {
                    crate::app::gx_store::client_presence::note_user_interaction(cx);
                }
                // Escape puts a narrow window's sidebar away before it reaches the chat, where it
                // would stop the agent. An open menu takes it first.
                if event.keystroke.key == "escape"
                    && app.web_narrow_sidebar_open()
                    && app.native_sidebar.menu.is_none()
                {
                    cx.stop_propagation();
                    app.web_close_floating_reveal(cx);
                }
            }))
            .child(
                // The desktop's body row (render/root.rs): the frame's gutter above everything,
                // the rail, the docked sidebar and its divider, then the work area card.
                h_flex()
                    .id("ghostex-web-body-row")
                    .flex_1()
                    .w_full()
                    .min_h_0()
                    .items_start()
                    .relative()
                    .overflow_hidden()
                    .map(|row| {
                        if glass {
                            row.bg(gpui::transparent_black())
                        } else {
                            row.bg(work_area_frame_gutter_fill())
                        }
                    })
                    .pt(px(WORK_AREA_FRAME_MARGIN))
                    .child(rail)
                    .when_some(sidebar, |row, sidebar| {
                        row.child(
                            div()
                                .id("ghostex-gpui-docked-sidebar")
                                .h_full()
                                .w(px(self.sidebar_width))
                                .flex_none()
                                .child(sidebar),
                        )
                        // The divider draws nothing of its own: the body row (or, over an
                        // artwork, the gutter ring) paints there and the card's border is the
                        // edge (the desktop's `render_sidebar_resize_divider`).
                        .child(self.render_web_sidebar_divider(cx))
                    })
                    // Over an artwork the frame's gutter is a ring the card sits in, painted
                    // before it.
                    .when(glass, |row| {
                        row.child(crate::app::element::work_area_frame_glass_gutter(
                            card_left_gutter == 0.0,
                            None,
                        ))
                    })
                    .child(
                        h_flex()
                            .id("ghostex-gpui-work-area-frame-gutter")
                            .flex_1()
                            .h_full()
                            .min_w_0()
                            .min_h_0()
                            .items_stretch()
                            .pr(margin)
                            .pb(margin)
                            .pl(px(card_left_gutter))
                            .child(crate::app::element::work_area_frame_card(card)),
                    )
                    // The hidden sidebar's hot zone over the card's left edge, then the floating
                    // sidebar itself over the work area (app/floating_reveal/).
                    .children(edge_strip)
                    .children(narrow_sidebar_dim)
                    .children(floating_sidebar),
            )
            .children(self.render_web_git_menu(cx))
            .children(self.render_web_header_more_menu(cx))
            .children(self.render_web_resize_listener(cx))
            .children(self.render_web_toasts())
            .into_any_element()
    }
}
