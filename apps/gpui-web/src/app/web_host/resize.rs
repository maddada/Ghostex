//! Dragging the page's two dividers: the sidebar's edge, and the line between the chat and the side
//! panel. The grab strips and their hover line are the desktop's (`render/resize_rail.rs`), and so
//! are the limits; the widths are kept in the browser's localStorage.

use gpui::{
    AnyElement, Context, DispatchPhase, InteractiveElement as _, IntoElement, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, Window, div, prelude::FluentBuilder as _, px,
    relative,
};
use gpui_component::h_flex;

use crate::GhostexGpuiApp;
use crate::app::consts::*;
use crate::app::helpers::*;
use crate::app::model::WorkspaceSplitAxis;
use crate::app::render::resize_rail::*;

const SIDEBAR_WIDTH_KEY: &str = "ghostex-web-sidebar-width";
const SPLIT_RATIO_KEY: &str = "ghostex-web-side-panel-split";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum WebRail {
    Sidebar,
    SidePanel,
}

pub(crate) struct WebResize {
    /// The rail being dragged, the pointer's x at the press and the value it started from.
    dragging: Option<(WebRail, f32, f32)>,
    hovered: Option<WebRail>,
    /// The width the sidebar was left at. It is drawn narrower while the window has no room for it.
    sidebar_width: f32,
    /// The chat column's share of the work area while the side panel is open.
    split_ratio: f32,
    /// The window has too little room for the chat and an open side panel beside each other
    /// (`web_sync_panel_room`).
    no_room_for_panel: bool,
}

impl WebResize {
    pub(crate) fn saved() -> Self {
        Self {
            dragging: None,
            hovered: None,
            sidebar_width: saved_sidebar_width(),
            split_ratio: saved_number(SPLIT_RATIO_KEY).unwrap_or(WORKAREA_SPLIT_DEFAULT_RATIO),
            no_room_for_panel: false,
        }
    }
}

/// The sidebar's width as this browser last left it, or the desktop's default.
pub(crate) fn saved_sidebar_width() -> f32 {
    clamp_sidebar_width(
        saved_number(SIDEBAR_WIDTH_KEY).unwrap_or(DEFAULT_SIDEBAR_WIDTH),
        SIDEBAR_MAX_WIDTH,
    )
}

fn local_storage() -> Option<web_sys::Storage> {
    web_sys::window()?.local_storage().ok()?
}

pub(crate) fn saved_number(key: &str) -> Option<f32> {
    let value: f32 = local_storage()?.get_item(key).ok()??.parse().ok()?;
    value.is_finite().then_some(value)
}

pub(crate) fn save_number(key: &str, value: f32) {
    if let Some(storage) = local_storage() {
        let _ = storage.set_item(key, &value.to_string());
    }
}

impl GhostexGpuiApp {
    /// CDXC:WebGpui 2026-12-25 DECISION:
    /// User (pick-fixes page, "board"): "Share the space. The board takes only the room beside the chat. If there isn't enough for both, it covers the chat, and opening a chat closes the board." Before, the chat kept its 388pt and what was left of the board in a narrow window was a sliver. "Enough for both" is what the desktop keeps for the same two (`workarea_min_width_beside_open_view`), with the sidebar at its narrowest, since it makes way for the panel first. The side panel's other views and the side chat are tabs of the same panel, so they follow the same rule.
    pub(crate) fn web_side_panel_covers_chat(&self) -> bool {
        self.web_side_panel_open() && self.web_resize.no_room_for_panel
    }

    /// Works out whether this window has room for the chat and the side panel. Runs before each
    /// frame's layout, after `sync_web_narrow_window`.
    pub(crate) fn web_sync_panel_room(&mut self, window: &Window) {
        let room = self.web_workarea_width(window, SIDEBAR_MIN_WIDTH);
        self.web_resize.no_room_for_panel = room < workarea_min_width_beside_open_view();
    }

    /// The width inside the work area's card, beside a sidebar this wide while one is docked.
    fn web_workarea_width(&self, window: &Window, sidebar_width: f32) -> f32 {
        let docked = !self.sidebar_layout_collapsed();
        let sidebar = if docked {
            sidebar_width + SIDEBAR_DIVIDER_WIDTH
        } else {
            0.0
        };
        window.bounds().size.width.as_f32()
            - self.sidebar_rail_width()
            - sidebar
            - self.work_area_frame_left_gutter(docked)
            - WORK_AREA_FRAME_MARGIN
            - 2.0 * WORK_AREA_FRAME_BORDER
    }

