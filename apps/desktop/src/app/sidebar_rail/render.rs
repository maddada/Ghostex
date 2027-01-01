//! Drawing the rail: a 52pt column at the window's left, Toggle sidebar in the slot at its top
//! (the sidebar's top row's height), the pinned icons that stay in view, the arrow that opens the
//! others and ⋯ (fold.rs), an item that is not in view while its page shows (under a dashed line),
//! and at its foot Docs, Usage, the account usage toggle and the Settings gear.

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, AppContext as _, Context, Hsla, InteractiveElement as _, IntoElement, MouseButton,
    MouseDownEvent, ParentElement as _, Render, StatefulInteractiveElement as _, Styled as _,
    Window, div, px,
};
use gpui_component::ElementExt as _;
use gpui_component::v_flex;

use ghostex_gx_core::sidebar_rail::{
    RAIL_ALL_PANES_ITEM, RAIL_FLOW_ITEM, RAIL_FOOT_ITEM, RAIL_ITEMS, RailKept, RailSection,
    is_rail_foot_item, is_rail_window_item, rail_item,
};

use super::fold::{rail_attention_dot, rail_fold_clip};
use super::model::*;
use super::tooltip::RailTooltipExt as _;
use crate::GhostexGpuiApp;
use crate::app::helpers::*;
use crate::app::native_sidebar::appearance::SidebarAppearance;
use crate::app::native_sidebar::menus::press_position;

impl Render for RailDragPreview {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        match &self.artwork {
            RailDragArtwork::Button(face) => div()
                .size(px(RAIL_BUTTON))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(RAIL_BUTTON_RADIUS))
                .bg(self.fill)
                .border_1()
                .border_color(self.border)
                .child(rail_button_artwork(face, self.color))
                .into_any_element(),
            RailDragArtwork::Separator => div()
                .w(px(RAIL_BUTTON))
                .h(px(18.0))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(6.0))
                .bg(self.fill)
                .border_1()
                .border_color(self.border)
                .child(div().w(px(22.0)).h(px(1.5)).rounded_full().bg(self.color))
                .into_any_element(),
        }
    }
}

/// A button's artwork: its image (a link's site icon) or its outline icon.
pub(super) fn rail_button_artwork(face: &RailButtonFace, color: Hsla) -> AnyElement {
    match &face.image {
        Some(image) => gpui::img(image.clone())
            .size(px(16.0))
            .rounded(px(3.0))
            .into_any_element(),
        None => gpui::svg()
            .size(px(face.icon_size))
            .path(face.icon.clone())
            .text_color(color)
            .into_any_element(),
    }
}

/// Whether a lit `key` has something open to get back to, so it stays in sight when it is tucked
/// away. Hey Ghostex listens all the time, and its pill shows that already; the overview is left with
/// a click on a pane.
fn has_page(key: &str) -> bool {
    key != "heyGhostex" && key != RAIL_ALL_PANES_ITEM
}

/// The face of rail item `key`.
fn rail_item_face(key: &'static str) -> RailButtonFace {
    #[cfg(not(ghostex_web))]
    if key == crate::app::hey_ghostex::rail::RAIL_KEY {
        use crate::app::hey_ghostex::rail::{Now, now};
        let now = now();
        return RailButtonFace {
            label: now.label().to_string(),
            icon: gpui::SharedString::new_static(if now == Now::Listens {
                "titlebar/microphone.svg"
            } else {
                "titlebar/microphone-off.svg"
            }),
            icon_size: RAIL_ICON,
            image: None,
        };
    }
    RailButtonFace {
        label: rail_item(key).map_or(key, |item| item.label).to_string(),
        icon: gpui::SharedString::new_static(rail_item_icon(key)),
        icon_size: rail_item_icon_size(key),
        image: None,
    }
}

/// Where the divider beside the docked sidebar starts, from the rail's top: the window's top edge.
/// The body row starts the rail one work area frame gutter down (`WORK_AREA_FRAME_MARGIN` in
/// helpers/work_area_frame.rs), in the web page too.
const RAIL_DIVIDER_TOP: f32 = -crate::app::helpers::WORK_AREA_FRAME_MARGIN;

/// The rail-coloured tab under the macOS lights, for a surface whose top-left corner is at window
/// (`left`, `top`) and steps around them: the work area card with the sidebar hidden
/// (`work_area_card_notch`) and the floating panels that join the rail (`floating_reveal_lights_tab`).
/// One shape for both, so the panel's step lands exactly on the card's: it ends
/// `mac_lights_tab_right` in from the window's left, at the header's bottom.
#[cfg(not(ghostex_web))]
pub(crate) fn window_lights_tab(left: f32, top: f32) -> crate::app::element::WorkAreaCardNotch {
    crate::app::element::WorkAreaCardNotch {
        width: crate::app::helpers::mac_lights_tab_right() - left,
        height: WORK_AREA_FRAME_MARGIN + crate::app::consts::WORKAREA_HEADER_HEIGHT - top,
    }
}

/// The straight 2px horizontal drop-reorder line (matching `native_sidebar/drop_lines.rs`).
const RAIL_DROP_LINE_HEIGHT: f32 = 2.0;
const RAIL_DROP_LINE_COLOR: u32 = 0x60a5fa;
/// Padding above and below each rail slot so `pb + border_t + pt == RAIL_GAP` and the 2px drop
/// line sits centered in the gap between icons.
const RAIL_SLOT_PAD_Y: f32 = (RAIL_GAP - RAIL_DROP_LINE_HEIGHT) / 2.0;
/// A button's slot, from one button to the next.
pub(super) const RAIL_SLOT: f32 = RAIL_BUTTON + RAIL_GAP;
/// A separator, and its slot.
const RAIL_SEPARATOR: f32 = 16.0;
const RAIL_SEPARATOR_SLOT: f32 = RAIL_SEPARATOR + RAIL_GAP;
/// The line under Classic and Flow while they stand first, and its slot with the gap under it.
const RAIL_WINDOW_LINE: f32 = 1.5;
const RAIL_WINDOW_LINE_SLOT: f32 = RAIL_WINDOW_LINE + RAIL_GAP;
/// The least space between the rail's top and bottom groups.
const RAIL_SPACER_MIN: f32 = 16.0;
/// The dashed line's own height, its margins included (`rail_dashed_line`).
const RAIL_DASHED_LINE: f32 = 7.0;

/// Wraps a rail entry (pinned icon, separator, or ⋯) in a flat, non-rounded drop slot whose top
/// edge draws a plain straight 2px horizontal line centered between icons while a rail drag hovers
/// over it.
///
/// CDXC:Sidebar 2026-11-22 DECISION:
/// User: the curved drop-position line (from `border_t_2` on a rounded rail button) looked wrong;
/// use a plain straight horizontal line between icons (and separators), matching the sidebar's
/// drag-reorder line (`native_sidebar/drop_lines.rs`).
pub(super) fn rail_drop_slot(
    child: AnyElement,
    drop_target: Option<RailDropTarget>,
    cx: &mut Context<GhostexGpuiApp>,
) -> AnyElement {
    let slot = div()
        .flex_shrink_0()
        .w(px(RAIL_BUTTON))
        .flex()
        .justify_center()
        .pt(px(RAIL_SLOT_PAD_Y))
        .pb(px(RAIL_SLOT_PAD_Y))
        .border_t(px(RAIL_DROP_LINE_HEIGHT))
        .border_color(gpui::transparent_black())
        .child(child);
    let Some(target) = drop_target.filter(|_| !cfg!(ghostex_web)) else {
        return slot.into_any_element();
    };
    slot.drag_over::<DraggedRailItem>(|style, _, _, _| {
        style.border_color(gpui::rgb(RAIL_DROP_LINE_COLOR))
    })
    .on_drop(
        cx.listener(move |app, dragged: &DraggedRailItem, _window, cx| {
            app.move_sidebar_rail_pin(&dragged.key, target, cx);
        }),
    )
    .into_any_element()
}

