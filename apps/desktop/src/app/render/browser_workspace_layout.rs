// C1 wave-4 re-cluster: further split out of app/render.rs (~7,340
// lines, itself moved verbatim out of main.rs) into descriptively named
// modules; pure move, no logic changes. Cluster: browser workspace top-level render entry, pane split/leaf recursion, find bar, and media-permission bar/button.

use gpui::AnyElement;
use gpui::AppContext as _;
use gpui::FontWeight;
use gpui::InteractiveElement as _;
use gpui::IntoElement;
use gpui::MouseButton;
use gpui::MouseDownEvent;
use gpui::MouseUpEvent;
use gpui::ParentElement as _;
use gpui::Render;
use gpui::Styled as _;
use gpui::Window;
use gpui::div;
use gpui::prelude::FluentBuilder as _;
use gpui::px;
use gpui::relative;
use gpui_component::h_flex;
use gpui_component::v_flex;

use crate::app::consts::*;
use crate::app::helpers::*;
use crate::app::model::*;
use crate::app::render::resize_rail::*;
use crate::app::render::view_instance_tabs::with_view_instance_tab_row;
use crate::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct BrowserToolbarKey {
    runtime_key: u64,
    settings_rev: u64,
    theme_roles_rev: u64,
    window_active: bool,
    fullscreen: bool,
    active_tab_id: Option<BrowserTabId>,
    loading: bool,
    can_go_back: bool,
    can_go_forward: bool,
    has_surface: bool,
    editing: bool,
}

/// Cached GPUI view for a Browser pane's toolbar (navigation controls, address Input, and right
/// actions) so 30 FPS chat indicator ticks and scroll frames replay the toolbar from GPUI's
/// retained cache instead of calling into CEF and laying out the address input on every frame.
/// `CefElement` itself stays outside this cache so `page_cover` and native occlusion run every
/// frame.
pub(crate) struct BrowserToolbarHost {
    app: gpui::WeakEntity<GhostexGpuiApp>,
    pane_id: BrowserPaneId,
}

impl Render for BrowserToolbarHost {
    fn render(&mut self, _window: &mut Window, cx: &mut gpui::Context<Self>) -> impl IntoElement {
        match self.app.upgrade() {
            Some(app) => app.update(cx, |app, cx| {
                app.render_browser_toolbar(self.pane_id, cx)
                    .into_any_element()
            }),
            None => div().into_any_element(),
        }
    }
}

impl GhostexGpuiApp {
    pub(crate) fn render_browser_workspace(
        &mut self,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        if self.last_render_was_dirty
            || self.browser_address_inputs.is_empty()
            || self.pending_browser_address_focus.is_some()
        {
            self.sync_browser_address_inputs(window, cx);
        }
        if self.last_render_was_dirty || self.pending_browser_find_focus.is_some() {
            self.sync_browser_find_inputs(window, cx);
        }
        if self.last_render_was_dirty {
            let live_panes = self.browser_tabs.rendered_leaf_order();
            self.browser_toolbar_hosts
                .borrow_mut()
                .retain(|pane_id, _| live_panes.contains(pane_id));
        }
        let panes = v_flex()
            .flex_1()
            .w_full()
            .h_full()
            .min_w_0()
            .min_h_0()
            .bg(browser_toolbar_background())
            .child(self.render_browser_node(&self.browser_tabs.root, window, cx))
            .into_any_element();
        with_view_instance_tab_row(self.render_browser_page_tab_row(cx), panes)
    }

