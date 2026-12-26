//! How the panel of what a Space holds is drawn (space_panel.rs): a card inside the window that
//! hangs from the Space row, wider than the sidebar.

use gpui::prelude::FluentBuilder;
use gpui::{
    AnyElement, Corners, Div, FontWeight, InteractiveElement, IntoElement, MouseButton,
    ParentElement, Point, SharedString, Stateful, StatefulInteractiveElement, Styled, Window,
    anchored, div, point, px, svg,
};
use gpui_component::{h_flex, v_flex};

use ghostex_gx_core::flow_lanes::{FlowBrowser, FlowHolds};
use ghostex_i18n::tr;

use super::space_panel::{PanelPart, PanelRow, SpacePanel, browser_row};
use crate::GhostexGpuiApp;
use crate::app::helpers::agents_hub::workspace_tab_visuals::*;
use crate::app::helpers::floating_glass::*;
use crate::app::helpers::titlebar::chrome_colors::*;
use crate::app::helpers::titlebar::tooltips_and_popup_geometry::*;
use crate::app::native_sidebar::appearance::{SIDEBAR_NOTE_TEXT_SIZE, SidebarAppearance};
use crate::app::native_sidebar::session_list::SESSION_INSET_X;
use crate::app::titlebar::account_usage::account_display_text;
use crate::app::window::native_modal_kit::{
    UI_RADIUS_PANEL, UI_RADIUS_SMALL, a11y_toggled, app_vertical_scrollbar,
};

const WIDTH: f32 = 372.0;
const PADDING: f32 = 14.0;
const ROW_HEIGHT: f32 = 34.0;
/// Between the panel and the window's edges.
const MARGIN: f32 = 8.0;

/// Between the panel and the row it hangs from.
const GAP: f32 = 4.0;
/// What the window's own buttons take at its top edge.
const WINDOW_BUTTONS_HEIGHT: f32 = 44.0;

/// How a row shows whether it is on.
enum Mark {
    Tick(bool),
    /// One of several.
    Dot(bool),
    None,
}

/// What a row says.
struct Said {
    icon: Option<AnyElement>,
    name: String,
    /// At the right, quietly.
    note: String,
    mark: Mark,
}

impl GhostexGpuiApp {
    /// The open panel, for the place right under the Space row.
    pub(in crate::app::native_sidebar) fn render_flow_space_panel(
        &self,
        appearance: &SidebarAppearance,
        window: &Window,
        cx: &mut gpui::Context<Self>,
    ) -> Option<AnyElement> {
        if self.sidebar_layout_collapsed() {
            return None;
        }
        let scale = appearance.scale;
        let insets = self.native_sidebar_side_insets(scale);
        let list =
            crate::app::native_sidebar::render::native_sidebar_list_insets(insets, false, scale);
        let left = list.left + SESSION_INSET_X * scale;
        let at = point(left, 0.0);
        self.render_flow_space_panel_at(at, MARGIN, appearance, window, cx)
    }

    /// The same over the islands while the sidebar is hidden, where the floating sidebar was.
    pub(crate) fn render_flow_space_panel_over_islands(
        &self,
        window: &Window,
        cx: &mut gpui::Context<Self>,
    ) -> Option<AnyElement> {
        self.native_sidebar.flow.space_panel.as_ref()?;
        if !self.sidebar_layout_collapsed() {
            return None;
        }
        let snapshot = self.native_sidebar.snapshot.as_ref()?;
        let appearance = SidebarAppearance::from_hud(&snapshot.hud, window);
        let at = point(MARGIN, WINDOW_BUTTONS_HEIGHT);
        self.render_flow_space_panel_at(at, WINDOW_BUTTONS_HEIGHT, &appearance, window, cx)
    }

    /// `above` stays free between the window's top edge and the panel.
    fn render_flow_space_panel_at(
        &self,
        at: Point<f32>,
        above: f32,
        appearance: &SidebarAppearance,
        window: &Window,
        cx: &mut gpui::Context<Self>,
    ) -> Option<AnyElement> {
        let panel = self.native_sidebar.flow.space_panel.as_ref()?;
        let card = self.render_flow_space_card(panel, above, appearance, window, cx);
        Some(
            div()
                .absolute()
                .top(px(at.y))
                .left(px(at.x))
                .size_0()
                .child(
                    gpui::deferred(
                        anchored()
                            .offset(point(px(0.0), px(GAP * appearance.scale)))
                            .snap_to_window_with_margin(px(MARGIN))
                            .child(card),
                    )
                    .with_priority(15),
                )
                .into_any_element(),
        )
    }