/// One group's entries by where they are drawn, each in the rail's order.
#[derive(Default)]
struct RailGroup {
    kept: Vec<RailEntry>,
    tucked: Vec<RailEntry>,
    showing: Vec<RailEntry>,
}

impl From<Vec<RailEntry>> for RailGroup {
    fn from(entries: Vec<RailEntry>) -> Self {
        let mut group = Self::default();
        for entry in entries {
            match entry.place {
                RailPlace::Kept => group.kept.push(entry),
                RailPlace::Tucked => group.tucked.push(entry),
                RailPlace::Showing => group.showing.push(entry),
            }
        }
        group
    }
}

fn rail_entries_height(entries: &[RailEntry]) -> f32 {
    entries.iter().map(|entry| entry.height).sum()
}

/// How one button is drawn.
#[derive(Clone, Copy)]
struct RailButtonLook {
    on: bool,
    temporary: bool,
}

impl GhostexGpuiApp {
    /// The rail's width in this window's row in this frame: it slides as it is pinned and hidden.
    pub(crate) fn sidebar_rail_width(&self) -> f32 {
        #[cfg(not(ghostex_web))]
        if !self.gx_air_on()
            && let Some(rail) = self.panel_motion.rail.sampled()
        {
            return rail.extent;
        }
        self.sidebar_rail_width_at_rest()
    }

    /// The same once nothing moves: nothing while the rail is hidden (pinned_open.rs).
    pub(crate) fn sidebar_rail_width_at_rest(&self) -> f32 {
        // Gx Air has no rail (app/gx_air/).
        #[cfg(not(ghostex_web))]
        if self.gx_air_on() {
            return 0.0;
        }
        if super::sidebar_rail_kept_open() {
            RAIL_WIDTH
        } else {
            0.0
        }
    }

    /// The work area frame's gutter left of the card: none beside the rail while the sidebar is
    /// hidden (the card starts at the rail's right edge), the frame's gutter otherwise, less the
    /// divider's 1pt that counts toward it while the sidebar is in the row.
    pub(crate) fn work_area_frame_left_gutter(&self, sidebar_in_row: bool) -> f32 {
        use crate::app::consts::SIDEBAR_DIVIDER_WIDTH;
        if sidebar_in_row {
            WORK_AREA_FRAME_MARGIN - SIDEBAR_DIVIDER_WIDTH
        } else {
            self.work_area_gutter_without_sidebar(self.sidebar_rail_width())
        }
    }

    /// The gutter left of the card with the sidebar hidden and the rail `rail` wide: the card
    /// starts at the rail's edge, and keeps the frame's gutter from the window's with the rail
    /// hidden too.
    pub(crate) fn work_area_gutter_without_sidebar(&self, rail: f32) -> f32 {
        #[cfg(not(ghostex_web))]
        if self.gx_air_on() {
            return 0.0;
        }
        WORK_AREA_FRAME_MARGIN * (1.0 - (rail / RAIL_WIDTH).clamp(0.0, 1.0))
    }

    /// A rail context menu (pinned icon, separator, ⋯ or empty rail space), hung beside `button`
    /// as ⋯'s is, or beside the pointer without one, and drawn by the rail itself.
    ///
    /// CDXC:Sidebar 2026-11-25 WHY:
    /// User: "i can't right click on an icon on the rail to unpin it pls fix". The rail's menus were the sidebar's menus, which only the sidebar draws (`render_native_sidebar_menu`), and the right-click ones opened as a right-click in the sidebar's list does (`show_native_sidebar_menu`), sized from the sidebar's frame and centred across it. With the sidebar hidden nothing drew them (⋯'s neither, in the web page), and its frame was empty, so a menu had no width; with it shown the menu came up over the sidebar, away from the icon. They are the rail's own now (`show_native_rail_menu`): hung beside the icon with the whole window as their room and drawn by the rail (`render_native_rail_menu`), so they show next to every pinned icon (items, agents, hubs, links) whatever the sidebar is doing.
    fn show_sidebar_rail_context_menu(
        &self,
        menu: &serde_json::Value,
        button: Option<gpui::Bounds<gpui::Pixels>>,
        pointer: gpui::Point<gpui::Pixels>,
        key: Option<&str>,
        window: &mut Window,
        cx: &mut gpui::App,
    ) {
        // The gear at the foot has none (`sidebar_rail_item_menu`).
        if menu.as_array().is_some_and(Vec::is_empty) {
            return;
        }
        let anchor = button.unwrap_or(gpui::Bounds {
            origin: pointer,
            size: gpui::size(px(0.0), px(0.0)),
        });
        // Right-click and primary click can open different menus from the same icon.
        let toggle = key.map(|key| (format!("rail-context:{key}"), Some(pointer)));
        Self::show_native_rail_menu(menu, anchor, toggle, window, cx);
    }

    /// One section's pinned entries (separators, links, built-in rail items) in order, each
    /// wrapped in a drop slot targeting its exact `(section, index)`. The tucked away ones are
    /// only counted, not drawn, unless `draw_tucked`.
    fn render_sidebar_rail_section_entries(
        &self,
        section: RailSection,
        keys: &[String],
        kept: &RailKept,
        draw_tucked: bool,
        appearance: &SidebarAppearance,
        cx: &mut Context<Self>,
    ) -> Vec<RailEntry> {
        let mut entries = Vec::new();
        for (index, key) in keys.iter().enumerate() {
            let in_view = kept.contains(key);
            let target = RailDropTarget {
                section,
                index,
                in_view,
            };
            // A rail separator (`sep:<id>`): non-clickable thin line, draggable, right-click menu.
            if ghostex_gx_core::sidebar_rail::is_rail_separator_key(key) {
                let place = RailPlace::of(in_view, false);
                entries.push(RailEntry {
                    button: if place == RailPlace::Kept || draw_tucked {
                        self.render_sidebar_rail_separator(key.clone(), target, appearance, cx)
                    } else {
                        gpui::Empty.into_any_element()
                    },
                    height: RAIL_SEPARATOR_SLOT,
                    place,
                    separator: true,
                    window_kind: false,
                    all_panes: false,
                    dot: false,
                });
                continue;
            }
            let (face, showing, dot) = if let Some(link) = self.sidebar_rail_link_pin(key) {
                // A pinned link (`link:<id>`): its chosen app icon or site icon, its name, its page.
                let face = RailButtonFace {
                    label: link.label,
                    icon: link
                        .icon
                        .unwrap_or_else(|| gpui::SharedString::new_static("titlebar/world.svg")),
                    icon_size: RAIL_ICON,
                    image: link.image,
                };
                (face, link.showing, false)
            } else if ghostex_gx_core::sidebar_rail::rail_extension_pin_id(key).is_some() {
                // A pinned extension view (`ext:<id>`): its icon and title, its view in the side
                // panel. Not drawn while the extension is off or its view can't open here.
                let Some(view) = self.sidebar_rail_extension_pin(key) else {
                    continue;
                };
                let face = RailButtonFace {
                    label: view.title,
                    icon: gpui::SharedString::new_static("titlebar/puzzle.svg"),
                    icon_size: RAIL_ICON,
                    image: view.image,
                };
                (face, view.showing, false)
            } else {
                // The gear is at the foot, wherever its pin sits in the list.
                let Some(item) = rail_item(key).filter(|item| !is_rail_foot_item(item.key)) else {
                    continue;
                };
                let state = self.sidebar_rail_item_state(item.key, cx);
                if !state.available {
                    continue;
                }
                (rail_item_face(item.key), state.showing, state.dot)
            };
            // One of Classic and Flow is always on, so a tucked away one stays behind the arrow (the
            // new user's Flow: CDXC:Sidebar 2026-12-27 in packages/settings-catalog/src/new_rail.rs).
            let shows_itself = showing && has_page(key) && !is_rail_window_item(key);
            let place = RailPlace::of(in_view, shows_itself && !draw_tucked);
            entries.push(RailEntry {
                button: if place != RailPlace::Tucked || draw_tucked {
                    self.render_sidebar_rail_button(
                        key.clone(),
                        face,
                        RailButtonLook {
                            on: showing,
                            temporary: false,
                        },
                        (place != RailPlace::Showing).then_some(target),
                        appearance,
                        cx,
                    )
                } else {
                    gpui::Empty.into_any_element()
                },
                height: RAIL_SLOT,
                place,
                separator: false,
                window_kind: is_rail_window_item(key),
                all_panes: key == RAIL_ALL_PANES_ITEM,
                dot,
            });
        }
        entries
    }

