use super::drag::SidebarDropTarget;
use super::drag_source::SidebarDragSource;
use super::drop_lines::LineRow;
use super::{
    appearance::SidebarAppearance,
    model::{NativeSidebarCollection, NativeSidebarSnapshot},
};
use crate::{GhostexGpuiApp, app::helpers::*};
use gpui::prelude::FluentBuilder;
use gpui::{
    AnyElement, FontWeight, InteractiveElement, IntoElement, MouseButton, ParentElement,
    StatefulInteractiveElement, Styled, div, px, rgb,
};
use gpui_component::{
    ElementExt as _, h_flex,
    input::{Escape, Input},
    v_flex,
};
use serde_json::json;

impl GhostexGpuiApp {
    /// CDXC:Projects 2026-09-19 DECISION:
    /// User: keep only the Branched rail look for project groups and default everyone to it (the Quiet and Header rail options are gone); the group header shows no chevron, and double-clicking it no longer renames it (Rename stays in its context menu).
    pub(crate) fn render_native_collection(
        &self,
        collection: &NativeSidebarCollection,
        snapshot: &NativeSidebarSnapshot,
        appearance: &SidebarAppearance,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        let id = collection.collection_id.clone();
        let hovered = self.native_sidebar.hovered_collection.as_ref() == Some(&id);
        let hover_id = id.clone();
        // Drawn on the collection's whole block: a row dropped after an open collection lands
        // after the projects inside it.
        let drop_inside = self
            .native_sidebar
            .drop_command
            .as_ref()
            .is_some_and(|command| command["collectionId"] == id);
        let drop_id = id.clone();
        let bulk_id = id.clone();
        let menu = collection.menu.clone();
        let scale = appearance.scale;
        let color = u32::from_str_radix(collection.color.trim_start_matches('#'), 16)
            .map(rgb)
            .map(gpui::Hsla::from)
            .unwrap_or(appearance.muted);
        let dragged = super::drag::SidebarDrag {
            kind: "collection",
            preview: super::drag::SidebarDragPreview::Row(super::row_drag::RowDragPreview {
                identity: super::row_drag::RowDragIdentity::Collection {
                    color,
                    background: color.opacity(0.18),
                },
                appearance: appearance.clone(),
                width: px(0.0),
                pointer_x: px(0.0),
                count: 0,
            }),
            id: id.clone(),
            title: collection.title.clone(),
            scale: appearance.scale,
            refused: Default::default(),
            hint: Default::default(),
            panes_only: false,
            selection: Default::default(),
        };
        let rail_width = 2.0;
        let active = collection.collapsed && collection.contains_active_session;
        let name = match self
            .native_sidebar
            .name_editor
            .as_ref()
            .filter(|editor| editor.kind == "collection" && editor.id == id)
        {
            Some(editor) => div()
                .flex_1()
                .min_w_0()
                // The field's own right-click menu opens, not the row's (window/text_field_menu.rs).
                .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                .on_action(cx.listener(|app, _: &Escape, _, cx| {
                    cx.stop_propagation();
                    app.finish_native_sidebar_rename(false, cx);
                }))
                .child(Input::new(&editor.input).h(px(24.0 * scale)))
                .into_any_element(),
            None => div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_size(px(15.55 * scale))
                .font_weight(FontWeight::LIGHT)
                .child(crate::app::screenshot_mode::masked_string(
                    collection.title.clone(),
                ))
                .into_any_element(),
        };
        let owner = super::menus::MenuOwner::default();
        let menu_owner = owner.clone();
        let (view, header_id) = (cx.weak_entity(), id.clone());
        v_flex().relative().when(self.native_sidebar.is_dragging("collection", &id), |row| row.opacity(0.28)).flex_shrink_0().ml(px(3.0 * scale)).mr(px(5.0 * scale)).mb(px(10.0 * scale)).pb(px(5.0 * scale)).pl(px((rail_width + 10.0) * scale))
            .child(div().absolute().left_0().top_0().bottom(px(5.0 * scale)).w(px(rail_width * scale)).bg(color.opacity(0.18)))
            .when(cx.has_active_drag(), |column| column.child(self.native_sidebar.drop_lines.note(LineRow::Block("collection", id.clone()), scale, 0.0, 0.0)))
            .child(h_flex().id(format!("native-collection-{id}")).role(gpui::Role::TreeItem).aria_label(collection.title.clone()).aria_expanded(!collection.collapsed).relative().ml(px(-10.0 * scale)).mr(px(3.0 * scale)).h(px(30.0 * scale)).pl(px(8.0 * scale)).pr(px(8.0 * scale)).gap(px(5.0 * scale))
                .on_prepaint(super::menus::record_menu_owner(&owner))
                // It stands for the projects folded into it.
                .on_prepaint(move |bounds, window, cx| {
                    let _ = view.update(cx, |app, cx| app.reveal_lane_header(&header_id, &header_id, bounds, scale, window, cx));
                })
                .bg(color.opacity(0.18))
                .hover(|row| row.bg(color.opacity(0.22)))
                .when(active, |row| row.bg(appearance.selected).rounded(px(super::appearance::SIDEBAR_ROW_RADIUS * scale)).child(super::decorations::selected_outline(appearance)))
                .when(drop_inside, |row| row.bg(color.opacity(0.28)))
                .child(name)
                .when(collection.collapsed && collection.working_count > 0, |row| row.child(div().text_size(px(11.0 * scale)).text_color(rgb(super::status::WORKING_COLOR)).child(collection.working_count.to_string())))
                .when(collection.collapsed && collection.attention_count > 0, |row| row.child(div().text_size(px(11.0 * scale)).text_color(rgb(0x95d7f6)).child(collection.attention_count.to_string())))
                .when(collection.collapsed && collection.question_count > 0, |row| row.child(div().text_size(px(11.0 * scale)).text_color(rgb(super::status::QUESTION_COLOR)).child(collection.question_count.to_string())))
                .when(collection.collapsed && collection.approval_count > 0, |row| row.child(div().text_size(px(11.0 * scale)).text_color(rgb(super::status::APPROVAL_COLOR)).child(collection.approval_count.to_string())))
                .when(collection.collapsed && collection.working_count == 0 && collection.background_work_count > 0, |row| row.child(div().text_size(px(11.0 * scale)).text_color(super::status::background_work_color()).child(collection.background_work_count.to_string())))
                .when(collection.collapsed && collection.working_count == 0 && collection.attention_count == 0 && collection.question_count == 0 && collection.approval_count == 0 && collection.awake_count > 0, |row| row.child(div().text_size(px(11.0 * scale)).child(collection.awake_count.to_string())))
                .when(!collection.collapsed && hovered, |row| row.child(div().id(format!("native-collection-bulk-{id}")).role(gpui::Role::Button).aria_label("Collection actions").size(px(22.0 * scale)).flex().items_center().justify_center().child(titlebar_svg_icon("titlebar/arrows-diagonal.svg", 14.0 * scale, appearance.muted))
                    .on_click(cx.listener(move |app, _, _, cx| { cx.stop_propagation(); app.dispatch_native_sidebar_ui(json!({ "type": "collectionAction", "collectionId": bulk_id, "action": "toggleProjects" }), cx); }))))
                .on_hover(cx.listener(move |app, hovered, _, cx| {
                    if *hovered { app.native_sidebar.hovered_collection = Some(hover_id.clone()); }
                    else if app.native_sidebar.hovered_collection.as_ref() == Some(&hover_id) { app.native_sidebar.hovered_collection = None; }
                    cx.notify();
                }))
                .sidebar_drag_source(dragged, cx)
.sidebar_drop_target("collection", drop_id, None, cx)
                .on_mouse_down(MouseButton::Right, move |event, window, cx| { cx.stop_propagation(); Self::show_native_sidebar_context_menu(&menu, menu_owner.get(), event.position, scale, window, cx); })
                .on_click(cx.listener(move |app, _, _, cx| { cx.stop_propagation(); app.dispatch_native_sidebar_ui(json!({ "type": "collectionAction", "collectionId": id, "action": "toggle" }), cx); }))
                .map(|row| self.sidebar_focus_stop(row, format!("collection:{}", collection.collection_id), super::focus_order::SidebarStopPlace::List, appearance, cx)))
            .when(self.native_sidebar.disclosures.present(&format!("collection:{}", collection.collection_id), collection.collapsed), |column| {
                let session_groups = super::session_group_tree::SessionGroupTree::new(snapshot);
                let content = v_flex().w_full().pt(px(5.0 * scale)).pl(px(8.0 * scale))
                    .children(collection.group_ids.iter().filter_map(|id| snapshot.groups.iter().find(|group| &group.group_id == id)).filter(|group| !session_groups.nests(group)).map(|group| div().mb(px(if group.collapsed { 5.0 } else { 7.0 } * scale)).child(self.render_native_sidebar_group(group, session_groups.children(&group.group_id), &snapshot.hud, appearance, cx))));
                column.child(self.render_native_disclosure(format!("collection:{}", collection.collection_id), content.into_any_element(), cx))
            })
            .child(super::drag::block_gap(super::drag::COLLECTION_GAP, &collection.collection_id, 10.0, scale, cx))
            .into_any_element()
    }
}
