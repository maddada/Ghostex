use super::drag::SidebarDrag;
use super::drag::SidebarDropTarget;
use super::drag_source::SidebarDragSource;
use ghostex_gx_core::SpaceSleepScope;
use gpui::prelude::FluentBuilder;
use gpui::{
    AnyElement, InteractiveElement, IntoElement, MouseButton, ParentElement,
    StatefulInteractiveElement, Styled, div, px, rgb,
};
use gpui_component::tooltip::ManagedTooltipExt as _;
use gpui_component::{ElementExt as _, h_flex, v_flex};
use serde_json::json;

use super::{
    appearance::SidebarAppearance,
    model::{NativeSidebarSnapshot, NativeSidebarSpace},
};
use crate::GhostexGpuiApp;
use crate::app::helpers::*;

/// The fill and outline of a selected Space-row tile.
///
/// CDXC:Spaces 2026-09-21 DECISION:
/// User: the selected Space's grey box looked bad in light mode, make it nicer. In light mode it is
/// a raised white tile (white fill, hairline outline, small shadow); dark mode keeps its translucent
/// fill.
///
/// CDXC:DesignSystem 2026-12-09 DECISION: User picked "Borders: one look for picked, filled and
/// boxed?" on the UI consistency page ("Sidebar top: New session is filled, the three under it are
/// outlined → fill, no border"): the Space, workspace and computer tiles take New session's fill
/// (`usage_card_fills`) and no outline; a picked tile shows only its stronger fill.
pub(super) fn space_tile_selected_colors(
    appearance: &SidebarAppearance,
) -> (gpui::Hsla, gpui::Hsla) {
    if appearance.light {
        (
            appearance.selected,
            appearance.selected_outline.opacity(0.14 / 0.12),
        )
    } else {
        (
            appearance.foreground.opacity(0.12),
            appearance.foreground.opacity(0.16),
        )
    }
}

/// The room between two rows at the top of the sidebar, and between the last of them and the list,
/// before the zoom (CDXC:Sidebar 2026-11-11 DECISION in navigation.rs: even spacing).
pub(crate) const SIDEBAR_TOP_ROW_GAP: f32 = 8.0;
/// The gap between the New session row and the Inbox row, which read as one pair.
pub(crate) const SIDEBAR_INBOX_ROW_GAP: f32 = 4.0;
pub(crate) const SIDEBAR_TOP_LIST_GAP: f32 = 10.0;
/// How narrow a computer tile or a Space tile may get while the two share the row, before the zoom.
pub(crate) const SHARED_ROW_TILE_MIN: f32 = 24.0;
/// How much lower the Spaces row sits with the rail on, before the zoom.
///
/// CDXC:Sidebar 2026-11-21 DECISION:
/// User (rail): "pls shift the spaces by 4px down". With the rail on, the room above the Spaces row (the computers and the Spaces) is `SIDEBAR_TOP_ROW_GAP` and 4 more, in the Project sidebar and the Unified header alike, and what is under the row moves down with it, so its room to the list stays even.
const RAIL_SPACE_ROW_DROP: f32 = 4.0;

impl GhostexGpuiApp {
    /// The room above the Spaces row, before the zoom (`RAIL_SPACE_ROW_DROP`).
    pub(crate) fn native_sidebar_space_row_gap(&self) -> f32 {
        SIDEBAR_TOP_ROW_GAP + RAIL_SPACE_ROW_DROP
    }