    /// A button that stands at the rail's foot while there is something to tell, with the dot.
    #[cfg(not(ghostex_web))]
    pub(crate) fn sidebar_rail_notice_button(
        &self,
        id: &'static str,
        icon: &'static str,
        words: String,
        appearance: &SidebarAppearance,
        press: impl Fn(&mut Self, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let hover = appearance.hover;
        let words = crate::app::screenshot_mode::masked_string(words).to_string();
        div()
            .id(id)
            .role(gpui::Role::Button)
            .aria_label(words.clone())
            .relative()
            .flex_shrink_0()
            .size(px(RAIL_BUTTON))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(RAIL_BUTTON_RADIUS))
            .cursor_default()
            .hover(move |button| button.bg(hover))
            .child(titlebar_svg_icon(icon, RAIL_ICON, appearance.chrome_icon))
            .child(rail_attention_dot())
            .on_click(cx.listener(move |app, _, _, cx| {
                cx.stop_propagation();
                press(app, cx);
            }))
            .rail_tooltip(
                move |window, cx| {
                    crate::app::native_sidebar::link_chips::sidebar_style_tooltip(
                        words.clone(),
                        window,
                        cx,
                    )
                },
                cx,
            )
            .into_any_element()
    }

    /// The rail's foot, top to bottom, each in its slot: the Account usage switch and the Settings
    /// gear, always there (CDXC:Sidebar 2026-12-27 on gx-core `RAIL_FOOT_ITEM`).
    fn render_sidebar_rail_foot(
        &self,
        appearance: &SidebarAppearance,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let mut foot = Vec::new();
        // CDXC:Achievements 2026-12-27 in native_sidebar/getting_started/mod.rs: with the sidebar
        // hidden, its percent is here.
        if let Some(percent) = self.getting_started_rail_percent(cx) {
            let ring = self
                .render_getting_started_rail_ring(
                    percent,
                    RAIL_BUTTON,
                    RAIL_BUTTON_RADIUS,
                    appearance,
                    cx,
                )
                .rail_tooltip(
                    |window, cx| {
                        crate::app::native_sidebar::link_chips::sidebar_style_tooltip(
                            "Getting started".to_string(),
                            window,
                            cx,
                        )
                    },
                    cx,
                );
            foot.push(rail_drop_slot(ring.into_any_element(), None, cx));
        }
        #[cfg(not(ghostex_web))]
        if let Some(button) = self.render_page_answers_rail_button(appearance, cx) {
            foot.push(rail_drop_slot(button, None, cx));
        }
        let switch = self.render_sidebar_rail_usage_toggle(appearance, cx);
        foot.push(rail_drop_slot(switch, None, cx));
        foot.push(self.render_sidebar_rail_button(
            RAIL_FOOT_ITEM.to_string(),
            rail_item_face(RAIL_FOOT_ITEM),
            RailButtonLook {
                on: false,
                temporary: false,
            },
            None,
            appearance,
            cx,
        ));
        foot
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct SidebarRailKey {
    settings_rev: u64,
    theme_roles_rev: u64,
    has_snapshot: bool,
    line: bool,
    lights_in_rail: bool,
    fullscreen: bool,
    window_active: bool,
    getting_started: Option<u8>,
    overview: bool,
}

/// Cached GPUI view hosting the sidebar rail so frames driven only by child chat views (scroll
/// ticks, composer animations, caret blinks, and 30 FPS indicator pulses) replay the rail from
/// GPUI's retained cache instead of rebuilding every icon, tooltip, and drop slot.
pub(super) struct SidebarRailHost {
    app: gpui::WeakEntity<GhostexGpuiApp>,
}

impl Render for SidebarRailHost {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        match self.app.upgrade() {
            Some(app) => app.update(cx, |app, cx| app.render_sidebar_rail_inner(window, cx)),
            None => div().into_any_element(),
        }
    }
}

impl GhostexGpuiApp {
    /// The rail column, left of the sidebar, from the window's top to its bottom.
    pub(crate) fn render_sidebar_rail(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        self.settle_sidebar_rail_fold(window, cx);
        let key = SidebarRailKey {
            settings_rev: crate::shared_settings::shared_sidebar_settings_snapshot().revision(),
            theme_roles_rev: crate::app::helpers::theme_roles_revision(),
            has_snapshot: self.native_sidebar.snapshot.is_some(),
            line: self.sidebar_rail_line_shown(),
            lights_in_rail: self.window_lights_in_rail(),
            fullscreen: window.is_fullscreen(),
            window_active: window.is_window_active(),
            getting_started: self.getting_started_rail_percent(cx),
            overview: self
                .sidebar_rail_item_state(RAIL_ALL_PANES_ITEM, cx)
                .showing,
        };

        let app = cx.weak_entity();
        let host = self
            .sidebar_rail
            .host
            .get_or_insert_with(|| cx.new(|_| SidebarRailHost { app }))
            .clone();
        if window.view_was_notified(cx.entity_id()) || self.sidebar_rail.host_key.get() != Some(key)
        {
            self.sidebar_rail.host_key.set(Some(key));
            window.render_view_this_frame(host.entity_id());
        }
        gpui::AnyView::from(host)
            .cached(
                gpui::StyleRefinement::default()
                    .w(px(RAIL_WIDTH))
                    .h_full()
                    .flex_shrink_0(),
            )
            .into_any_element()
    }

    /// The rail as the floating panel draws it while it is hidden: the same column, at the same
    /// place in the window (pinned_open.rs).
    #[cfg(not(ghostex_web))]
    pub(crate) fn render_sidebar_rail_in_reveal(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        self.settle_sidebar_rail_fold(window, cx);
        super::draw_in_reveal(|| self.render_sidebar_rail_inner(window, cx))
    }

    /// Whether the line between the rail and the docked sidebar is drawn.
    ///
    /// CDXC:Sidebar 2026-12-27 DECISION:
    /// User: "im seeing the rail's right border line disappear when the animation begins (i think no need for this)". It stays for as long as the sidebar beside it is in sight, so it goes once a closing sidebar has slid away; hidden or floating there is still no line (CDXC:Sidebar 2026-11-21 below).
    fn sidebar_rail_line_shown(&self) -> bool {
        super::drawn_in_reveal()
            || !self.sidebar_layout_collapsed()
            || self.docked_sidebar_sliding()
    }

