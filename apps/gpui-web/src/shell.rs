//! The page's root view, laid out as the desktop's window (render/root.rs): the rail, the docked sidebar and the work area card in the frame's gutter, and the hidden sidebar floating out over the work area (app/floating_reveal/). The card's header keeps the desktop's measurements, palette and icons. Chat and terminal switch through the surfaces' own buttons, as on the desktop (the composer's Terminal View, the terminal bar's Chat View); the header carries no toggle.
//!
//! CDXC:WebGpui 2026-12-08 DECISION: User: "make the web build draw just like the dekstop app in terms of the layout of stuff please so we can use it for testing later". The page draws the desktop's frame with the desktop's own pieces (helpers/work_area_frame.rs, element/work_area_frame.rs, native_sidebar/host.rs, app/sidebar_rail/), so a change to the card, the gutter or the sidebar's forms shows here the same way; what still differs is listed in apps/gpui-web/README.md (Known gaps).
//!
//! CDXC:WebGpui 2026-09-22 DECISION: User: "just disable some buttons that don't apply for the web version (show them in ui but disabled)", and earlier "you can hide the stuff like Code/Docs/Automate in the web version". So Start, Open, Commit, the more menu and the panel toggles are drawn where the desktop draws them and do nothing, and the view tabs other than Agents are not drawn at all.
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

const WEB_DISABLED_REASON: &str = "Not available in the browser yet";

impl GhostexGpuiApp {
    fn open_session_titles(&self) -> Option<(String, String)> {
        let key = self.web_visible_session()?;
        self.gx_store
            .sidebar_view()
            .groups
            .iter()
            .find_map(|group| {
                group
                    .core
                    .sessions
                    .iter()
                    .find(|session| session.row.key.as_ref() == Some(key))
                    .map(|session| {
                        // A worktree session its parent project lists is the worktree's (gx-core
                        // sidebar_view/worktree_fold.rs), as the desktop header names it.
                        let project = match &session.row.worktree {
                            Some(worktree) if !worktree.name.is_empty() => worktree.name.clone(),
                            _ => group.core.title.clone(),
                        };
                        (project, session.row.display_title.clone())
                    })
            })
    }

    /// A header button the browser build has no behaviour for yet: drawn, dimmed, and explained on hover.
    fn render_disabled_header_button(
        id: &'static str,
        icon: &'static str,
        label: Option<&'static str>,
    ) -> AnyElement {
        let color: Hsla = titlebar_active_text_color().opacity(0.35);
        h_flex()
            .id(id)
            .h(px(TITLEBAR_CONTROL_HEIGHT))
            .px(px(7.0))
            .gap(px(5.0))
            .rounded(px(6.0))
            .items_center()
            .text_size(px(12.0))
            .text_color(color)
            .cursor_not_allowed()
            .child(titlebar_svg_icon(icon, 16.0, color))
            .when_some(label, |button, label| button.child(label))
            .tooltip(|window, cx| Tooltip::new(WEB_DISABLED_REASON).build(window, cx))
            .into_any_element()
    }

    /// Built-in extension `id` is on in the settings gxserver gave this page.
    fn web_built_in_enabled(id: &str) -> bool {
        ghostex_settings_catalog::built_in_extensions::enabled(
            crate::shared_settings::shared_sidebar_settings_snapshot().object(),
            id,
        )
    }

