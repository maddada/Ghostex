use super::drag::SidebarDropTarget;
use gpui::prelude::FluentBuilder;
use gpui::{
    AnyElement, FontWeight, InteractiveElement, IntoElement, ParentElement,
    StatefulInteractiveElement, Styled, div, px,
};
use gpui_component::v_flex;

use super::appearance::SidebarAppearance;
use super::model::{NativeSidebarGroup, NativeSidebarSnapshot};
use crate::GhostexGpuiApp;

thread_local! {
    /// Set while the floating reveal draws the sidebar (`render_native_sidebar_in_reveal`).
    static IN_FLOATING_REVEAL: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// The space under a project's block: about 15pt between its last row and the next header
/// (sections.rs, 2026-11-21). GBots next to each other stand close together.
fn block_space(content: &NativeSidebarSnapshot, group: &NativeSidebarGroup, next: usize) -> f32 {
    let next = content.order.get(next).filter(|item| item.kind == "group");
    let next = next.and_then(|item| content.groups.iter().find(|it| it.group_id == item.id));
    match group.is_gbot() && next.is_some_and(NativeSidebarGroup::is_gbot) {
        true => 4.0,
        false => 14.0,
    }
}

/// Whether the sidebar being drawn is the floating panel's.
pub(super) fn drawn_in_reveal() -> bool {
    IN_FLOATING_REVEAL.with(std::cell::Cell::get)
}

impl GhostexGpuiApp {
    /// The sidebar in the floating reveal (the sidebar that slides over the work area while the
    /// docked one is hidden), which draws its own fill: the Floating sidebar layout's card is the
    /// docked sidebar's.
    pub(crate) fn render_native_sidebar_in_reveal(
        &mut self,
        window: &mut gpui::Window,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        IN_FLOATING_REVEAL.with(|flag| flag.set(true));
        let sidebar = self.render_native_sidebar(window, cx);
        IN_FLOATING_REVEAL.with(|flag| flag.set(false));
        self.under_native_drop_line(sidebar, cx)
    }

    /// Whether the docked sidebar slides open or shut in this frame.
    pub(crate) fn docked_sidebar_sliding(&self) -> bool {
        #[cfg(not(ghostex_web))]
        return self.panel_motion.sidebar.frame().animating;
        #[cfg(ghostex_web)]
        return false;
    }

    /// Whether the sidebar being drawn is the docked one, with its top row in the window's corner
    /// and the frame's gutter at its right.
    ///
    /// CDXC:Sidebar 2026-12-27 DECISION:
    /// User: "when i close or expand the sidebar i'm seeing the + new session button and the buttons below it shift up/down by 1 px". A closing sidebar counts as collapsed from its first frame, and it was drawn then as the floating sidebar, whose top row has another height at any zoom but 100% and whose rows end elsewhere. It stays the docked one until it is out of sight.
    pub(crate) fn sidebar_laid_out_docked(&self) -> bool {
        !self.sidebar_layout_collapsed()
            || (self.docked_sidebar_sliding() && !IN_FLOATING_REVEAL.with(std::cell::Cell::get))
            || self.floating_sidebar_drawn_docked()
            || self.floating_sidebar_beside_its_rail()
    }

    /// Whether the sidebar being drawn is the floating panel's, with the rail left of it: it is
    /// laid out as the docked one then (sidebar_rail/pinned_open.rs).
    fn floating_sidebar_beside_its_rail(&self) -> bool {
        #[cfg(not(ghostex_web))]
        return drawn_in_reveal() && self.floating_rail_out();
        #[cfg(ghostex_web)]
        return false;
    }

    /// How much lower than at rest the docked sidebar's rows start in this frame, its top row
    /// being `top_row` high: while it is pinned they come up from where the floating one had them.
    pub(super) fn native_sidebar_rows_drop(&self, top_row: f32) -> f32 {
        #[cfg(not(ghostex_web))]
        return self.pinned_sidebar_rows_drop(top_row);
        #[cfg(ghostex_web)]
        {
            let _ = top_row;
            0.0
        }
    }

    pub(crate) fn render_native_sidebar(
        &mut self,
        window: &mut gpui::Window,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        if !cx.has_active_drag() {
            self.native_sidebar.drop_command = None;
            self.native_sidebar.drop_memo = None;
            self.native_sidebar.dragging = None;
            self.native_sidebar.drag_selection = Default::default();
            self.native_sidebar.space_hold = None;
        }
        // CDXC:Sidebar 2026-09-21 WHY: Rows only carry their tooltip while the pointer is inside, no menu is open and nothing is dragged. The frame that drops it also drops the hover-leave listener that would have closed an open tooltip, so it stayed up with the pointer elsewhere; close it on that transition.
        let row_tooltips_attached = self.native_sidebar.pointer_inside
            && self.native_sidebar.menu.is_none()
            && !cx.has_active_drag();
        if self.native_sidebar.row_tooltips_attached && !row_tooltips_attached {
            gpui_component::Root::hide_tooltip(window, cx);
        }
        self.native_sidebar.row_tooltips_attached = row_tooltips_attached;
        // The Main Hub card beside the sidebar follows the same rule: the pointer left the
        // sidebar (or a menu or a drag took over), so it closes and its pending open is dropped
        // (CDXC:Chief 2026-12-06 in window/main_hub_card.rs).
        if !row_tooltips_attached {
            self.native_sidebar.main_hub_card_pending = None;
            self.native_sidebar.main_hub_card_open = None;
        }
        // Its row reports itself again as it lays out this frame.
        self.native_sidebar.main_hub_card_row.set(false);
        let Some(snapshot) = self.native_sidebar.snapshot.clone() else {
            return div().size_full().into_any_element();
        };
        let bare = std::mem::take(&mut self.native_sidebar.bare);
        self.native_sidebar.focus_stops.begin_frame();
        let entry_handle = self.native_sidebar.focus_stops.entry_handle(cx);
        #[cfg(not(ghostex_web))]
        if self.gx_air_on() {
            return self.render_gx_air_sidebar(&snapshot, entry_handle, window, cx);
        }
        // The list keeps showing the outgoing Space while its exit fade runs; the selector row above it already shows the new one.
        let content = self
            .native_sidebar
            .space_gesture
            .exiting_snapshot()
            .or(self.native_sidebar.listed())
            .cloned()
            .unwrap_or_else(|| snapshot.clone());
        let session_groups = super::session_group_tree::SessionGroupTree::new(&content);
        let view = cx.entity().clone();
        let bounds_view = view.clone();
        let wheel_view = view.clone();
        let blocks_view = view.clone();
        let grabbing = self.native_sidebar.space_gesture.is_mouse_dragging();
        let presence_view = view.clone();
        let header_view = view.clone();
        self.native_sidebar.header_hover = Default::default();
        let header_hover = self.native_sidebar.header_hover.clone();
        let hint_rows = self.native_sidebar.hint_rows.clone();
        hint_rows.begin_frame();
        self.native_sidebar.drop_lines.begin_frame();
        let list_scroll = self.native_sidebar.scroll.clone();
        let (space_offset, space_opacity) = self.native_sidebar.space_gesture.presentation();
        let appearance = SidebarAppearance::from_hud(&snapshot.hud, window);
        let appearance_scale = appearance.scale;
        // The Unified sidebar draws its own header and list in the classic ones' places; nothing
        // else of the sidebar changes (native_sidebar/unified/).
        //
        // CDXC:Spaces 2026-11-05 DECISION:
        // User: "please implement spaces for the unified sidebar so when that extension is enabled it applies for unified sidebar also not just projecst sidebar". With Spaces on, the Unified header carries the Project sidebar's own Space row (selectors.rs, without the Bots slot), the list takes the same sideways swipe and empty-space drag with the same slide and fade (space_gesture.rs), and the outgoing Space's list stays frozen through the exit fade just as the Project list's does. The scope itself is gx-core's (`unified_space_scope`, `build_unified_sidebar_scoped`).
        let unified = self.native_sidebar.unified.clone();
        // A sidebar extension's mode takes the classic list's place, and its sections sit above
        // and below the projects (extension_panel/).
        let extension_view = self.native_extension_sidebar_view();
        // The rows keep the Project sidebar's even spacing (selectors.rs): the filter has its own row.
        let gap = |height: f32| div().h(px(height * appearance.scale)).flex_shrink_0();
        let new_session_button = super::new_session_row::new_session_button_shown(&snapshot.hud);
        let unified_header = unified.as_ref().map(|unified| {
            let space_row = self.render_native_sidebar_space_row(&snapshot, &appearance, false, cx);
            v_flex()
                .w_full()
                .flex_shrink_0()
                .child(gap(super::selectors::SIDEBAR_TOP_FIRST_GAP))
                .when(new_session_button, |header| {
                    header
                        .child(self.render_native_sidebar_new_session_row(&appearance, window, cx))
                        .child(gap(super::selectors::SIDEBAR_INBOX_ROW_GAP))
                })
                .child(self.render_native_sidebar_inbox_row(&appearance, cx))
                .child(gap(super::selectors::SIDEBAR_TOP_ROW_GAP))
                .child(self.render_native_unified_header(unified, &appearance, window, cx))
                .children(space_row.into_iter().flat_map(|row| {
                    [
                        gap(super::selectors::SIDEBAR_SPACES_ROW_GAP).into_any_element(),
                        row,
                    ]
                }))
                .children(self.render_space_panel_here(&appearance, window, cx))
                .children(self.render_space_suggestion_here(&appearance, cx))
                // CDXC:Chief 2026-11-08 DECISION: User (Q1922): Main Hub shows in the Unified sidebar too, under its header, drawn as in the Project sidebar (native_sidebar/chief.rs); its block lines up with the Unified group headers' box.
                .child(gap(super::selectors::SIDEBAR_TOP_LIST_GAP))
                .children(self.render_native_sidebar_chief(&snapshot, &appearance, true, cx))
                .into_any_element()
        });
        let unified_list = unified.as_ref().map(|unified| {
            let shown = self
                .native_sidebar
                .space_gesture
                .exiting_unified()
                .cloned()
                .unwrap_or_else(|| unified.clone());
            self.render_native_unified_list(&shown, &snapshot.hud, &appearance, cx)
        });
        let classic = unified.is_none();
        let list_insets = native_sidebar_list_insets(
            self.native_sidebar_side_insets(appearance.scale),
            classic,
            appearance.scale,
        );
        let extension_mode = extension_view
            .active
            .clone()
            .filter(|view| classic || view.page.is_some());
        // Full-height custom sidebar HTML page (`sidebar.page`): replaces selectors, list, and
        // footer below the top row while keeping the top row Ghostex's own
        // (CDXC:Extensions 2026-12-30).
        let custom_sidebar_page = extension_mode
            .as_ref()
            .filter(|view| view.page.is_some())
            .cloned();
        let in_custom_sidebar = custom_sidebar_page.is_some();
        // The classic list's own rows, which an extension's mode replaces.
        let list_classic = classic && extension_mode.is_none();
        // What stands around the projects: an extension's sections, the card that brings chats in
        // and what an empty list offers.
        let lists_projects =
            list_classic && !content.bots_mode && !content.autopilot_mode && !content.gbots_mode;
        if let Some(view) = &extension_mode {
            self.note_extension_panel_rendered(
                &view.extension_id,
                "sidebar",
                view.revision,
                window,
            );
        } else if lists_projects {
            for section in extension_view
                .sections_top
                .iter()
                .chain(&extension_view.sections_bottom)
            {
                self.note_extension_panel_rendered(
                    &section.extension_id,
                    "sidebar",
                    section.revision,
                    window,
                );
            }
        }
        // An extension's mode draws no project rows, so no project header is pinned over it; nor
        // does Autopilot's list, whose rows have no header (rows.rs).
        let headers_drawn = list_classic && !content.autopilot_mode;
        let sticky_clip_top = if headers_drawn {
            self.native_sticky_project_clip_top(&content, &appearance)
        } else {
            None
        };
        // The project header pinned at the top: focusing it reveals nothing, its pinned copy shows.
        let pinned_header = if headers_drawn {
            self.native_sticky_project_group_id(&content, &appearance)
        } else {
            None
        };
        // The panel below the Projects list, in every mode of the list above it (dock.rs).
        let dock_panel = extension_view.dock.as_ref().map(|dock| {
            self.note_extension_panel_rendered(
                &dock.active.extension_id,
                "sidebar",
                dock.active.revision,
                window,
            );
            self.render_native_sidebar_extension_dock(
                dock,
                (list_insets.left.max(0.0), list_insets.right.max(0.0)),
                &appearance,
                cx,
            )
        });
        let reveal_scale = appearance.scale;
        // Built once per frame for the Commands row's button and whichever strip can draw: the
        // pinned one and the peek are exclusive (`sidebar_usage_visible`).
        let usage_meters = self.account_usage_meters();
        let (pinned_usage_meters, peek_usage_meters) = if self.sidebar_usage_visible {
            (usage_meters, Vec::new())
        } else {
            (Vec::new(), usage_meters)
        };
        v_flex()
            .on_children_prepainted(move |bounds, window, cx| {
                if bounds.len() >= 4 {
                    bounds_view.update(cx, |app, _| {
                        app.native_sidebar.bounds = gpui::Bounds {
                            origin: bounds[0].origin,
                            size: gpui::size(
                                bounds[0].size.width,
                                bounds[3].bottom() - bounds[0].top(),
                            ),
                        };
                        #[cfg(all(target_os = "macos", not(ghostex_web)))]
                        super::pointer::track_bounds(app.native_sidebar.bounds, window);
                    });
                    // A sidebar that narrowed or widened under an open menu refits its tiles.
                    bounds_view.update(cx, |app, cx| {
                        if app.fit_native_sidebar_menu_tiles() {
                            cx.notify();
                        }
                    });
                }
                // After every part of the sidebar prepainted, the bottom bar's stops included.
                bounds_view.update(cx, |app, cx| {
                    app.reveal_focused_native_sidebar_stop(
                        reveal_scale,
                        pinned_header.as_deref(),
                        window,
                        cx,
                    );
                });
            })
            .id("native-sidebar-root")
            // The arrow keys and Escape while one of the sidebar's controls has focus (keyboard.rs).
            .on_key_down(cx.listener(Self::native_sidebar_keyboard_key_down))
            // CDXC:Accessibility 2026-09-22 DECISION:
            // User: "add full accessibility to the sidebar, the button at the bottom, and the chat view so that we can drive this UI using AI", for "an e2e tester or an engineer to debug issues", without going "overboard with it if it would affect performance". Every row, header, section and button carries a role, a label and its state words; gpui builds the tree only while an assistive client (a screen reader, cua-driver, the web build's DOM mirror) is connected, so an idle desktop pays nothing.
            .role(gpui::Role::Navigation)
            .aria_label("Sidebar")
            .relative()
            .on_drag_move::<super::drag::SidebarDrag>(cx.listener(|app, event, _, cx| {
                app.clear_native_sidebar_drop_outside(event, cx);
            }))
            .on_drop::<super::drag::SidebarDrag>(cx.listener(|app, _, _, cx| {
                app.finish_native_sidebar_drop(cx);
            }))
            .on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(|app, event: &gpui::MouseDownEvent, window, cx| {
                    if app
                        .native_sidebar
                        .more_button_bounds
                        .get()
                        .is_some_and(|bounds| {
                            bounds.contains(&event.position)
                                || bounds.contains(&window.mouse_position())
                        })
                    {
                        return;
                    }
                    app.dismiss_native_sidebar_menu_by_press(event.position, window, cx);
                }),
            )
            .on_click(cx.listener(move |app, event: &gpui::ClickEvent, _, cx| {
                // A second press dragged sideways far enough to switch Space is not a double-click.
                let space_drag = match event {
                    gpui::ClickEvent::Mouse(click) => {
                        super::space_gesture::SpaceGesture::is_drag_click(
                            click.down.position,
                            click.up.position,
                        )
                    }
                    _ => false,
                };
                if event.click_count() == 2
                    && !space_drag
                    && !in_custom_sidebar
                    && app
                        .native_sidebar
                        .snapshot
                        .as_ref()
                        .is_some_and(|snapshot| {
                            snapshot.hud["createSessionOnSidebarDoubleClick"] == true
                        })
                {
                    app.dispatch_native_sidebar_command(
                        serde_json::json!({"type": "createSession"}),
                        cx,
                    );
                }
            }))
            .size_full()
            .min_h_0()
            .when(!bare, |sidebar| {
                sidebar.bg(crate::app::helpers::sidebar_chrome_fill(
                    appearance.glass,
                    180.0,
                ))
            })
            .text_color(appearance.foreground)
            .text_size(px(super::appearance::SIDEBAR_TEXT_SIZE * appearance.scale))
            .font_family(crate::ui_fonts::UI_FONT)
            .font_weight(FontWeight::LIGHT)
            .child(
                div()
                    .relative()
                    .w_full()
                    .flex_shrink_0()
                    .child(self.render_native_sidebar_navigation(&appearance, cx)),
            )
            .child(if custom_sidebar_page.is_some() {
                div().size_0().into_any_element()
            } else {
                v_flex()
                    .flex_none()
                    .w_full()
                    .child(match unified_header {
                        Some(header) => header,
                        None => {
                            self.render_native_sidebar_selectors(&snapshot, &appearance, window, cx)
                        }
                    })
                    .into_any_element()
            })
            /*
            The list and its bottom fade ramp are one child on purpose: the
            `on_children_prepainted` above measures the sidebar from its fourth
            child, so the ramp must live inside the list's own slot rather than
            become a root child of its own.
            CDXC:Sidebar 2026-09-20 WHY:
            This wrapper has to be a flex column, not a bare `div()`: GPUI's default display is
            block, and under block layout the scroll view's `flex_1().min_h_0()` does nothing, so it
            took its full content height, never clipped and never scrolled, and the session rows
            painted straight over the usage strip and the Commands row below it.
            */
            .child(
                v_flex()
                    .relative()
                    .w_full()
                    .flex_1()
                    .min_h_0()
                    .child(if let Some(view) = custom_sidebar_page.as_ref() {
                        self.render_native_sidebar_custom_page(view, &appearance)
                    } else {
                        self.space_maker_or_list(self.wrap_native_sidebar_extension_dock(
                        dock_panel,
                        v_flex()
                            .relative()
                            .w_full()
                            .flex_1()
                            .min_h_0()
                            .child(crate::app::element::clip_above(
                            sticky_clip_top,
                            v_flex()
                                .on_children_prepainted(move |_, window, cx| {
                                    view.update(cx, |app, cx| {
                                        app.update_native_sidebar_scroll(window, cx);
                                        app.update_native_space_transition(window, cx);
                                        app.begin_pending_group_rename(
                                            appearance_scale,
                                            window,
                                            cx,
                                        );
                                        // The store's own request wins over the publish's.
                                        //
                                        // CDXC:Projects 2026-09-21 WHY:
                                        // `ui.renameRequest` used to be the sidebar page's, carried
                                        // here on every snapshot. Since M5 piece 7d the CREATE is the
                                        // store's (a project dropped onto New Group mints the
                                        // collection in Rust), so the page never learns that collection
                                        // exists and its snapshot carries nothing. Both are read, newest
                                        // first, because the page still creates collections from its own
                                        // menus until that path moves too.
                                        if let Some(request) =
                                            app.gx_store_pending_collection_rename().or_else(|| {
                                                app.native_sidebar.snapshot.as_ref().and_then(
                                                    |snapshot| snapshot.rename_request.clone(),
                                                )
                                            })
                                            && app.native_sidebar.handled_rename
                                                != Some(request.request_id)
                                        {
                                            app.native_sidebar.handled_rename =
                                                Some(request.request_id);
                                            cx.defer_in(window, move |app, window, cx| {
                                                app.begin_native_collection_rename(
                                                    &request.collection_id,
                                                    window,
                                                    cx,
                                                )
                                            });
                                        }
                                    })
                                })
                                .id("native-sidebar-scroll")
                                .w_full()
                                .flex_1()
                                .min_h_0()
                                .overflow_y_scroll()
                                .track_scroll(&self.native_sidebar.scroll)
                                .on_scroll(cx.listener(|app, _, _, cx| {
                                    app.native_sidebar.scroll_animation = None;
                                    app.native_sidebar.stop_going_along();
                                    app.native_sidebar.opened.scrolled_by_hand();
                                    app.native_sidebar_scroll_wheel_moved(cx);
                                }))
                                .on_mouse_down(
                                    gpui::MouseButton::Left,
                                    cx.listener(|app, event: &gpui::MouseDownEvent, _, cx| {
                                        app.begin_native_space_mouse_drag(event, cx)
                                    }),
                                )
                                .child(
                                    v_flex()
                                        // Every block but the trailing ungroup drop zone, which is empty list space.
                                        // (The end the list scrolls to for what was opened is a block of no height.)
                                        .on_children_prepainted(move |bounds, _, cx| {
                                            blocks_view.update(cx, |app, _| {
                                                app.native_sidebar.space_gesture.set_list_blocks(
                                                    &bounds[..bounds.len().saturating_sub(1)],
                                                )
                                            })
                                        })
                                        .pl(px(list_insets.left))
                                        // Docked beside the work area card, the rows' right margins
                                        // are more than the right inset, so the list reaches into the
                                        // sidebar's clip by the difference (a negative margin: it is
                                        // stretched, not `w_full`).
                                        .map(|column| {
                                            if list_insets.right >= 0.0 {
                                                column.w_full().pr(px(list_insets.right))
                                            } else {
                                                column.mr(px(list_insets.right))
                                            }
                                        })
                                        .relative()
                                        .left(px(space_offset * appearance.scale))
                                        .opacity(space_opacity)
                                        .children(unified_list)
                                        .when_some(extension_mode.as_ref(), |column, view| {
                                            column.child(self.render_native_sidebar_extension_mode(
                                                view,
                                                &appearance,
                                                cx,
                                            ))
                                        })
                                        .when(lists_projects, |column| {
                                            column.children(self.render_native_extension_sections(
                                                &extension_view.sections_top,
                                                &appearance,
                                                cx,
                                            ))
                                        })
                                        .when(list_classic && content.automations_row, |column| {
                                            column.child(
                                                self.render_native_sidebar_automations_row(
                                                    content.automations_today,
                                                    &appearance,
                                                    cx,
                                                ),
                                            )
                                        })
                                        // The rail's GBots space draws its own list
                                        // (gbots_space.rs).
                                        .when(list_classic && content.gbots_mode, |column| {
                                            column.child(self.render_native_gbots_space(
                                                &content,
                                                &appearance,
                                                cx,
                                            ))
                                        })
                                        .when(
                                            classic
                                                && !content.gbots_mode
                                                && content.order.is_empty()
                                                && content.machine_notice.is_none(),
                                            |column| {
                                                column.child(self.render_native_sidebar_empty(
                                                    &content,
                                                    &appearance,
                                                    cx,
                                                ))
                                            },
                                        )
                                        .children(
                                            content
                                                .order
                                                .iter()
                                                .enumerate()
                                                .filter(|_| list_classic)
                                                .filter_map(|(at, item)| {
                                                    if item.kind == "collection" {
                                                        content
                                                            .collections
                                                            .iter()
                                                            .find(|collection| {
                                                                collection.collection_id == item.id
                                                            })
                                                            .map(|collection| {
                                                                self.render_native_collection(
                                                                    collection,
                                                                    &content,
                                                                    &appearance,
                                                                    cx,
                                                                )
                                                            })
                                                    } else {
                                                        content
                                                            .groups
                                                            .iter()
                                                            .find(|group| group.group_id == item.id)
                                                            .filter(|group| {
                                                                !session_groups.nests(group)
                                                            })
                                                            // All GBots draws its own (gbots_space.rs).
                                                            .filter(|_| !content.gbots_mode)
                                                            .map(|group| {
                                                                let under = block_space(&content, group, at + 1);
                                                                // CDXC:Spaces 2026-10-06 WHY: padding, not a margin, so this block's measured bounds (where a press is a row's and not the empty list space that starts a Space drag) cover the project header's box, which reaches left over its chevron; as a margin, a click on the chevron armed the Space drag and showed the grabbing hand.
                                                                div()
                                                            .pl(px(18.0 * appearance.scale))
                                                            .mr(px(5.0 * appearance.scale))
                                                            .mb(px(under * appearance.scale))
                                                            .relative()
                                                            .child(
                                                                self.render_native_sidebar_group(
                                                                    group,
                                                                    session_groups
                                                                        .children(&group.group_id),
                                                                    &content.hud,
                                                                    &appearance,
                                                                    cx,
                                                                ),
                                                            )
                                                            .child(super::drag::block_gap(
                                                                super::drag::GROUP_GAP,
                                                                &group.group_id,
                                                                under,
                                                                appearance.scale,
                                                                cx,
                                                            ))
.into_any_element()
                                                            })
                                                    }
                                                }),
                                        )
                                        .when(lists_projects, |column| {
                                            column.children(self.render_native_extension_sections(
                                                &extension_view.sections_bottom,
                                                &appearance,
                                                cx,
                                            ))
                                        })
                                        .when(list_classic && content.bots_mode, |column| {
                                            column.child(
                                                self.render_native_sidebar_new_bot_row(
                                                    &appearance,
                                                    cx,
                                                ),
                                            )
                                        })
                                        .children(
                                            content
                                                .show_all_projects_row
                                                .filter(|_| list_classic)
                                                .map(|row| {
                                                    self.render_native_show_all_projects_row(
                                                        row,
                                                        &appearance,
                                                        cx,
                                                    )
                                                }),
                                        )
                                        // A new user's import card under their first projects
                                        // (an empty list has it under Add Project, empty.rs).
                                        .when(
                                            lists_projects && !content.order.is_empty(),
                                            |column| {
                                                column.children(
                                                    self.render_native_sidebar_import_card(
                                                        &content,
                                                        &appearance,
                                                        cx,
                                                    )
                                                    .map(|card| {
                                                        div()
                                                            .pl(px(18.0 * appearance.scale))
                                                            .mr(px(8.0 * appearance.scale))
                                                            .mb(px(8.0 * appearance.scale))
                                                            .child(card)
                                                    }),
                                                )
                                            },
                                        )
                                        .child(
                                            self.native_sidebar
                                                .opened
                                                .content_end(&self.native_sidebar.scroll),
                                        )
                                        // The Unified list's cards drag only onto the panes: there
                                        // the zone would move a session into the classic list's last
                                        // project.
                                        .child(
                                            div()
                                                .id("native-sidebar-ungroup-drop")
                                                // All of the empty space under a short list.
                                                .flex_1()
                                                .min_h(
                                                    px(24.0 * appearance.scale)
                                                        .max(self.folder_card_room(&content)),
                                                )
                                                .w_full()
                                                .when(classic, |zone| {
                                                    zone.sidebar_drop_target(
                                                        "ungroup",
                                                        String::new(),
                                                        None,
                                                        cx,
                                                    )
                                                }),
                                        ),
                                ),
                        ))
                        .child(self.render_native_sidebar_list_fade(&appearance))
                        // Beside the scroll view, never inside it (GPUI moves a scrolling element's
                        // children with its offset).
                        .child(
                            crate::app::window::native_modal_kit::app_vertical_scrollbar_beside(
                                &self.native_sidebar.scroll,
                                self.native_sidebar_side_insets(appearance.scale).right,
                                LIST_ROW_END_ROOM * appearance.scale,
                            )
                            .id("native-sidebar-scrollbar"),
                        )
                        .when_some(
                            content.machine_notice.as_ref().filter(|_| classic),
                            |list, notice| {
                                list.child(self.render_native_sidebar_machine_notice(
                                    notice,
                                    &appearance,
                                    cx,
                                ))
                            },
                        ),
                    ), &appearance, cx)
                    })
                    // Sidebar toasts and pending actions floating above the bottom of the sidebar
                    // (toasts.rs, pending_actions.rs).
                    .children(self.render_native_sidebar_bottom_overlays(&appearance, cx)),
            )
            /*
            The bottom (the usage strip) is one footer
            child on purpose, and always there: `on_children_prepainted` above measures the
            sidebar from its fourth child, so parts that come and go must not shift that index.
            */
            .child(if custom_sidebar_page.is_some() {
                div().h_0().w_full().into_any_element()
            } else {
                self.render_native_sidebar_bottom(&appearance, pinned_usage_meters, window, cx)
            })
            .child(
                gpui::canvas(
                    |bounds, window, _| window.insert_hitbox(bounds, gpui::HitboxBehavior::Normal),
                    move |bounds, hitbox, window, cx| {
                        track_pointer_presence(presence_view, hitbox, window);
                        header_hover.track(header_view, window);
                        hint_rows.settle(list_scroll.bounds(), window, cx);
                        wheel_view.update(cx, |app, _| app.aim_native_sidebar_drag_again(window));
                        let view = wheel_view.clone();
                        window.on_mouse_event(move |event: &gpui::MouseMoveEvent, phase, _, cx| {
                            if phase == gpui::DispatchPhase::Capture && cx.has_active_drag() {
                                view.update(cx, |app, cx| {
                                    app.note_drag_over_native_sidebar(event.position, cx)
                                });
                            }
                        });
                        let view = wheel_view.clone();
                        window.on_mouse_event(
                            move |event: &gpui::ScrollEvent, phase, window, cx| {
                                if phase == gpui::DispatchPhase::Capture
                                    && bounds.contains(&event.position)
                                {
                                    view.update(cx, |app, cx| {
                                        app.handle_native_space_wheel(event, window, cx)
                                    });
                                }
                            },
                        );
                        // A Space drag follows the pointer anywhere in the window until the button comes up.
                        if grabbing {
                            window.set_window_cursor_style(gpui::CursorStyle::ClosedHand);
                        }
                        let view = wheel_view.clone();
                        window.on_mouse_event(move |event: &gpui::MouseMoveEvent, phase, _, cx| {
                            if phase == gpui::DispatchPhase::Capture {
                                view.update(cx, |app, cx| {
                                    app.move_native_space_mouse_drag(event, cx)
                                });
                            }
                        });
                        let view = wheel_view.clone();
                        window.on_mouse_event(move |event: &gpui::MouseUpEvent, phase, _, cx| {
                            if phase == gpui::DispatchPhase::Capture
                                && event.button == gpui::MouseButton::Left
                            {
                                view.update(cx, |app, cx| app.end_native_space_mouse_drag(cx));
                            }
                        });
                    },
                )
                .absolute()
                .inset_0(),
            )
            .children(
                list_classic
                    .then(|| self.render_native_sticky_project(&content, &appearance, window, cx))
                    .flatten(),
            )
            .when(custom_sidebar_page.is_none(), |sidebar| {
                sidebar.children(self.render_native_sidebar_usage_peek(
                    &appearance,
                    peek_usage_meters,
                    window,
                    cx,
                ))
            })
            .children(self.render_native_sidebar_menu(window, cx))
            // The floating links card, where a build draws it in the page (the desktop's is a window).
            .children(self.render_session_links_page_card(cx))
            // The Main Hub card, where a build draws it in the page (the desktop's is a window).
            .children(self.render_main_hub_page_card(window, cx))
            // A merged PR's Clean up / Keep popup, where a build draws it in the page (the
            // desktop's is a window, work_chips.rs).
            .children(self.render_merged_pr_page_popup(cx))
            // Where the Focus Sidebar hotkey's entry holds the keyboard while it waits for its row:
            // no size, so no click ever focuses it. Last, so the children the bounds above count
            // keep their places.
            .child(div().absolute().size_0().track_focus(&entry_handle))
            .into_any_element()
    }
}