    fn render_sidebar_rail_inner(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let appearance = match self.native_sidebar.snapshot.as_ref() {
            Some(snapshot) => SidebarAppearance::from_hud(&snapshot.hud, window),
            None => {
                return div()
                    .w(px(RAIL_WIDTH))
                    .h_full()
                    .flex_shrink_0()
                    .into_any_element();
            }
        };
        // CDXC:Sidebar 2026-11-21 DECISION:
        // User: the gap between Toggle sidebar at the rail's top and Search under it was smaller
        // than the gaps between the other rail buttons; make it the same. Toggle sidebar stays on
        // the window lights' line, and the icon column starts one rail pitch (`RAIL_BUTTON` +
        // `RAIL_GAP`, 44pt) below its centre, so Search is as far from it as every icon from the
        // next.
        //
        // On macOS the window's lights take the top slot (`window_lights_in_rail`; the decision is
        // on the top slot below), so Toggle sidebar and the icons under it move one pitch down.
        let lights_slot = if self.window_lights_in_rail() {
            RAIL_BUTTON + RAIL_GAP
        } else {
            0.0
        };
        let toggle_center =
            crate::app::native_sidebar::navigation::corner_row_top_padding(appearance.scale)
                + crate::app::consts::TITLEBAR_CONTROL_HEIGHT * appearance.scale / 2.0
                + lights_slot;
        // The line beside the docked sidebar starts at the window's top, or under the lights' row
        // while they sit in the rail's top slot, so it never runs between them.
        let divider_top = if lights_slot > 0.0 {
            crate::app::native_sidebar::navigation::corner_row_height(appearance.scale)
        } else {
            RAIL_DIVIDER_TOP
        };
        // A hidden rail has no Toggle sidebar: that is in the sidebar then (pinned_open.rs). Under
        // the macOS lights its slot goes with it, elsewhere the slot is the top row's height.
        let toggle_here = super::sidebar_rail_kept_open();
        let empty_slot = if toggle_here { 0.0 } else { lights_slot };
        let icons_top = toggle_center + RAIL_BUTTON / 2.0 + RAIL_GAP
            - (RAIL_SLOT_PAD_Y + RAIL_DROP_LINE_HEIGHT)
            - empty_slot;
        let layout = sidebar_rail_layout();
        let kept = sidebar_rail_kept(&layout);
        // The icons behind the arrow slide open and shut (fold.rs).
        let fold = self.sidebar_rail.fold.sample(cx.reduce_motion());
        if fold.animating {
            window.request_animation_frame();
        }
        let fold_drawn = fold.extent > 0.0;
        let mut top = RailGroup::from(self.render_sidebar_rail_section_entries(
            RailSection::Top,
            &layout.top,
            &kept,
            fold_drawn,
            &appearance,
            cx,
        ));
        let mut bottom = RailGroup::from(self.render_sidebar_rail_section_entries(
            RailSection::Bottom,
            &layout.bottom,
            &kept,
            fold_drawn,
            &appearance,
            cx,
        ));
        let foot = self.render_sidebar_rail_foot(&appearance, cx);
        // An unpinned item opened from ⋯ shows here while its page is on screen. The side panel
        // views and the feed are no rail items (CDXC:Sidebar 2026-11-21 on gx-core's `RAIL_ITEMS`),
        // so an open view never shows here.
        let temporary: Vec<_> = RAIL_ITEMS
            .iter()
            .filter(|item| {
                !layout.contains(item.key)
                    && !is_rail_foot_item(item.key)
                    && has_page(item.key)
                    && {
                        let state = self.sidebar_rail_item_state(item.key, cx);
                        state.available && state.showing
                    }
            })
            .collect();
        // Classic can be one of them beside a page that is open in it.
        let temporary: Vec<AnyElement> = temporary
            .into_iter()
            .map(|item| {
                self.render_sidebar_rail_button(
                    item.key.to_string(),
                    rail_item_face(item.key),
                    RailButtonLook {
                        on: true,
                        temporary: true,
                    },
                    None,
                    &appearance,
                    cx,
                )
            })
            .collect();
        let has_fold = [&top, &bottom]
            .iter()
            .any(|group| !group.tucked.is_empty() || !group.showing.is_empty());
        // Tucked away icons whose page is on screen, and the temporary one, under the dashed line.
        // Until the fold has slid shut they keep their own place in it: a pick that moved the
        // others would put one of them, and its tooltip, under the pointer.
        let showing: Vec<AnyElement> = [&mut top, &mut bottom]
            .into_iter()
            .flat_map(|group| std::mem::take(&mut group.showing))
            .map(|entry| entry.button)
            .chain(temporary)
            .collect();
        let end_target = |section, in_view| RailDropTarget {
            section,
            index: layout.end_index(section, &kept, in_view),
            in_view,
        };
        let foot_padding = 5.0;
        let foot_height = foot.len() as f32 * RAIL_SLOT;
        let bottom_kept_height = rail_entries_height(&bottom.kept);
        let rail_height = self
            .sidebar_rail
            .frame
            .get()
            .map_or(window.viewport_size().height, |frame| frame.size.height)
            .as_f32();
        // ⋯ is behind the arrow with the icons it adds to, or in view when nothing is tucked away.
        let more_target = end_target(RailSection::Top, !has_fold);
        let window_kinds = top
            .kept
            .iter()
            .take_while(|entry| entry.window_kind || entry.all_panes)
            .count();
        let under_them = top.kept.get(window_kinds);
        if top.kept[..window_kinds]
            .iter()
            .any(|entry| entry.window_kind)
            && under_them.is_some_and(|entry| !entry.separator)
        {
            top.kept
                .insert(window_kinds, rail_window_line(appearance.muted));
        }
        let top_kept_height = rail_entries_height(&top.kept);
        let hidden = [&top, &bottom]
            .iter()
            .flat_map(|group| &group.tucked)
            .filter(|entry| !entry.separator)
            .count();
        let hidden_dot = [&top, &bottom]
            .iter()
            .flat_map(|group| &group.tucked)
            .any(|entry| entry.dot);
        let mut top_children: Vec<AnyElement> =
            top.kept.into_iter().map(|entry| entry.button).collect();
        if has_fold {
            top_children.push(self.render_sidebar_rail_arrow(
                hidden,
                hidden_dot,
                fold,
                end_target(RailSection::Top, true),
                &appearance,
                cx,
            ));
        }
        let showing_height = if showing.is_empty() {
            0.0
        } else {
            RAIL_DASHED_LINE + showing.len() as f32 * RAIL_SLOT
        };
        if !showing.is_empty() {
            top_children.push(rail_dashed_line(appearance.muted));
            top_children.extend(showing);
        }
        let mut spill = None;
        let mut bottom_fold = None;
        if !has_fold {
            top_children.push(self.render_sidebar_rail_more_button(more_target, &appearance, cx));
        } else if fold_drawn {
            // What the rail has left for the opened icons beside ⋯.
            let room = rail_height
                - icons_top
                - top_kept_height
                - RAIL_SLOT
                - showing_height
                - RAIL_SLOT
                - RAIL_SPACER_MIN
                - bottom_kept_height
                - foot_height
                - foot_padding;
            // The ones at the bottom come first, from the lowest up; the top ones get the rest.
            let mut bottom_tucked = bottom.tucked;
            let mut bottom_tucked_height = rail_entries_height(&bottom_tucked);
            let mut bottom_left_over = 0;
            while bottom_tucked_height > room && bottom_left_over < bottom_tucked.len() {
                bottom_tucked_height -= bottom_tucked[bottom_left_over].height;
                bottom_left_over += 1;
            }
            let bottom_left_over: Vec<RailEntry> =
                bottom_tucked.drain(..bottom_left_over).collect();
            let room = room - bottom_tucked_height;
            let mut height = 0.0;
            let mut opened: Vec<AnyElement> = Vec::new();
            let mut left_over: Vec<RailEntry> = Vec::new();
            for entry in top.tucked {
                if left_over.is_empty() && height + entry.height <= room {
                    height += entry.height;
                    opened.push(entry.button);
                } else {
                    left_over.push(entry);
                }
            }
            left_over.extend(bottom_left_over);
            opened.push(self.render_sidebar_rail_more_button(more_target, &appearance, cx));
            height += RAIL_SLOT;
            top_children.push(rail_fold_clip(opened, height, fold.extent, false));
            spill = self.render_sidebar_rail_spill(
                left_over,
                fold,
                icons_top + top_kept_height + RAIL_SLOT + showing_height,
                rail_height,
                window,
            );
            if !bottom_tucked.is_empty() {
                let buttons = bottom_tucked
                    .into_iter()
                    .map(|entry| entry.button)
                    .collect();
                bottom_fold = Some(rail_fold_clip(
                    buttons,
                    bottom_tucked_height,
                    fold.extent,
                    true,
                ));
            }
        }
        if spill.is_none() {
            self.sidebar_rail.fold.spill_frame.set(None);
        }
        let foot_target = end_target(RailSection::Bottom, true);
        // The foot's buttons are in their slots already, so this adds only the drop line, over the
        // gap above them.
        let foot_slot = v_flex()
            .id("ghostex-gpui-sidebar-rail-foot")
            .flex_shrink_0()
            .w(px(RAIL_BUTTON))
            .items_center()
            .mt(px(-RAIL_DROP_LINE_HEIGHT))
            .border_t(px(RAIL_DROP_LINE_HEIGHT))
            .border_color(gpui::transparent_black())
            .children(foot)
            .when(!cfg!(ghostex_web), |foot| {
                foot.drag_over::<DraggedRailItem>(|style, _, _, _| {
                    style.border_color(gpui::rgb(RAIL_DROP_LINE_COLOR))
                })
                .on_drop(cx.listener(
                    move |app, dragged: &DraggedRailItem, _window, cx| {
                        app.move_sidebar_rail_pin(&dragged.key, foot_target, cx);
                    },
                ))
            });
        // The flexible middle spacer pushes bottom-pinned items and the foot down, and doubles as
        // a generous drop target into the start of the bottom group (showing the straight 2px
        // horizontal drop line along its bottom edge, right where the dropped item will land):
        // the opened icons' start while some show there, else the start of the ones that stay.
        let spacer_target = RailDropTarget {
            section: RailSection::Bottom,
            index: 0,
            in_view: bottom_fold.is_none(),
        };
        let spacer = div()
            .id("ghostex-gpui-sidebar-rail-spacer")
            .flex_1()
            .min_h(px(RAIL_SPACER_MIN))
            .w(px(RAIL_BUTTON))
            .border_b(px(RAIL_DROP_LINE_HEIGHT))
            .border_color(gpui::transparent_black())
            .when(!cfg!(ghostex_web), |spacer| {
                spacer
                    .drag_over::<DraggedRailItem>(|style, _, _, _| {
                        style.border_color(gpui::rgb(RAIL_DROP_LINE_COLOR))
                    })
                    .on_drop(
                        cx.listener(move |app, dragged: &DraggedRailItem, _window, cx| {
                            app.move_sidebar_rail_pin(&dragged.key, spacer_target, cx);
                        }),
                    )
            });
        // The rail's menus, drawn from its own frame (`show_sidebar_rail_menu`).
        let in_reveal = super::drawn_in_reveal();
        let frame = self.sidebar_rail.frame.clone();
        let menu = frame
            .get()
            .and_then(|at| self.render_native_rail_menu(at, window, cx));
        v_flex()
            .id("ghostex-gpui-sidebar-rail")
            .on_prepaint(move |rect, _, _| frame.set(Some(rect)))
            .w(px(RAIL_WIDTH))
            .h_full()
            .flex_shrink_0()
            .items_center()
            .pb(px(foot_padding))
            // The whole column, its top slot under the macOS lights included, with a floating
            // panel open or not (CDXC:Titlebar 2026-12-08 on `floating_reveal_lights_tab` in
            // app/floating_reveal/model.rs).
            .bg(sidebar_rail_fill(appearance.glass))
            // Which half has the pointer, for the hidden sidebar's reveal
            // (`sidebar_rail_reveal_hover`); a press starts its wait again.
            .on_mouse_move(
                cx.listener(move |app, event: &gpui::MouseMoveEvent, window, cx| {
                    if in_reveal {
                        return;
                    }
                    let top_half = event.position.y < window.viewport_size().height / 2.0;
                    app.sidebar_rail_reveal_hover(Some(top_half), cx);
                }),
            )
            .on_hover(cx.listener(|app, hovered: &bool, _, cx| {
                app.sidebar_rail.fold.rail_hovered = *hovered;
                if !*hovered {
                    #[cfg(not(ghostex_web))]
                    app.sidebar_rail_reveal_left(cx);
                    #[cfg(ghostex_web)]
                    app.sidebar_rail_reveal_hover(None, cx);
                }
            }))
            .capture_any_mouse_down(cx.listener(|app, _, _, cx| {
                app.sidebar_rail_reveal_hover(None, cx);
            }))
            // Right-clicking empty rail space opens the rail menu (Add separator at top/bottom,
            // Add link…). Buttons, separators and ⋯ stop propagation so their own menus open
            // instead.
            .when(!cfg!(ghostex_web), |rail| {
                rail.on_mouse_down(
                    MouseButton::Right,
                    cx.listener(|app, event: &MouseDownEvent, window, cx| {
                        cx.stop_propagation();
                        let section = if event.position.y >= window.viewport_size().height / 2.0 {
                            RailSection::Bottom
                        } else {
                            RailSection::Top
                        };
                        let menu = app.sidebar_rail_background_menu(section);
                        app.show_sidebar_rail_context_menu(
                            &menu,
                            None,
                            event.position,
                            None,
                            window,
                            cx,
                        );
                    }),
                )
            })
            // CDXC:Sidebar 2026-11-21 DECISION:
            // User: "No right border on the rail: remove the rail's right-side border line, and
            // widen the main area's frame 7px to the left into that space (Rail layout; Classic
            // unchanged)." The rail has no hairline of its own: it shares the sidebar's fill, and
            // with the sidebar hidden the work area card starts at its right edge, taking the
            // frame's gutter and the old hairline (`work_area_frame_left_gutter`). Supersedes the
            // hairline that set the rail apart as a column of its own.
            //
            // CDXC:Sidebar 2026-11-21 DECISION:
            // User: "With the rail on AND the sidebar expanded (docked), draw a thin divider line
            // on the rail's right edge so the rail is separated from the sidebar. It must start at
            // the top of the rail's icon column (below the traffic lights / top bar row) and never
            // overlap the traffic lights; it runs down to the bottom." So the docked sidebar gets
            // the frame's 1px line (`work_area_frame_border_color`, one opaque colour since
            // CDXC:Workarea 2026-12-08), from under the top row to
            // the rail's foot. With the sidebar hidden or floating the rail still has no line of
            // its own (the decision above).
            //
            // CDXC:Sidebar 2026-11-21 DECISION:
            // User (rail, after the traffic lights moved over the sidebar): the divider between
            // the rail and the docked sidebar reaches the very top of the window. The lights sit
            // at the sidebar's top left then (moved the rail's width right), so the line no longer
            // stops under the top row: it starts at the window's top edge, above the rail's own
            // top, across the body row's top gutter (`RAIL_DIVIDER_TOP`), beside Toggle sidebar in
            // the rail's top slot. Supersedes the start "below the traffic lights / top bar row"
            // above; hidden or floating, there is still no line.
            //
            // Since 2026-12-07 the macOS lights are back in the window's corner, over the rail's top
            // slot and reaching into the sidebar (the decision on the top slot below), so there the
            // line starts under their row again (`divider_top`), as the first decision above asked;
            // in full screen, on Windows and on Linux it still reaches the window's top.
            .relative()
            // Above the rail the body row's top gutter shows the sidebar's tint (the work area
            // frame's glass ring); the sidebar's colour at the rail's extra cover laid over it
            // makes the same tint as the rail's, so the rail's column runs to the window's top.
            .when(appearance.glass && RAIL_DIVIDER_TOP < 0.0, |rail| {
                rail.child(
                    div()
                        .absolute()
                        .top(px(RAIL_DIVIDER_TOP))
                        .left_0()
                        .right_0()
                        .h(px(-RAIL_DIVIDER_TOP))
                        .bg(rail_glass_gutter_tint(sidebar_glass_tint())),
                )
            })
            .when(self.sidebar_rail_line_shown(), |rail| {
                rail.child(
                    div()
                        .id("ghostex-gpui-sidebar-rail-divider")
                        .absolute()
                        .top(px(divider_top))
                        .bottom_0()
                        .right_0()
                        .w(px(1.0))
                        .bg(crate::app::helpers::work_area_frame_border_color()),
                )
            })
            // The top slot, the sidebar's top row's height: Toggle sidebar on that row's line, in
            // a drag band (`render_sidebar_rail_sidebar_toggle`). The divider runs past it to the
            // window's top.
            //
            // CDXC:Sidebar 2026-12-07 DECISION:
            // User (window buttons page, Q772 B, Q773 "rail top", Q774 "always in corner"): macOS only, "Layout B: the window buttons take the rail's top slot, and Toggle sidebar and the rail icons move one slot down. In full screen it's as today." and "With the rail on, the window buttons always show in the corner." So on macOS outside full screen the traffic lights sit at AppKit's place in the window's corner (`workspace_traffic_light_position`) on the rail's top row, reaching into the sidebar, and the band under them holds Toggle sidebar one rail pitch lower (`lights_slot`), with the icons hanging from it as before. Full screen, Windows and Linux keep Toggle sidebar in the top slot. Supersedes the 2026-11-21 decision that moved the lights the rail's width right, onto the sidebar.
            .child(super::drag_region_unless_in_reveal(
                v_flex()
                    .id("ghostex-gpui-sidebar-rail-top")
                    .w_full()
                    .h(px(icons_top))
                    .flex_shrink_0()
                    .items_center()
                    .pt(px(
                        crate::app::native_sidebar::navigation::corner_row_top_padding(
                            appearance.scale,
                        ) + lights_slot,
                    ))
                    .when(toggle_here, |top| {
                        top.child(self.render_sidebar_rail_sidebar_toggle(&appearance, cx))
                    }),
            ))
            .child(
                v_flex()
                    .id("ghostex-gpui-sidebar-rail-icons")
                    .flex_shrink_1()
                    .min_h_0()
                    .w_full()
                    .items_center()
                    .overflow_y_scroll()
                    .children(top_children),
            )
            .child(spacer)
            .children(bottom_fold)
            .when(!bottom.kept.is_empty(), |rail| {
                rail.child(
                    v_flex()
                        .id("ghostex-gpui-sidebar-rail-bottom")
                        .flex_shrink_1()
                        .min_h_0()
                        .w_full()
                        .items_center()
                        .overflow_y_scroll()
                        .children(bottom.kept.into_iter().map(|entry| entry.button)),
                )
            })
            .child(foot_slot)
            .child(self.render_sidebar_rail_pointer_watch(cx))
            .children(spill)
            .children(menu)
            .into_any_element()
    }

