//! An island's bar: which chat it shows and how that is doing, or its tabs, and
//! New pane, its three dots and its close button. The one the user is in has the controls of Classic's header too (`bar_buttons`).
//!
//! CDXC:Islands 2026-12-26 DECISION:
//! User: "for the flow panes we should never have them show the close button on the left side, it should always be on the top right pls even no matter the setting about placement of close button". So the close button is last in every bar, and Close buttons on the right (`closeButtonsOnRight`) has no say here. Since it is always in sight in the pane the user is in, it closes only the tab in front, and the pane with its last one; the three dots close all. Supersedes the same day's icon at the bar's start that turned into the close button under the pointer.

use ghostex_islands_core::{Action, ContentId, ContentKind, DragSource, Tile, TileId, Width};
use gpui::{
    AnyElement, App, ClickEvent, Context, Div, Hsla, InteractiveElement as _, IntoElement as _,
    MouseButton, MouseDownEvent, ParentElement as _, Role, SharedString, Stateful,
    StatefulInteractiveElement as _, Styled as _, Window, div, prelude::FluentBuilder as _, px,
};
use gpui_component::ElementExt as _;

use super::back_forward::BackForwardPlace;
use super::bar_buttons::{self, SlotLook};
use super::middle::Middle;
use super::middle_click::BarButton;
use super::page_bar::{ADDRESS_MORE, OUTSIDE, PageAsked, PageFace, PageWish, page_controls_least};
use super::stage::{AddTabAsked, CloseAsked, Face, Favicon, IslandsStage};
use super::tabs::{BETWEEN, FROM_EDGE, readable, second_of_two};
use super::terminal_computer::{TabComputer, button_room};
use crate::GhostexGpuiApp;
use crate::app::consts::{TITLEBAR_ICON_DOTS, TITLEBAR_ICON_MAXIMIZE, TITLEBAR_ICON_TERMINAL};
use crate::app::helpers::*;
use crate::app::model::TabSound;
use crate::app::titlebar::titlebar_buttons_misc::UpdateButtonLook;
use crate::navigation_history::{BACK_FORWARD_WIDTH, GpuiNavigationHistoryState};

pub(super) const TEXT: f32 = 13.5;
pub(super) const BUTTON: f32 = 26.0;
pub(super) const DOT: f32 = 8.0;
const ICON: f32 = 15.4;
/// Between an island's icon, title, dot and speaker.
const ICON_GAP: f32 = 9.0;
const SMALL_TEXT: f32 = 12.0;
const SMALL_ICON: f32 = 12.0;
const SMALL_GAP: f32 = 5.0;
pub(super) const RADIUS: f32 = 6.0;
/// Between its parts, and right of its buttons.
pub(super) const GAP: f32 = 2.0;
const END: f32 = 6.0;
/// What a chat's title or an island's tabs keep beside the header's controls, and the tabs beside a
/// page's Annotate.
const NAME_LEAST: f32 = 120.0;
/// What a sign (bar_signs.rs) leaves of a title: enough to tell the chat by.
const TITLE_BESIDE_SIGNS: f32 = 48.0;
/// How much of the bar the tab of a page on its own has at least.
const ONE_LEAST: f32 = 0.2;
/// How wide each tab stays when a page's address beside them needs room.
const TAB_READABLE: f32 = 110.0;
/// Kept free beside an island's tabs, to pick the island up by.
const GRIP: f32 = 20.0;
const BAR_GROUP: &str = "island-bar";
const PILL_GROUP: &str = "island-drag-pill";
/// The centered top pill drag handle's grab box and visible pill, at 100% zoom.
const PILL_HIT_W: f32 = 48.0;
const PILL_HIT_H: f32 = 12.0;
const PILL_W: f32 = 28.0;
const PILL_H: f32 = 3.0;
const PILL_TOP: f32 = 3.0;
/// A button there is nothing to press for.
pub(super) const FAINT: f32 = 0.35;
/// keys.rs's.
pub(super) const FILL_KEYS: &str = "cmd+alt+enter";

