//! The page's work area header: the desktop's (`render/workarea_header/`), with the controls a page
//! can answer. The arrows, the split button's outline, the icon buttons and the measurements are the
//! desktop's own code (extracted-items.txt); the desktop's rows themselves are tied to its panes,
//! windows and pins, so they are laid out here.
//!
//! CDXC:WebGpui 2026-12-25 DECISION:
//! User, asked what the header's Open button should do in the browser: hide it. So a header control that can do nothing in a page (Start, Open, the side panel's pop-out) is left out here; the bottom panel's toggle stays drawn and dimmed, which the user left as it was the same day. Supersedes the 2026-09-22 rule to draw such buttons disabled.
use gpui::{
    AnyElement, Context, Hsla, IntoElement, MouseButton, SharedString, div, prelude::*, px, rgb,
};
use gpui_component::tooltip::Tooltip;
use gpui_component::{ElementExt as _, h_flex};

use crate::GhostexGpuiApp;
use crate::app::consts::*;
use crate::app::helpers::*;

/// The header's arrows, lifted from the desktop's `navigation_history/mod.rs` and
/// `titlebar/session_reveal.rs`.
#[allow(dead_code)]
pub(crate) mod arrows {
    use crate::app::helpers::*;
    use crate::*;
    use gpui::{AnyElement, IntoElement, MouseButton, MouseDownEvent, div, prelude::*, px};
    use gpui_component::tooltip::{ManagedTooltipExt as _, ManagedTooltipPlacement};
    include!(concat!(env!("OUT_DIR"), "/header_arrows.rs"));
}