    /// The same, less the side panel's divider while that is open.
    fn web_workarea_span(&self, window: &Window) -> f32 {
        let divider = if self.web_side_panel_open() {
            WORKSPACE_SPLIT_HANDLE_THICKNESS
        } else {
            0.0
        };
        (self.web_workarea_width(window, self.sidebar_width) - divider).max(1.0)
    }

    fn web_split_ratio(&self, window: &Window) -> f32 {
        workarea_split_ratio_for_span(self.web_resize.split_ratio, self.web_workarea_span(window))
    }

    /// Whether the header is narrow enough to drop its labels (`workarea_header_compact`).
    pub(crate) fn web_header_compact(&self, window: &Window) -> bool {
        let share = if self.web_side_panel_open() {
            self.web_split_ratio(window)
        } else {
            1.0
        };
        self.web_workarea_span(window) * share < WORKAREA_HEADER_COMPACT_WIDTH
    }

    /// Whether the header is as narrow as a phone's, where the chat's title needs the room its
    /// history arrows take. Not beside an open side panel, whose own strip has the panel toggles.
    pub(crate) fn web_header_phone_sized(&self, window: &Window) -> bool {
        !self.web_side_panel_open()
            && self.web_workarea_span(window) < WORKAREA_AGENTS_COLUMN_MIN_WIDTH
    }

    /// The widest the sidebar can be and still leave the work area its room.
    fn web_sidebar_max_width(&self, window: &Window) -> f32 {
        if self.sidebar_hidden_for_narrow_window {
            // It opens over the work area, which has its own limit (app/floating_reveal/).
            return SIDEBAR_MAX_WIDTH;
        }
        let room = window.bounds().size.width.as_f32()
            - self.sidebar_rail_width()
            - SIDEBAR_DIVIDER_WIDTH
            - WORK_AREA_FRAME_GUTTER_WIDTH
            - if self.web_side_panel_covers_chat() {
                WORKAREA_VIEW_PANEL_MIN_WIDTH
            } else if self.web_side_panel_open() {
                workarea_min_width_beside_open_view()
            } else {
                WORKSPACE_MIN_WIDTH
            };
        SIDEBAR_MAX_WIDTH.min(room)
    }

    /// Keeps the drawn sidebar inside the window; the width it was left at comes back with the room.
    pub(crate) fn web_fit_sidebar_width(&mut self, window: &Window) {
        self.sidebar_width = clamp_sidebar_width(
            self.web_resize.sidebar_width,
            self.web_sidebar_max_width(window),
        );
    }

    fn web_start_resize(
        &mut self,
        rail: WebRail,
        event: &MouseDownEvent,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        if event.click_count > 1 {
            // A double click puts the desktop's width back.
            match rail {
                WebRail::Sidebar => {
                    self.sidebar_width = DEFAULT_SIDEBAR_WIDTH;
                    self.web_resize.sidebar_width = DEFAULT_SIDEBAR_WIDTH;
                }
                WebRail::SidePanel => self.web_resize.split_ratio = WORKAREA_SPLIT_DEFAULT_RATIO,
            }
            self.web_end_resize(rail, cx);
            return;
        }
        let from = match rail {
            WebRail::Sidebar => self.sidebar_width,
            WebRail::SidePanel => self.web_split_ratio(window),
        };
        self.web_resize.dragging = Some((rail, event.position.x.as_f32(), from));
        cx.notify();
    }

    fn web_end_resize(&mut self, rail: WebRail, cx: &mut Context<Self>) {
        self.web_resize.dragging = None;
        match rail {
            WebRail::Sidebar => save_number(SIDEBAR_WIDTH_KEY, self.web_resize.sidebar_width),
            WebRail::SidePanel => save_number(SPLIT_RATIO_KEY, self.web_resize.split_ratio),
        }
        cx.notify();
    }

    fn web_resize_to(&mut self, x: f32, window: &Window, cx: &mut Context<Self>) {
        let Some((rail, start, from)) = self.web_resize.dragging else {
            return;
        };
        match rail {
            WebRail::Sidebar => {
                self.web_resize.sidebar_width =
                    clamp_sidebar_width(from + x - start, self.web_sidebar_max_width(window));
                self.sidebar_width = self.web_resize.sidebar_width;
            }
            WebRail::SidePanel => {
                let width = self.web_workarea_span(window);
                self.web_resize.split_ratio =
                    workarea_split_ratio_for_span(from + (x - start) / width, width);
            }
        }
        cx.notify();
    }