/// CDXC:Islands 2026-12-25 DECISION:
/// User: "what i wanted to show in these 3 dots at the top is the stuff related to the pane itself only (i saw these appear when i right clicked on the pane basically)" . Where they are: `bar_buttons.rs`, 2026-12-27. They open the very menu a right-click on the bar does (`menu_items` in menu.rs). Supersedes 2026-12-24, when a chat's opened the chat's own menu. Since 2026-12-26 (bar_buttons.rs) every island has them. Fill was a row of theirs for a day and is a button again (`fill_button`).
pub(super) fn menu_trigger(id: TileId) -> String {
    format!("island-menu:{}", id.0)
}

#[derive(Clone, PartialEq)]
enum Icon {
    Drawn(&'static str, Hsla),
    Site(Favicon),
    Computer(TabComputer),
}

/// A tab's title, icon, dot and speaker.
type TabLook = (SharedString, Option<Icon>, Option<Hsla>, Option<TabSound>);

/// All that a bar's looks depend on, to tell when a picture of it is out of date.
#[derive(PartialEq)]
pub(super) struct BarLook {
    tabs: Vec<Option<TabLook>>,
    page: Option<PageFace>,
    active: usize,
    /// The user is in it, and then what it has of the header's controls.
    current: bool,
    slots: Vec<SlotLook>,
    update: Option<UpdateButtonLook>,
    filled: Option<bool>,
    /// It has Back and Forward, and which of them has somewhere to go.
    back_forward: Option<GpuiNavigationHistoryState>,
    /// The theme's.
    ink: Hsla,
    scale: f32,
}

/// The agent's, a view's, a terminal's for one that runs none, or a page's own.
fn icon(face: &Face) -> Option<Icon> {
    if let Some(page) = &face.page {
        return Some(Icon::Site(page.favicon.clone()));
    }
    if let Some(computer) = &face.computer {
        return Some(Icon::Computer(computer.clone()));
    }
    if let Some(path) = face.view_icon {
        return Some(Icon::Drawn(path, titlebar_icon_color()));
    }
    match face.icon {
        Some(agent) => Some(Icon::Drawn(
            workspace_tab_agent_icon_path(agent)?,
            chrome_agent_icon_color(agent).into(),
        )),
        None => face
            .terminal
            .then(|| Icon::Drawn(TITLEBAR_ICON_TERMINAL, titlebar_icon_color())),
    }
}

pub(super) fn face_icon(face: &Face, size: f32) -> Option<AnyElement> {
    let icon = match icon(face)? {
        Icon::Drawn(path, color) => titlebar_svg_icon(path, size, color).into_any_element(),
        Icon::Computer(computer) => computer.icon(size, size / ICON),
        Icon::Site(Favicon { image, fetch }) => {
            browser_favicon_element(size, image.as_ref(), fetch.as_ref())
        }
    };
    Some(div().flex_none().child(icon).into_any_element())
}

/// The same in a bar, where a chat without an agent yet has one too.
pub(super) fn tab_icon(face: &Face, size: f32) -> AnyElement {
    face_icon(face, size).unwrap_or_else(|| {
        let path = "titlebar/message-circle.svg";
        titlebar_svg_icon(path, size, titlebar_icon_color()).into_any_element()
    })
}

/// What the speaker of a page, or of a chat whose sound plays, says while it has one.
pub(super) fn sound(face: &Face) -> Option<TabSound> {
    match &face.page {
        Some(page) => page.sound,
        None => face.heard.then_some(TabSound::Playing),
    }
}

pub(super) fn dot(color: Hsla, scale: f32) -> Div {
    div()
        .flex_none()
        .size(px(DOT * scale))
        .rounded_full()
        .bg(color)
}

/// A line's width, a little more than drawn so that it is not cut in a box this wide.
pub(super) fn text_width(text: &SharedString, size: f32, window: &Window) -> f32 {
    let run = window.text_style().to_run(text.len());
    let line = window.text_system();
    let line = line.shape_line(text.clone(), px(size), &[run], None);
    line.width.as_f32().ceil() + 1.0
}

pub(super) fn title(face: &Face, size: f32) -> Div {
    div()
        .min_w_0()
        .truncate()
        .text_size(px(size))
        .text_color(titlebar_text_color())
        .child(face.title.clone())
}

/// `scale` times as big as `size` and `side` say.
pub(super) fn button(
    id: &'static str,
    icon: &'static str,
    (size, side): (f32, f32),
    scale: f32,
    label: &'static str,
    keys: &'static str,
) -> Stateful<Div> {
    still_button(id, icon, (size, side), scale, label, keys)
        .hover(|this| this.bg(titlebar_button_hover_color()))
}

/// The same one that does not answer the pointer, for when there is nothing to press it for.
pub(super) fn still_button(
    id: &'static str,
    icon: &'static str,
    (size, side): (f32, f32),
    scale: f32,
    label: &'static str,
    keys: &'static str,
) -> Stateful<Div> {
    let label = ghostex_i18n::tr(label).to_string();
    let tip = if keys.is_empty() {
        label.clone()
    } else {
        format!(
            "{label} ({})",
            crate::hotkey_label::terminal_overlay_hotkey_chord_label(keys)
        )
    };
    button_that_says(id, icon, (size, side), scale, label.into(), tip.into())
}

/// The same with a tooltip that is not its name and a fixed key.
pub(super) fn button_that_says(
    id: &'static str,
    icon: &'static str,
    (size, side): (f32, f32),
    scale: f32,
    label: SharedString,
    tip: SharedString,
) -> Stateful<Div> {
    div()
        .id(id)
        .role(Role::Button)
        .aria_label(label)
        .flex_none()
        .size(px(side * scale))
        .rounded(px(RADIUS * scale))
        .flex()
        .items_center()
        .justify_center()
        // Pressing a button is not picking up the island or dragging the window.
        .when(cfg!(target_os = "windows"), |button| button.occlude())
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .tooltip(move |window, cx| titlebar_tooltip(tip.clone(), window, cx))
        .child(titlebar_svg_icon(icon, size * scale, titlebar_icon_color()))
}

/// The speaker of a page, and the button it is.
const SPEAKER_ICON: f32 = 12.0;
pub(super) const SPEAKER: f32 = 16.0;

impl IslandsStage {
    /// The speaker of a page that is heard or muted, which mutes it and back; a chat's pauses its
    /// sound, which its player starts again.
    pub(super) fn speaker(
        &self,
        page: ContentId,
        face: &Face,
        cx: &mut Context<Self>,
    ) -> Option<Stateful<Div>> {
        let (id, label) = match sound(face)? {
            _ if face.heard => ("pause-sound", "Pause sound"),
            TabSound::Playing => ("mute", "Mute tab"),
            TabSound::Muted => ("unmute", "Unmute tab"),
        };
        let icon = sound(face)?.icon();
        let speaker = button(id, icon, (SPEAKER_ICON, SPEAKER), self.scale, label, "");
        if face.heard {
            return Some(
                speaker.on_click(cx.listener(|_, _, _, cx| crate::app::sound_player::pause(cx))),
            );
        }
        Some(speaker.on_click(cx.listener(move |_, _, _, cx| {
            let wish = PageWish::ToggleMuted;
            cx.emit(PageAsked { page, wish });
        })))
    }