    pub(crate) fn render_native_sidebar_selectors(
        &self,
        snapshot: &NativeSidebarSnapshot,
        appearance: &SidebarAppearance,
        window: &gpui::Window,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        let scale = appearance.scale;
        // The New session row sits right under the top row (new_session_row.rs); the computers and
        // the Spaces share the row that follows, `SIDEBAR_TOP_ROW_GAP` below it, and the list
        // starts `SIDEBAR_TOP_LIST_GAP` below the last.
        // Spaces sort projects, so the GBots space, which lists no projects, has no Spaces row.
        let switch_row = (!snapshot.gbots_mode)
            .then(|| self.render_native_sidebar_space_row(snapshot, appearance, true, cx))
            .flatten();
        let gap = |height: f32| div().h(px(height * scale)).flex_shrink_0();
        let row_gap = self.native_sidebar_space_row_gap();
        v_flex()
            .w_full()
            .flex_shrink_0()
            .when(
                super::new_session_row::new_session_button_shown(&snapshot.hud),
                |column| {
                    column
                        .child(self.render_native_sidebar_new_session_row(appearance, window, cx))
                        .child(gap(SIDEBAR_INBOX_ROW_GAP))
                },
            )
            .child(self.render_native_sidebar_inbox_row(appearance, cx))
            .children(
                switch_row
                    .into_iter()
                    .flat_map(|row| [gap(row_gap).into_any_element(), row]),
            )
            .children(self.render_space_panel_here(appearance, window, cx))
            .child(gap(SIDEBAR_TOP_LIST_GAP))
            .children(self.render_native_sidebar_chief(snapshot, appearance, false, cx))
            .into_any_element()
    }

    /// What the picked Space holds, hanging from the Space row (flow/space_panel_view.rs).
    pub(super) fn render_space_panel_here(
        &self,
        _appearance: &SidebarAppearance,
        _window: &gpui::Window,
        _cx: &mut gpui::Context<Self>,
    ) -> Option<gpui::Div> {
        #[cfg(not(ghostex_web))]
        if let Some(panel) = self.render_flow_space_panel(_appearance, _window, _cx) {
            return Some(div().relative().child(panel));
        }
        None
    }