    fn render_browser_toolbar_cached(
        &self,
        pane_id: BrowserPaneId,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        let active_tab = self.browser_tabs.active_tab_for_pane(pane_id);
        let key = BrowserToolbarKey {
            runtime_key: self.browser_tabs_runtime_key,
            settings_rev: crate::shared_settings::shared_sidebar_settings_snapshot().revision(),
            theme_roles_rev: crate::app::helpers::theme_roles_revision(),
            window_active: window.is_window_active(),
            fullscreen: window.is_fullscreen(),
            active_tab_id: active_tab.map(|tab| tab.id),
            loading: active_tab.is_some_and(|tab| tab.runtime_is_loading),
            can_go_back: active_tab.is_some_and(|tab| tab.runtime_can_go_back),
            can_go_forward: active_tab.is_some_and(|tab| tab.runtime_can_go_forward),
            has_surface: self.browser_surface_for_pane(pane_id).is_some(),
            editing: self.browser_address_input_editing.contains(&pane_id),
        };
        let app = cx.weak_entity();
        let (host, needs_render) = {
            let mut hosts = self.browser_toolbar_hosts.borrow_mut();
            if let Some((host, cached_key)) = hosts.get_mut(&pane_id) {
                let dirty = self.last_render_was_dirty || *cached_key != key;
                if dirty {
                    *cached_key = key;
                }
                (host.clone(), dirty)
            } else {
                let host = cx.new(|_| BrowserToolbarHost { app, pane_id });
                hosts.insert(pane_id, (host.clone(), key));
                (host, true)
            }
        };
        if needs_render {
            window.render_view_this_frame(host.entity_id());
        }
        gpui::AnyView::from(host)
            .cached(
                gpui::StyleRefinement::default()
                    .flex_shrink_0()
                    .w_full()
                    .h(px(BROWSER_TOOLBAR_HEIGHT)),
            )
            .into_any_element()
    }

    pub(crate) fn render_browser_node(
        &self,
        node: &BrowserNode,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        match node {
            BrowserNode::Split(split) => self.render_browser_split(split, window, cx),
            BrowserNode::Leaf(leaf) => self.render_browser_leaf(leaf, window, cx),
        }
    }

    pub(crate) fn render_browser_split(
        &self,
        split: &BrowserSplit,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        let split_id = split.id;
        let axis = split.axis;
        let ratio = workspace_split_ratio(split.ratio);
        let first = div()
            .id(format!("ghostex-gpui-browser-split-{}-first", split_id.0))
            .flex()
            .flex_col()
            .min_w_0()
            .min_h_0()
            .when(axis == WorkspaceSplitAxis::Horizontal, |this| this.h_full())
            .flex_grow(ratio)
            .flex_shrink_1()
            .flex_basis(relative(0.0))
            .child(self.render_browser_node(&split.first, window, cx));
        let second = div()
            .id(format!("ghostex-gpui-browser-split-{}-second", split_id.0))
            .flex()
            .flex_col()
            .min_w_0()
            .min_h_0()
            .when(axis == WorkspaceSplitAxis::Horizontal, |this| this.h_full())
            .flex_grow(1.0 - ratio)
            .flex_shrink_1()
            .flex_basis(relative(0.0))
            .child(self.render_browser_node(&split.second, window, cx));

        /*
        CDXC:Browser 2026-06-22-09:02:
        Browser split panes are normal non-overlapping layout siblings. Split creation and persistence stay shell-owned while rendered leaves may attach existing tab-owned CEF bodies without adding overlays or hidden hit regions.

        CDXC:Browser 2026-06-22-09:05:
        Browser split containers report first/handle/second child bounds from normal GPUI layout before resize starts. The visible handle is the actual drag target, matching Agents workspace and command-pane split behavior without transparent overlays, root hit-test routing, or hidden drag regions.
        */
        match split.axis {
            WorkspaceSplitAxis::Horizontal => {
                let view = cx.entity().clone();
                h_flex()
                    .on_children_prepainted(move |child_bounds, _window, cx| {
                        view.update(cx, |this, _cx| {
                            this.record_browser_split_layout_metrics(split_id, axis, &child_bounds);
                        });
                    })
                    .id(format!("ghostex-gpui-browser-split-{}", split_id.0))
                    .flex_1()
                    .min_w_0()
                    .min_h_0()
                    .items_start()
                    .overflow_hidden()
                    .child(first)
                    .child(self.render_browser_split_handle(split, cx))
                    .child(second)
                    .into_any_element()
            }
            WorkspaceSplitAxis::Vertical => {
                let view = cx.entity().clone();
                v_flex()
                    .on_children_prepainted(move |child_bounds, _window, cx| {
                        view.update(cx, |this, _cx| {
                            this.record_browser_split_layout_metrics(split_id, axis, &child_bounds);
                        });
                    })
                    .id(format!("ghostex-gpui-browser-split-{}", split_id.0))
                    .flex_1()
                    .min_w_0()
                    .min_h_0()
                    .overflow_hidden()
                    .child(first)
                    .child(self.render_browser_split_handle(split, cx))
                    .child(second)
                    .into_any_element()
            }
        }
    }