    /// Whether `id` is the topmost pane in its column (so its bar touches the top of the window).
    /// `Width::Fill` widens the column horizontally while keeping stacked tiles vertical, so
    /// `at.tile == 0` is exact for full-height, filled, and top-of-stack panes alike.
    pub(super) fn touches_top(&self, id: TileId) -> bool {
        self.scene
            .lanes
            .lane_of(id)
            .and_then(|lane| lane.find(id))
            .is_some_and(|at| at.tile == 0)
    }

    /// Fills `bar`, which is where the bar goes, `width` wide.
    ///
    /// CDXC:Islands 2026-12-28 DECISION:
    /// User: "flow title and buttons on the top right of flow pane and notifications dropdown aren't affected in the main window of ghostex by me doing cmd + = and cmd + - please fix". So all of a pane's bar is drawn at the chat's size (`chat_scale`), its height and what can be pressed too. What fits is worked out in the lengths it has at 100%, `width` too, and only what is drawn is multiplied by `scale`, so at any zoom it looks as it does at 100% in a window that much narrower or wider.
    /// SEE-ALSO: `Scene::header` in packages/islands-core (the bar's height, for hits and drops).
    ///
    /// CDXC:Islands 2026-12-30 DECISION:
    /// User (Q3868 top-pill, Q3869 handle-only, Q3870 zoom-window, Q3871 title-drags): hovering any Flow pane titlebar reveals a centered top pill drag handle with zero layout shift; only the handle moves the pane (top or lower stacked panes, and double-clicking the handle toggles Fill). Grabbing anywhere else on a top-row pane's titlebar (including its title text on narrow panes, outside buttons, tabs, address and handle) moves the Ghostex window, and double-clicking it zooms or maximizes the window; lower stacked panes never move the window and empty titlebar space only focuses them.
    pub(super) fn bar(
        &self,
        bar: Div,
        width: f32,
        touches_top: bool,
        tile: &Tile,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let scale = self.scale;
        let at_scale = |length: f32| px(length * scale);
        let middle = Middle::new(scale, window);
        let width = width / scale;
        let id = tile.id;
        let content = tile.content().id;
        let current = self.is_current(tile);
        let page = self.face(content).and_then(|face| face.page.as_ref());
        let adds_tabs = self.adds_tabs(tile);
        // Its title stands there instead of a tab.
        let alone = tile.tabs.len() == 1 && !adds_tabs;
        let back_forward = self.bar_back_forward(tile, cx).and_then(|_| {
            let buttons = |app: &mut GhostexGpuiApp, cx: &mut Context<GhostexGpuiApp>| {
                app.render_back_forward_buttons(scale, cx)
            };
            self.app.update(cx, buttons).ok()
        });
        let start = match back_forward {
            Some(_) => 8.0,
            None if alone => 14.0,
            None => FROM_EDGE,
        };
        // The space a title or the tabs begin with stays right of the two buttons.
        let before = if back_forward.is_some() {
            BACK_FORWARD_WIDTH + if alone { ICON_GAP } else { GAP }
        } else {
            0.0
        };
        let add_tab_room = if adds_tabs { BUTTON + GAP } else { 0.0 };
        let menu_open = self.open_menu_trigger.as_deref() == Some(menu_trigger(id).as_str());
        let picking = self.picks_new_pane(Some(id));
        let room = width - 2.0 - start - before - END;
        // In a narrow bar a page's address gets shorter first, then the header's controls go, then
        // the default browser's button, and Annotate, which has its shortcut too, goes last. The +
        // takes its room from the tabs, so none of the header's controls goes because of it.
        let heard = page.is_some_and(|page| page.sound.is_some());
        let picks = self.picks_computer(content).filter(|_| alone).cloned();
        let list = picks.as_ref().map_or(0.0, |_| button_room(width, ICON));
        let marks = ICON + list + if heard { ICON_GAP + SPEAKER } else { 0.0 };
        let filled = self.fills_window(id);
        // The three dots, fill and the close button.
        let ends = 3.0 * BUTTON + 2.0 * GAP;
        let free = room - ends - GAP;
        let tabs_least = match tile.tabs.len() == 1 && page.is_some() {
            true => (room * ONE_LEAST).min(NAME_LEAST),
            false => NAME_LEAST,
        };
        let name = tabs_least + page.map_or(0.0, |_| page_controls_least(true) + GAP);
        let spare = free - name;
        let opens =
            page.is_some_and(|page| page.web || self.typed_address(content, page, cx).is_some());
        let outside = opens && spare - add_tab_room >= OUTSIDE;
        let outside_room = if outside { OUTSIDE } else { 0.0 };
        let (slots, named) =
            self.bar_slots_in(tile, width, spare - outside_room, free - marks, window, cx);
        let taken = bar_buttons::width(&slots, named, window);
        let views = self.bar_views(tile, spare - outside_room - taken);
        let (more_owner, place, places) = {
            // Its menu has what is not in it.
            let mut bars = self.bars.borrow_mut();
            let drawn = bars.entry(id).or_default();
            drawn.outside = outside;
            drawn.outside_at.set(None);
            drawn.tabs.borrow_mut().clear();
            drawn.buttons.borrow_mut().clear();
            drawn.slots = slots.iter().map(|(slot, ..)| *slot).collect();
            drawn.views = views.iter().map(|view| view.mode).collect();
            (
                drawn.more.clone(),
                drawn.place.clone(),
                drawn.buttons.clone(),
            )
        };
        // What in the bar a middle click leaves alone.
        let spare_it = |hides: bool| {
            let places = places.clone();
            move |at| places.borrow_mut().push(BarButton { at, hides })
        };
        let details_too = !slots
            .iter()
            .any(|(slot, ..)| *slot == HeaderSlot::SessionDetails);
        let cards = current.then(|| self.cards_hang_from_dots(details_too, cx));
        let buttons = ends + taken + views.len() as f32 * (BUTTON + GAP);
        let slots = self.render_bar_slots(tile, &slots, views, named, window, cx);
        let controls = page_controls_least(true) + outside_room;
        let beside = room - add_tab_room - buttons - 2.0 * GAP - controls;
        let annotate = beside >= tabs_least;
        // Left beside a sign: the title's first letters, and of tabs one at its narrowest.
        let kept = match alone {
            true => marks + TITLE_BESIDE_SIGNS,
            false => {
                let page = page.map_or(0.0, |_| page_controls_least(annotate) + outside_room + GAP);
                page + add_tab_room + GRIP + super::tabs::LEAST
            }
        };
        let (signs, signs_width) = self.bar_signs(tile, room - buttons - GAP - kept, window, cx);
        let add_tab_btn = adds_tabs.then(|| {
            // The key adds it in the pane the user is in.
            let tip = match current {
                true => titlebar_tooltip_label("Add tab", "openBrowserPane"),
                false => ghostex_i18n::tr("Add tab").to_string().into(),
            };
            button_that_says(
                "add-tab",
                "titlebar/plus.svg",
                (13.5, BUTTON),
                scale,
                ghostex_i18n::tr("Add tab").to_string().into(),
                tip,
            )
            .hover(|this| this.bg(titlebar_button_hover_color()))
            .on_click(cx.listener(move |_, _, _, cx| {
                cx.emit(AddTabAsked(id));
            }))
            .on_prepaint({
                let spare = spare_it(false);
                move |at, _, _| spare(at)
            })
        });
        let what = div()
            .min_w_0()
            .h_full()
            // A page's address is beside the tabs.
            .map(|what| match page {
                Some(_) => what,
                None => what.flex_1(),
            })
            .flex()
            .items_center()
            .map(|what| {
                if alone {
                    // CDXC:Islands 2026-12-30 DECISION:
                    // User: "I don't want to see the dot next to the name of the chat in Flow mode". How the chat is doing (`Face::dot`; done is as blue as the Update button's dot) shows in the sidebar, on a tab, and in the overview, but not behind the title.
                    let Some(face) = self.face(content) else {
                        return what;
                    };
                    let icon = match &picks {
                        Some(computer) => {
                            let spare = spare_it(false);
                            div()
                                .on_children_prepainted(move |at, _, _| {
                                    at.into_iter().for_each(&spare)
                                })
                                .flex_none()
                                .child(self.computer_button(id, content, computer, width, cx))
                                .into_any_element()
                        }
                        None => tab_icon(face, middle.icon(ICON * scale)),
                    };
                    let words = middle.line(TEXT * scale, window);
                    what.gap(at_scale(ICON_GAP))
                        .child(icon)
                        .child(words.of(title(face, TEXT * scale)))
                } else {
                    let page =
                        page.map_or(0.0, |_| page_controls_least(annotate) + outside_room + GAP);
                    let room = room - buttons - signs_width - GAP - page - add_tab_room - GRIP;
                    let room = room.max(0.0);
                    // The address stays readable before the tabs get wider than they need.
                    let readable_tabs = tile.tabs.len() as f32 * (TAB_READABLE + BETWEEN);
                    let room = match page > 0.0 {
                        true => room - (room - readable_tabs).clamp(0.0, ADDRESS_MORE),
                        false => room,
                    };
                    let spare = spare_it(false);
                    what.gap(at_scale(BETWEEN))
                        .on_children_prepainted(move |at, _, _| {
                            // With what is between two tabs.
                            if let Some(at) = at.into_iter().reduce(|all, at| all.union(&at)) {
                                spare(at);
                            }
                        })
                        .child(self.tabs(tile, room, window, cx))
                        .children(add_tab_btn)
                }
            });
        let pill_min_left = if back_forward.is_some() {
            start + before
        } else {
            0.0
        };
        let pill_span = (width - END - buttons - pill_min_left).max(0.0);
        let pill = (pill_span >= 24.0).then(|| {
            let pill_hit_w = pill_span.min(PILL_HIT_W);
            let pill_w = (pill_hit_w - 8.0).clamp(16.0, PILL_W);
            let pill_max_left = width - END - buttons - pill_hit_w;
            let pill_left = ((width - pill_hit_w) * 0.5).clamp(pill_min_left, pill_max_left);
            div()
                .id("pane-drag-handle")
                .group(PILL_GROUP)
                .aria_label(ghostex_i18n::tr("Move pane").to_string())
                .absolute()
                .top_0()
                .left(at_scale(pill_left))
                .w(at_scale(pill_hit_w))
                .h(at_scale(PILL_HIT_H))
                .flex()
                .justify_center()
                .cursor_grab()
                .opacity(0.0)
                .group_hover(BAR_GROUP, |handle| handle.opacity(1.0))
                .hover(|handle| handle.opacity(1.0))
                .when(cfg!(target_os = "windows"), |handle| handle.occlude())
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |stage, event, window, cx| {
                        cx.stop_propagation();
                        stage.grab(DragSource::Tile(id), event, window, cx);
                    }),
                )
                .child(
                    div()
                        .w(at_scale(pill_w))
                        .h(at_scale(PILL_H))
                        .mt(at_scale(PILL_TOP))
                        .rounded_full()
                        .bg(titlebar_text_color().opacity(0.38))
                        .group_hover(PILL_GROUP, |pill| {
                            pill.bg(titlebar_active_text_color().opacity(0.80))
                        }),
                )
        });
        middle
            .of(bar)
            .id("bar")
            .group(BAR_GROUP)
            .flex()
            .items_center()
            .pl(at_scale(start))
            .pr(at_scale(END))
            .gap(at_scale(GAP))
            .map(|bar| {
                if touches_top {
                    crate::app::render::window_drag_region::window_drag_region(bar)
                } else {
                    // Lower stacked panes never move the window and only move by their handle.
                    bar.on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                }
            })
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |stage, event: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    stage.show_menu(DragSource::Tile(id), event.position, window, cx);
                }),
            )
            .children(back_forward.map(|buttons| {
                let space = if alone { ICON_GAP } else { GAP } - GAP;
                let spare = spare_it(false);
                div()
                    .flex_none()
                    .mr(at_scale(space))
                    .when(cfg!(target_os = "windows"), |group| group.occlude())
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(buttons)
                    .on_prepaint(move |at, _, _| spare(at))
            }))
            .child(what)
            .children(page.map(|page| {
                let controls = self.page_controls(id, content, page, annotate, outside, cx);
                let spare = spare_it(false);
                div()
                    .on_children_prepainted(move |at, _, _| at.into_iter().for_each(&spare))
                    .min_w_0()
                    .flex_1()
                    .flex()
                    .justify_center()
                    .child(controls)
            }))
            .children(pill)
            .on_prepaint(move |at, _, _| place.set(Some(at)))
            .child(
                div()
                    .on_children_prepainted({
                        let spare = spare_it(!menu_open && !picking && !current);
                        move |at, _, _| {
                            // With what is between them.
                            if let Some(at) = at.into_iter().reduce(|all, at| all.union(&at)) {
                                spare(at);
                            }
                        }
                    })
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(at_scale(GAP))
                    .when(cfg!(target_os = "windows"), |buttons| buttons.occlude())
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .when(!menu_open && !picking && !current, |buttons| {
                        buttons
                            .opacity(0.0)
                            .group_hover(BAR_GROUP, |buttons| buttons.opacity(1.0))
                            .hover(|buttons| buttons.opacity(1.0))
                    })
                    .children(signs)
                    .child({
                        let anchor = more_owner.clone();
                        button(
                            "more",
                            TITLEBAR_ICON_DOTS,
                            (15.0, BUTTON),
                            scale,
                            "More",
                            "",
                        )
                        .when(menu_open, |more| more.bg(titlebar_button_hover_color()))
                        .on_click(cx.listener(move |stage, event: &ClickEvent, window, cx| {
                            stage.show_button_menu(id, anchor.get(), event, window, cx);
                        }))
                        .on_prepaint(move |bounds, _, _| {
                            more_owner.set(Some(bounds));
                            if let Some(cards) = &cards {
                                cards(bounds);
                            }
                        })
                    })
                    .children(slots)
                    .child(self.fill_button(id, filled, current, cx))
                    .child({
                        // What the keys do too: of several tabs the one in front.
                        let last = tile.tabs.len() == 1;
                        let (label, front) =
                            (if last { "Close" } else { "Close tab" }, tile.tab().id);
                        // The keys close in the pane the user is in.
                        let keys = if current { "cmd+w" } else { "" };
                        button(
                            "close",
                            "titlebar/x.svg",
                            (15.0, BUTTON),
                            scale,
                            label,
                            keys,
                        )
                        .on_click(cx.listener(
                            move |stage, event: &ClickEvent, _, cx| {
                                if !second_of_two(event) {
                                    stage.click_closed = true;
                                    cx.emit(CloseAsked(Action::CloseTab(id, front)));
                                }
                            },
                        ))
                    }),
            )
    }

    /// Whether the pane shows its tabs also when there is only one, with the + behind the last. Not
    /// one with chats only.
    ///
    /// CDXC:Islands 2026-12-28 DECISION:
    /// User: "just open empty pane tab so he can open something else not just browser, for views we always show the first tab with the + but for chat we don't show + even if multiple chats (if at least 1 of the tabs is not a chat in a pane group then show the +". So web pages, views and plain terminals show it, and it opens the same empty start as an empty pane. An agent's session is a chat in its terminal too. Supersedes the + that only panes with a view had, behind a title that was no tab.
    pub(super) fn adds_tabs(&self, tile: &Tile) -> bool {
        tile.tabs.iter().any(|tab| match tab.content.kind {
            ContentKind::Chat => false,
            ContentKind::Page => true,
            // One that waits for a chat or terminal has that one's face, and becomes it.
            ContentKind::View => self.face(tab.content.id).is_none_or(|face| {
                face.view_icon.is_some() || face.terminal && face.icon.is_none()
            }),
            ContentKind::Terminal => self
                .face(tab.content.id)
                .is_some_and(|face| face.icon.is_none()),
        })
    }

    /// Whether the pane has the window to itself, or nothing when it is the only column of its
    /// strip, which has the window anyway.
    pub(super) fn fills_window(&self, id: TileId) -> Option<bool> {
        let lane = self.scene.lanes.lane_of(id)?;
        if lane.columns.len() < 2 {
            return None;
        }
        let column = lane.columns.get(lane.find(id)?.col)?;
        Some(column.width == Width::Fill)
    }

    /// CDXC:Islands 2026-12-27 DECISION:
    /// User: "please put the maximize button here to the left of the x button exactly". So fill is a button right before the close button, with nothing ever between the two, and it stays in a narrow bar and can't be unpinned, like the three dots and the close button. Supersedes 2026-12-26, when it was a row of the three dots.
    ///
    /// CDXC:Islands 2026-12-27 DECISION:
    /// User: "i don't like that the maximise button isn't shown in ur screenshot i see empty space there" and "maximize (faded/disabled if not usable)". So every pane has it, and it is faded and does nothing where the pane is as wide as the window anyway, alone or with others only above or below it. Supersedes the same day's button that only showed beside another pane.
    fn fill_button(
        &self,
        id: TileId,
        filled: Option<bool>,
        current: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let Some(filled) = filled else {
            let label = "Already as wide as the window";
            let side = (15.0, BUTTON);
            return still_button("fill", TITLEBAR_ICON_MAXIMIZE, side, self.scale, label, "")
                .opacity(FAINT);
        };
        let (label, icon) = if filled {
            ("Share the window", "titlebar/minimize.svg")
        } else {
            ("Fill the window", TITLEBAR_ICON_MAXIMIZE)
        };
        // The keys fill the pane the user is in.
        let keys = if current { FILL_KEYS } else { "" };
        button("fill", icon, (15.0, BUTTON), self.scale, label, keys).on_click(cx.listener(
            move |stage, _, _, cx| {
                stage.toggle_fill(id, cx);
            },
        ))
    }

    /// Whether the bar has Back and Forward, and which of them has somewhere to go.
    fn bar_back_forward(&self, tile: &Tile, cx: &App) -> Option<GpuiNavigationHistoryState> {
        let app = self.app.upgrade().filter(|_| self.is_current(tile))?;
        let app = app.read(cx);
        (app.flow_back_forward_place() == Some(BackForwardPlace::Pane))
            .then(|| app.navigation_history_state.clone())
    }

    /// What the bar would show now.
    pub(super) fn bar_look(&self, tile: &Tile, cx: &App) -> BarLook {
        let faces = tile.tabs.iter().map(|tab| self.face(tab.content.id));
        let face = self.face(tile.content().id);
        BarLook {
            page: face.and_then(|face| face.page.clone()),
            tabs: faces
                .map(|face| {
                    face.map(|face| (face.title.clone(), icon(face), face.dot, sound(face)))
                })
                .collect(),
            active: tile.active,
            current: self.is_current(tile),
            slots: self.bar_slots(tile, cx),
            update: self.bar_update_look(tile, cx),
            filled: self.fills_window(tile.id),
            back_forward: self.bar_back_forward(tile, cx),
            ink: titlebar_text_color(),
            scale: self.scale,
        }
    }

    /// The same in the overview: which chat it is and how that is doing, at a size that can be read
    /// however small the island is, and nothing to press.
    pub(super) fn small_bar(&self, bar: Div, width: f32, tile: &Tile, window: &Window) -> Div {
        const PAD: f32 = 8.0;
        let scale = self.scale;
        let width = width / scale;
        let bar = bar
            .flex()
            .items_center()
            .px(px(PAD * scale))
            .gap(px(SMALL_GAP * scale))
            .overflow_hidden();
        let active = tile.content().id;
        let Some(face) = self.face(active) else {
            return bar;
        };
        // How the tabs behind it are doing, each colour once.
        let mut behind = Vec::<Hsla>::new();
        let others = tile.tabs.iter().filter(|tab| tab.content.id != active);
        for color in others.filter_map(|tab| self.face(tab.content.id)?.dot) {
            if !behind.contains(&color) {
                behind.push(color);
            }
        }
        // How it is doing comes first, then how many there are, and its title has the rest.
        let mut room = width - 2.0 * PAD - SMALL_ICON;
        let mut fits = |part: f32| {
            let fits = part + SMALL_GAP <= room + PAD * 0.5;
            if fits {
                room -= part + SMALL_GAP;
            }
            fits
        };
        let own = face.dot.filter(|_| fits(DOT));
        let heard = sound(face).filter(|_| fits(SPEAKER_ICON));
        behind.retain(|_| fits(DOT));
        let more = tile.tabs.len() - 1;
        let more = (more > 0).then(|| SharedString::from(format!("+{more}")));
        let more = more.filter(|more| fits(text_width(more, SMALL_TEXT, window)));
        let whole = text_width(&face.title, SMALL_TEXT, window);
        let shows = readable(whole, room - SMALL_GAP);
        bar.children(face_icon(face, SMALL_ICON * scale))
            .when(shows, |bar| bar.child(title(face, SMALL_TEXT * scale)))
            .children(own.map(|color| dot(color, scale)))
            .children(heard.map(|sound| {
                titlebar_svg_icon(sound.icon(), SPEAKER_ICON * scale, titlebar_icon_color())
            }))
            .children(more.map(|more| {
                div()
                    .flex_none()
                    .text_size(px(SMALL_TEXT * scale))
                    .text_color(titlebar_text_color())
                    .child(more)
            }))
            .children(behind.into_iter().map(|color| dot(color, scale)))
    }
}
