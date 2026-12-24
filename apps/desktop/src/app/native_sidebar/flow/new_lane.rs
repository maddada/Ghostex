//! New lane: the row above the list, whose click opens the chat of a coordinator in a lane of its
//! own (gx_store/flow_new_chats.rs), and the box that hangs under it for Move to lane > New lane,
//! which takes a chat or a web page along. The box has one field for what the user is working on;
//! while they type, what else could come along is offered with a tick (suggestions.rs).
//!
//! CDXC:Islands 2026-12-24 DECISION: User (Q104 "chat") picked the chat at once and no box for a click on New lane; the box they picked on 2026-12-23 (Q14: what fits is offered with a tick, "with a ui like what you show in A") stays for a chat or a page that goes to a new lane.
//! SEE-ALSO: gx-core `flow_lanes/open_project.rs`, for what the coordinator does with the lane.

use std::collections::HashMap;

use gpui::prelude::FluentBuilder;
use gpui::{
    AnyElement, AppContext as _, Bounds, ClickEvent, Corners, Entity, Focusable as _, FontWeight,
    InteractiveElement, IntoElement, MouseButton, ParentElement, Pixels,
    StatefulInteractiveElement, Styled, Subscription, Window, div, px, relative,
};
use gpui_component::input::{Escape, Input, InputEvent, InputState};
use gpui_component::{ElementExt as _, Sizable as _, Size as ComponentSize, h_flex, v_flex};

use ghostex_gx_core::flow_lanes::{FlowEdit, FlowFind, FlowFold, FlowOffer, FlowOfferOf};

use super::state::lane_row_id;
use crate::GhostexGpuiApp;
use crate::app::helpers::*;
use crate::app::native_sidebar::appearance::{
    SIDEBAR_NOTE_TEXT_SIZE, SIDEBAR_ROW_RADIUS, SidebarAppearance,
};
use crate::app::native_sidebar::focus_order::SidebarStopPlace;
use crate::app::native_sidebar::menus;
use crate::app::native_sidebar::session_list::{SESSION_HEIGHT, SESSION_INSET_X};
use crate::app::window::native_modal_kit::{UI_RADIUS_PANEL, UI_RADIUS_SMALL, UI_TEXT_MIN};

const STOP: &str = "flow-new-lane";
/// The least width of the box, at 100%: that of its row in a sidebar of the usual width. The sidebar
/// doesn't widen with the interface size, so there the box hangs over the islands.
const BOX_WIDTH: f32 = 226.0;
/// A box with less room than this leaves out the notes beside what it offers.
const NOTES_NEED: f32 = 170.0;
/// A name this short finds nothing to bring along yet.
const SHORTEST: usize = 3;

/// The open box.
pub(crate) struct NewLaneBox {
    pub(crate) input: Entity<InputState>,
    /// What the user ticked and took the tick off; the rest is as it was offered.
    ticks: HashMap<String, bool>,
    /// What was offered when the pointer came over Make lane. It stays that while the pointer is
    /// there, so what Flow finds meanwhile doesn't push the button away from under it.
    held: Option<Offered>,
    /// Chats that come along whatever the name is: New lane in a chat's menu.
    with: Vec<String>,
    /// And a web page, from its own menu: its id and title.
    page: Option<(String, String)>,
    _typing: Subscription,
}

/// What the box offers for the name typed in it.
#[derive(Clone, Default)]
struct Offered {
    name: String,
    along: Vec<Along>,
    /// Flow is still looking; what it finds joins under these.
    finding: bool,
}

/// Something the lane can take along.
#[derive(Clone)]
struct Along {
    id: String,
    title: String,
    /// How many chats a project has, or the lane a chat is in now, which tells two chats with one
    /// title apart.
    note: String,
    /// `None` is the web page.
    of: Option<FlowOfferOf>,
    /// Starts with a tick.
    sure: bool,
}

impl NewLaneBox {
    fn takes(&self, along: &Along) -> bool {
        self.ticks.get(&along.id).copied().unwrap_or(along.sure)
    }
}

