//! Claude's (or Grok's) page in the sessions column's place while it is on (claude_web/takeover.rs): the
//! whole work area with the side panel closed, the left column beside it when it is open.

use gpui::AnyElement;
use gpui::InteractiveElement as _;
use gpui::IntoElement;
use gpui::ParentElement as _;
use gpui::Styled as _;
use gpui::Window;
use gpui::div;
use gpui::px;
use gpui::relative;
use gpui_component::h_flex;
use gpui_component::tooltip::{ManagedTooltipExt as _, ManagedTooltipPlacement};
use gpui_component::v_flex;
use std::time::Duration;

use super::place::WebPlace;
use crate::app::consts::*;
use crate::app::core::*;
use crate::app::helpers::browser::*;
use crate::app::helpers::chrome_palette::*;
use crate::app::helpers::project::colors::*;
use crate::app::helpers::titlebar::chrome_colors::*;
use crate::app::helpers::titlebar::tooltips_and_popup_geometry::*;
use crate::app::helpers::window_art::pane_ground;
use crate::app::helpers::window_glass::*;
use crate::app::model::runtime_state::*;
use crate::app::model::titlebar_mode::*;
use crate::app::render::agents_workspace_layout::AgentsWorkspaceLayout;
use crate::app::render::resize_rail::*;
use crate::prelude::*;

impl GhostexGpuiApp {
    /// The work area's main column: the sessions, or Claude's or Grok's page while it is on.
    pub(crate) fn render_workarea_primary_column(
        &mut self,
        layout: AgentsWorkspaceLayout,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        match self.takeover_page_on() {
            Some(super::place::TakeoverPage::AgentsHub) => {
                let hub = self.agents_hub_takeover_view(window, cx);
                return self.render_takeover_native_column(
                    "ghostex-gpui-agents-hub-takeover",
                    gpui::AnyView::from(hub).into_any_element(),
                    layout,
                    window,
                );
            }
            Some(super::place::TakeoverPage::AllAutomations) => {
                let automate = self.render_native_automate_all_projects_surface(window, cx);
                return self.render_takeover_native_column(
                    "ghostex-gpui-all-automations-takeover",
                    automate,
                    layout,
                    window,
                );
            }
            Some(super::place::TakeoverPage::Usage) => {
                let usage = self.usage_takeover_view(window, cx);
                return self.render_takeover_native_column(
                    "ghostex-gpui-usage-takeover",
                    gpui::AnyView::from(usage).into_any_element(),
                    layout,
                    window,
                );
            }
            Some(super::place::TakeoverPage::Storage) => {
                let storage = self.render_storage_page(window, cx);
                return self.render_takeover_native_column(
                    "ghostex-gpui-storage-takeover",
                    storage,
                    layout,
                    window,
                );
            }
            Some(
                page @ (super::place::TakeoverPage::Library | super::place::TakeoverPage::MediaGen),
            ) => {
                let media = page == super::place::TakeoverPage::MediaGen;
                let library = self.library_takeover_view(media, window, cx);
                return self.render_takeover_native_column(
                    "ghostex-gpui-library-takeover",
                    gpui::AnyView::from(library).into_any_element(),
                    layout,
                    window,
                );
            }
            Some(super::place::TakeoverPage::Achievements) => {
                let achievements = self.achievements_takeover_view(window, cx);
                return self.render_takeover_native_column(
                    "ghostex-gpui-achievements-takeover",
                    gpui::AnyView::from(achievements).into_any_element(),
                    layout,
                    window,
                );
            }
            Some(super::place::TakeoverPage::LivePages) => {
                let live_pages = self.live_pages_takeover_view(window, cx);
                return self.render_takeover_native_column(
                    "ghostex-gpui-live-pages-takeover",
                    gpui::AnyView::from(live_pages).into_any_element(),
                    layout,
                    window,
                );
            }
            Some(super::place::TakeoverPage::Inbox) => {
                let inbox = self.render_inbox_page(window, cx);
                return self.render_takeover_native_column(
                    "ghostex-gpui-inbox-takeover",
                    inbox,
                    layout,
                    window,
                );
            }
            Some(super::place::TakeoverPage::Web(_)) | None => {}
        }
        if let Some(place) = self.web_place_on() {
            if place.enabled() && self.titlebar_mode_available(place.mode()) {
                if place == WebPlace::Grok {
                    // A login renamed away or removed in Settings moves the page to another.
                    self.sync_grok_web_page_if_moved(cx);
                }
                if place == WebPlace::Link {
                    // The address bar's text field needs the window to be made.
                    self.ensure_custom_link_address_input(window, cx);
                }
                return self.render_claude_column(place, layout, window, cx);
            }
            // Its extension was switched off in Settings: the layout it replaced comes back.
            self.turn_claude_off(cx);
        }
        self.render_agents_workspace(layout, window, cx)
    }

