//! The closed sidebar's narrow column beside the rail: Home and one tile for each lane, or each
//! project in Classic (gx_store/narrow_column.rs), and the body row's sidebar while it opens and
//! shuts, in which the column turns into the list.

use ghostex_gx_core::flow_lanes::flow_lane_of_group;
use ghostex_gx_core::{FoldedStatus, HOME_SPACE_ID, ProjectKey};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, FontWeight, InteractiveElement as _, IntoElement as _, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, Window, div, px,
};
use serde_json::json;

use super::appearance::SidebarAppearance;
use crate::GhostexGpuiApp;
use crate::app::panel_motion::PanelFrame;

const TILE_WIDTH: f32 = 28.0;
const TILE_HEIGHT: f32 = 26.0;
const TILE_RADIUS: f32 = 6.0;
const TILE_PITCH: f32 = 37.0;
const TILE_LEFT: f32 = 4.0;
/// Home stands apart from the lanes.
const HOME_GAP: f32 = 5.0;
/// The tile's dot hangs over its top-right corner.
const DOT: f32 = 8.0;
/// Where a lane's icon stands in the list, which its tile goes to as the list opens.
const ICON_CENTER: f32 = 24.5;

/// What one tile stands for.
#[derive(Clone)]
enum Entry {
    Home,
    Group(String),
}

/// How much of the list shows at `opened`. The column is gone by then.
fn list_opacity(opened: f32) -> f32 {
    ((opened - 0.6) / 0.35).clamp(0.0, 1.0)
}

fn column_opacity(opened: f32) -> f32 {
    (1.0 - 1.6 * opened).clamp(0.0, 1.0)
}