impl From<FlowFind> for Along {
    fn from(FlowFind { offer, sure }: FlowFind) -> Self {
        Self {
            sure,
            id: offer.id().to_string(),
            note: match &offer.of {
                FlowOfferOf::Project { chats: 1, .. } => "1 chat".to_string(),
                FlowOfferOf::Project { chats, .. } => format!("{chats} chats"),
                FlowOfferOf::Chat { lane, .. } => match lane {
                    Some(lane) => crate::app::screenshot_mode::masked_string(lane),
                    None => ghostex_i18n::tr("No project").to_string(),
                },
            },
            title: offer.title,
            of: Some(offer.of),
        }
    }
}

impl GhostexGpuiApp {
    /// Opens the box, with `with` (chats) to put in the lane.
    pub(super) fn open_flow_new_lane(
        &mut self,
        with: Vec<String>,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        let input =
            cx.new(|cx| InputState::new(window, cx).placeholder(ghostex_i18n::tr("Type a name")));
        let typing = cx.subscribe_in(&input, window, |app, _, event, window, cx| match event {
            InputEvent::Focus => {
                app.drop_pending_browser_keyboard_handoff();
                app.reclaim_gpui_root_for_chrome_input_focus();
            }
            InputEvent::Change => {
                if let Some(open) = &mut app.native_sidebar.flow.new_lane {
                    open.held = None;
                    let name = open.input.read(cx).value().to_string();
                    app.gx_store_look_for_flow_lane(&name, cx);
                }
                app.notify_native_sidebar(cx);
            }
            InputEvent::PressEnter { .. } => app.make_flow_lane(window, cx),
            _ => {}
        });
        self.native_sidebar.flow.new_lane = Some(NewLaneBox {
            input: input.clone(),
            ticks: HashMap::new(),
            held: None,
            with,
            page: None,
            _typing: typing,
        });
        // As a name typed in the sidebar takes the keyboard (CDXC:FocusRouting 2026-12-17 in
        // rename.rs).
        self.reclaim_gpui_root_for_native_chat_composer(window);
        input.update(cx, |input, cx| input.focus(window, cx));
        cx.notify();
    }

    /// The same with a web page that stands alone.
    pub(super) fn open_flow_new_lane_with_page(
        &mut self,
        page: &str,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        let pages = self.islands_lone_pages().iter();
        let page = pages
            .map(|known| (known.id.to_string(), known.title.to_string()))
            .find(|(id, _)| id == page);
        if page.is_none() {
            return;
        }
        self.open_flow_new_lane(Vec::new(), window, cx);
        if let Some(open) = &mut self.native_sidebar.flow.new_lane {
            open.page = page;
        }
    }

    /// Closes the box and gives the keyboard back to the open chat.
    pub(crate) fn close_flow_new_lane(&mut self, cx: &mut gpui::Context<Self>) {
        if self.native_sidebar.flow.new_lane.take().is_some() {
            self.gx_store_forget_flow_finds();
            self.islands_hand_over_keyboard();
            cx.notify();
        }
    }

    fn flow_new_lane_offers(&self, cx: &gpui::App) -> Offered {
        let Some(open) = &self.native_sidebar.flow.new_lane else {
            return Default::default();
        };
        if let Some(held) = &open.held {
            return held.clone();
        }
        let name = open.input.read(cx).value().trim().to_string();
        let page = open.page.iter().map(|(id, title)| Along {
            id: id.clone(),
            title: title.clone(),
            note: ghostex_i18n::tr("No project").to_string(),
            of: None,
            sure: true,
        });
        let mut offers: Vec<Along> = page.collect();
        if let Some(list) = self.gx_store_flow_list().filter(|_| !open.with.is_empty()) {
            let asked = list
                .chats()
                .into_iter()
                .filter(|(_, chat)| open.with.contains(&chat.id));
            offers.extend(asked.map(|(lane, chat)| {
                let of = FlowOfferOf::Chat {
                    id: chat.id.clone(),
                    lane: lane.map(|lane| lane.name.clone()),
                };
                let title = chat.title.clone();
                Along::from(FlowFind {
                    offer: FlowOffer { title, of },
                    sure: true,
                })
            }));
        }
        let finds = self.flow_lane_offers(&name);
        let found: Vec<Along> = finds
            .offers
            .into_iter()
            .map(Along::from)
            .filter(|along| offers.iter().all(|known| known.id != along.id))
            .collect();
        offers.extend(found);
        Offered {
            name,
            along: offers,
            finding: finds.finding,
        }
    }