    fn render_flow_space_card(
        &self,
        panel: &SpacePanel,
        above: f32,
        appearance: &SidebarAppearance,
        window: &Window,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        let scale = appearance.scale;
        let room = window.viewport_size();
        let radius = px(UI_RADIUS_PANEL * scale);
        let fill = titlebar_popup_menu_background();
        // Over an art theme the blurred artwork, as under the sidebar's menus.
        let backdrop = floating_glass_active(window)
            .then(|| floating_glass_backdrop(Corners::all(radius), fill, appearance.light))
            .flatten();
        let holds = self.flow_space_panel_holds();
        let parts: Vec<AnyElement> = self
            .flow_space_panel_parts()
            .into_iter()
            .enumerate()
            .map(|(index, part)| {
                self.render_flow_space_part(panel, &holds, part, index == 0, appearance, cx)
            })
            .collect();
        let name = crate::app::screenshot_mode::masked_string(&panel.space.name);
        v_flex()
            .id("native-flow-space-panel")
            .role(gpui::Role::Dialog)
            .aria_label(format!("What {name} holds"))
            .relative()
            .occlude()
            .track_focus(&panel.focus)
            .on_key_down(cx.listener(Self::flow_space_panel_key))
            .w(px(WIDTH * scale).min(room.width - px(MARGIN * 2.0)))
            .max_h(room.height - px(above + MARGIN + GAP * scale))
            .rounded(radius)
            .border_1()
            .border_color(titlebar_popup_menu_border_color())
            .when(backdrop.is_none(), |card| card.bg(fill))
            .children(backdrop)
            .child(crate::app::element::page_cover())
            .shadow_lg()
            .text_size(px(13.0 * scale))
            .font_weight(FontWeight::NORMAL)
            .text_color(appearance.foreground)
            .cursor_default()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
            .on_scroll(|_, _, cx| cx.stop_propagation())
            .on_mouse_down_out(cx.listener(|app, _, _, cx| app.close_flow_space_panel(cx)))
            .child(
                div()
                    .flex_shrink_0()
                    .px(px(PADDING * scale))
                    .pt(px(12.0 * scale))
                    .truncate()
                    .font_weight(FontWeight::MEDIUM)
                    .child(name),
            )
            .child(
                div()
                    .relative()
                    .flex()
                    .flex_col()
                    .min_h_0()
                    .child(
                        div()
                            .id("native-flow-space-panel-rows")
                            .flex()
                            .flex_col()
                            .min_h_0()
                            .gap(px(4.0 * scale))
                            .px(px(PADDING * scale))
                            .pb(px(PADDING * scale))
                            .overflow_y_scroll()
                            .track_scroll(&panel.scroll)
                            .children(parts),
                    )
                    .child(
                        app_vertical_scrollbar(&panel.scroll).id("native-flow-space-panel-scroll"),
                    ),
            )
            .into_any_element()
    }

    fn render_flow_space_part(
        &self,
        panel: &SpacePanel,
        holds: &FlowHolds,
        part: PanelPart,
        first: bool,
        appearance: &SidebarAppearance,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        let scale = appearance.scale;
        let quiet = |text: Div| {
            text.text_size(px(SIDEBAR_NOTE_TEXT_SIZE * scale))
                .text_color(appearance.muted)
        };
        match part {
            PanelPart::Title(title, aside) => h_flex()
                .flex_shrink_0()
                .justify_between()
                .pt(px(if first { 8.0 } else { 12.0 } * scale))
                .child(quiet(div()).child(tr(title)))
                .children(aside.map(|row| {
                    let at = panel.at.as_ref() == Some(&row);
                    clickable(div().id("flow-space-every-app"), row, cx)
                        .role(gpui::Role::Button)
                        .px(px(6.0 * scale))
                        .mr(px(-6.0 * scale))
                        .rounded(px(UI_RADIUS_SMALL * scale))
                        .text_size(px(SIDEBAR_NOTE_TEXT_SIZE * scale))
                        .text_color(appearance.muted)
                        .when(at, |button| button.bg(titlebar_popup_menu_hover_color()))
                        .hover(|button| button.text_color(appearance.foreground))
                        .child(tr("Use every app"))
                }))
                .into_any_element(),
            PanelPart::Note(note) => quiet(div())
                .flex_shrink_0()
                .pb(px(2.0 * scale))
                .child(note)
                .into_any_element(),
            PanelPart::Row(row) => self.render_flow_space_row(panel, holds, row, appearance, cx),
        }
    }