/// CDXC:Sidebar 2026-09-19 WHY:
/// GPUI `on_hover` reports "not hovered" while a mouse button is held, so a click that moved by a pixel marked the pointer as outside the sidebar and cleared the hovered card mid-click; its X vanished and the release landed on the card.
/// Presence follows the hit test alone and still goes false during a drag and when the pointer leaves the window.
fn track_pointer_presence(
    view: gpui::Entity<GhostexGpuiApp>,
    hitbox: gpui::Hitbox,
    window: &mut gpui::Window,
) {
    let set_inside = move |inside: bool, cx: &mut gpui::App| {
        view.update(cx, |app, cx| {
            if inside {
                app.native_sidebar.pointer_moved_at = Some(web_time::Instant::now());
            }
            if app.native_sidebar.pointer_inside == inside {
                return;
            }
            app.native_sidebar.pointer_inside = inside;
            if !inside {
                app.native_sidebar.hovered_collection = None;
                app.native_sidebar.hovered_group = None;
                app.native_sidebar.hovered_session = None;
                app.native_sidebar.hovered_section = None;
            }
            cx.notify();
        })
    };
    let set_outside = set_inside.clone();
    let set_scrolled = set_inside.clone();
    let scrolled = hitbox.clone();
    window.on_mouse_event(move |_: &gpui::ScrollWheelEvent, phase, window, cx| {
        if phase == gpui::DispatchPhase::Capture && scrolled.is_hovered(window) {
            set_scrolled(!cx.has_active_drag(), cx);
        }
    });
    window.on_mouse_event(move |_: &gpui::MouseMoveEvent, phase, window, cx| {
        if phase == gpui::DispatchPhase::Bubble {
            set_inside(!cx.has_active_drag() && hitbox.is_hovered(window), cx);
        }
    });
    window.on_mouse_event(move |_: &gpui::MouseExitEvent, phase, _, cx| {
        if phase == gpui::DispatchPhase::Bubble {
            set_outside(false, cx);
        }
    });
}