    /// The pointer came over Make lane, or left it.
    fn hold_flow_new_lane_offers(&mut self, hold: bool, cx: &mut gpui::Context<Self>) {
        let held = hold.then(|| self.flow_new_lane_offers(cx));
        if let Some(open) = &mut self.native_sidebar.flow.new_lane {
            open.held = held;
            self.notify_native_sidebar(cx);
        }
    }

    fn make_flow_lane(&mut self, window: &mut Window, cx: &mut gpui::Context<Self>) {
        let Offered { name, along, .. } = self.flow_new_lane_offers(cx);
        if name.is_empty() {
            return;
        }
        let (Some(open), Some(list)) = (
            self.native_sidebar.flow.new_lane.take(),
            self.gx_store_flow_list(),
        ) else {
            return;
        };
        self.gx_store_forget_flow_finds();
        let (lane, new) = self.flow_new_lane_edit(&name);
        let (mut projects, mut chats, mut page) = (Vec::new(), Vec::new(), None);
        let mut unticked = Vec::new();
        for along in along {
            let takes = open.takes(&along);
            match along.of {
                Some(FlowOfferOf::Chat { id, .. }) if !takes => unticked.push(id),
                _ if !takes => {}
                Some(FlowOfferOf::Project { key, .. }) => projects.push(key),
                Some(FlowOfferOf::Chat { id, .. }) => chats.push(id),
                None => page = Some(along.id),
            }
        }
        // A chat without its tick stays out when its project comes along.
        let all = list.chats();
        unticked.retain(|id| {
            let chat = all.iter().find(|(_, chat)| chat.id == *id);
            let project = chat.and_then(|(_, chat)| chat.project_key.as_ref());
            project.is_some_and(|project| projects.contains(project))
        });
        let mut edits = vec![new];
        if !projects.is_empty() {
            edits.push(FlowEdit::PutProjects {
                lane: lane.clone(),
                projects,
            });
        }
        if !chats.is_empty() {
            edits.push(list.put_chats(&chats, Some(&lane)));
        }
        if !unticked.is_empty() {
            edits.push(list.put_chats(&unticked, None));
        }
        self.gx_store_edit_flow_lanes_with_undo(edits, Some(lane_row_id(&lane)), cx);
        if let Some(page) = page {
            self.islands_move_lone_page(&page, &lane, cx);
        }
        self.gx_store_set_flow_fold(FlowFold::Lane(lane.clone()), true, cx);
        self.open_flow_lane(&lane, window, cx);
        cx.notify();
    }

    /// The row, with the open box hanging under it.
    pub(super) fn render_flow_new_lane_row(
        &self,
        appearance: &SidebarAppearance,
        window: &Window,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        let scale = appearance.scale;
        let insets = self.native_sidebar_side_insets(scale);
        let open = self.native_sidebar.flow.new_lane.is_some();
        let owner = menus::MenuOwner::default();
        let row = h_flex()
            .id("native-flow-new-lane")
            .on_prepaint(menus::record_menu_owner(&owner))
            .role(gpui::Role::Button)
            .aria_label("New lane")
            .aria_expanded(open)
            .h(px(SESSION_HEIGHT * scale))
            .pl(px(5.0 * scale))
            .pr(px(6.0 * scale))
            .gap(px(6.0 * scale))
            .rounded(px(SIDEBAR_ROW_RADIUS * scale))
            .font_weight(FontWeight::LIGHT)
            .text_color(appearance.muted)
            .hover(|row| row.bg(appearance.session_hover))
            .when(open, |row| row.bg(appearance.session_hover))
            .child(
                div()
                    .size(px(15.0 * scale))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(titlebar_svg_icon(
                        "titlebar/plus.svg",
                        14.0 * scale,
                        appearance.muted,
                    )),
            )
            .child(ghostex_i18n::tr("New lane"))
            .on_click(cx.listener(move |app, _: &ClickEvent, _, cx| {
                cx.stop_propagation();
                match open {
                    true => app.close_flow_new_lane(cx),
                    false => app.gx_store_start_new_lane(cx),
                }
            }))
            .map(|row| self.sidebar_focus_stop(row, STOP, SidebarStopPlace::Fixed, appearance, cx));
        // In line with the rows of the list, whose own inset is `SESSION_INSET_X`.
        let list =
            crate::app::native_sidebar::render::native_sidebar_list_insets(insets, false, scale);
        // The floating sidebar ends at its own edge.
        let floats = self.sidebar_layout_collapsed();
        let least = px(BOX_WIDTH * scale).min(window.viewport_size().width * 0.6);
        div()
            .relative()
            .w_full()
            .flex_shrink_0()
            .pl(px(list.left + SESSION_INSET_X * scale))
            .pr(px(list.right + SESSION_INSET_X * scale))
            .child(row)
            .when(open, |place| {
                place.child(
                    gpui::deferred(
                        div()
                            .absolute()
                            .top(px((SESSION_HEIGHT + 3.0) * scale))
                            .left(px(list.left + SESSION_INSET_X * scale))
                            .right(px(list.right + SESSION_INSET_X * scale))
                            .when(!floats, |place| place.min_w(least))
                            .child(self.render_flow_new_lane_box(owner, appearance, window, cx)),
                    )
                    .with_priority(15),
                )
            })
            .into_any_element()
    }

