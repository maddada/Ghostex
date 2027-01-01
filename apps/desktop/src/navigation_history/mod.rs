/*
CDXC:Navigation 2026-08-19:
The titlebar's Back/Forward pair, sitting between the sidebar toggle and the
active project name. It walks ONE chronological trail of everything the user has
had active — sessions and projects, across machines — not a per-project stack.

The pair is deliberately LEFT of the project name: anchored to the fixed-width
sidebar toggle it never moves, whereas right of the name it slid horizontally
every time the active project's title changed length.

Ownership is deliberately split:
- gxserver owns the trail and the cursor (`server/src/navigation_history`).
- `controller.rs` owns the conversation with it and the activation of a target
  (since 2026-09-25; before that the CEF sidebar runtime did).
- This file owns pixels and nothing else. It renders from the cached state the
  controller keeps, and a click sends one intent to it.

That split is what keeps the buttons off the frame-rate path: `render_titlebar`
runs on every frame, so it may only read `navigation_history_state`. There is no
RPC, no blocking read, and no allocation-heavy work in the render path here —
the same discipline the Actions snapshot and the git menu state follow after a
per-frame `readSidebarHud` call once cost this titlebar its frame rate.
*/

mod controller;
#[cfg(target_os = "macos")]
mod native_gestures;
#[cfg(target_os = "windows")]
pub(crate) mod windows_mouse;

pub(crate) use controller::NavigationHistoryHost;

use gpui::{
    AnyElement, InteractiveElement as _, IntoElement, MouseButton, MouseDownEvent,
    ParentElement as _, StatefulInteractiveElement as _, Styled as _, div,
    prelude::FluentBuilder as _, px,
};
use gpui_component::h_flex;
use gpui_component::tooltip::{ManagedTooltipExt as _, ManagedTooltipPlacement};

use crate::app::model::{ShellFocusTarget, TitlebarMode};
use crate::{
    GhostexGpuiApp, TITLEBAR_BUTTON_HORIZONTAL_PADDING, TITLEBAR_BUTTON_RADIUS,
    TITLEBAR_CONTROL_HEIGHT, TITLEBAR_LEADING_TALL_BUTTON_HEIGHT, titlebar_button_hover_color,
    titlebar_disabled_text_color, titlebar_icon_color, titlebar_svg_icon, titlebar_tooltip,
    titlebar_tooltip_label,
};

const NAVIGATION_ICON_SIZE: f32 = 15.0;
/// Between the two buttons, and how wide both are with that.
const BACK_FORWARD_GAP: f32 = 2.0;
pub(crate) const BACK_FORWARD_WIDTH: f32 =
    2.0 * (NAVIGATION_ICON_SIZE + 2.0 * TITLEBAR_BUTTON_HORIZONTAL_PADDING) + BACK_FORWARD_GAP;
const NAVIGATION_ICON_BACK: &str = "titlebar/chevron-left.svg";
const NAVIGATION_ICON_FORWARD: &str = "titlebar/chevron-right.svg";

/// Availability only. The arrows carry no hover tooltip, so the destination
/// labels the daemon also answers with are deliberately not read here: two
/// arrows beside the project name do not need a hover card to explain themselves.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct GpuiNavigationHistoryState {
    pub(crate) can_go_back: bool,
    pub(crate) can_go_forward: bool,
}

/// Map the shared hotkey action ids (`packages/shared/ghostex-hotkeys.ts` (deleted 2026-10-01)) onto a trail
/// direction, so a keypress and a titlebar click enter the exact same route.
pub(crate) fn navigation_history_hotkey_direction(action_id: &str) -> Option<&'static str> {
    match action_id {
        "navigateHistoryBack" => Some("back"),
        "navigateHistoryForward" => Some("forward"),
        _ => None,
    }
}

impl GhostexGpuiApp {
    /// One of the two buttons was pressed: walk the trail one stop (`controller.rs`), Flow's web
    /// pages included. A hotkey, a mouse button or a swipe asks `navigate_history` to go past those.
    pub(crate) fn request_navigation_history_navigation(
        &mut self,
        direction: &'static str,
        cx: &mut gpui::Context<Self>,
    ) {
        self.navigate_history(direction, true, cx);
    }

    /// CDXC:Navigation 2026-10-01 DECISION:
    /// User: when the browser is focused, mouse 4/5 and the Back/Forward hotkeys go back and forward in the browser, not in the rest of the app.
    /// A focused Browser pane keeps the press even when its page has nowhere to go; the titlebar arrows always walk the app trail.
    /// Supersedes the browser-tab part of the 2026-09-08 decision in GpuiNavigationGestures.m.
    pub(crate) fn navigate_focused_browser_history(
        &mut self,
        back: bool,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        let ShellFocusTarget::BrowserPane(pane_id) = self.shell_focus else {
            return false;
        };
        if self.active_mode != TitlebarMode::Browser {
            return false;
        }
        let Some(surface) = self.browser_surface_for_pane(pane_id) else {
            return false;
        };
        surface.update(cx, |surface, _| {
            if back {
                surface.go_back();
            } else {
                surface.go_forward();
            }
        });
        true
    }

