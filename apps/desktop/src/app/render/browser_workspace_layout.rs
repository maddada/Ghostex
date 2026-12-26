// C1 wave-4 re-cluster: further split out of app/render.rs (~7,340
// lines, itself moved verbatim out of main.rs) into descriptively named
// modules; pure move, no logic changes. Cluster: browser workspace top-level render entry, pane split/leaf recursion, find bar, and media-permission bar/button.

use gpui::AnyElement;
use gpui::InteractiveElement as _;
use gpui::IntoElement;
use gpui::MouseButton;
use gpui::MouseDownEvent;
use gpui::ParentElement as _;
use gpui::Styled as _;
use gpui::Window;
use gpui::div;
use gpui::prelude::FluentBuilder as _;
use gpui::px;
use gpui::relative;
use gpui_component::h_flex;
use gpui_component::v_flex;

use crate::app::consts::*;
use crate::app::core::*;
use crate::app::element::window_corner_pane::*;
use crate::app::helpers::browser::*;
use crate::app::helpers::project::colors::*;
use crate::app::media_permission_bar::media_permission_bar;
use crate::app::model::browser_tabs::types::*;
use crate::app::model::resize_drag_state::*;
use crate::app::model::workspace_tree::*;
use crate::app::render::resize_rail::*;
use crate::app::render::view_instance_tabs::with_view_instance_tab_row;

impl GhostexGpuiApp {
    pub(crate) fn render_browser_workspace(
        &mut self,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        self.sync_browser_address_inputs(window, cx);
        self.sync_browser_find_inputs(window, cx);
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

    pub(crate) fn render_browser_node(
        &self,
        node: &BrowserNode,
        window: &Window,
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
        window: &Window,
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
        window: &Window,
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
            .child(self.render_browser_toolbar(pane_id, cx))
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
        let id = format!("{}-{}", leaf.pane_id.0, tab_id.0);
        let answer = move |this: &mut Self, allow, cx: &mut gpui::Context<Self>| {
            this.resolve_browser_media_permission_prompt(tab_id, allow, cx);
        };
        Some(media_permission_bar(&id, prompt, answer, cx))
    }
}