    fn render_workarea_header(&self, cx: &mut Context<Self>) -> AnyElement {
        let text = titlebar_active_text_color();
        let titles = self.open_session_titles();
        h_flex()
            .h(px(WORKAREA_HEADER_HEIGHT))
            .w_full()
            .flex_none()
            .px(px(WORKAREA_HEADER_EDGE_PADDING))
            .gap(px(8.0))
            .items_center()
            // The colour of the surface beneath it, with no line under it, as the desktop header
            // (`workarea_header_surface_color` in render/workarea_header/overlap.rs): the chat's
            // background over a chat, the work area's otherwise, clear over an artwork; then the
            // selected Space's colour (helpers/space_tint.rs).
            .bg(crate::app::helpers::space_tinted(
                self.web_workarea_header_surface(),
                crate::app::helpers::SpaceTintPart::Header,
            ))
            // Where the header ends, for what opens below it (the floating sidebar).
            .on_prepaint(|bounds, _, _| {
                crate::app::render::workarea_header::record_workarea_header_bottom_y(
                    bounds.bottom().as_f32(),
                );
            })
            // Toggle sidebar is the rail's top button (app/sidebar_rail/render.rs).
            .when_some(titles, |header, (project, session)| {
                header.child(
                    h_flex()
                        .min_w_0()
                        .gap(px(6.0))
                        .text_size(px(12.5))
                        .overflow_hidden()
                        .child(
                            div()
                                .flex_none()
                                .text_color(text.opacity(0.6))
                                .child(SharedString::from(project)),
                        )
                        .child(div().flex_none().text_color(text.opacity(0.35)).child("/"))
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .text_color(text)
                                .child(SharedString::from(session)),
                        ),
                )
            })
            .child(div().flex_1())
            // Approvals put aside with Escape or Close, as on the desktop (notice_modal_host.rs).
            .children(self.render_approvals_waiting_pill(false, cx))
            // Start and Open follow the Actions and Open In extensions, as the desktop header does.
            .when(
                Self::web_built_in_enabled(ghostex_settings_catalog::built_in_extensions::ACTIONS),
                |header| {
                    header.child(Self::render_disabled_header_button(
                        "web-header-start",
                        TITLEBAR_ICON_PLAYER_PLAY,
                        Some("Start"),
                    ))
                },
            )
            .when(
                Self::web_built_in_enabled(ghostex_settings_catalog::built_in_extensions::OPEN_IN),
                |header| {
                    header.child(Self::render_disabled_header_button(
                        "web-header-open",
                        TITLEBAR_ICON_FOLDER_OPEN,
                        Some("Open"),
                    ))
                },
            )
            .child(self.render_web_git_button(cx))
            .children(self.render_web_work_button(cx))
            .children(self.render_web_session_details_button(cx))
            .child(Self::render_disabled_header_button(
                "web-header-panel-bottom",
                TITLEBAR_ICON_PANEL_BOTTOM,
                None,
            ))
            .child(self.render_web_beads_button(cx))
            .child(self.render_web_changes_button(cx))
            .child(self.render_web_privacy_button(cx))
            .into_any_element()
    }

    /// The header's fill before the Space's tint (the desktop's `workarea_header_surface_color`).
    fn web_workarea_header_surface(&self) -> Hsla {
        if window_glass_active() {
            return gpui::transparent_black();
        }
        let chat_shown = self
            .web_visible_session()
            .is_some_and(|session| !self.web_shows_terminal(session));
        if chat_shown {
            rgb(gpui_session_chat_background_rgb(
                crate::shared_settings::shared_sidebar_settings_snapshot().object(),
            ))
            .into()
        } else {
            workspace_background_color()
        }
    }

    /// The Work button, as the desktop header draws it (`render/workarea_header/work_button.rs`):
    /// the open chat's Work panel, no count badge; Session details makes way while
    /// it opens.
    fn render_web_work_button(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let session = self.web_visible_session()?;
        if self.web_shows_terminal(session) {
            return None;
        }
        let open = {
            let view = self.native_chats.get(session)?.1.read(cx);
            if !view.work_panel_available() {
                return None;
            }
            view.work_panel_shown()
        };
        let key = session.to_sidebar_session_id();
        let bounds = self.work_button_bounds.clone();
        let text = titlebar_active_text_color();
        Some(
            div()
                .id("web-header-work")
                .role(gpui::Role::Button)
                .aria_label("Work")
                .aria_expanded(open)
                .flex()
                .flex_none()
                .items_center()
                .gap(px(5.0))
                .px(px(6.0))
                .py(px(3.0))
                .rounded(px(6.0))
                .cursor_pointer()
                .when(open, |button| button.bg(titlebar_popup_menu_hover_color()))
                .hover(|button| button.bg(titlebar_popup_menu_hover_color()))
                .child(
                    gpui::svg()
                        .path("titlebar/layout-board-split.svg")
                        // The desktop header's sizing rule: a solid shape drawn to about 11px
                        // (render/workarea_header/header_pins.rs `header_icon_size`).
                        .size(px(15.0))
                        .flex_none()
                        .text_color(text),
                )
                .child(div().text_size(px(12.0)).text_color(text).child("Work"))
                .tooltip(move |window, cx| {
                    Tooltip::new(if open {
                        "Hide work items"
                    } else {
                        "Show work items"
                    })
                    .build(window, cx)
                })
                .on_click(cx.listener(move |app, _, window, cx| {
                    let Some(session) = app.web_visible_session().cloned() else {
                        return;
                    };
                    let Some((_, view)) = app.native_chats.get(&session).cloned() else {
                        return;
                    };
                    let details_put_away = !view.read(cx).work_panel_shown_or_closing()
                        && app.session_details_choices.is_open(&key);
                    if details_put_away {
                        app.session_details_choices.set(&key, false);
                    }
                    let anchor = app.work_button_bounds.get();
                    view.update(cx, |view, cx| {
                        view.toggle_work_panel_from_header(anchor, details_put_away, window, cx)
                    });
                    cx.notify();
                }))
                .on_prepaint(move |painted, _, _| bounds.set(painted))
                .into_any_element(),
        )
    }

    /// The Session details button, as the desktop header draws it
    /// (`render/workarea_header/session_details_button.rs`): the open chat's context ring, which
    /// shows and hides that chat's Session details panel.
    fn render_web_session_details_button(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let session = self.web_visible_session()?;
        if self.web_shows_terminal(session) {
            return None;
        }
        let (percent, label, tokens) = {
            let view = self.native_chats.get(session)?.1.read(cx);
            if !view.session_details_available() {
                return None;
            }
            let (percent, label) = view.session_details_ring();
            (percent, label, view.context_tokens_label())
        };
        let open = self
            .session_details_choices
            .is_open(&session.to_sidebar_session_id());
        // The context's tokens, as the desktop header's hover says them (CDXC:SessionDetails
        // 2026-11-27 on `context_tokens_label`).
        let action = if open {
            "Hide session details"
        } else {
            "Show session details"
        };
        let tooltip: gpui::SharedString = match tokens {
            Some(tokens) => format!("{action} \u{b7} {tokens}").into(),
            None => action.into(),
        };
        let key = session.to_sidebar_session_id();
        let bounds = self.session_details_button_bounds.clone();
        let text = titlebar_active_text_color();
        Some(
            div()
                .id("web-header-session-details")
                .flex()
                .flex_none()
                .items_center()
                .gap(px(5.0))
                .px(px(6.0))
                .py(px(3.0))
                .rounded(px(6.0))
                .cursor_pointer()
                .when(open, |button| button.bg(titlebar_popup_menu_hover_color()))
                .hover(|button| button.bg(titlebar_popup_menu_hover_color()))
                .child(
                    crate::app::native_chat::session_details::session_details_ring(
                        percent.unwrap_or(0.0) as f32,
                        text.opacity(0.18),
                        text,
                        14.0,
                    ),
                )
                .child(
                    crate::app::native_chat::session_details::session_details_ring_label(
                        label, text,
                    ),
                )
                .tooltip(move |window, cx| {
                    gpui_component::tooltip::Tooltip::new(tooltip.clone()).build(window, cx)
                })
                .on_click(cx.listener(move |app, _, _, cx| {
                    // The click that just closed the floating card does not reopen it.
                    let open = app.session_details_choices.is_open(&key);
                    let reopening = !open
                        && app
                            .session_details_dismissed_at
                            .is_some_and(|at| at.elapsed() < std::time::Duration::from_millis(350));
                    if !reopening {
                        app.session_details_choices.set(&key, !open);
                        // One panel at a time beside the chat: the Work panel makes way.
                        if !open {
                            if let Some(session) = app.web_visible_session() {
                                if let Some((_, view)) = app.native_chats.get(session) {
                                    view.update(cx, |view, cx| view.close_work_panel(cx));
                                }
                            }
                        }
                        cx.notify();
                    }
                }))
                .on_prepaint(move |painted, _, _| bounds.set(painted))
                .into_any_element(),
        )
    }

    /// The right-panel button shows and hides the Changes view beside the chat; the page has no
    /// view panel, so this panel is where the desktop's Changes tab lives here.
    fn render_web_changes_button(&self, cx: &mut Context<Self>) -> AnyElement {
        let text = titlebar_active_text_color();
        let open = self.changes_open;
        div()
            .id("web-header-panel-right")
            .size(px(TITLEBAR_CONTROL_HEIGHT))
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .rounded(px(6.0))
            .cursor_pointer()
            .when(open, |button| button.bg(titlebar_popup_menu_hover_color()))
            .hover(|button| button.bg(titlebar_popup_menu_hover_color()))
            .child(titlebar_svg_icon(TITLEBAR_ICON_PANEL_RIGHT, 16.0, text))
            .tooltip(move |window, cx| {
                gpui_component::tooltip::Tooltip::new(if open {
                    "Hide Changes"
                } else {
                    "Show Changes"
                })
                .build(window, cx)
            })
            .on_click(cx.listener(|app, _, _, cx| app.web_toggle_changes(cx)))
            .into_any_element()
    }

    /// The Beads button shows and hides the Beads view beside the chat, as Changes does.
    fn render_web_beads_button(&self, cx: &mut Context<Self>) -> AnyElement {
        let text = titlebar_active_text_color();
        let open = self.beads_open;
        div()
            .id("web-header-beads")
            .size(px(TITLEBAR_CONTROL_HEIGHT))
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .rounded(px(6.0))
            .cursor_pointer()
            .when(open, |button| button.bg(titlebar_popup_menu_hover_color()))
            .hover(|button| button.bg(titlebar_popup_menu_hover_color()))
            .child(titlebar_svg_icon("titlebar/route.svg", 16.0, text))
            .tooltip(move |window, cx| {
                gpui_component::tooltip::Tooltip::new(if open {
                    "Hide Beads"
                } else {
                    "Show Beads"
                })
                .build(window, cx)
            })
            .on_click(cx.listener(|app, _, _, cx| app.web_toggle_beads(cx)))
            .into_any_element()
    }

    /// Commit opens the Git menu, as the desktop's Commit split button's main half does (`CDXC:Git 2026-09-20`).
    /// It shows the desktop pill's summary of the active project's Git state (render/workarea_header/git_summary.rs):
    /// the same numbers, arrows and tooltip, the icon left out while an arrow shows, and "Commit" with nothing to show.
    fn render_web_git_button(&self, cx: &mut Context<Self>) -> AnyElement {
        let text = titlebar_active_text_color();
        let recorded = self.web_host.git_button_bounds.clone();
        let summary = self.workarea_header_git_summary();
        h_flex()
            .id("web-header-commit")
            .h(px(TITLEBAR_CONTROL_HEIGHT))
            .px(px(7.0))
            .gap(px(5.0))
            .rounded(px(6.0))
            .items_center()
            .text_size(px(12.0))
            .text_color(text)
            .cursor_pointer()
            .hover(|button| button.bg(titlebar_popup_menu_hover_color()))
            .when(!summary.shows_arrows(), |button| {
                button.child(titlebar_svg_icon(TITLEBAR_ICON_GIT_COMMIT, 16.0, text))
            })
            .map(|button| match summary.render() {
                Some(rich) => button.child(rich),
                None => button.child("Commit"),
            })
            .when_some(summary.tooltip(), |button, tooltip| {
                let tooltip = SharedString::from(tooltip);
                button.tooltip(move |window, cx| titlebar_tooltip(tooltip.clone(), window, cx))
            })
            .child(
                gpui::canvas(
                    move |element_bounds, _, _| recorded.set(Some(element_bounds)),
                    |_, _, _, _| {},
                )
                .absolute()
                .size_full(),
            )
            .on_click(cx.listener(move |app, _, window, cx| app.web_toggle_git_menu(window, cx)))
            .into_any_element()
    }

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
            visible.extend(self.web_visible_session().cloned());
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
        self.web_sync_client_viewed_sessions(window, cx);
        self.web_sync_terminal_zmx_visibility(cx);
        self.web_report_chat_grid_claims(cx);
        // An entry waiting in a sidebar that was just hidden ends at once (native_sidebar/keyboard.rs).
        self.check_native_sidebar_keyboard_entry(cx);
        // The docked sidebar as the desktop's body row draws it: its cached view (native_sidebar/host.rs).
        let sidebar = (!self.sidebar_collapsed).then(|| self.render_docked_native_sidebar(cx));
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
        // The Session details panel belongs to the chat the page shows, while its button is on.
        let anchor = self.session_details_button_bounds.clone();
        for (key, (_, view)) in &self.native_chats {
            let focused =
                !shows_terminal && open.as_ref() == Some(key) && window.is_window_active();
            let wanted = !shows_terminal
                && open.as_ref() == Some(key)
                && self
                    .session_details_choices
                    .is_open(&key.to_sidebar_session_id());
            let work_anchor = self.work_button_bounds.clone();
            view.update(cx, |view, cx| {
                view.set_pane_focused(focused);
                view.set_session_details_wanted(wanted, Some(anchor.clone()), cx);
                view.set_work_header_anchor(Some(work_anchor));
            });
        }
        let header = self.render_workarea_header(cx);
        let changes = self.render_web_changes_panel(window, cx);
        let beads = self.render_web_beads_panel(window, cx);
        let inbox = self.render_web_inbox_page(window, cx);
        let storage = self.render_web_storage_page(window, cx);
        let media_gen = self.render_web_media_gen_page(window, cx);
        let side_chat = self.render_web_side_chat_panel(cx);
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
        } else if let Some(storage) = storage {
            column.child(storage)
        } else {
            column
                .child(header)
                .child(
                    div()
                        .flex_1()
                        .min_h_0()
                        .flex()
                        .child(match surface {
                            Some(surface) => div()
                                .flex_1()
                                .min_w_0()
                                .h_full()
                                .overflow_hidden()
                                .child(surface),
                            None => div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .items_center()
                                .justify_center()
                                .text_color(rgb(0x8a8a8a))
                                .child(status.unwrap_or_else(|| "Select a session".to_string())),
                        })
                        .children(beads)
                        .children(changes)
                        .children(side_chat),
                )
                .children(terminal_bar)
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
                    if !app.run_configured_ghostex_hotkey(&action.action_id, window, cx) {
                        cx.propagate();
                    }
                },
            ))
            .on_key_down(cx.listener(|app, event: &gpui::KeyDownEvent, window, cx| {
                if app.handle_web_switch_request_key_down(event, cx) {
                    window.prevent_default();
                    cx.stop_propagation();
                }
            }))
            .capture_any_mouse_down(cx.listener(|_, _: &gpui::MouseDownEvent, _, cx| {
                if crate::app::collab_guest::guest().is_none() {
                    crate::app::gx_store::client_presence::note_user_interaction(cx);
                }
            }))
            .capture_key_down(cx.listener(|_, _: &gpui::KeyDownEvent, _, cx| {
                if crate::app::collab_guest::guest().is_none() {
                    crate::app::gx_store::client_presence::note_user_interaction(cx);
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
                        .child(
                            div()
                                .relative()
                                .h_full()
                                .w(px(SIDEBAR_DIVIDER_WIDTH))
                                .flex_none()
                                .child(crate::app::element::work_area_frame_sidebar_edge_marker()),
                        )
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
                    .children(floating_sidebar),
            )
            .children(self.render_web_git_menu(cx))
            .children(self.render_web_privacy_dialog(cx))
            .children(self.render_web_toasts())
            .into_any_element()
    }
}