    /// While a divider is held the whole window follows the pointer, whatever is under it.
    pub(crate) fn render_web_resize_listener(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (rail, ..) = self.web_resize.dragging?;
        let app = cx.weak_entity();
        Some(
            gpui::canvas(
                |_, _, _| {},
                move |_, _, window, _| {
                    window.on_mouse_event({
                        let app = app.clone();
                        move |event: &MouseMoveEvent, phase, window, cx| {
                            if phase != DispatchPhase::Capture {
                                return;
                            }
                            let _ = app.update(cx, |app, cx| {
                                // Released outside the page.
                                if event.pressed_button != Some(MouseButton::Left) {
                                    app.web_end_resize(rail, cx);
                                } else {
                                    app.web_resize_to(event.position.x.as_f32(), window, cx);
                                }
                            });
                            cx.stop_propagation();
                        }
                    });
                    window.on_mouse_event(move |event: &MouseUpEvent, phase, _, cx| {
                        if phase == DispatchPhase::Capture && event.button == MouseButton::Left {
                            let _ = app.update(cx, |app, cx| app.web_end_resize(rail, cx));
                        }
                    });
                },
            )
            .absolute()
            .size_0()
            .into_any_element(),
        )
    }

    fn render_web_grab_strip(
        &self,
        id: String,
        rail: WebRail,
        side: ResizeRailGrabSide,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let shown = self.web_resize.hovered == Some(rail)
            || self
                .web_resize
                .dragging
                .is_some_and(|(dragged, ..)| dragged == rail);
        resize_rail_grab_strip(id.clone(), WorkspaceSplitAxis::Horizontal, side)
            .on_hover(cx.listener(move |app, hovered: &bool, _, cx| {
                app.web_resize.hovered = hovered.then_some(rail);
                cx.notify();
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |app, event: &MouseDownEvent, window, cx| {
                    window.prevent_default();
                    cx.stop_propagation();
                    app.web_start_resize(rail, event, window, cx);
                }),
            )
            .when(shown, |strip| {
                strip.child(resize_rail_hover_line(
                    format!("{id}-line"),
                    WorkspaceSplitAxis::Horizontal,
                    side,
                ))
            })
    }

    /// The gutter between the sidebar and the card. It draws nothing of its own; its grab strip
    /// sits on the card's left border (the desktop's `render_sidebar_resize_divider`).
    pub(crate) fn render_web_sidebar_divider(&self, cx: &mut Context<Self>) -> AnyElement {
        div()
            .relative()
            .h_full()
            .w(px(SIDEBAR_DIVIDER_WIDTH))
            .flex_none()
            .child(crate::app::element::work_area_frame_sidebar_edge_marker())
            .child(resize_rail_deferred_strip(
                div()
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .left(px(WORK_AREA_FRAME_MARGIN))
                    .w(px(SIDEBAR_DIVIDER_WIDTH))
                    .child(self.render_web_grab_strip(
                        "web-sidebar-resize".to_string(),
                        WebRail::Sidebar,
                        ResizeRailGrabSide::FrameEdge,
                        cx,
                    )),
            ))
            .into_any_element()
    }

    /// One row of the work area: the chat's side and, while it is open, the side panel's, with the
    /// divider between them. The band and the body are two such rows, so they always split alike.
    /// `expanded` gives the whole row to the panel.
    pub(crate) fn web_workarea_split_row(
        &self,
        segment: &'static str,
        leading: AnyElement,
        trailing: Option<AnyElement>,
        expanded: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let row = h_flex().w_full().min_w_0().items_stretch();
        let Some(trailing) = trailing else {
            return row.child(div().flex_1().min_w_0().child(leading));
        };
        if expanded {
            return row.child(div().flex_1().min_w_0().child(trailing));
        }
        let ratio = self.web_split_ratio(window);
        row.child(
            div()
                .flex_grow(ratio)
                .flex_shrink(1.0)
                .flex_basis(relative(0.0))
                .min_w(px(WORKAREA_AGENTS_COLUMN_MIN_WIDTH))
                .overflow_hidden()
                .child(leading),
        )
        .child(
            div()
                .relative()
                .flex_shrink_0()
                .h_auto()
                .w(px(WORKSPACE_SPLIT_HANDLE_THICKNESS))
                .bg(workspace_pane_border_color())
                .child(resize_rail_deferred_strip(self.render_web_grab_strip(
                    format!("web-side-panel-resize-{segment}"),
                    WebRail::SidePanel,
                    ResizeRailGrabSide::Leading,
                    cx,
                ))),
        )
        .child(
            div()
                .flex_grow(1.0 - ratio)
                .flex_shrink(1.0)
                .flex_basis(relative(0.0))
                .min_w_0()
                .overflow_hidden()
                .child(trailing),
        )
    }
}