    fn render_flow_space_row(
        &self,
        panel: &SpacePanel,
        holds: &FlowHolds,
        row: PanelRow,
        appearance: &SidebarAppearance,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        let scale = appearance.scale;
        let Some(said) = self.flow_space_row_says(panel, holds, &row, appearance) else {
            return div().into_any_element();
        };
        let on = match said.mark {
            Mark::Tick(on) | Mark::Dot(on) => Some(on),
            Mark::None => None,
        };
        let ink = match on {
            Some(true) => appearance.foreground,
            _ => appearance.muted,
        };
        let at = panel.at.as_ref() == Some(&row);
        let id = SharedString::from(format!("flow-space-{row:?}"));
        clickable(h_flex().id(id), row, cx)
            .role(match said.mark {
                Mark::Tick(_) => gpui::Role::CheckBox,
                Mark::Dot(_) => gpui::Role::RadioButton,
                Mark::None => gpui::Role::Button,
            })
            .aria_label(said.name.clone())
            .when_some(on, |row, on| row.aria_toggled(a11y_toggled(on)))
            .flex_shrink_0()
            .h(px(ROW_HEIGHT * scale))
            .px(px(10.0 * scale))
            .gap(px(9.0 * scale))
            .rounded(px(UI_RADIUS_SMALL * scale))
            .border_1()
            .map(|row| match on {
                Some(_) => row
                    .border_color(gpui::transparent_black())
                    .bg(appearance.foreground.opacity(0.045)),
                None => row
                    .border_dashed()
                    .border_color(appearance.foreground.opacity(0.14)),
            })
            .text_color(ink)
            .when(at, |row| row.bg(appearance.foreground.opacity(0.1)))
            .hover(|row| row.bg(appearance.foreground.opacity(0.085)))
            .children(self.render_flow_space_mark(&said.mark, appearance))
            .children(said.icon.map(|icon| {
                div()
                    .size(px(16.0 * scale))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .when(on == Some(false), |icon| icon.opacity(0.6))
                    .child(icon)
            }))
            .child(div().flex_1().min_w_0().truncate().child(said.name))
            .child(
                div()
                    .flex_shrink_0()
                    .text_size(px(SIDEBAR_NOTE_TEXT_SIZE * scale))
                    .text_color(appearance.muted)
                    .child(said.note),
            )
            .into_any_element()
    }

    fn render_flow_space_mark(
        &self,
        mark: &Mark,
        appearance: &SidebarAppearance,
    ) -> Option<AnyElement> {
        let on = match *mark {
            Mark::Tick(on) => return Some(flow_tick(on, appearance).into_any_element()),
            Mark::Dot(on) => on,
            Mark::None => return None,
        };
        let scale = appearance.scale;
        let ink = appearance.foreground;
        let edge = match on {
            true => ink,
            false => appearance.muted.opacity(0.6),
        };
        let dot = div()
            .size(px(15.0 * scale))
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_center()
            .rounded_full()
            .border_1()
            .border_color(edge)
            .when(on, |dot| {
                dot.child(div().size(px(7.0 * scale)).rounded_full().bg(ink))
            });
        Some(dot.into_any_element())
    }