    fn render_sidebar_rail_button(
        &self,
        key: String,
        face: RailButtonFace,
        look: RailButtonLook,
        drop_target: Option<RailDropTarget>,
        appearance: &SidebarAppearance,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let label = face.label.clone();
        let name = if look.temporary {
            format!("{label} (not pinned)")
        } else {
            label.clone()
        };
        // The chord goes last, where the tooltip draws a trailing "(⌘P)" as its key icons.
        let tooltip = match rail_item_hotkey(&key) {
            Some(hotkey) => titlebar_tooltip_label(&name, hotkey).to_string(),
            #[cfg(not(ghostex_web))]
            None if key == RAIL_FLOW_ITEM && self.flow_button_goes_to_classic() => {
                ghostex_i18n::tr("Switch to Classic").to_string()
            }
            #[cfg(not(ghostex_web))]
            None if key == RAIL_FLOW_ITEM && !self.islands_on() => {
                ghostex_i18n::tr("Switch to Flow").to_string()
            }
            // The web build has no Flow, so no overview.
            #[cfg(not(ghostex_web))]
            None if key == RAIL_ALL_PANES_ITEM => {
                let keys = crate::app::islands::overview_chord_label();
                format!("{} ({keys})", ghostex_i18n::tr(&name))
            }
            None => name,
        };
        let color = if key == "heyGhostex" {
            // Off or paused: the microphone is closed.
            appearance
                .chrome_icon
                .opacity(if look.on { 1.0 } else { 0.6 })
        } else if look.on {
            appearance.foreground
        } else {
            appearance.chrome_icon
        };
        let hover = appearance.hover;
        let selected = appearance.selected;
        let temporary_border = appearance.muted.opacity(0.55);
        let bounds = self.sidebar_rail.item_bounds(&key);
        // Autopilot's button carries a dot while one of its rows needs the user (host.rs).
        let dot = key == "autopilot" && self.sidebar_rail_item_state("autopilot", cx).dot;
        let button = div()
            .id(gpui::SharedString::from(format!(
                "ghostex-gpui-sidebar-rail-{key}"
            )))
            .role(gpui::Role::Button)
            .aria_label(label)
            .aria_selected(look.on)
            .when(key == "remote", |button| {
                // Preserve Remote's keyboard focus stop and visible ring when moved.
                let ring = appearance.ring;
                button
                    .track_focus(&self.sidebar_rail.focus_handle("remote", cx))
                    .focus_visible(move |v| {
                        v.shadow(crate::app::native_sidebar::focus_order::sidebar_focus_ring(
                            ring, 1., true,
                        ))
                    })
                    // A press leaves the keyboard where it is, as `rail_plain_button` does.
                    .on_mouse_down(gpui::MouseButton::Left, |_, window, _| {
                        window.prevent_default();
                    })
            })
            .relative()
            .flex_shrink_0()
            .size(px(RAIL_BUTTON))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(RAIL_BUTTON_RADIUS))
            .cursor_default()
            .when(look.on && !look.temporary, move |button| {
                button.bg(selected)
            })
            .when(look.temporary, move |button| {
                button.border_1().border_color(temporary_border)
            })
            .hover(move |button| button.bg(if look.on { selected } else { hover }))
            .on_prepaint({
                let bounds = bounds.clone();
                move |rect, _, _| {
                    bounds.set(Some(rect));
                }
            })
            .child(
                div()
                    .size(px(RAIL_ICON))
                    .flex()
                    .items_center()
                    .justify_center()
                    .when(look.temporary, |icon| icon.opacity(0.8))
                    .child(rail_button_artwork(&face, color)),
            )
            .when(dot, |button| button.child(rail_attention_dot()))
            .on_click({
                let key = key.clone();
                let bounds = bounds.clone();
                cx.listener(move |app, event: &gpui::ClickEvent, window, cx| {
                    cx.stop_propagation();
                    // A pinned Theme button opens the Theme editor beside itself (host.rs).
                    if key == "theme" {
                        app.sidebar_rail.theme_editor_anchor.set(bounds.get());
                    }
                    if let Some(item) = rail_item(&key) {
                        let (key, press) = (item.key, press_position(event));
                        app.in_rail_work_window(key, window, cx, move |app, window, cx| {
                            app.run_sidebar_rail_item(key, press, window, cx)
                        });
                    } else if let Some(id) = ghostex_gx_core::sidebar_rail::rail_link_pin_id(&key) {
                        let link = id.to_owned();
                        app.in_rail_work_window("", window, cx, move |app, window, cx| {
                            app.run_sidebar_rail_link(&link, window, cx)
                        });
                    } else if let Some(id) =
                        ghostex_gx_core::sidebar_rail::rail_extension_pin_id(&key)
                    {
                        let view = id.to_owned();
                        app.in_rail_work_window("", window, cx, move |app, window, cx| {
                            app.run_sidebar_rail_extension(&view, window, cx)
                        });
                    }
                })
            })
            // Move, separator and unpin save the pins, which the web build cannot (menu.rs), so it
            // offers neither them nor dragging.
            .when(!cfg!(ghostex_web), |button| {
                let key_mouse = key.clone();
                let key_a11y = key.clone();
                let bounds_mouse = bounds.clone();
                let bounds_a11y = bounds.clone();
                let rail = cx.entity().downgrade();
                button
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |app, event: &MouseDownEvent, window, cx| {
                            cx.stop_propagation();
                            let menu = app.sidebar_rail_item_menu(&key_mouse);
                            app.show_sidebar_rail_context_menu(
                                &menu,
                                bounds_mouse.get(),
                                event.position,
                                Some(&key_mouse),
                                window,
                                cx,
                            );
                        }),
                    )
                    .on_a11y_action(
                        gpui::AccessibleAction::ShowContextMenu,
                        move |_, window, cx| {
                            let _ = rail.update(cx, |app, cx| {
                                let menu = app.sidebar_rail_item_menu(&key_a11y);
                                app.show_sidebar_rail_context_menu(
                                    &menu,
                                    bounds_a11y.get(),
                                    gpui::point(px(RAIL_WIDTH), px(80.0)),
                                    Some(&key_a11y),
                                    window,
                                    cx,
                                );
                            });
                        },
                    )
            })
            .rail_tooltip(
                move |window, cx| {
                    crate::app::native_sidebar::link_chips::sidebar_style_tooltip(
                        tooltip.clone(),
                        window,
                        cx,
                    )
                },
                cx,
            );
        let Some(target) = drop_target.filter(|_| !cfg!(ghostex_web)) else {
            return rail_drop_slot(button.into_any_element(), None, cx);
        };
        let preview_fill = appearance.selected;
        let preview_border = appearance.muted.opacity(0.4);
        let draggable = button
            .on_drag(
                DraggedRailItem {
                    key,
                    artwork: RailDragArtwork::Button(face),
                },
                move |dragged, _offset, _window, cx| {
                    cx.new(|_| RailDragPreview {
                        artwork: dragged.artwork.clone(),
                        fill: preview_fill,
                        border: preview_border,
                        color,
                    })
                },
            )
            .into_any_element();
        rail_drop_slot(draggable, Some(target), cx)
    }

    /// A thin horizontal divider line in the rail (`sep:<id>`): disabled (not clickable),
    /// draggable like a pinned icon and right-clickable for Remove or, in the bottom group, Move to top.
    fn render_sidebar_rail_separator(
        &self,
        key: String,
        drop_target: RailDropTarget,
        appearance: &SidebarAppearance,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let hover = appearance.hover;
        let line_color = appearance.muted.opacity(0.42);
        let bounds = self.sidebar_rail.item_bounds(&key);
        let separator = div()
            .id(gpui::SharedString::from(format!(
                "ghostex-gpui-sidebar-rail-{key}"
            )))
            .role(gpui::Role::Button)
            .aria_label("Rail separator")
            .flex_shrink_0()
            .w(px(RAIL_BUTTON))
            .h(px(RAIL_SEPARATOR))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(6.0))
            .cursor_default()
            // CDXC:Sidebar 2026-11-26 DECISION:
            // User: "please lets show regular pointer for the separator and not the grab handle".
            // A separator shows the arrow, as the rail's icons do, and still drags to reorder.
            .when(!cfg!(ghostex_web), |el| el.hover(move |el| el.bg(hover)))
            .on_prepaint({
                let bounds = bounds.clone();
                move |rect, _, _| bounds.set(Some(rect))
            })
            .child(div().w(px(22.0)).h(px(1.5)).rounded_full().bg(line_color));
        if cfg!(ghostex_web) {
            return rail_drop_slot(separator.into_any_element(), None, cx);
        }
        let preview_fill = appearance.selected;
        let preview_border = appearance.muted.opacity(0.4);
        let preview_line = appearance.foreground.opacity(0.75);
        let key_mouse = key.clone();
        let key_a11y = key.clone();
        let bounds_mouse = bounds.clone();
        let rail = cx.entity().downgrade();
        let draggable = separator
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |app, event: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    let menu = app.sidebar_rail_item_menu(&key_mouse);
                    app.show_sidebar_rail_context_menu(
                        &menu,
                        bounds_mouse.get(),
                        event.position,
                        Some(&key_mouse),
                        window,
                        cx,
                    );
                }),
            )
            .on_a11y_action(
                gpui::AccessibleAction::ShowContextMenu,
                move |_, window, cx| {
                    let _ = rail.update(cx, |app, cx| {
                        let menu = app.sidebar_rail_item_menu(&key_a11y);
                        app.show_sidebar_rail_context_menu(
                            &menu,
                            bounds.get(),
                            gpui::point(px(RAIL_WIDTH), px(80.0)),
                            Some(&key_a11y),
                            window,
                            cx,
                        );
                    });
                },
            )
            .on_drag(
                DraggedRailItem {
                    key,
                    artwork: RailDragArtwork::Separator,
                },
                move |dragged, _offset, _window, cx| {
                    cx.new(|_| RailDragPreview {
                        artwork: dragged.artwork.clone(),
                        fill: preview_fill,
                        border: preview_border,
                        color: preview_line,
                    })
                },
            )
            .into_any_element();
        rail_drop_slot(draggable, Some(drop_target), cx)
    }

    /// ⋯, which also takes a dragged pin dropped on it: after the last top pin over it.
    fn render_sidebar_rail_more_button(
        &self,
        drop_target: RailDropTarget,
        appearance: &SidebarAppearance,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let bounds = self.sidebar_rail.more_bounds.clone();
        let bounds_right = bounds.clone();
        let hover = appearance.hover;
        // ⋯ is no anchor of the notifications feed: it wrote the bell's on every frame and won
        // whenever the cached docked sidebar did not repaint (CDXC:Notifications 2026-11-21 on
        // `toggle_gpui_titlebar_notifications_popup_at`).
        let more = div()
            .id("ghostex-gpui-sidebar-rail-more")
            .role(gpui::Role::Button)
            .aria_label("More")
            .flex_shrink_0()
            .size(px(RAIL_BUTTON))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(RAIL_BUTTON_RADIUS))
            .cursor_default()
            .hover(move |button| button.bg(hover))
            .on_prepaint({
                let bounds = bounds.clone();
                move |rect, _, _| bounds.set(Some(rect))
            })
            .child(titlebar_svg_icon(
                "titlebar/dots.svg",
                RAIL_ICON,
                appearance.chrome_icon,
            ))
            .on_click(
                cx.listener(move |app, event: &gpui::ClickEvent, window, cx| {
                    cx.stop_propagation();
                    app.open_sidebar_rail_more_menu(bounds.get(), event, window, cx);
                }),
            )
            .when(!cfg!(ghostex_web), |more| {
                more.on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |app, event: &MouseDownEvent, window, cx| {
                        cx.stop_propagation();
                        let menu = app.sidebar_rail_background_menu(RailSection::Top);
                        app.show_sidebar_rail_context_menu(
                            &menu,
                            bounds_right.get(),
                            event.position,
                            Some("more"),
                            window,
                            cx,
                        );
                    }),
                )
            })
            .rail_tooltip(
                |window, cx| {
                    crate::app::native_sidebar::link_chips::sidebar_style_tooltip(
                        "More: pin anything to the rail".to_string(),
                        window,
                        cx,
                    )
                },
                cx,
            )
            .into_any_element();
        rail_drop_slot(more, Some(drop_target), cx)
    }

    /// The account usage tiles' switch: one click shows or hides them at the sidebar's foot.
    ///
    /// CDXC:Sidebar 2026-11-20 DECISION:
    /// User (rail page): "account usage pinning at the bottom of the sidebar can be a toggle there in that bar at the bottom of it instead of the hidden button we have now". With the rail on, the chart at the rail's foot shows and hides the tiles in one click; the sidebar's hidden handle and its hover peek are not drawn (native_sidebar/usage.rs).
    ///
    /// CDXC:Sidebar 2026-11-21 DECISION:
    /// User: "make this button for the usages not have a background when it is enabled or disabled. No need for that. Just make it a toggle. Should stay the same look, basically, if it is enabled, if it is pinned or not pinned." The chart looks the same whether the tiles show or not: no fill and the rail's usual icon ink, with the rail's hover fill under the pointer. This supersedes "filled while they show" above; the button still reports its state to screen readers.
    ///
    /// CDXC:Sidebar 2026-12-28 DECISION:
    /// User: "dont show this tooltip pls", of "Show account usage" on this button. It lay on top of the account tiles in the sidebar, right where one wants to read. The button has no tooltip in any state; its name is there for screen readers only. The other rail buttons keep theirs.
    fn render_sidebar_rail_usage_toggle(
        &self,
        appearance: &SidebarAppearance,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        // Without an account to show there is nothing to switch, so it leads to where one is added.
        let has_accounts = self.has_account_usage();
        let on = has_accounts && self.sidebar_usage_visible;
        let hover = appearance.hover;
        let name = if !has_accounts {
            ghostex_i18n::tr("Set up account usage")
        } else if on {
            ghostex_i18n::tr("Hide account usage")
        } else {
            ghostex_i18n::tr("Show account usage")
        }
        .to_string();
        div()
            .id("ghostex-gpui-sidebar-rail-usage")
            .role(gpui::Role::Button)
            .aria_label(name)
            .aria_selected(on)
            .flex_shrink_0()
            .size(px(RAIL_BUTTON))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(RAIL_BUTTON_RADIUS))
            .cursor_default()
            .hover(move |button| button.bg(hover))
            .child(titlebar_svg_icon(
                "titlebar/chart-bar.svg",
                RAIL_ICON,
                appearance.chrome_icon,
            ))
            .on_click(cx.listener(|app, _, window, cx| {
                cx.stop_propagation();
                if app.has_account_usage() {
                    app.toggle_native_sidebar_usage_visible(cx);
                } else {
                    app.open_gpui_settings_accounts_page(Some(window), cx);
                }
            }))
            // Always there, so it has no menu of its own.
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
            // Hovering peeks the unpinned strip at the sidebar's bottom.
            .on_hover(cx.listener(|app, hovered: &bool, _, cx| {
                app.set_sidebar_rail_usage_hovered(*hovered && app.has_account_usage(), cx);
            }))
            .into_any_element()
    }
}

