//! A web page's row, at the end of No project at Home while the page is in no lane and has no chat beside
//! it. It has the measures and the fills of the chats' rows (sessions.rs).

use gpui::prelude::FluentBuilder;
use gpui::{
    AnyElement, ClickEvent, InteractiveElement, IntoElement, MouseButton, ParentElement,
    StatefulInteractiveElement, Styled, div, px,
};
use gpui_component::tooltip::ManagedTooltipExt as _;
use gpui_component::{ElementExt as _, h_flex};

use ghostex_gx_core::LanePage;
use serde_json::Value;

use super::drag::PAGE_DRAG;
use super::state::page_row_id;
use crate::GhostexGpuiApp;
use crate::app::helpers::*;
use crate::app::islands::LonePage;
use crate::app::native_sidebar::appearance::{SIDEBAR_ROW_RADIUS, SidebarAppearance};
use crate::app::native_sidebar::drag::{SidebarDrag, SidebarDragPreview};
use crate::app::native_sidebar::drag_source::SidebarDragSource;
use crate::app::native_sidebar::focus_order::{SidebarStopPlace, session_stop_key};
use crate::app::native_sidebar::row_drag::{RowDragIdentity, RowDragPreview};
use crate::app::native_sidebar::session_list::{SESSION_HEIGHT, SESSION_INSET_X, SESSION_SPACING};
use crate::app::native_sidebar::{decorations, menus, tooltips};
use crate::app::screenshot_mode::masked_string;

/// Where a chat of the list has its icon (sessions.rs).
pub(in crate::app::native_sidebar) const PAGE_INDENT: f32 = 5.0;
pub(in crate::app::native_sidebar) const PAGE_ICON: f32 = 14.0;

impl GhostexGpuiApp {
    pub(in crate::app::native_sidebar) fn render_flow_page_row(
        &self,
        page: &LanePage,
        hud: &Value,
        appearance: &SidebarAppearance,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        let scale = appearance.scale;
        let row_id = page_row_id(&page.id);
        let mut pages = self.islands_lone_pages().iter();
        let known = pages.find(|known: &&LonePage| known.id == page.id.as_str());
        let (image, fetch) = known.map_or((None, None), |page| {
            (page.image.clone(), page.fetch.clone())
        });
        let title = masked_string(&page.title);
        let owner = menus::MenuOwner::default();
        let menu_owner = owner.clone();
        let dragged = SidebarDrag {
            kind: PAGE_DRAG,
            id: page.id.clone(),
            title: page.title.clone(),
            scale,
            preview: SidebarDragPreview::Row(RowDragPreview {
                identity: RowDragIdentity::Page {
                    image: image.clone(),
                    fetch: fetch.clone(),
                },
                appearance: appearance.clone(),
                width: px(0.0),
                pointer_x: px(0.0),
            }),
            refused: Default::default(),
            hint: Default::default(),
            panes_only: false,
        };
        let resting = self.native_sidebar.menu.is_none();
        let tooltips = hud["settings"]["showSidebarSessionTooltips"].as_bool() != Some(false);
        let hovers = self.native_sidebar.pointer_inside && resting && !cx.has_active_drag();
        let tooltip = (tooltips && hovers).then(|| match page.title == page.address {
            true => page.address.clone(),
            false => format!("{}\n{}", page.title, page.address),
        });
        let card = self.native_sidebar.session_card_bounds.get(&row_id);
        let span = card.map_or_else(
            || self.native_sidebar_tooltip_span(scale),
            |card| tooltips::SidebarTooltipSpan {
                left: card.left().as_f32(),
                right: card.right().as_f32(),
            },
        );
        let (view, bounds_id) = (cx.weak_entity(), row_id.clone());
        let (open_id, close_id, menu_id) = (page.id.clone(), page.id.clone(), page.id.clone());
        let row = h_flex()
            .id(gpui::SharedString::from(row_id.clone()))
            .on_prepaint(menus::record_menu_owner(&owner))
            .on_prepaint({
                let (hint_rows, id) = (self.native_sidebar.hint_rows.clone(), row_id.clone());
                move |bounds, _, _| hint_rows.note(&id, bounds)
            })
            .role(gpui::Role::TreeItem)
            .aria_label(title.clone())
            .aria_description("web page")
            .aria_selected(page.focused)
            .relative()
            .h(px(SESSION_HEIGHT * scale))
            .w_full()
            .min_w_0()
            .pl(px(PAGE_INDENT * scale))
            .pr(px(6.0 * scale))
            .gap(px(6.0 * scale))
            .rounded(px(SIDEBAR_ROW_RADIUS * scale))
            .cursor_default()
            .when(
                self.native_sidebar.is_dragging(PAGE_DRAG, &page.id),
                |row| row.opacity(0.2),
            )
            .when(!page.focused, |row| {
                row.hover(|row| row.bg(appearance.session_hover))
            })
            .when(page.focused, |row| {
                row.bg(appearance.session_selected)
                    .text_color(chrome_color(0xd8d8d8, 0x292929))
                    .child(decorations::session_outline(appearance))
            })
            .child(
                div()
                    .size(px(15.0 * scale))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(browser_favicon_element(
                        PAGE_ICON * scale,
                        image.as_ref(),
                        fetch.as_ref(),
                    )),
            )
            .child(
                div()
                    .id(gpui::SharedString::from(format!("{row_id}-title")))
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .flex()
                    .items_center()
                    .child(div().min_w_0().truncate().child(title))
                    .when_some(tooltip, |title, tooltip| {
                        title.managed_discrete_tooltip_with_placement(
                            span.placement(),
                            appearance.tooltip_delay,
                            move |window, cx| {
                                tooltips::sidebar_tooltip(tooltip.clone(), span, scale, window, cx)
                            },
                        )
                    }),
            )
            .when(resting, |row| row.sidebar_drag_source(dragged, cx))
            .on_click(cx.listener(move |app, event: &ClickEvent, window, cx| {
                cx.stop_propagation();
                let modifiers = event.modifiers();
                if modifiers.shift || modifiers.platform || modifiers.control {
                    return;
                }
                app.close_sidebar_extension_view(window, cx);
                app.islands_open_lone_page(&open_id, cx);
            }))
            .on_mouse_down(MouseButton::Middle, |_, window, _| window.prevent_default())
            .on_aux_click(cx.listener(move |app, event: &ClickEvent, window, cx| {
                if event.is_middle_click() {
                    window.prevent_default();
                    cx.stop_propagation();
                    app.close_native_sidebar_menu(window, cx);
                    app.islands_close_lone_page(&close_id, cx);
                }
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |app, event: &gpui::MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    Self::show_native_sidebar_context_menu(
                        &app.flow_page_menu(&menu_id),
                        menu_owner.get(),
                        event.position,
                        scale,
                        window,
                        cx,
                    );
                }),
            )
            .map(|row| {
                self.sidebar_focus_stop(
                    row,
                    session_stop_key(&row_id),
                    SidebarStopPlace::List,
                    appearance,
                    cx,
                )
            });
        div()
            // How wide its tooltip is.
            .on_children_prepainted(move |bounds, _, cx| {
                let Some(bounds) = bounds.first().copied() else {
                    return;
                };
                let _ = view.update(cx, |app, _| {
                    let known = &mut app.native_sidebar.session_card_bounds;
                    known.insert(bounds_id.clone(), bounds);
                });
            })
            .w_full()
            .pb(px(SESSION_SPACING * scale))
            .px(px(SESSION_INSET_X * scale))
            .child(row)
            .into_any_element()
    }
}
