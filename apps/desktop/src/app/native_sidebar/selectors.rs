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

use super::space_drag::SpaceTabPlaces;
use super::space_tabs::*;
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
/// outlined → fill, no border"): a tile has no outline, and a picked one shows only its stronger fill. Since 2026-12-28 the Spaces row has tabs instead of tiles (space_tabs.rs); a dragged Space and the narrow column keep these fills.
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
/// before the zoom (CDXC:Spaces 2026-12-28 DECISION in space_tabs.rs).
pub(crate) const SIDEBAR_TOP_ROW_GAP: f32 = 8.0;
/// The room above the first row, under the window's own row.
pub(crate) const SIDEBAR_TOP_FIRST_GAP: f32 = 4.0;
/// The gap between the New session row and the Inbox row, which read as one pair.
pub(crate) const SIDEBAR_INBOX_ROW_GAP: f32 = 6.0;
/// The room above the Spaces row, in the Project sidebar and the Unified header alike.
pub(crate) const SIDEBAR_SPACES_ROW_GAP: f32 = 14.0;
pub(crate) const SIDEBAR_TOP_LIST_GAP: f32 = 14.0;
/// How narrow a computer tile or a Space tile may get while the two share the row, before the zoom.
pub(crate) const SHARED_ROW_TILE_MIN: f32 = 24.0;
/// A Space's name beside its icon, before the zoom, and how strong it is where the user is not in
/// it: text needs more than the icon's `QUIET_TAB` to stay readable.
const SPACE_NAME_SIZE: f32 = 12.5;
const QUIET_NAME: f32 = 0.75;

impl GhostexGpuiApp {
    pub(crate) fn render_native_sidebar_selectors(
        &self,
        snapshot: &NativeSidebarSnapshot,
        appearance: &SidebarAppearance,
        window: &gpui::Window,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        let scale = appearance.scale;
        // The New session row sits right under the top row (new_session_row.rs); the computers and
        // the Spaces share the row that follows, `SIDEBAR_SPACES_ROW_GAP` below it, and the list
        // starts `SIDEBAR_TOP_LIST_GAP` below the last.
        // Spaces sort projects, so the GBots space, which lists no projects, has no Spaces row.
        let switch_row = (!snapshot.gbots_mode)
            .then(|| self.render_native_sidebar_space_row(snapshot, appearance, true, cx))
            .flatten();
        let gap = |height: f32| div().h(px(height * scale)).flex_shrink_0();
        v_flex()
            .w_full()
            .flex_shrink_0()
            .child(gap(SIDEBAR_TOP_FIRST_GAP))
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
                    .flat_map(|row| [gap(SIDEBAR_SPACES_ROW_GAP).into_any_element(), row]),
            )
            .children(self.render_space_panel_here(appearance, window, cx))
            .children(self.render_space_suggestion_here(appearance, cx))
            .children(
                self.render_native_sidebar_computers_line(snapshot, appearance, cx)
                    .into_iter()
                    .flat_map(|line| [gap(SIDEBAR_SPACES_ROW_GAP).into_any_element(), line]),
            )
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

    /// The card that suggests Spaces to someone who has none (space_start/card.rs).
    pub(super) fn render_space_suggestion_here(
        &self,
        _appearance: &SidebarAppearance,
        _cx: &mut gpui::Context<Self>,
    ) -> Option<AnyElement> {
        #[cfg(not(ghostex_web))]
        if let Some(card) = self.render_space_suggestion(_appearance, _cx) {
            return Some(card);
        }
        None
    }

    /// What stands under the selectors: the list, or the Space someone who starts with them is
    /// making (space_start/maker.rs).
    pub(super) fn space_maker_or_list(
        &self,
        list: AnyElement,
        _appearance: &SidebarAppearance,
        _cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        #[cfg(not(ghostex_web))]
        if let Some(maker) = self.render_open_space_maker(_appearance, _cx) {
            return maker;
        }
        list
    }

    /// New Space: in the list's place for someone who starts with Spaces (space_start/maker.rs),
    /// else its dialog.
    pub(crate) fn open_new_space(
        &mut self,
        _window: &mut gpui::Window,
        cx: &mut gpui::Context<Self>,
    ) {
        #[cfg(not(ghostex_web))]
        if self.makes_spaces_in_place() {
            self.open_space_maker(_window, cx);
            return;
        }
        self.dispatch_native_sidebar_ui(json!({"type": "editSpace"}), cx);
    }