impl GhostexGpuiApp {
    /// Toggle sidebar, in the rail's top slot, above Search.
    ///
    /// CDXC:Sidebar 2026-11-21 DECISION:
    /// User (rail): "please move the toggle sidebar button to the top of the rail. on windows we need to move the toggle sidebar buttons to the rail in this case." With the rail on, Toggle sidebar is the rail's first button on every OS and in every state (sidebar docked, hidden or floating), in the slot the sidebar's top row's height leaves at the rail's top, centred on that row's line (the macOS lights' line); since 2026-12-07 the macOS lights take that slot outside full screen and Toggle sidebar sits one rail pitch under it (the CDXC:Sidebar 2026-12-07 decision on the top slot in `render_sidebar_rail`). The sidebar's top row, docked or floating, Claude's copy of it and the hidden sidebar's header draw no toggle then (native_sidebar/navigation.rs, render/workarea_header/breadcrumb.rs; the web page's header neither). The button is a rail button (the rail's width, the top row's height, the rail's icon size, ink and hover) with the same action, Toggle Sidebar hotkey and tooltip as the header's (`render_sidebar_collapse_button`). This supersedes the 2026-11-20 decision that put it back in the sidebar's top bar (native_sidebar/navigation.rs); Classic is unchanged.
    fn render_sidebar_rail_sidebar_toggle(
        &self,
        appearance: &SidebarAppearance,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let hover = appearance.hover;
        let tooltip = titlebar_tooltip_label("Toggle sidebar", "toggleSidebarCollapsed");
        div()
            .id("ghostex-gpui-sidebar-rail-sidebar-toggle")
            .role(gpui::Role::Button)
            .aria_label("Toggle sidebar")
            // In the rail's drag band: see the CDXC:Sidebar 2026-09-23 WHY in
            // native_sidebar/navigation.rs.
            .when(cfg!(target_os = "windows"), |button| button.occlude())
            .flex_shrink_0()
            .w(px(RAIL_BUTTON))
            .h(px(
                crate::app::consts::TITLEBAR_CONTROL_HEIGHT * appearance.scale
            ))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(RAIL_BUTTON_RADIUS))
            .cursor_default()
            .hover(move |button| button.bg(hover))
            .child(titlebar_svg_icon(
                crate::app::consts::TITLEBAR_ICON_LAYOUT_SIDEBAR,
                RAIL_ICON,
                appearance.chrome_icon,
            ))
            .on_click(cx.listener(|app, _, _, cx| {
                cx.stop_propagation();
                // With Claude on, showing the sidebar leaves Claude (app/claude_web/takeover.rs).
                app.toggle_sidebar_from_user(cx);
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|app, event: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    #[cfg(not(ghostex_web))]
                    app.show_sidebar_rail_context_menu(
                        &app.sidebar_toggle_menu(),
                        None,
                        event.position,
                        Some("sidebarToggle"),
                        window,
                        cx,
                    );
                    #[cfg(ghostex_web)]
                    let _ = (app, event, window);
                }),
            )
            .rail_tooltip(
                move |window, cx| {
                    crate::app::native_sidebar::link_chips::sidebar_style_tooltip(
                        tooltip.to_string(),
                        window,
                        cx,
                    )
                },
                cx,
            )
            .into_any_element()
    }
}

/// The line that sets Classic and Flow apart from the icons under them.
fn rail_window_line(color: Hsla) -> RailEntry {
    let line = div()
        .w(px(22.0))
        .h(px(RAIL_WINDOW_LINE))
        .rounded_full()
        .bg(color.opacity(0.42));
    RailEntry {
        button: div()
            .flex_shrink_0()
            .h(px(RAIL_WINDOW_LINE_SLOT))
            .pt(px(RAIL_GAP / 2.0))
            .child(line)
            .into_any_element(),
        height: RAIL_WINDOW_LINE_SLOT,
        place: RailPlace::Kept,
        separator: true,
        window_kind: false,
        all_panes: false,
        dot: false,
    }
}

/// The dashed line above an unpinned item shown for now: short dashes in the muted ink.
fn rail_dashed_line(color: Hsla) -> AnyElement {
    gpui::div()
        .flex()
        .flex_shrink_0()
        .my(px(3.0))
        .gap(px(2.0))
        .children((0..5).map(move |_| div().w(px(2.0)).h(px(1.0)).bg(color.opacity(0.7))))
        .into_any_element()
}