    /// The row of the computers (with more than this one, `with_machines`) and the selected
    /// machine's Spaces, or `None` when it has neither. The Unified header draws it too, without the
    /// computers, which its filter lists (machines.rs).
    pub(crate) fn render_native_sidebar_space_row(
        &self,
        snapshot: &NativeSidebarSnapshot,
        appearance: &SidebarAppearance,
        with_machines: bool,
        cx: &mut gpui::Context<Self>,
    ) -> Option<AnyElement> {
        let scale = appearance.scale;
        let insets = self.native_sidebar_side_insets(scale);
        let row_room = (self.sidebar_width - insets.left - insets.right) / scale;
        let machines = if with_machines && snapshot.machines.len() > 1 {
            snapshot.machines.len()
        } else {
            0
        };
        // The workspace tile leads the Spaces, after the computers (workspace_tile.rs).
        let workspace_tile = self.render_native_sidebar_workspace_tile(appearance, cx);
        let has_workspace_tile = workspace_tile.is_some();
        let workspace_room = if has_workspace_tile {
            super::workspace_tile::WORKSPACE_TILE_ROOM
        } else {
            0.0
        };
        if !snapshot.spaces_enabled {
            if machines == 0 && !has_workspace_tile {
                return None;
            }
            // The computers and the workspace tile alone: the computers fold only when even their
            // tiles do not fit.
            let folded = machines as f32 * 32.0 - 4.0 > row_room - workspace_room;
            let computers = if machines > 0 {
                self.render_native_machine_icons(snapshot, appearance, folded, cx)
            } else {
                Vec::new()
            };
            return Some(
                h_flex()
                    .id("native-sidebar-machine-row")
                    .w_full()
                    .h(px(28.0 * scale))
                    .pl(px(insets.left))
                    .pr(px(insets.right))
                    .gap(px(4.0 * scale))
                    .children(computers)
                    .when(machines > 0 && has_workspace_tile, |row| {
                        row.child(
                            div()
                                .flex_shrink_0()
                                .w(px(1.0))
                                .h(px(16.0 * scale))
                                .bg(appearance.foreground.opacity(0.12)),
                        )
                    })
                    .children(workspace_tile)
                    .into_any_element(),
            );
        }
        // A Space tile is at least 28 wide with a 4 gap; the tiles then share the row's whole width.
        let user_spaces: Vec<_> = snapshot
            .spaces
            .iter()
            .filter(|space| {
                space.id != "other"
                    && space.id != ghostex_gx_core::HOME_SPACE_ID
                    && space.id != ghostex_gx_core::ACTIVE_SPACE_ID
            })
            .collect();
        // Home and then the Active projects star lead the Spaces. Home never folds into More, the
        // star only in a row with no room left (space_row_fit.rs; gx-core home_space.rs,
        // active_projects.rs).
        let mut first: Vec<_> = [
            ghostex_gx_core::HOME_SPACE_ID,
            ghostex_gx_core::ACTIVE_SPACE_ID,
        ]
        .into_iter()
        .filter_map(|id| snapshot.spaces.iter().find(|space| space.id == id))
        .collect();
        // The computers come first (machines.rs). Sharing the row, the computer tiles and the Space
        // tiles may narrow from 28 to `SHARED_ROW_TILE_MIN`; the computers fold into one button
        // only when every Space and Other still cannot fit beside them at that, and after that the
        // Spaces fold into More as before. Create space, shown while there is no Space, counts as
        // about 110.
        //
        // CDXC:RemoteMachines 2026-11-11 WHY:
        // At the user's 220pt sidebar two computers and five Spaces need 225pt at 28 each but the row has 204, so the 28 minimum folded the computers into one button there, which read as folding with room to spare. At 24 the row holds them all from about 213pt wide; a 16pt icon still has 4pt either side.
        let tile_min = if machines > 0 {
            SHARED_ROW_TILE_MIN
        } else {
            28.0
        };
        let pitch_min = tile_min + 4.0;
        let first_room = first.len() as f32 * pitch_min;
        let computers_room = |shown: usize| {
            if machines == 0 {
                0.0
            } else {
                super::machines::machine_icons_room(shown) - shown as f32 * (28.0 - tile_min)
            }
        };
        // Another workspace's Spaces this window shows too sit among its own in one stored order,
        // with no line between them (CDXC:Workspaces 2026-11-26 in gx-protocol side_state.rs); with
        // none of the window's own, Create space keeps only its plus in front of them. With nothing
        // joined the room is 0 and the row is laid out as before.
        let create_plus = !user_spaces.is_empty()
            && user_spaces
                .iter()
                .all(|space| space.joined_workspace.is_some());
        let plus_room = if create_plus { 28.0 + 4.0 } else { 0.0 };
        let spaces_need = if user_spaces.is_empty() {
            110.0 + 4.0 + tile_min
        } else {
            (user_spaces.len() + 1) as f32 * pitch_min - 4.0 + plus_room
        } + first_room;
        let folded =
            machines > 0 && row_room - computers_room(machines) - workspace_room < spaces_need;
        // Folded into one button they keep its full width (machines.rs); only the tiles narrow.
        let leading = workspace_room
            + if folded {
                super::machines::machine_icons_room(1)
            } else {
                computers_room(machines)
            };
        let capacity = ((row_room + 4.0 - leading - plus_room - first_room) / pitch_min)
            .floor()
            .max(2.0) as usize;
        let overflow = user_spaces.len() + 1 > capacity;
        let row_cut = if overflow {
            capacity - 2
        } else {
            user_spaces.len()
        };
        let mut visible: Vec<_> = user_spaces.iter().copied().take(row_cut).collect();
        if let Some(selected) = user_spaces.iter().find(|space| space.selected)
            && !visible.iter().any(|space| space.id == selected.id)
            && overflow
        {
            visible.pop();
            visible.push(selected);
        }
        let other = snapshot.spaces.iter().find(|space| space.id == "other");
        // The picked Space's tile comes on top of a cut that already holds none, and Home, the
        // star and Other on top of any, so a tight row checks what it really holds.
        let (tiles, tile_min) = super::space_row_fit::SpaceRowTiles {
            star: first
                .iter()
                .any(|space| space.id == ghostex_gx_core::ACTIVE_SPACE_ID),
            spaces: visible.len(),
            create: user_spaces.is_empty(),
            plus: create_plus,
            other: other.is_some(),
            more: overflow,
        }
        .fit(
            row_room - leading,
            tile_min,
            snapshot
                .spaces
                .iter()
                .find(|space| space.selected)
                .map(|space| space.id.as_str()),
        );
        let pitch_min = tile_min + 4.0;
        let plus_room = if tiles.plus { plus_room } else { 0.0 };
        visible.truncate(tiles.spaces);
        let folded_star = (!tiles.star)
            .then(|| {
                first
                    .iter()
                    .position(|space| space.id == ghostex_gx_core::ACTIVE_SPACE_ID)
            })
            .flatten()
            .map(|index| first.remove(index).clone());
        let folded_other = other.filter(|_| !tiles.other).cloned();
        // Every shown Space drags among all the others, a joined workspace's too (CDXC:Workspaces
        // 2026-11-26 in gx-protocol side_state.rs).
        let visible_ids: Vec<String> = visible.iter().map(|space| space.id.clone()).collect();
        let light = appearance.light;
        // CDXC:Spaces 2026-12-09 DECISION: User: "when I open the dropdown with other spaces, instead of my current page disappearing, I want it to be still there in the dropdown but highlighted", then "show the current space in the menu with a tick plus a tinted row, not tick only." The More menu keeps every Space past the row's cut in its own order, the selected one too, even though its tile is also pulled into the row. That row is `checked` (the tick, like the Computers menu's current computer) and `current` (resting on the menu's own hover fill, menus.rs). Picking it only closes the menu (`select_native_space`, space_gesture.rs).
        // The star and Other lead and end them when they folded too, as in the row.
        let hidden: Vec<_> = folded_star
            .into_iter()
            .chain(
                user_spaces
                    .iter()
                    .enumerate()
                    .filter(|(index, space)| {
                        *index >= row_cut || !visible.iter().any(|item| item.id == space.id)
                    })
                    .map(|(_, space)| (*space).clone()),
            )
            .chain(folded_other)
            .collect();
        let more_owner = super::menus::MenuOwner::default();
        // From one tile's start to the next's, which a dropped Space reads to find its place: the
        // tiles that stretch (the shown Spaces, Other and the More tile) share what the Create
        // button and the Bots slot leave of the row.
        let shared = row_room - leading - plus_room + 4.0;
        let pitch = (shared / tiles.stretched() as f32).max(pitch_min);
        let spaces_leading = leading + first.len() as f32 * pitch + plus_room;
        let computers = if machines > 0 {
            self.render_native_machine_icons(snapshot, appearance, folded, cx)
        } else {
            Vec::new()
        };
        // CDXC:Spaces 2026-10-11 DECISION: User: Create a space fits its content, and the Spaces row has no background behind it (a left-aligned row in a rounded track was tried and removed the same day). The workspace tile left the row for the sidebar's bottom bar (workspace_tile.rs); it came back as the row's first tile on 2026-11-20 (Q4296 F).
        // CDXC:Spaces 2026-11-11 DECISION: User (sidebar top page, Q2424 C): the Spaces stretch across their row: the tiles share its full width evenly between the same 8pt edges as New session, so both edges line up with the rows above (10pt since 2026-11-20, `SIDEBAR_SIDE_INSET` in navigation.rs). The Bots slot keeps its size. This supersedes the centred row of 2026-09-21 and 2026-10-11.
        let radius = super::navigation::SIDEBAR_TOP_ROW_BUTTON_RADIUS;
        Some(
            h_flex().id("native-sidebar-space-track").sidebar_drop_target("space-row", String::new(), None, cx).w_full().h(px(28.0 * scale)).pl(px(insets.left)).pr(px(insets.right)).gap(px(4.0 * scale))
                .children(computers)
                .when(machines > 0, |row| row.child(div().flex_shrink_0().w(px(1.0)).h(px(16.0 * scale)).bg(appearance.foreground.opacity(0.12))))
                .children(workspace_tile)
                .when(has_workspace_tile, |row| row.child(div().flex_shrink_0().w(px(1.0)).h(px(16.0 * scale)).bg(appearance.foreground.opacity(0.12))))
                .children(first.into_iter().map(|space| self.render_native_sidebar_space(space, &visible_ids, (pitch, leading, tile_min), appearance, cx)))
                // Words give way first: on a narrow row Create space keeps its plus and loses its label.
                .when(tiles.create, |row| row.child(h_flex().id("native-sidebar-create-space").role(gpui::Role::Button).aria_label("Create space").flex_shrink(1.0).min_w(px(tile_min.min(28.0) * scale)).overflow_hidden().h(px(28.0 * scale)).px(px(10.0 * scale)).gap(px(6.0 * scale)).rounded(px(radius * scale)).border_1().border_color(appearance.muted.opacity(0.25)).text_size(px(12.0 * scale))
                    .text_color(appearance.chrome_label).child(div().flex_shrink_0().child(titlebar_svg_icon("titlebar/plus.svg", 14.0 * scale, appearance.chrome_icon))).child(div().min_w_0().whitespace_nowrap().overflow_hidden().child(ghostex_i18n::tr("Create space")))
                    .on_click(cx.listener(|app, _, _, cx| { cx.stop_propagation(); app.dispatch_native_sidebar_ui(json!({"type": "editSpace"}), cx); }))
                    .map(|button| self.sidebar_focus_stop(button, "space:create", super::focus_order::SidebarStopPlace::Fixed, appearance, cx))))
                // Create space as its plus alone, while every Space in the row is another workspace's.
                .when(tiles.plus, |row| row.child(div().id("native-sidebar-create-space").role(gpui::Role::Button).aria_label("Create space").flex_shrink_0().w(px(28.0 * scale)).h(px(28.0 * scale)).flex().items_center().justify_center().rounded(px(radius * scale)).border_1().border_color(appearance.muted.opacity(0.25)).cursor_pointer().hover(|row| row.bg(appearance.hover))
                    .child(titlebar_svg_icon("titlebar/plus.svg", 14.0 * scale, appearance.chrome_icon))
                    .on_click(cx.listener(|app, _, _, cx| { cx.stop_propagation(); app.dispatch_native_sidebar_ui(json!({"type": "editSpace"}), cx); }))
                    .map(|button| self.sidebar_focus_stop(button, "space:create", super::focus_order::SidebarStopPlace::Fixed, appearance, cx))))
                // A dragged Space finds its place after the first tiles too.
                .children(visible.into_iter().chain(other.filter(|_| tiles.other)).map(|space| self.render_native_sidebar_space(space, &visible_ids, (pitch, spaces_leading, tile_min), appearance, cx)))
                .when(tiles.more, |row| row.child(div().id("native-sidebar-more-spaces").on_prepaint(super::menus::record_menu_owner(&more_owner)).role(gpui::Role::Button).aria_label("More spaces").h(px(28.0 * scale)).flex_1().min_w(px(tile_min * scale)).flex().items_center().justify_center().rounded(px(radius * scale)).hover(|row| row.bg(appearance.hover))
                    .child(titlebar_svg_icon("titlebar/dots.svg", 16.0 * scale, appearance.chrome_icon))
                    .on_click(cx.listener(move |_, event: &gpui::ClickEvent, window, cx| {
                        // CDXC:Spaces 2026-09-20 DECISION: User: the More menu lists the overflowing Spaces first and puts New Space last, under a separator.
                        let mut items: Vec<_> = hidden.iter().map(|space| super::space_row_fit::more_menu_row(space, light)).collect();
                        if !items.is_empty() { items.push(json!({"separator": true})); }
                        items.push(json!({"label": "New Space", "icon": "plus", "command": {"type": "editSpace"}}));
                        Self::show_native_sidebar_menu_hung(&json!(items), more_owner.get(), more_owner.get(), Some(("more-spaces".to_owned(), super::menus::press_position(event))), event.position(), scale, window, cx);
                    }))
                    .map(|button| self.sidebar_focus_stop(button, "space:more", super::focus_order::SidebarStopPlace::Fixed, appearance, cx))))
            .into_any_element(),
        )
    }