    /// While the Files view has focus, mouse 4/5 and Back/Forward walk its per-pane file history
    /// instead of switching sessions or projects (GitHub #733).
    pub(crate) fn navigate_focused_docs_history(
        &mut self,
        back: bool,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        if self.focused_view_mode() != Some(TitlebarMode::Manage) {
            return false;
        }
        self.native_docs_navigate_history(back, cx);
        true
    }

    /// Mouse 4/5, swipes and the Back/Forward hotkeys: the focused browser or Files view first,
    /// then the app trail.
    pub(crate) fn navigate_history_from_input(&mut self, back: bool, cx: &mut gpui::Context<Self>) {
        if self.navigate_focused_browser_history(back, cx)
            || self.navigate_focused_docs_history(back, cx)
        {
            return;
        }
        let enabled = if back {
            self.navigation_history_state.can_go_back
        } else {
            self.navigation_history_state.can_go_forward
        };
        if enabled {
            self.navigate_history(if back { "back" } else { "forward" }, false, cx);
        }
    }

    /// CDXC:Navigation 2026-12-27 DECISION: User, of the circle between the two arrows that showed the
    /// active session in the sidebar: "this middle button not needed anymore, if i just do back and
    /// then forward then it should show me in the sidebar my session that i want so remove the middle
    /// button". So a stop of Back or Forward unfolds and scrolls to its row (controller.rs). This
    /// supersedes the 2026-09-16 decision that put the circle there.
    pub(crate) fn render_titlebar_navigation_history_buttons(
        &self,
        cx: &mut gpui::Context<Self>,
    ) -> impl IntoElement {
        h_flex()
            .h(px(TITLEBAR_CONTROL_HEIGHT))
            .mt(px(2.0))
            .ml(px(2.0))
            .gap(px(2.0))
            .flex_shrink_0()
            .items_center()
            .child(self.render_titlebar_navigation_history_button(true, 1.0, cx))
            .child(self.render_titlebar_navigation_history_button(false, 1.0, cx))
    }

    /// Flow's two buttons (app/islands/back_forward.rs), `scale` times as big.
    pub(crate) fn render_back_forward_buttons(
        &self,
        scale: f32,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        h_flex()
            .w(px(BACK_FORWARD_WIDTH * scale))
            .gap(px(BACK_FORWARD_GAP * scale))
            .flex_none()
            .items_center()
            .child(self.render_titlebar_navigation_history_button(true, scale, cx))
            .child(self.render_titlebar_navigation_history_button(false, scale, cx))
            .into_any_element()
    }

    /// One arrow. Unavailable directions render dimmed and install no click
    /// handler at all rather than swallowing the press later.
    fn render_titlebar_navigation_history_button(
        &self,
        back: bool,
        scale: f32,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        let state = &self.navigation_history_state;
        let enabled = if back {
            state.can_go_back
        } else {
            state.can_go_forward
        };
        let icon = if back {
            NAVIGATION_ICON_BACK
        } else {
            NAVIGATION_ICON_FORWARD
        };
        let icon_color = if enabled {
            titlebar_icon_color()
        } else {
            titlebar_disabled_text_color()
        };
        let tooltip = if back {
            titlebar_tooltip_label("Back", "navigateHistoryBack")
        } else {
            titlebar_tooltip_label("Forward", "navigateHistoryForward")
        };

        div()
            .id(if back {
                "ghostex-gpui-titlebar-navigate-back"
            } else {
                "ghostex-gpui-titlebar-navigate-forward"
            })
            .role(gpui::Role::Button)
            .aria_label(ghostex_i18n::tr(if back { "Back" } else { "Forward" }))
            .flex()
            /*
            CDXC:Navigation 2026-09-20 DECISION:
            User: Back/Forward carry the same corner rounding as the Quick Actions
            split button, like every other header button. This supersedes the
            2026-09-06 rule that they are square; the rest of that decision still
            holds, so their hit and hover area keeps reaching 1px past the titlebar
            control height at the top and the bottom and the arrows still sit in a
            taller strip than the sidebar toggle next to them.
            */
            .h(px(TITLEBAR_LEADING_TALL_BUTTON_HEIGHT * scale))
            .px(px(TITLEBAR_BUTTON_HORIZONTAL_PADDING * scale))
            .flex_shrink_0()
            .items_center()
            .justify_center()
            .rounded(px(TITLEBAR_BUTTON_RADIUS * scale))
            .cursor_default()
            .when(enabled, |this| {
                this.hover(|this| this.bg(titlebar_button_hover_color()))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _: &MouseDownEvent, window, cx| {
                            window.prevent_default();
                            cx.stop_propagation();
                            let direction = if back { "back" } else { "forward" };
                            this.request_navigation_history_navigation(direction, cx);
                        }),
                    )
            })
            // Not a press on the band it lies in either, where two of them zoom the window.
            .when(!enabled, |this| {
                this.on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            })
            .managed_tooltip_with_placement(ManagedTooltipPlacement::Right, move |window, cx| {
                titlebar_tooltip(tooltip.clone(), window, cx)
            })
            .child(titlebar_svg_icon(
                icon,
                NAVIGATION_ICON_SIZE * scale,
                icon_color,
            ))
            .into_any_element()
    }
}
