// C1 wave-4 deferred split: apps/desktop/src/app/titlebar.rs (~3.9k lines)
// further divided into responsibility-scoped submodules, pure move (the
// only edit from the original app/titlebar.rs body is wrapping each group
// of `impl GhostexGpuiApp` methods in its own impl block; multiple impl
// blocks for the same type across files is the established pattern used by
// every sibling file in apps/desktop/src/app/). This file holds the extension popup panel renderer.
// See docs/2026-08-22/repo-restructure/SPLITS.md C1.

// C1 wave-4 extraction: `impl GhostexGpuiApp` methods moved verbatim out of
// main.rs (pure move; the only edit is the `pub(crate) ` visibility prefix the
// cross-module split requires). See docs/2026-08-22/repo-restructure/SPLITS.md C1.
//
// Cluster: titlebar menus, popups, actions, and titlebar render_* builders

// RefCell backs cross-platform runtime state (window frame persistence), not
// just the macOS-only shims that first introduced the import.

use gpui::Anchor;
use gpui::AnyElement;
use gpui::Bounds;
use gpui::InteractiveElement as _;
use gpui::IntoElement;
use gpui::MouseDownEvent;
use gpui::ParentElement as _;
use gpui::Pixels;
use gpui::Styled as _;
use gpui::Window;
use gpui::anchored;
use gpui::deferred;
use gpui::div;
use gpui::point;
use gpui::prelude::FluentBuilder as _;
use gpui::px;
use gpui::size;
use gpui_component::v_flex;

use crate::app::actions::*;
use crate::app::consts::*;
use crate::app::helpers::*;
use crate::app::titlebar::in_window_popup::IN_WINDOW_POPUP_PRIORITY;
use crate::*;

impl GhostexGpuiApp {
    pub(crate) fn titlebar_extension_popup_bounds(
        &self,
        window: &Window,
    ) -> Option<Bounds<Pixels>> {
        let state = self.titlebar_extension_popup.as_ref()?;
        Some(extension_popup_frame(
            window.viewport_size(),
            state.trigger_bounds,
            state.size.width,
            state.size.height,
        ))
    }

    pub(crate) fn render_titlebar_extension_popup_panel(
        &self,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) -> Option<AnyElement> {
        let (id, trigger_bounds, panel, error, waiting_for_web_runtime) =
            self.titlebar_extension_popup.as_ref().map(|state| {
                (
                    state.id,
                    state.trigger_bounds,
                    state.panel.clone(),
                    state.error.clone(),
                    state.waiting_for_web_runtime.is_some(),
                )
            })?;
        let web_runtime_prompt = waiting_for_web_runtime
            .then(crate::app::helpers::web_runtime::web_runtime_install_prompt)
            .flatten()
            .map(|prompt| {
                self.render_web_runtime_prompt_card(
                    "ghostex-gpui-titlebar-extension-web-runtime-prompt",
                    prompt,
                    None,
                    cx,
                )
            });
        let popup_bounds = self.titlebar_extension_popup_bounds(window)?;
        let position = popup_bounds.top_right();

        let popup = deferred(
            anchored()
                .anchor(Anchor::TopRight)
                .position(position)
                .child(
                    div()
                        .id(format!(
                            "ghostex-gpui-titlebar-extension-popup-{}",
                            id.as_str()
                        ))
                        .occlude()
                        .tab_group()
                        .key_context(TITLEBAR_DROPDOWN_KEY_CONTEXT)
                        .track_focus(&self.titlebar_dropdown_focus_handle)
                        .w(popup_bounds.size.width)
                        .h(popup_bounds.size.height)
                        .overflow_hidden()
                        .rounded(px(2.0))
                        .border_1()
                        .border_color(titlebar_popup_menu_border_color())
                        .bg(titlebar_popup_menu_background())
                        .on_action(cx.listener(|this, _: &TitlebarDropdownCancel, window, cx| {
                            this.close_titlebar_extension_popup(window, cx);
                        }))
                        .on_mouse_down_out(cx.listener(
                            move |this, event: &MouseDownEvent, window, cx| {
                                if trigger_bounds.contains(&event.position) {
                                    return;
                                }
                                this.close_titlebar_extension_popup(window, cx);
                            },
                        ))
                        .map(|this| {
                            if let Some(panel) = panel {
                                this.child(panel)
                            } else if let Some(prompt) = web_runtime_prompt {
                                this.child(prompt)
                            } else if let Some(error) = error {
                                this.child(
                                    v_flex()
                                        .size_full()
                                        .items_center()
                                        .justify_center()
                                        .px(px(24.0))
                                        .text_center()
                                        .text_size(px(12.0))
                                        .text_color(titlebar_inactive_text_color())
                                        .child(crate::app::screenshot_mode::masked_string(error)),
                                )
                            } else {
                                this.child(
                                    v_flex()
                                        .size_full()
                                        .items_center()
                                        .justify_center()
                                        .text_size(px(12.0))
                                        .text_color(titlebar_inactive_text_color())
                                        .child(ghostex_i18n::tr("Starting extension…")),
                                )
                            }
                        }),
                ),
        )
        .with_priority(IN_WINDOW_POPUP_PRIORITY)
        .into_any_element();
        Some(popup)
    }
}

/// Where an extension's popup draws in the window: under its button with their right edges in
/// line, or to the right from a button too far left for that (the sidebar's menu button, the
/// rail's ⋯). A short window shortens it, but from a button in the lower half of the window it
/// moves up instead: under the rail's ⋯ there is room for a few pixels only.
fn extension_popup_frame(
    window: gpui::Size<Pixels>,
    trigger: Bounds<Pixels>,
    width: f32,
    height: f32,
) -> Bounds<Pixels> {
    let margin = 8.0;
    let (window_width, window_height) = (window.width.as_f32(), window.height.as_f32());
    let width = width.min((window_width - margin * 2.0).max(1.0));
    let hung_left = trigger.right().as_f32() - width;
    let left = if hung_left < margin {
        trigger.left().as_f32()
    } else {
        hung_left
    };
    // The rail's ⋯ gives a place without a height, level with it.
    let gap = if trigger.size.height > px(1.0) {
        HEADER_MENU_TRIGGER_GAP
    } else {
        0.0
    };
    let top = trigger.bottom().as_f32() + gap;
    let most_left = (window_width - margin - width).max(margin);
    let (top, height) = if trigger.top().as_f32() < window_height / 2.0 {
        (top, height.min((window_height - margin - top).max(1.0)))
    } else {
        let height = height.min((window_height - margin * 2.0).max(1.0));
        (top.min(window_height - margin - height), height)
    };
    Bounds::new(
        point(px(left.clamp(margin, most_left)), px(top)),
        size(px(width), px(height)),
    )
}