    fn render_claude_column(
        &self,
        place: WebPlace,
        layout: AgentsWorkspaceLayout,
        window: &Window,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        let id = place.view_id();
        let mode = TitlebarMode::Extension(id);
        let slot_key = ProjectWorkareaCefSurfaceSlotKey::Extension(id);
        let page = if !self.project_editor_shell.is_mode_awake(mode) {
            // After a relaunch the page sleeps until clicked, like every web view
            // (CDXC:Browser 2026-09-19).
            self.render_project_editor_sleeping_placeholder(mode, cx)
        } else if self.workarea_slot_broadcast_covered(slot_key) {
            // Broadcast mode covers the site until it is allowed (app/broadcast_cover.rs).
            self.render_broadcast_cover(crate::app::broadcast_cover::CoverKey::Extension(id), cx)
        } else if let Some(surface) = self.project_workarea_runtime_cef_surface_for_render(slot_key)
        {
            let page = self.render_project_workarea_runtime_cef_surface(slot_key, surface, cx);
            // A link's page takes the toolbar's phone or tablet frame (app/custom_links/page.rs).
            if place == WebPlace::Link {
                self.custom_link_framed_page(page)
            } else {
                page
            }
        } else {
            let signature = self
                .web_runtime_placeholder_signature(mode)
                .unwrap_or_else(|| self.extension_view_placeholder_signature(id));
            self.render_project_editor_placeholder(signature, cx)
        };
        let outer_rail_edges = self.main_workspace_outer_rail_edges(window);
        let rail_edges = match layout {
            // The split divider is the column's right-hand rail.
            AgentsWorkspaceLayout::Column { .. } => RailFacingEdges {
                right: true,
                ..outer_rail_edges
            },
            _ => outer_rail_edges,
        };
        // The page is a native child view that paints over GPUI, so it starts below the floating
        // header like any column that is not the GPUI chat (render/workarea_header/overlap.rs).
        let column = v_flex()
            .id("ghostex-gpui-claude-column")
            .pt(px(self.workarea_header_column_top_inset(false)))
            .min_h_0()
            .overflow_hidden()
            .bg(pane_ground(workspace_background_color()));
        let column = match layout {
            AgentsWorkspaceLayout::FullWidth | AgentsWorkspaceLayout::Floating => {
                column.flex_1().min_w_0()
            }
            AgentsWorkspaceLayout::Column { split_ratio } => column
                .flex_grow(split_ratio)
                .flex_shrink_1()
                .flex_basis(relative(0.0))
                .h_full()
                .min_w(px(WORKAREA_AGENTS_COLUMN_MIN_WIDTH)),
        };
        let pane = v_flex()
            .flex_1()
            .w_full()
            .min_w_0()
            .min_h_0()
            .overflow_hidden()
            // The account bar is a sibling row above the page, never over it.
            .child(self.render_web_place_bar(place, cx))
            .child(
                div()
                    .flex()
                    .flex_1()
                    .w_full()
                    .min_w_0()
                    .min_h_0()
                    .child(page),
            );
        column
            .child(rail_aware_pane_border(
                pane,
                rail_edges,
                workspace_pane_border_color_for_state(
                    self.project_editor_surface_border_state(mode, window),
                ),
                workspace_pane_border_color(),
                None,
            ))
            .into_any_element()
    }
}