    pub(crate) fn render_browser_split_handle(
        &self,
        split: &BrowserSplit,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        let split_id = split.id;
        let axis = split.axis;
        let rail = div()
            .id(format!("ghostex-gpui-browser-split-handle-{}", split_id.0))
            .relative()
            .flex_shrink_0()
            .bg(browser_split_separator_color());
        let rail = match axis {
            WorkspaceSplitAxis::Horizontal => rail.h_full().w(px(WORKSPACE_SPLIT_HANDLE_THICKNESS)),
            WorkspaceSplitAxis::Vertical => rail.w_full().h(px(WORKSPACE_SPLIT_HANDLE_THICKNESS)),
        };
        // Browser pages are CEF on both sides, so the strip only ever catches the mouse over the panes'
        // native tab bars and toolbars, plus the rail itself between the pages.
        rail.child(resize_rail_deferred_strip(
            resize_rail_grab_strip(
                format!("ghostex-gpui-browser-split-grab-strip-{}", split_id.0),
                axis,
                ResizeRailGrabSide::Straddle,
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    this.handle_browser_split_handle_mouse_down(split_id, axis, event, window, cx);
                }),
            ),
        ))
        .into_any_element()
    }

    pub(crate) fn render_browser_leaf(
        &self,
        leaf: &BrowserLeaf,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        let pane_id = leaf.pane_id;
        let border_state = self.browser_leaf_border_state(leaf, window);
        let view = cx.entity().clone();

        /*
        CDXC:FocusRouting 2026-06-22-09:24:
        Browser split leaf panes report focus geometry from their actual rendered tab-strip/body children. Directional keyboard focus must treat Browser split placeholders and existing visible Browser CEF bodies as real panes, so geometry stays runtime-only and comes from normal layout rather than overlays or hit-test routing.
        */
        v_flex()
            .on_children_prepainted(move |child_bounds, _window, cx| {
                view.update(cx, |this, _cx| {
                    this.record_browser_leaf_layout_bounds(pane_id, &child_bounds);
                });
            })
            .id(format!("ghostex-gpui-browser-pane-{}", pane_id.0))
            .flex_1()
            .min_w_0()
            .min_h_0()
            .overflow_hidden()
            .border_r_1()
            .border_b_1()
            .border_color(browser_pane_border_color_for_state(border_state))
            .bg(workspace_terminal_placeholder_color())
            .child(self.render_browser_toolbar_cached(pane_id, window, cx))
            .when_some(self.render_browser_lend_bar(leaf, cx), |this, lend_bar| {
                this.child(lend_bar)
            })
            .when_some(
                self.render_browser_media_permission_bar(leaf, cx),
                |this, permission_bar| this.child(permission_bar),
            )
            .when_some(self.render_browser_find_bar(leaf, cx), |this, find_bar| {
                this.child(find_bar)
            })
            .child(self.render_browser_body(leaf, cx))
            .window_corner_pane()
            .into_any_element()
    }

    pub(crate) fn render_browser_find_bar(
        &self,
        leaf: &BrowserLeaf,
        cx: &mut gpui::Context<Self>,
    ) -> Option<AnyElement> {
        let tab_id = leaf.tab_group.active_tab_id()?;
        let find = self.browser_find_states.get(&tab_id)?;
        let input = self.browser_find_inputs.get(&tab_id).cloned();
        let count_label = browser_find_count_label(find);
        let on: crate::app::page_find_bar::PageFindHandler<Self> =
            std::rc::Rc::new(move |this, command, window, cx| {
                use crate::app::page_find_bar::PageFindCommand;
                match command {
                    PageFindCommand::Close => this.close_browser_find(tab_id, window, cx),
                    PageFindCommand::Previous => {
                        let _ = this.perform_browser_find_navigation(tab_id, false, cx);
                    }
                    PageFindCommand::Next => {
                        let _ = this.perform_browser_find_navigation(tab_id, true, cx);
                    }
                }
            });
        Some(crate::app::page_find_bar::page_find_bar(
            &format!("ghostex-gpui-browser-find-{}-{}", leaf.pane_id.0, tab_id.0),
            input,
            count_label,
            Some(terminal_search_bar_row_color()),
            on,
            cx,
        ))
    }

    pub(crate) fn render_browser_media_permission_bar(
        &self,
        leaf: &BrowserLeaf,
        cx: &mut gpui::Context<Self>,
    ) -> Option<AnyElement> {
        /*
        CDXC:Browser 2026-07-27:
        The prompt is a real chrome row owned by the pane's normal layout, like
        the find bar: it shrinks the CEF child view instead of floating over it,
        so nothing overlaps the page and no hit-test routing is involved.
        */
        let tab_id = leaf.tab_group.active_tab_id()?;
        let prompt = self.browser_media_permission_prompt_for_tab(tab_id)?;
        let element_id_suffix = format!("{}-{}", leaf.pane_id.0, tab_id.0);
        let icon = if prompt.pending.microphone {
            BROWSER_ICON_MICROPHONE
        } else {
            BROWSER_ICON_CAMERA
        };
        let message = format!(
            "{} wants to use {}",
            gpui_browser_media_permission_display_origin(&prompt.origin),
            gpui_browser_media_permission_kinds_label(prompt.pending),
        );

        Some(
            h_flex()
                .id(format!(
                    "ghostex-gpui-browser-media-permission-bar-{element_id_suffix}"
                ))
                .flex_shrink_0()
                .w_full()
                .h(px(BROWSER_MEDIA_PERMISSION_BAR_HEIGHT))
                .items_center()
                .gap(px(8.0))
                .px(px(BROWSER_TOOLBAR_HORIZONTAL_PADDING))
                .bg(browser_toolbar_background())
                .border_b_1()
                .border_color(chrome_color(0x252525, 0xd4d4d4))
                .child(titlebar_svg_icon(
                    icon,
                    15.0,
                    browser_toolbar_button_icon_color(),
                ))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .text_size(px(12.5))
                        .text_color(chrome_ink().opacity(0.88))
                        .child(message),
                )
                .child(self.render_browser_media_permission_button(
                    format!("ghostex-gpui-browser-media-permission-block-{element_id_suffix}"),
                    "Block",
                    false,
                    move |this, _window, cx| {
                        this.resolve_browser_media_permission_prompt(tab_id, false, cx);
                    },
                    cx,
                ))
                .child(self.render_browser_media_permission_button(
                    format!("ghostex-gpui-browser-media-permission-allow-{element_id_suffix}"),
                    "Allow",
                    true,
                    move |this, _window, cx| {
                        this.resolve_browser_media_permission_prompt(tab_id, true, cx);
                    },
                    cx,
                ))
                .into_any_element(),
        )
    }

    pub(crate) fn render_browser_media_permission_button(
        &self,
        id: String,
        label: &'static str,
        primary: bool,
        on_click: impl Fn(&mut Self, &mut Window, &mut gpui::Context<Self>) + 'static,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        let (background, hover_background, border, text) = if primary {
            (0.16, 0.22, 0.28, 0.95)
        } else {
            (0.06, 0.11, 0.16, 0.8)
        };

        div()
            .id(id)
            .flex()
            .flex_shrink_0()
            .h(px(24.0))
            .items_center()
            .justify_center()
            .rounded(px(crate::app::window::native_modal_kit::UI_RADIUS_SMALL))
            .border_1()
            .border_color(chrome_ink().opacity(border))
            .bg(chrome_ink().opacity(background))
            .px(px(12.0))
            .text_size(px(12.0))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(chrome_ink().opacity(text))
            .cursor_pointer()
            .hover(|this| this.bg(chrome_ink().opacity(hover_background)))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|_this, _event: &MouseDownEvent, window, cx| {
                    window.prevent_default();
                    cx.stop_propagation();
                }),
            )
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(move |this, _event: &MouseUpEvent, window, cx| {
                    window.prevent_default();
                    cx.stop_propagation();
                    on_click(this, window, cx);
                }),
            )
            .child(label)
            .into_any_element()
    }
}