    fn render_flow_new_lane_box(
        &self,
        row: menus::MenuOwner,
        appearance: &SidebarAppearance,
        window: &Window,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        let scale = appearance.scale;
        let offered = self.flow_new_lane_offers(cx);
        let Some(open) = &self.native_sidebar.flow.new_lane else {
            return div().into_any_element();
        };
        let radius = px(UI_RADIUS_PANEL * scale);
        let fill = titlebar_popup_menu_background();
        // Over an art theme the blurred artwork, as under the sidebar's menus.
        let backdrop = floating_glass_active(window)
            .then(|| floating_glass_backdrop(Corners::all(radius), fill, appearance.light))
            .flatten();
        let looking = || offered.finding.then_some("Flow is looking");
        let said = match offered.along.is_empty() {
            false => Some(("Bring these along", looking())),
            true if offered.name.chars().count() < SHORTEST => None,
            // On the line the answer comes on, so nothing moves when it is there.
            true => Some((
                looking().unwrap_or("No chat fits this name. It starts empty."),
                None,
            )),
        };
        let empty = offered.name.is_empty();
        let notes = !self.sidebar_layout_collapsed() || self.sidebar_width >= NOTES_NEED * scale;
        let ticks = offered
            .along
            .into_iter()
            .map(|along| {
                let on = open.takes(&along);
                self.render_flow_new_lane_tick(along, on, notes, appearance, cx)
            })
            .collect::<Vec<_>>();
        v_flex()
            .id("native-flow-new-lane-box")
            .relative()
            .occlude()
            .w_full()
            .p(px(10.0 * scale))
            .gap(px(8.0 * scale))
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
            .on_click(|_, _, cx| cx.stop_propagation())
            .on_mouse_down_out(
                cx.listener(move |app, event: &gpui::MouseDownEvent, _, cx| {
                    // A press on the row closes it by itself.
                    let on_row = |row: Bounds<Pixels>| row.contains(&event.position);
                    if !row.get().is_some_and(on_row) {
                        app.close_flow_new_lane(cx);
                    }
                }),
            )
            .on_action(cx.listener(|app, _: &Escape, _, cx| {
                cx.stop_propagation();
                app.close_flow_new_lane(cx);
            }))
            .child(
                div()
                    .font_weight(FontWeight::MEDIUM)
                    .child(ghostex_i18n::tr("What are you working on?")),
            )
            .child(flow_field(&open.input, appearance, window, cx))
            .children(said.map(|(said, more)| {
                h_flex()
                    .justify_between()
                    .gap(px(8.0 * scale))
                    .text_size(px(SIDEBAR_NOTE_TEXT_SIZE * scale))
                    .text_color(appearance.muted)
                    .child(div().min_w_0().child(ghostex_i18n::tr(said)))
                    .children(more.map(|more| {
                        div()
                            .min_w_0()
                            .truncate()
                            .text_size(px(UI_TEXT_MIN * scale))
                            .child(ghostex_i18n::tr(more))
                    }))
            }))
            .when(!ticks.is_empty(), |card| {
                card.child(
                    v_flex()
                        .mx(px(-4.0 * scale))
                        .mt(px(-4.0 * scale))
                        .children(ticks),
                )
            })
            .child(self.render_flow_make_lane_button(empty, appearance, cx))
            .into_any_element()
    }