    /// What a tile's dot counts, and whether the open session is in it.
    pub(super) fn native_space_tile_state(
        &self,
        space: &NativeSidebarSpace,
    ) -> (super::status::TileCounts, bool) {
        (space.tile_counts(), space.contains_active_session)
    }

    fn render_native_sidebar_space(
        &self,
        space: &NativeSidebarSpace,
        visible_ids: &[String],
        (pitch, leading, tile_min): (f32, f32, f32),
        appearance: &SidebarAppearance,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        let id = space.id.clone();
        let menu_id = id.clone();
        let drag_id = id.clone();
        // The Active projects star: no drag, no project drops, its own menu (active_projects.rs).
        let is_star = id == ghostex_gx_core::ACTIVE_SPACE_ID;
        // Home stays first, and a chat can be held over it (gx-core home_space.rs).
        let is_home = id == ghostex_gx_core::HOME_SPACE_ID;
        // A joined workspace's Space names its workspace on the hover card's second line (Q5012 A).
        let name = match &space.joined_workspace {
            Some((_, workspace)) => format!("{}\n{workspace} workspace", space.name),
            None => space.name.clone(),
        };
        let name = match (space.muted, space.muted_waiting) {
            (false, _) => name,
            (true, 0) => format!("{name}\nMuted"),
            (true, waiting) => format!("{name}\nMuted, {waiting} waiting"),
        };
        let scale = appearance.scale;
        let tooltip_span = self.native_sidebar_tooltip_span(scale);
        let display_color = crate::app::window::space_editor_modal::space_display_color(
            &space.color,
            appearance.light,
        );
        // The single Gray Space takes the header's icon grey; the other colours stay their own.
        let color = if crate::app::window::space_editor_modal::is_space_gray(&space.color) {
            appearance.chrome_icon
        } else {
            u32::from_str_radix(display_color.trim_start_matches('#'), 16)
                .map(rgb)
                .map(gpui::Hsla::from)
                .unwrap_or(appearance.foreground)
        };
        let (tile_counts, holds_active_session) = self.native_space_tile_state(space);
        let (selected_background, selected_outline) = space_tile_selected_colors(appearance);
        // The selected Space's tile takes its colour with the rest of the app (helpers/space_tint.rs).
        let selected_background = crate::app::helpers::space_tinted(
            selected_background,
            crate::app::helpers::SpaceTintPart::Accent,
        );
        // The tile's own fill behind its status dots, for their rings (a selected tile is `selected_background`, the one holding the active session `appearance.selected`).
        let dot_group = format!("native-space-dots-{id}");
        let dot_backdrop = super::status::DotBackdrop::new(
            appearance,
            if space.selected {
                Some(selected_background)
            } else if holds_active_session {
                Some(appearance.selected)
            } else {
                None
            },
            dot_group.clone(),
        );
        // The first project's icon, when that is what the tile shows.
        let project = space
            .logo
            .as_deref()
            .filter(|_| space.logo_is_project)
            .and_then(|picture| match self.gx_store_tile_of_picture(picture) {
                Some(tile) => Some(super::project_tile::ProjectMark::Tile(tile)),
                None => super::images::sidebar_image(picture)
                    .map(super::project_tile::ProjectMark::Picture),
            })
            .map(|mark| (mark, appearance.light));
        let dragged = SidebarDrag {
            kind: "space",
            id: id.clone(),
            title: space.name.clone(),
            scale,
            refused: Default::default(),
            hint: Default::default(),
            panes_only: false,
            selection: Default::default(),
            preview: super::drag::SidebarDragPreview::Space(super::space_drag::SpaceDragPreview {
                visible_ids: visible_ids.to_vec(),
                pitch,
                leading,
                icon: space.icon.clone(),
                logo: space.logo.clone(),
                project: project.clone(),
                color,
                background: if space.selected {
                    selected_background
                } else if holds_active_session {
                    appearance.selected
                } else {
                    appearance.foreground.opacity(0.08)
                },
                outline: if space.selected {
                    selected_outline
                } else if holds_active_session {
                    appearance.selected_outline
                } else {
                    appearance.foreground.opacity(0.08)
                },
                pointer_y: px(0.0),
            }),
        };
        let drop_position = self.native_sidebar_drop_position("targetSpaceId", &id);
        let has_status = tile_counts.has_status();
        let icon = super::space_drag::space_tile_mark(
            &space.icon,
            space.logo.as_deref(),
            project.as_ref(),
            color,
            if space.muted && super::muted::mute_look().dim {
                super::muted::MUTED_OPACITY
            } else if has_status {
                0.8
            } else {
                1.0
            },
            scale,
        );
        /*
        CDXC:Spaces 2026-09-21 DECISION:
        User: every Space's icon has a very light outline. A selected Space, or one holding the
        active session, keeps its stronger outline. (The row is no longer centred: CDXC:Spaces
        2026-11-11 DECISION above.)
        */
        let owner = super::menus::MenuOwner::default();
        let space_owner = owner.clone();
        v_flex()
            .id(format!("native-sidebar-space-{id}"))
            .group(dot_group)
            .on_prepaint(super::menus::record_menu_owner(&owner))
            .role(gpui::Role::Button)
            .aria_label(
                std::iter::once(format!("Space {}", name.replace('\n', ", ")))
                    .chain(tile_counts.tooltip_lines())
                    .collect::<Vec<_>>()
                    .join(", "),
            )
            .aria_selected(space.selected)
            .relative()
            .h(px(28.0 * scale))
            .flex_1()
            .min_w(px(tile_min * scale))
            .items_center()
            .justify_center()
            .rounded(px(super::navigation::SIDEBAR_TOP_ROW_BUTTON_RADIUS * scale))
            .bg(super::usage::usage_card_fills(appearance.light).rest)
            .cursor_pointer()
            // A hidden Space, drawn while Show Hidden is on (gx-core `SpaceView::hidden`).
            .when(space.hidden, |row| row.opacity(0.4))
            .when(space.muted && super::muted::mute_look().bell, |row| {
                row.child(
                    div()
                        .absolute()
                        .top(px(2.0 * scale))
                        .right(px(2.0 * scale))
                        .child(super::muted::crossed_bell(9.0 * scale, appearance.muted)),
                )
            })
            .when(self.native_sidebar.is_dragging("space", &id), |row| {
                row.opacity(0.3)
            })
            .when(holds_active_session && !space.selected, |row| {
                row.bg(appearance.selected)
            })
            .when(space.selected, |row| {
                row.bg(selected_background)
                    .when(appearance.light && !appearance.glass, |row| row.shadow_sm())
            })
            .hover(|row| row.bg(super::usage::usage_card_fills(appearance.light).hover))
            .when(self.native_sidebar_space_drop_target(&id), |row| {
                super::sections::section_drop_highlight(row, scale)
            })
            .child(icon)
            .children(
                drop_position.map(|position| super::space_drag::insertion_line(position, scale)),
            )
            // CDXC:Spaces 2026-09-22 DECISION: User: remove the numbers for now and match the dots exactly to the session card status dots. Since 2026-11-20 one dot, the most urgent (status.rs `TileCounts`); since 2026-11-21 a 4pt dot in the tile's top-right corner (status.rs `tile_status_dot`).
            .children(super::status::tile_status_dot(
                tile_counts,
                scale,
                dot_backdrop,
            ))
            .when(
                self.native_sidebar.pointer_inside
                    && self.native_sidebar.menu.is_none()
                    && !cx.has_active_drag(),
                |row| {
                    row.managed_discrete_tooltip_with_placement(
                        tooltip_span.placement(),
                        appearance.tooltip_delay,
                        move |window, cx| {
                            super::tooltips::sidebar_free_width_tooltip(
                                tile_counts.tooltip(&name),
                                tooltip_span,
                                scale,
                                window,
                                cx,
                            )
                        },
                    )
                },
            )
            .when(id != "other" && !is_star && !is_home, |row| {
                row.sidebar_drag_source(dragged, cx)
            })
            .when(!is_star, |row| {
                row.sidebar_drop_target("space", drag_id, None, cx)
            })
            .on_click(cx.listener(move |app, _, _, cx| {
                cx.stop_propagation();
                app.select_native_space(&id, cx);
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |app, event: &gpui::MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    let items = app.native_space_menu(&menu_id);
                    Self::show_native_sidebar_context_menu(
                        &items,
                        space_owner.get(),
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
                    format!("space:{}", space.id),
                    super::focus_order::SidebarStopPlace::Fixed,
                    appearance,
                    cx,
                )
            })
            .into_any_element()
    }
}

impl GhostexGpuiApp {
    /// A Space's right-click menu, which the Unified filter dropdown's Space rows open too.
    pub(crate) fn native_space_menu(&self, space_id: &str) -> serde_json::Value {
        if space_id == ghostex_gx_core::ACTIVE_SPACE_ID {
            return super::active_projects::active_projects_menu();
        }
        let mut items = Vec::new();
        // CDXC:Spaces 2026-09-22 DECISION: User: a Space icon's menu is two labelled groups: "Manage" at the top (Edit Space, New Space) and "Sleep" at the bottom, and the Sleep group shows only Sleep Inactive. This supersedes the same-day request for Sleep Space and Sleep Others on this menu. Sleep Inactive is the Space's idle sessions only. The Other button offers the same rows for the projects no Space claims.
        items.push(json!({"label": "Manage", "heading": true}));
        if space_id != "other" && space_id != ghostex_gx_core::HOME_SPACE_ID {
            items.push(json!({"label": "Edit Space", "icon": "pencil", "command": {"type": "editSpace", "spaceId": space_id}}));
        }
        #[cfg(not(ghostex_web))]
        if self.flow_space_has_panel(space_id) {
            items.push(json!({"label": "Accounts and connectors", "icon": "key", "command": {"type": "spaceHolds", "space": space_id}}));
        }
        items.push(json!({"label": "New Space", "icon": "plus", "command": {"type": "editSpace"}}));
        if let Some(muted) = self.gx_store_space_muted(space_id) {
            items.push(json!({
                "label": if muted { "Unmute Space" } else { "Mute Space" },
                "icon": if muted { "bell" } else { "bell-off" },
                "command": {"type": "setSpaceMuted", "spaceId": space_id, "muted": !muted},
            }));
        }
        // Another workspace's Space shown here hides from this row alone: Hide Here, or Unhide
        // Here (CDXC:Workspaces 2026-11-26 in gx_store/space_hide.rs), never Hide Space.
        if let Some(hidden) = self.gx_store_space_hidden_here(space_id) {
            items.push(json!({
                "label": if hidden { "Unhide Here" } else { "Hide Here" },
                "icon": if hidden { "eye" } else { "eye-off" },
                "command": {"type": "setSpaceHiddenHere", "spaceId": space_id, "hidden": !hidden},
            }));
        // Hide Space, or Unhide Space on a hidden one Show Hidden draws (gx_store/space_hide.rs).
        } else if let Some(hidden) = self.gx_store_space_hidden(space_id) {
            items.push(json!({
                "label": if hidden { "Unhide Space" } else { "Hide Space" },
                "icon": if hidden { "eye" } else { "eye-off" },
                "command": {"type": "setSpaceHidden", "spaceId": space_id, "hidden": !hidden},
            }));
        }
        items.push(json!({"separator": true}));
        items.push(json!({"label": "Sleep", "heading": true}));
        let plans = self.gx_store_space_sleep_plans(space_id);
        items.push(json!({"label": "Sleep Inactive", "icon": "moon", "disabled": !self.gx_store_space_sleep_has_work(plans.as_ref(), SpaceSleepScope::Inactive), "command": {"type": "sleepSpace", "spaceId": space_id, "scope": SpaceSleepScope::Inactive.as_str()}}));
        serde_json::Value::Array(items)
    }
}