    /// Whether this person started with Spaces in the sidebar: names beside the icons, and New
    /// Space as a plus at the row's end.
    fn spaces_started_here(&self) -> bool {
        #[cfg(not(ghostex_web))]
        if super::space_start::answers::started_here() {
            return true;
        }
        false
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
        // The tabs' icons stand under New session's plus and arrow (space_tabs.rs).
        let tabs_end = tabs_end(self.top_row(appearance).end_width());
        let row_room =
            (self.sidebar_width - insets.left - insets.right) / scale - TABS_START - tabs_end;
        let row_left = insets.left + TABS_START * scale;
        let row_right = insets.right + tabs_end * scale;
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
                    .relative()
                    .w_full()
                    .h(px(TAB_HEIGHT * scale))
                    .pl(px(row_left))
                    .pr(px(row_right))
                    .gap(px(TAB_GAP * scale))
                    .child(row_line(insets.left, insets.right, appearance))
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
        // A Space's tab is 28 wide with a gap of 4 or more; the tabs then spread over the row's whole width.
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
        let started_here = self.spaces_started_here();
        // Someone who started with Spaces finds the next one at the row's end, not in a menu.
        let end_plus = started_here && !create_plus && !user_spaces.is_empty();
        let plus_room = if create_plus || end_plus {
            28.0 + 4.0
        } else {
            0.0
        };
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
            // The Space you are in keeps its tile in the tightest row too.
            (capacity - 2).max(usize::from(user_spaces.iter().any(|space| space.selected)))
        } else {
            user_spaces.len()
        };
        // Past the cut it holds the ones used last, in the user's order (space_row_fit.rs).
        let mut visible = if overflow {
            let ui = self.gx_store.sidebar_ui.state();
            let recent = ui.collapse.recent_spaces_by_section.get(&ui.section_key());
            super::space_row_fit::last_used_spaces(
                &user_spaces,
                recent.map_or(&[], Vec::as_slice),
                row_cut,
            )
        } else {
            user_spaces.clone()
        };
        let other = snapshot.spaces.iter().find(|space| space.id == "other");
        // The picked Space's tile comes on top of a cut that already holds none, and Home, the
        // star and Other on top of any, so a tight row checks what it really holds.
        let (tiles, tile_min) = super::space_row_fit::SpaceRowTiles {
            star: first
                .iter()
                .any(|space| space.id == ghostex_gx_core::ACTIVE_SPACE_ID),
            spaces: visible.len(),
            create: user_spaces.is_empty(),
            plus: create_plus || end_plus,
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
        let order: Vec<String> = user_spaces.iter().map(|space| space.id.clone()).collect();
        let light = appearance.light;
        let hidden = super::space_row_fit::spaces_menu(
            folded_star.as_ref(),
            &user_spaces,
            folded_other.as_ref(),
            light,
        );
        let more_owner = super::menus::MenuOwner::default();
        // Where the tabs stand, which a dropped Space reads to find its place. The computers give
        // way only as far as the tabs need it.
        let tabs = tiles.stretched() + usize::from(tiles.plus);
        let tabs_min = tabs as f32 * (tile_min + TAB_GAP) - TAB_GAP;
        let computers_full = if folded || machines == 0 {
            leading
        } else {
            workspace_room + super::machines::machine_icons_room(machines)
        };
        let leading = computers_full.min(row_room - tabs_min).max(leading);
        let (tab, pitch) = tab_places(tabs, row_room - leading);
        let end_plus = end_plus && tiles.plus;
        let front_plus = tiles.plus && !end_plus;
        // Names beside the icons, in the room Home, the star, Other and the plus leave.
        let names = if started_here && machines == 0 && !tiles.more {
            let icons = first.len() + usize::from(tiles.other) + usize::from(tiles.plus);
            let widths: Vec<f32> = visible
                .iter()
                .map(|space| {
                    let name = crate::app::screenshot_mode::masked_string(space.name.clone());
                    crate::app::helpers::title_width(&name, px(SPACE_NAME_SIZE), cx).into()
                })
                .collect();
            super::space_row_fit::TabNames::fit(
                &widths,
                visible.iter().position(|space| space.selected),
                row_room - leading - icons as f32 * (TAB_WIDTH + TAB_GAP),
            )
        } else {
            Default::default()
        };
        // With a name in the row the tabs stand together, and Other and the plus at its end.
        let named = names != super::space_row_fit::TabNames::None;
        let (tab, pitch) = match names
            .width(0)
            .filter(|_| matches!(names, super::space_row_fit::TabNames::All { .. }))
        {
            Some(width) => (width, width + TAB_GAP),
            None if named => (TAB_WIDTH, TAB_WIDTH + TAB_GAP),
            None => (tab, pitch),
        };
        let front = (first.len() + usize::from(front_plus)) as f32;
        let places = SpaceTabPlaces {
            pitch,
            tab,
            leading: TABS_START + leading + front * if named { TAB_WIDTH + TAB_GAP } else { pitch },
            names,
        };
        let computers = if machines > 0 {
            self.render_native_machine_icons(snapshot, appearance, folded, cx)
        } else {
            Vec::new()
        };
        // CDXC:Spaces 2026-10-11 DECISION: User: Create a space fits its content, and the Spaces row has no background behind it (a left-aligned row in a rounded track was tried and removed the same day). The workspace tile left the row for the sidebar's bottom bar (workspace_tile.rs); it came back as the row's first tile on 2026-11-20 (Q4296 F).
        // CDXC:Spaces 2026-11-11 DECISION: User (sidebar top page, Q2424 C): the Spaces spread over their whole row, so both ends line up with the rows above. Since 2026-12-28 the icons line up, not the tiles' edges (space_tabs.rs). This supersedes the centred row of 2026-09-21 and 2026-10-11.
        let radius = super::navigation::SIDEBAR_TOP_ROW_BUTTON_RADIUS;
        Some(
            h_flex()
                .id("native-sidebar-space-track")
                .sidebar_drop_target("space-row", String::new(), None, cx)
                .relative()
                .w_full()
                .h(px(TAB_HEIGHT * scale))
                .pl(px(row_left))
                .pr(px(row_right))
                .gap(px(TAB_GAP * scale))
                .child(row_line(insets.left, insets.right, appearance))
                .children(computers)
                .when(machines > 0, |row| {
                    row.child(
                        div()
                            .flex_shrink_0()
                            .w(px(1.0))
                            .h(px(16.0 * scale))
                            .bg(appearance.foreground.opacity(0.12)),
                    )
                })
                .children(workspace_tile)
                .when(has_workspace_tile, |row| {
                    row.child(
                        div()
                            .flex_shrink_0()
                            .w(px(1.0))
                            .h(px(16.0 * scale))
                            .bg(appearance.foreground.opacity(0.12)),
                    )
                })
                .child(
                    h_flex()
                        .flex_1()
                        .min_w(px(tabs_min * scale))
                        .gap(px(TAB_GAP * scale))
                        .when(!named, |row| row.justify_between())
                        .children(first.into_iter().map(|space| {
                            self.render_native_sidebar_space(
                                space,
                                &visible_ids,
                                &order,
                                places,
                                tile_min,
                                appearance,
                                cx,
                            )
                        }))
                        // Words give way first: on a narrow row Create space keeps its plus and loses its label.
                        .when(tiles.create, |row| {
                            row.child(
                                h_flex()
                                    .id("native-sidebar-create-space")
                                    .role(gpui::Role::Button)
                                    .aria_label("Create space")
                                    .flex_shrink(1.0)
                                    .min_w(px(tile_min.min(28.0) * scale))
                                    .overflow_hidden()
                                    .h(px(28.0 * scale))
                                    .px(px(10.0 * scale))
                                    .gap(px(6.0 * scale))
                                    .rounded(px(radius * scale))
                                    .border_1()
                                    .border_color(appearance.muted.opacity(0.25))
                                    .text_size(px(12.0 * scale))
                                    .text_color(appearance.chrome_label)
                                    .child(div().flex_shrink_0().child(titlebar_svg_icon(
                                        "titlebar/plus.svg",
                                        14.0 * scale,
                                        appearance.chrome_icon,
                                    )))
                                    .child(
                                        div()
                                            .min_w_0()
                                            .whitespace_nowrap()
                                            .overflow_hidden()
                                            .child(ghostex_i18n::tr("Create space")),
                                    )
                                    .on_click(cx.listener(|app, _, window, cx| {
                                        cx.stop_propagation();
                                        app.open_new_space(window, cx);
                                    }))
                                    .map(|button| {
                                        self.sidebar_focus_stop(
                                            button,
                                            "space:create",
                                            super::focus_order::SidebarStopPlace::Fixed,
                                            appearance,
                                            cx,
                                        )
                                    }),
                            )
                        })
                        // Create space as its plus alone, while every Space in the row is another workspace's.
                        .when(front_plus, |row| {
                            row.child(self.render_new_space_plus(true, appearance, cx))
                        })
                        // A dragged Space finds its place after the first tiles too.
                        .children(visible.into_iter().map(|space| {
                            self.render_native_sidebar_space(
                                space,
                                &visible_ids,
                                &order,
                                places,
                                tile_min,
                                appearance,
                                cx,
                            )
                        }))
                        .when(named, |row| row.child(div().flex_1()))
                        .children(other.filter(|_| tiles.other).map(|space| {
                            self.render_native_sidebar_space(
                                space,
                                &visible_ids,
                                &order,
                                places,
                                tile_min,
                                appearance,
                                cx,
                            )
                        }))
                        .when(end_plus, |row| {
                            row.child(self.render_new_space_plus(false, appearance, cx))
                        })
                        .when(tiles.more, |row| {
                            row.child(
                                div()
                                    .id("native-sidebar-more-spaces")
                                    .group("native-more-spaces")
                                    .relative()
                                    .on_prepaint(super::menus::record_menu_owner(&more_owner))
                                    .role(gpui::Role::Button)
                                    .aria_label("All Spaces")
                                    .w(px(TAB_WIDTH * scale))
                                    .h(px(TAB_HEIGHT * scale))
                                    .min_w(px(tile_min * scale))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(tab_fill(
                                        "native-more-spaces",
                                        appearance.hover,
                                        false,
                                        scale,
                                    ))
                                    .child(titlebar_svg_icon(
                                        "titlebar/dots.svg",
                                        16.0 * scale,
                                        appearance.chrome_icon,
                                    ))
                                    .on_click(cx.listener(
                                        move |_, event: &gpui::ClickEvent, window, cx| {
                                            let trigger = Some((
                                                "more-spaces".to_owned(),
                                                super::menus::press_position(event),
                                            ));
                                            Self::show_native_spaces_menu(
                                                &json!(hidden),
                                                more_owner.get(),
                                                trigger,
                                                event.position(),
                                                scale,
                                                window,
                                                cx,
                                            );
                                        },
                                    ))
                                    .map(|button| {
                                        self.sidebar_focus_stop(
                                            button,
                                            "space:more",
                                            super::focus_order::SidebarStopPlace::Fixed,
                                            appearance,
                                            cx,
                                        )
                                    }),
                            )
                        }),
                )
                .into_any_element(),
        )
    }