    fn render_flow_new_lane_tick(
        &self,
        along: Along,
        on: bool,
        note: bool,
        appearance: &SidebarAppearance,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        let scale = appearance.scale;
        let title = crate::app::screenshot_mode::masked_string(along.title);
        let id = along.id;
        h_flex()
            .id(gpui::SharedString::from(format!("flow-along-{id}")))
            .role(gpui::Role::CheckBox)
            .aria_label(title.clone())
            .aria_toggled(crate::app::window::native_modal_kit::a11y_toggled(on))
            .min_h(px(28.0 * scale))
            .px(px(4.0 * scale))
            .gap(px(8.0 * scale))
            .rounded(px(UI_RADIUS_SMALL * scale))
            .hover(|row| row.bg(titlebar_popup_menu_hover_color()))
            .child(flow_tick(on, appearance))
            .child(div().flex_1().min_w_0().map(|name| {
                match note {
                    true => name.truncate().child(title),
                    // Too narrow for the note: a name may take a second line, so two alike differ.
                    false => name
                        .py(px(3.0 * scale))
                        .line_clamp(2)
                        .text_ellipsis()
                        .child(title),
                }
            }))
            .when(note, |row| {
                row.child(
                    div()
                        .flex_shrink_0()
                        .max_w(relative(0.4))
                        .truncate()
                        .text_size(px(SIDEBAR_NOTE_TEXT_SIZE * scale))
                        .text_color(appearance.muted)
                        .child(along.note),
                )
            })
            .on_click(cx.listener(move |app, _, _, cx| {
                cx.stop_propagation();
                if let Some(open) = &mut app.native_sidebar.flow.new_lane {
                    open.ticks.insert(id.clone(), !on);
                    app.notify_native_sidebar(cx);
                }
            }))
            .into_any_element()
    }

    fn render_flow_make_lane_button(
        &self,
        disabled: bool,
        appearance: &SidebarAppearance,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        let scale = appearance.scale;
        let fills =
            crate::app::window::native_modal_kit::primary_button_fills_for(appearance.light);
        let color = |color: gpui::Rgba| gpui::Hsla::from(color);
        h_flex()
            .id("native-flow-make-lane")
            .role(gpui::Role::Button)
            .aria_label("Make lane")
            .h(px(30.0 * scale))
            .justify_center()
            .rounded(px(UI_RADIUS_SMALL * scale))
            .bg(color(fills.rest))
            .font_weight(FontWeight::MEDIUM)
            .when(disabled, |button| button.opacity(0.5))
            .on_hover(cx.listener(|app, over: &bool, _, cx| {
                app.hold_flow_new_lane_offers(*over, cx);
            }))
            .when(!disabled, |button| {
                button
                    .cursor_pointer()
                    .hover(move |button| button.bg(color(fills.hover)))
                    .active(move |button| button.bg(color(fills.pressed)))
                    .on_click(cx.listener(|app, _, window, cx| {
                        cx.stop_propagation();
                        app.make_flow_lane(window, cx);
                    }))
            })
            .child(ghostex_i18n::tr("Make lane"))
            .into_any_element()
    }
}

/// The box in front of something to tick.
pub(super) fn flow_tick(on: bool, appearance: &SidebarAppearance) -> gpui::Div {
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

/// A text field in the sidebar's measures: the app's own, whose edge turns to the muted text
/// colour while it has the keyboard (`modal_text_input`).
fn flow_field(
    input: &Entity<InputState>,
    appearance: &SidebarAppearance,
    window: &Window,
    cx: &gpui::App,
) -> AnyElement {
    let scale = appearance.scale;
    let focused = input.read(cx).focus_handle(cx).is_focused(window);
    h_flex()
        .w_full()
        .h(px(30.0 * scale))
        .px(px(8.0 * scale))
        .rounded(px(UI_RADIUS_SMALL * scale))
        .border_1()
        .border_color(match focused {
            true => appearance.muted,
            false => appearance.foreground.opacity(0.14),
        })
        .bg(appearance.foreground.opacity(0.05))
        // The field's own right-click menu opens (window/text_field_menu.rs).
        .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
        .child(
            Input::new(input)
                .with_size(ComponentSize::Small)
                .appearance(false)
                .bordered(false)
                .focus_bordered(false)
                .w_full()
                .px(px(0.0))
                .py(px(0.0))
                .text_size(px(13.0 * scale))
                .text_color(appearance.foreground),
        )
        .into_any_element()
}