impl GhostexGpuiApp {
    /// A native page of the rail's (Agents Hub, All Automations, Usage) in the sessions column's place,
    /// below the floating header like Claude's page, sized as Claude's column is.
    fn render_takeover_native_column(
        &self,
        id: &'static str,
        page: AnyElement,
        layout: AgentsWorkspaceLayout,
        window: &Window,
    ) -> AnyElement {
        let outer_rail_edges = RailFacingEdges {
            // Gx Air draws no line between its header and the page.
            top: self.gx_air_on(),
            ..self.main_workspace_outer_rail_edges(window)
        };
        let rail_edges = match layout {
            AgentsWorkspaceLayout::Column { .. } => RailFacingEdges {
                right: true,
                ..outer_rail_edges
            },
            _ => outer_rail_edges,
        };
        let column = v_flex()
            .id(id)
            .pt(px(self.workarea_header_column_top_inset(false)))
            .min_h_0()
            .overflow_hidden()
            .bg(pane_ground(workspace_background_color()));
        let column = match layout {
            AgentsWorkspaceLayout::FullWidth | AgentsWorkspaceLayout::Floating => {
                column.flex_1().min_w_0()
            }
            AgentsWorkspaceLayout::Column { split_ratio } => column
                .flex_grow(split_ratio)
                .flex_shrink_1()
                .flex_basis(relative(0.0))
                .h_full()
                .min_w(px(WORKAREA_AGENTS_COLUMN_MIN_WIDTH)),
        };
        let pane = div()
            .flex()
            .flex_1()
            .w_full()
            .min_w_0()
            .min_h_0()
            .overflow_hidden()
            .child(page);
        column
            .child(rail_aware_pane_border(
                pane,
                rail_edges,
                workspace_pane_border_color(),
                workspace_pane_border_color(),
                None,
            ))
            .into_any_element()
    }

    /// The bar above the page shows its account picker, sign-in controls or address bar.
    pub(crate) fn render_web_place_bar(
        &self,
        place: WebPlace,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        match place {
            WebPlace::Claude => self.render_claude_web_account_bar(cx),
            WebPlace::Grok => self.render_grok_web_login_bar(cx),
            WebPlace::Codex => self.render_codex_web_account_bar(cx),
            WebPlace::Hermes => self.render_hermes_web_bar(cx),
            WebPlace::Link => self.render_custom_link_bar(cx),
        }
    }

    pub(super) fn render_web_toolbar(
        &self,
        place: WebPlace,
        bar_id: &'static str,
        reload_id: &'static str,
        leading: AnyElement,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        let mode = place.mode();
        let reload = div()
            .id(reload_id)
            .role(gpui::Role::Button)
            .aria_label("Reload")
            .flex()
            .flex_shrink_0()
            .h(px(TITLEBAR_CONTROL_HEIGHT))
            .w(px(30.0))
            .items_center()
            .justify_center()
            .rounded(px(TITLEBAR_BUTTON_RADIUS))
            .cursor_default()
            .hover(|this| this.bg(titlebar_button_hover_color()))
            .child(titlebar_svg_icon(
                BROWSER_ICON_RELOAD,
                14.0,
                titlebar_icon_color(),
            ))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _: &MouseDownEvent, window, cx| {
                    window.prevent_default();
                    cx.stop_propagation();
                    this.in_web_place(place, cx, |this, cx| {
                        this.reload_titlebar_view(mode, window, cx)
                    });
                }),
            )
            .managed_discrete_tooltip_with_placement(
                ManagedTooltipPlacement::Auto,
                Duration::from_millis(300),
                |window, cx| titlebar_tooltip(ghostex_i18n::tr("Reload"), window, cx),
            );
        h_flex()
            .id(bar_id)
            .flex_shrink_0()
            .h(px(BROWSER_TOOLBAR_HEIGHT))
            .w_full()
            .items_center()
            .pl(px(BROWSER_TOOLBAR_LEADING_PADDING))
            .pr(px(WORKAREA_HEADER_EDGE_PADDING + WORKAREA_HEADER_PINNED_GAP))
            .gap(px(6.0))
            .bg(browser_toolbar_background())
            .border_b_1()
            .border_color(chrome_color(0x252525, 0xd4d4d4))
            .child(leading)
            .child(div().flex_1())
            .child(reload)
            .into_any_element()
    }
}