/// How much of a list row's right end the scrollbar may take the pointer in, before the zoom: less
/// than the 6pt every row keeps empty there.
const LIST_ROW_END_ROOM: f32 = 4.0;

/// The list's own padding, in window points: the sidebar's side insets less how far its rows' boxes
/// already sit in from the list's edges through their own margins. A project header (its block's
/// 18pt less the 15pt it reaches back over its chevron) and the classic list's other top-level
/// rows sit 3pt in on the left and 8pt in on the right (the block's 5pt and their own 3pt);
/// the Unified sidebar's rows 3pt in on both sides. The right one goes below zero docked beside
/// the work area card (`native_sidebar_right_gutter`).
///
/// CDXC:Sidebar 2026-12-27 DECISION:
/// User: "all the session cards have 18px from the right margin and 11 from the left should be 11 from both sides pls" (at 110% zoom; 10 before it). The rows no longer stay out of the scrollbar's 12pt strip, which held them 18pt from the work area card: the resting bar lies in the margin, and near the pointer it widens over at most the rows' empty right end (`LIST_ROW_END_ROOM`), never over a dot or a time.
pub(super) fn native_sidebar_list_insets(
    insets: super::navigation::SidebarSideInsets,
    classic: bool,
    scale: f32,
) -> super::navigation::SidebarSideInsets {
    let row_left = 3.0 * scale;
    let row_right = if classic { 8.0 } else { 3.0 } * scale;
    super::navigation::SidebarSideInsets {
        left: insets.left - row_left,
        right: insets.right - row_right,
    }
}