    fn flow_space_row_says(
        &self,
        panel: &SpacePanel,
        holds: &FlowHolds,
        row: &PanelRow,
        appearance: &SidebarAppearance,
    ) -> Option<Said> {
        let size = 14.0 * appearance.scale;
        let say = |text: &'static str| tr(text).to_string();
        let plain = |path: &'static str| {
            Some(titlebar_svg_icon(path, size, appearance.muted).into_any_element())
        };
        let picked = browser_row(&holds.browser);
        let browser = |name: String, note: String| Said {
            icon: plain("titlebar/world.svg"),
            name,
            note,
            mark: Mark::Dot(picked == *row),
        };
        Some(match row {
            PanelRow::Account(id) => {
                let accounts = panel.accounts.as_ref()?.as_ref().ok()?;
                let account = accounts.iter().find(|account| account.id == *id)?;
                let codex = account.provider == "codex";
                let agent = if codex { "codex" } else { "claude" };
                Said {
                    icon: workspace_tab_agent_icon_path(agent).map(|path| {
                        let color = chrome_agent_icon_color(agent);
                        titlebar_svg_icon(path, size, color.into()).into_any_element()
                    }),
                    name: match account.name.trim() {
                        "" => say("An account"),
                        name => account_display_text(name),
                    },
                    note: match account {
                        account if !account.here => say("Not on this computer"),
                        account if account.off => say("Turned off"),
                        account if account.manual => say("Only when you pick it"),
                        _ if codex => "Codex".to_string(),
                        _ => "Claude".to_string(),
                    },
                    mark: Mark::Tick(account.on),
                }
            }
            PanelRow::App(id) => {
                let apps = panel.apps.as_ref()?.as_ref().ok()?;
                let app = apps.iter().find(|app| app.id == *id)?;
                // Two connections of one service carry the names the user gave them.
                let (name, label) = app
                    .name
                    .split_once(" \u{b7} ")
                    .unwrap_or((app.name.as_str(), ""));
                Said {
                    icon: Some(app_logo(id, size, appearance)),
                    name: name.to_string(),
                    note: crate::app::screenshot_mode::masked_string(label),
                    mark: Mark::Tick(holds.has_connector(id)),
                }
            }
            PanelRow::AddAccount => Said {
                icon: plain("titlebar/plus.svg"),
                name: say("Add an account"),
                note: String::new(),
                mark: Mark::None,
            },
            PanelRow::Connect => Said {
                icon: plain("titlebar/plus.svg"),
                name: say("Connect something"),
                note: String::new(),
                mark: Mark::None,
            },
            PanelRow::Shared => browser(say("Shared sign-ins"), say("As in every Space")),
            PanelRow::Own => browser(say("Its own sign-ins"), say("Apart from other Spaces")),
            PanelRow::Profile(profile) => browser(
                self.browser_profiles.label(*profile),
                say("Browser profile"),
            ),
            PanelRow::AwayProfile => {
                let FlowBrowser::Profile(held) = &holds.browser else {
                    return None;
                };
                let mut said = browser(held.name.clone(), say("Not on this computer"));
                said.mark = Mark::Dot(true);
                said
            }
            PanelRow::EveryApp => return None,
        })
    }
}

fn clickable(
    element: Stateful<Div>,
    row: PanelRow,
    cx: &mut gpui::Context<GhostexGpuiApp>,
) -> Stateful<Div> {
    element
        .cursor_pointer()
        .on_click(cx.listener(move |app, _, window, cx| {
            cx.stop_propagation();
            app.pick_flow_space_row(&row, window, cx);
        }))
}

/// A connected app's logo, or a plug, as Settings > Connectors draws it.
fn app_logo(id: &str, size: f32, appearance: &SidebarAppearance) -> AnyElement {
    let service = match id.split('/').next().unwrap_or(id) {
        "discordbot" => "discord",
        service => service,
    };
    if ghostex_gx_chat_core::transcript::tool_apps::tool_app_svg(service).is_none() {
        return titlebar_svg_icon("modals/settings/plug-connected.svg", size, appearance.muted)
            .into_any_element();
    }
    svg()
        .path(format!("chat-tool-apps/{service}.svg"))
        .size(px(size))
        .text_color(appearance.foreground)
        .into_any_element()
}

/// The box in front of something to tick.
fn flow_tick(on: bool, appearance: &SidebarAppearance) -> gpui::Div {
    let scale = appearance.scale;
    let ink = appearance.foreground;
    div()
        .size(px(15.0 * scale))
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(4.0 * scale))
        .border_1()
        .border_color(if on {
            ink
        } else {
            appearance.muted.opacity(0.6)
        })
        .when(on, |tick| {
            tick.bg(ink).child(titlebar_svg_icon(
                "titlebar/check-bold.svg",
                11.0 * scale,
                titlebar_popup_menu_background(),
            ))
        })
}