impl GhostexGpuiApp {
    /// The sidebar's place in the body row while it is closed to the column or on its way.
    ///
    /// Both lists are drawn over one fill: two of them, one fading, would darken under glass.
    pub(crate) fn render_sidebar_with_column(
        &mut self,
        frame: PanelFrame,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        let opened = if frame.animating { frame.opened } else { 0.0 };
        // From the first frame, as the tiles go to where its rows are.
        let list = frame.animating.then(|| {
            self.native_sidebar.bare = true;
            let list = self.render_docked_native_sidebar(cx);
            // The cached view replays what it painted, at the opacity it had then.
            if let Some(host) = &self.native_sidebar.host {
                window.render_view_this_frame(host.entity_id());
            }
            div()
                .id("ghostex-gpui-docked-sidebar")
                .absolute()
                .top_0()
                .left_0()
                .w(px(self.sidebar_width))
                .h_full()
                .opacity(list_opacity(opened))
                .child(list)
        });
        let hud = self
            .native_sidebar
            .snapshot
            .as_ref()
            .map(|all| all.hud.clone());
        let hud = hud.unwrap_or_default();
        let appearance = SidebarAppearance::from_hud(&hud, window);
        let column = (column_opacity(opened) > 0.0)
            .then(|| self.render_narrow_column(opened, &appearance, cx));
        gpui_component::h_flex()
            .flex_none()
            .w(px(frame.extent.max(0.0)))
            .h_full()
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .overflow_hidden()
                    .bg(crate::app::helpers::sidebar_chrome_fill(
                        appearance.glass,
                        180.0,
                    ))
                    .children(column)
                    .children(list),
            )
            // Where the glass ring round the work area starts, as at the docked sidebar's divider.
            .child(
                div()
                    .relative()
                    .flex_none()
                    .w(px(crate::app::consts::SIDEBAR_DIVIDER_WIDTH))
                    .h_full()
                    .child(crate::app::element::work_area_frame_sidebar_edge_marker()),
            )
            .into_any_element()
    }

    fn render_narrow_column(
        &self,
        opened: f32,
        appearance: &SidebarAppearance,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        let scale = appearance.scale.clamp(0.8, 1.15);
        // Under the row the macOS lights and Toggle sidebar have.
        let top = super::navigation::corner_row_height(appearance.scale);
        let host = &self.gx_store.narrow_column;
        let mut y = top;
        let mut tiles = Vec::new();
        if let Some(home) = host.home {
            let status = home.status.map(status_color);
            let status = status.unwrap_or_else(|| self.home_tile_color());
            let icon = super::space_drag::space_tile_mark(
                "home",
                None,
                appearance.chrome_icon,
                1.0,
                scale,
            );
            let look = (home.picked, status, None);
            let label = "Home".to_string();
            tiles.push(self.column_tile(Entry::Home, label, icon, look, y, scale, appearance, cx));
            y += (TILE_PITCH + HOME_GAP) * scale;
        }
        for entry in &host.entries {
            // On its way the tile goes to where the list has the lane.
            let row = self.native_sidebar.group_bounds.get(&entry.group_id);
            let row = row.filter(|_| opened > 0.0).map(|row| {
                let slack = (row.size.height.as_f32() - TILE_HEIGHT * scale) / 2.0;
                row.top().as_f32() - crate::app::helpers::WORK_AREA_FRAME_MARGIN + slack
            });
            let at = row.map_or(y, |row| y + (row - y) * opened);
            let mark = div()
                .text_size(px(12.0 * scale))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(match entry.color {
                    Some(_) => gpui::rgb(0xffffff).into(),
                    None => appearance.foreground,
                })
                .child(entry.letters.clone())
                .into_any_element();
            let on = entry.holds_focus && host.home.is_none_or(|home| !home.picked);
            let look = (on, status_color(entry.status), entry.color);
            let of = Entry::Group(entry.group_id.clone());
            let label = entry.title.clone();
            tiles.push(self.column_tile(of, label, mark, look, at, scale, appearance, cx));
            y += TILE_PITCH * scale;
        }
        let slide = (ICON_CENTER - TILE_LEFT - TILE_WIDTH / 2.0) * opened;
        div()
            .id("ghostex-gpui-narrow-column")
            .size_full()
            .when(opened == 0.0, |column| column.overflow_y_scroll())
            .opacity(column_opacity(opened))
            .font_family(crate::ui_fonts::UI_FONT)
            .on_mouse_move(cx.listener(|app, _: &gpui::MouseMoveEvent, _, cx| {
                app.sidebar_rail_reveal_hover(Some(true), cx);
            }))
            .on_hover(cx.listener(|app, hovered: &bool, _, cx| {
                if !*hovered {
                    app.sidebar_rail_reveal_left(cx);
                }
            }))
            .child(
                div()
                    .relative()
                    .left(px(slide))
                    .w_full()
                    .h(px(y))
                    .children(tiles),
            )
            .into_any_element()
    }

    #[allow(clippy::too_many_arguments)]
    fn column_tile(
        &self,
        entry: Entry,
        label: String,
        mark: AnyElement,
        // `lane`: the colour of a lane of Ghostex Flow, as in the list (own_line.rs).
        (on, dot, lane): (bool, Option<gpui::Hsla>, Option<u32>),
        top: f32,
        scale: f32,
        appearance: &SidebarAppearance,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        let id = match &entry {
            Entry::Home => "narrow-column-home".to_string(),
            Entry::Group(id) => format!("narrow-column-{id}"),
        };
        let (picked, outline) = super::selectors::space_tile_selected_colors(appearance);
        let fills = super::usage::usage_card_fills(appearance.light);
        let ring = crate::app::helpers::titlebar_background();
        div()
            .id(id)
            .role(gpui::Role::Button)
            .aria_label(label)
            .aria_selected(on)
            .absolute()
            .top(px(top))
            .left(px(TILE_LEFT))
            .w(px(TILE_WIDTH * scale))
            .h(px(TILE_HEIGHT * scale))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(TILE_RADIUS * scale))
            .cursor_pointer()
            .border_1()
            .border_color(match (on, lane) {
                (true, Some(_)) => appearance.foreground,
                (true, None) => outline,
                (false, _) => gpui::transparent_black(),
            })
            .map(|tile| match lane {
                Some(color) => {
                    let color = gpui::Hsla::from(gpui::rgb(color));
                    tile.bg(color)
                        .hover(move |tile| tile.bg(color.opacity(0.8)))
                }
                None => tile
                    .bg(if on { picked } else { fills.rest })
                    .hover(|tile| tile.bg(fills.hover)),
            })
            .child(mark)
            .when_some(dot, |tile, color| {
                tile.child(
                    div()
                        .absolute()
                        .top(px(-DOT * scale / 2.0 - 1.0))
                        .right(px(-DOT * scale / 2.0))
                        .child(super::status::sized_overlapped_dots(
                            vec![color],
                            DOT,
                            scale,
                            ring,
                            None,
                        )),
                )
            })
            .on_click(cx.listener(move |app, _, window, cx| {
                app.press_narrow_column(entry.clone(), window, cx);
            }))
            .into_any_element()
    }

    /// Home's dot while another Space is picked, which its tile in the Spaces row says.
    fn home_tile_color(&self) -> Option<gpui::Hsla> {
        let snapshot = self.native_sidebar.snapshot.as_ref()?;
        let home = snapshot.spaces.iter().find(|s| s.id == HOME_SPACE_ID)?;
        self.native_space_tile_state(home).0.color()
    }

    /// Goes to the chat last used there. Without one the list opens over the work area with it in
    /// view: a press here never starts an agent.
    fn press_narrow_column(
        &mut self,
        entry: Entry,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        self.hold_sidebar_rail_reveal();
        let group = match entry {
            Entry::Home => {
                let Some(chat) = self.gx_store_pick_home(cx) else {
                    self.float_sidebar_list_at(None, cx);
                    return;
                };
                self.open_column_chat(&chat, window, cx);
                return;
            }
            Entry::Group(group) => group,
        };
        if let Some(lane) = flow_lane_of_group(&group).map(str::to_string) {
            let list = self.gx_store_flow_list();
            let chat = list.as_ref().and_then(|list| {
                let lane = list.lane(&lane)?;
                let row = |chat: &ghostex_gx_core::flow_lanes::FlowChat| {
                    Some(chat.row.as_ref()?.sidebar_session_id.clone())
                };
                let last = || {
                    let chats = lane.chats.iter().filter(|chat| chat.row.is_some());
                    row(chats.max_by_key(|chat| chat.last_used_ms)?)
                };
                lane.coordinator.as_ref().and_then(row).or_else(last)
            });
            if let Some(list) = &list {
                self.gx_store_show_flow_lane(list, Some(&lane), cx);
            }
            match chat {
                Some(chat) => self.open_column_chat(&chat, window, cx),
                None => self.float_sidebar_list_at(Some(group), cx),
            }
            return;
        }
        self.gx_store_leave_home_for_column(cx);
        let own_line = self.gx_store.sidebar_list.model().view().group(&group);
        let own_line = own_line.and_then(|group| {
            let lane = group.core.lane.as_ref()?;
            let lead = lane.lead.as_ref().filter(|_| lane.plan.among_projects)?;
            Some(lead.row.sidebar_session_id.clone())
        });
        if let Some(chat) = own_line {
            self.open_column_chat(&chat, window, cx);
            return;
        }
        let project = ProjectKey::parse_sidebar_group_id(&group);
        if project.is_some_and(|project| self.gx_store_project_has_a_session(&project)) {
            self.close_sidebar_extension_view(window, cx);
            let focus = json!({ "type": "focusGroup", "groupId": group });
            self.dispatch_native_sidebar_command(focus, cx);
        } else {
            self.float_sidebar_list_at(Some(group), cx);
        }
    }

    fn open_column_chat(&mut self, chat: &str, window: &mut Window, cx: &mut gpui::Context<Self>) {
        if self.islands_on() {
            self.close_sidebar_extension_view(window, cx);
            self.open_flow_chat(chat, cx);
        } else {
            self.open_own_line(chat, window, cx);
        }
    }

    /// Opens the list over the work area, with `group` scrolled into view.
    fn float_sidebar_list_at(&mut self, group: Option<String>, cx: &mut gpui::Context<Self>) {
        self.native_sidebar.pending_group_reveal = group;
        self.floating_reveal.want.sidebar = true;
        self.update_sidebar_reveal(true, false, cx);
    }
}

fn status_color(status: FoldedStatus) -> Option<gpui::Hsla> {
    let colors = super::status::stack_colors(
        status.working,
        status.attention,
        status.background_work,
        status.question,
        status.approval,
    );
    colors.last().copied()
}