impl GhostexGpuiApp {
    /// The open session's project and title. The sidebar may not be drawing its row (under a
    /// collapsed heading, a deep link), so what it cannot name comes from the store.
    fn open_session_titles(&self) -> Option<(String, String)> {
        let key = self.web_visible_session()?;
        let drawn = self
            .gx_store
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
            });
        drawn.or_else(|| {
            let project = self
                .gx_store
                .core
                .presentation()
                .project_of_session(key)
                .map(|project| project.title.trim().to_string())
                .unwrap_or_default();
            Some((project, self.web_session_title(key)?))
        })
    }

    pub(crate) fn render_workarea_header(
        &self,
        window: &gpui::Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let compact = self.web_header_compact(window);
        h_flex()
            .id("ghostex-gpui-workarea-header")
            .h(px(WORKAREA_HEADER_HEIGHT))
            .w_full()
            .flex_none()
            .pr(px(WORKAREA_HEADER_EDGE_PADDING))
            .pb(px(2.0 * WORK_AREA_FRAME_BORDER))
            .items_center()
            .text_color(titlebar_text_color())
            .font_family(crate::ui_fonts::UI_FONT)
            .line_height(px(TITLEBAR_CONTROL_HEIGHT))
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
            .child(self.render_web_breadcrumb(compact, !self.web_header_phone_sized(window), cx))
            .child(
                h_flex()
                    .flex_shrink_0()
                    .h(px(TITLEBAR_CONTROL_HEIGHT))
                    .items_center()
                    .child(self.render_web_git_button(compact, cx))
                    .child(
                        h_flex()
                            .flex_shrink_0()
                            .h(px(TITLEBAR_CONTROL_HEIGHT))
                            .items_center()
                            .gap(px(WORKAREA_HEADER_PINNED_GAP))
                            .ml(px(6.0))
                            // Approvals put aside with Escape or Close, as on the desktop
                            // (notice_modal_host.rs).
                            .children(self.render_approvals_waiting_pill(compact, cx))
                            .children(self.render_web_work_button(cx))
                            .children(self.render_web_session_details_button(cx))
                            .child(self.render_web_header_more_button(cx))
                            // With the side panel open they end its tab strip instead.
                            .when(!self.web_side_panel_open(), |row| {
                                row.child(self.render_web_panel_toggles(cx))
                            }),
                    ),
            )
            .into_any_element()
    }

    /// The arrows and the project / session breadcrumb, at the desktop's sizes and colours
    /// (`render/workarea_header/breadcrumb.rs`).
    fn render_web_breadcrumb(
        &self,
        compact: bool,
        arrows: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let titles = self.open_session_titles();
        // The chat's where pill names the project already.
        let pill_names_project = self.web_visible_session().is_some_and(|session| {
            !self.web_shows_terminal(session)
                && self
                    .native_chats
                    .get(session)
                    .is_some_and(|(_, chat)| chat.read(cx).where_pill_shows_project)
        });
        h_flex()
            .pl(px(WORKAREA_HEADER_EDGE_PADDING))
            .flex_1()
            .h(px(TITLEBAR_CONTROL_HEIGHT))
            .min_w_0()
            .items_center()
            .when(arrows, |row| {
                row.child(self.render_titlebar_navigation_history_buttons(cx))
            })
            .when_some(titles, |row, (project, session)| {
                let show_project = !compact && !project.is_empty() && !pill_names_project;
                row.child(
                    h_flex()
                        .h(px(TITLEBAR_CONTROL_HEIGHT))
                        .flex_1()
                        .min_w_0()
                        .items_center()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .px(px(3.0))
                        .ml(px(5.0))
                        .relative()
                        .top(px(1.0))
                        .text_size(px(WORKAREA_HEADER_TITLE_TEXT_SIZE))
                        .when(show_project, |row| {
                            row.child(
                                div()
                                    .max_w(px(210.0))
                                    .flex_shrink_0()
                                    .overflow_hidden()
                                    .text_ellipsis()
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(titlebar_project_text_color())
                                    .child(crate::app::screenshot_mode::masked_string(project)),
                            )
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .px(px(6.0))
                                    .text_color(titlebar_disabled_text_color())
                                    .child("/"),
                            )
                        })
                        .child(
                            div()
                                .min_w_0()
                                .overflow_hidden()
                                .text_ellipsis()
                                .child(crate::app::screenshot_mode::masked_string(session)),
                        ),
                )
            })
            .into_any_element()
    }

    /// The panel toggles after their divider, last in whichever half of the band reaches the card's
    /// trailing edge (`render_workarea_panel_toggles` in the desktop's toggles.rs).
    pub(crate) fn render_web_panel_toggles(&self, cx: &mut Context<Self>) -> AnyElement {
        h_flex()
            .flex_shrink_0()
            .h(px(TITLEBAR_CONTROL_HEIGHT))
            .items_center()
            .gap(px(2.0))
            .child(
                div()
                    .w(px(1.0))
                    .h(px(14.0))
                    .mx(px(5.0))
                    .bg(titlebar_split_button_border_color()),
            )
            .child(
                header_icon_button("web-header-panel-bottom", false)
                    .role(gpui::Role::Button)
                    .aria_label(ghostex_i18n::tr("Bottom panel"))
                    .cursor_not_allowed()
                    .child(header_icon(
                        TITLEBAR_ICON_PANEL_BOTTOM,
                        titlebar_active_text_color().opacity(0.35),
                    ))
                    .tooltip(|window, cx| {
                        Tooltip::new("Not available in the browser").build(window, cx)
                    }),
            )
            .child(self.render_web_side_panel_button(cx))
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
                .role(gpui::Role::Button)
                .aria_label(ghostex_i18n::tr("Session Details"))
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

    /// Commit, as the desktop's split button (`render_workarea_header_split_button` in
    /// action_buttons.rs): both halves open the Git menu (`CDXC:Git 2026-09-20`). It shows the
    /// desktop pill's summary of the active project's Git state (render/workarea_header/git_summary.rs):
    /// the same numbers, arrows and tooltip, the icon left out while an arrow shows, and "Commit" with nothing to show.
    fn render_web_git_button(&self, compact: bool, cx: &mut Context<Self>) -> AnyElement {
        let recorded = self.web_host.git_button_bounds.clone();
        let summary = self.workarea_header_git_summary();
        let open = self.web_host.git_menu_open;
        let color = if open {
            titlebar_icon_hover_color()
        } else {
            titlebar_icon_color()
        };
        let radius = titlebar_split_button_segment_radius(TITLEBAR_CONTROL_HEIGHT);
        let main = h_flex()
            .id("web-header-commit")
            .role(gpui::Role::Button)
            .aria_label(ghostex_i18n::tr("Commit"))
            .h_full()
            .items_center()
            .gap(px(6.0))
            .pl(px(10.0))
            .pr(px(9.0))
            .rounded_l(radius)
            .text_color(color)
            .text_size(px(12.5))
            .cursor_default()
            .hover(|half| {
                half.bg(titlebar_split_button_hover_color())
                    .text_color(titlebar_split_button_hover_text_color())
            })
            .when(compact || !summary.shows_arrows(), |half| {
                half.child(header_icon(TITLEBAR_ICON_GIT_COMMIT, color))
            })
            .when(!compact, |half| match summary.render() {
                Some(rich) => half.child(rich),
                None => half.child("Commit"),
            })
            .when_some(summary.tooltip(), |half, tooltip| {
                let tooltip = SharedString::from(tooltip);
                half.tooltip(move |window, cx| titlebar_tooltip(tooltip.clone(), window, cx))
            })
            .on_click(cx.listener(|app, _, window, cx| app.web_toggle_git_menu(window, cx)));
        let caret = h_flex()
            .id("web-header-commit-menu")
            .role(gpui::Role::Button)
            .aria_label(ghostex_i18n::tr("Git actions"))
            .aria_expanded(open)
            .h_full()
            .items_center()
            .pl(px(5.0))
            .pr(px(6.0))
            .rounded_r(radius)
            .cursor_default()
            .when(open, |half| half.bg(titlebar_split_button_open_color()))
            .hover(|half| half.bg(titlebar_split_button_hover_color()))
            .child(titlebar_svg_icon(TITLEBAR_ICON_CHEVRON_DOWN, 12.0, color))
            .on_click(cx.listener(|app, _, window, cx| app.web_toggle_git_menu(window, cx)));
        titlebar_split_button_frame(h_flex(), TITLEBAR_CONTROL_HEIGHT)
            .flex_shrink_0()
            .ml(px(4.0))
            .items_center()
            .overflow_hidden()
            .child(main)
            .child(titlebar_split_button_divider(TITLEBAR_CONTROL_HEIGHT))
            .child(caret)
            .on_prepaint(move |bounds, _, _| recorded.set(Some(bounds)))
            .into_any_element()
    }
}