    /// Create space as its plus alone: in front of the Spaces while every one in the row is another
    /// workspace's (`framed`), at the row's end for someone who started with Spaces in the sidebar.
    fn render_new_space_plus(
        &self,
        framed: bool,
        appearance: &SidebarAppearance,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        let scale = appearance.scale;
        div()
            .id("native-sidebar-create-space")
            .role(gpui::Role::Button)
            .aria_label("Create space")
            .flex_shrink_0()
            .w(px(28.0 * scale))
            .h(px(28.0 * scale))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(super::navigation::SIDEBAR_TOP_ROW_BUTTON_RADIUS * scale))
            .when(framed, |plus| {
                plus.border_1().border_color(appearance.muted.opacity(0.25))
            })
            .cursor_pointer()
            .hover(|row| row.bg(appearance.hover))
            .child(
                div()
                    .when(!framed, |icon| icon.opacity(QUIET_TAB))
                    .child(titlebar_svg_icon(
                        "titlebar/plus.svg",
                        14.0 * scale,
                        appearance.chrome_icon,
                    )),
            )
            .on_click(cx.listener(|app, _, window, cx| {
                cx.stop_propagation();
                app.open_new_space(window, cx);
            }))
            .map(|button| {
                self.sidebar_focus_stop(
                    button,
                    "space:create",
                    super::focus_order::SidebarStopPlace::Fixed,
                    appearance,
                    cx,
                )
            })
            .into_any_element()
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
        order: &[String],
        places: SpaceTabPlaces,
        tile_min: f32,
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
        // The tab's own fill behind its status dot, for the dot's ring.
        let dot_group = format!("native-space-dots-{id}");
        let dot_backdrop = super::status::DotBackdrop::new(
            appearance,
            (holds_active_session && !space.selected)
                .then(|| super::usage::usage_card_fills(appearance.light).rest),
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
                order: order.to_vec(),
                places,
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
        let icon = super::space_drag::space_tile_mark(
            &space.icon,
            space.logo.as_deref(),
            project.as_ref(),
            color,
            if space.muted {
                super::muted::MUTED_OPACITY
            } else if space.selected {
                1.0
            } else {
                QUIET_TAB
            },
            scale,
        );
        /*
        CDXC:Spaces 2026-09-21 DECISION:
        User: a Space holding the active session stands out from the others. Since 2026-12-28 it is
        the only tab with a quiet fill, and the selected one has its line (space_tabs.rs).
        */
        let line_ink = if crate::app::window::space_editor_modal::is_space_gray(&space.color) {
            plain_line_ink()
        } else {
            color
        };
        let quiet_fill = super::usage::usage_card_fills(appearance.light).rest;
        let named_width = visible_ids
            .iter()
            .position(|visible| *visible == id)
            .and_then(|index| places.names.width(index));
        // A tab that shows its whole name has no use for a hint that says it again.
        let names_itself = named_width.is_some_and(|width| {
            let shown = crate::app::screenshot_mode::masked_string(space.name.clone());
            let needs = crate::app::helpers::title_width(&shown, px(SPACE_NAME_SIZE), cx);
            f32::from(needs) + super::space_row_fit::NAME_ROOM <= width + 0.5
        });
        let hint = if names_itself {
            name.lines()
                .skip(1)
                .map(str::to_string)
                .chain(tile_counts.tooltip_lines())
                .collect::<Vec<_>>()
                .join("\n")
        } else {
            tile_counts.tooltip(&name)
        };
        let face = tab_face(icon, scale)
            .children(super::status::tile_status_dot(
                tile_counts,
                scale,
                dot_backdrop,
            ))
            // Where the dot stands, which a muted Space has none of.
            .when(space.muted, |face| {
                face.child(
                    div()
                        .absolute()
                        .top(px(2.0 * scale))
                        .right(px(2.0 * scale))
                        .child(super::muted::crossed_bell(9.0 * scale, appearance.muted)),
                )
            });
        let owner = super::menus::MenuOwner::default();
        let space_owner = owner.clone();
        v_flex()
            .id(format!("native-sidebar-space-{id}"))
            .group(dot_group.clone())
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
            .w(px(named_width.unwrap_or(TAB_WIDTH) * scale))
            .h(px(TAB_HEIGHT * scale))
            .min_w(px(named_width.unwrap_or(tile_min) * scale))
            .items_center()
            .justify_center()
            .cursor_pointer()
            // A hidden Space, drawn while Show Hidden is on (gx-core `SpaceView::hidden`).
            .when(space.hidden, |row| row.opacity(0.4))
            .when(self.native_sidebar.is_dragging("space", &id), |row| {
                row.opacity(0.3)
            })
            .child(
                tab_fill(
                    dot_group,
                    super::usage::usage_card_fills(appearance.light).hover,
                    named_width.is_some(),
                    scale,
                )
                .when(holds_active_session && !space.selected, |fill| {
                    fill.bg(quiet_fill)
                })
                .when(self.native_sidebar_space_drop_target(&id), |fill| {
                    super::sections::section_drop_highlight(fill, scale)
                }),
            )
            .when(space.selected, |row| {
                row.child(chosen_line(line_ink, scale))
            })
            .map(|row| {
                if named_width.is_none() {
                    return row.child(face);
                }
                let name = crate::app::screenshot_mode::masked_string(space.name.clone());
                row.child(
                    h_flex()
                        .w_full()
                        .child(
                            div()
                                .flex_shrink_0()
                                .w(px(super::space_row_fit::NAME_START * scale))
                                .child(face),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_size(px(SPACE_NAME_SIZE * scale))
                                .when(!space.selected, |name| name.opacity(QUIET_NAME))
                                .child(name),
                        ),
                )
            })
            .children(
                drop_position.map(|position| super::space_drag::insertion_line(position, scale)),
            )
            // CDXC:Spaces 2026-09-22 DECISION: User: remove the numbers for now and match the dots exactly to the session card status dots. Since 2026-11-20 one dot, the most urgent (status.rs `TileCounts`); since 2026-11-21 a 4pt dot in the tile's top-right corner (status.rs `tile_status_dot`).
            .when(
                self.native_sidebar.pointer_inside
                    && self.native_sidebar.menu.is_none()
                    && !cx.has_active_drag()
                    && !hint.is_empty(),
                |row| {
                    row.managed_discrete_tooltip_with_placement(
                        tooltip_span.placement(),
                        appearance.tooltip_delay,
                        move |window, cx| {
                            super::tooltips::sidebar_free_width_tooltip(
                                hint.clone(),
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
