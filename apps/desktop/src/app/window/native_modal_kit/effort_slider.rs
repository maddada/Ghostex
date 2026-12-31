//! The effort slider: a soft pill with one dot per level and the level's name beside it.
//! Every place on the desktop that picks an effort draws this one: the chat's model menu, Settings'
//! model picker, the Control Panel's thread rules and the Automations dialog.
//!
//! CDXC:ModelPicker 2026-12-30 DECISION:
//! User: "please live page how to make our effort a slider not button so we click once not twice pls". Of eight looks they picked "Soft pill", in the model menu "all on one line", and "Everywhere" for the other places. A drag shows each level's name and sets one level, when it is let go. What the old list said beside a level (Recommended, Max's note, Ultracode's description, why a coordinator can't use it) is on that step's tooltip. Supersedes the 2026-09-21 Reasoning button that opened a side list.
//! SEE-ALSO: apps/mobile/app/src/chat/native/composer/EffortSlider.tsx (the phone's).

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, AppContext as _, Bounds, ElementId, Entity, FocusHandle, Hsla,
    InteractiveElement as _, IntoElement as _, KeyDownEvent, MouseButton, MouseMoveEvent,
    MouseUpEvent, ParentElement as _, Pixels, SharedString, StatefulInteractiveElement as _,
    Styled as _, Window, canvas, div, point, px, relative,
};
use serde_json::Value;
use std::rc::Rc;

const TRACK_HEIGHT: f32 = 20.0;
const KNOB: f32 = 16.0;
/// The first and last stop sit this far inside the pill, so the knob never leaves it.
const INSET: f32 = 10.0;
const DOT: f32 = 4.0;
/// The name's room, wide enough for "Extra High" and "Ultracode", so no level moves its neighbours.
const NAME_WIDTH: f32 = 64.0;
/// How much further a level the core sets apart (Ultracode) stands, in steps.
const APART: f32 = 0.4;
const TIP_WIDTH: f32 = 200.0;

/// One level: what it is called and what its tooltip adds.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct EffortStep {
    pub(crate) value: String,
    pub(crate) label: String,
    /// What the core says beside the name; empty for most levels.
    pub(crate) note: String,
    pub(crate) apart: bool,
    /// This chat can't run on it; `note` says why.
    pub(crate) blocked: bool,
}

impl EffortStep {
    pub(crate) fn plain(value: impl Into<String>, label: impl Into<String>) -> Self {
        Self {
            value: value.into(),
            label: label.into(),
            note: String::new(),
            apart: false,
            blocked: false,
        }
    }

    /// The levels of a picker's Reasoning setting (gx-chat-core `ModelMenuTraitChoice`).
    pub(crate) fn from_choices(choices: &Value) -> Vec<Self> {
        let text = |value: &Value| value.as_str().unwrap_or_default().to_owned();
        choices
            .as_array()
            .into_iter()
            .flatten()
            .map(|choice| {
                let unavailable = text(&choice["unavailable"]);
                let blocked = !unavailable.is_empty();
                let note = if blocked {
                    unavailable
                } else {
                    [&choice["badge"], &choice["description"], &choice["info"]]
                        .into_iter()
                        .map(text)
                        .filter(|text| !text.is_empty())
                        .collect::<Vec<_>>()
                        .join(". ")
                };
                Self {
                    value: text(&choice["value"]),
                    label: text(&choice["label"]),
                    note,
                    apart: choice["setApart"] == true,
                    blocked,
                }
            })
            .collect()
    }
}

/// Where each stop stands along the track, 0 to 1.
fn stops(steps: &[EffortStep]) -> Vec<f32> {
    let mut at = 0.0;
    let mut stops: Vec<f32> = steps
        .iter()
        .enumerate()
        .map(|(index, step)| {
            if index > 0 {
                at += if step.apart { 1.0 + APART } else { 1.0 };
            }
            at
        })
        .collect();
    if at > 0.0 {
        stops.iter_mut().for_each(|stop| *stop /= at);
    }
    stops
}

/// The usable level nearest to `at` (0 to 1).
fn nearest(steps: &[EffortStep], at: f32) -> Option<usize> {
    stops(steps)
        .into_iter()
        .enumerate()
        .filter(|(index, _)| !steps[*index].blocked)
        .min_by(|(_, a), (_, b)| (a - at).abs().total_cmp(&(b - at).abs()))
        .map(|(index, _)| index)
}

/// What a slider keeps between two frames; its owner holds it for as long as the slider shows.
pub(crate) struct EffortDrag {
    /// The level under the pointer while the button is down.
    at: Option<usize>,
    track: Bounds<Pixels>,
    focus: FocusHandle,
}

impl EffortDrag {
    pub(crate) fn new(cx: &mut App) -> Entity<Self> {
        cx.new(|cx| Self {
            at: None,
            track: Bounds::default(),
            focus: cx.focus_handle().tab_stop(true),
        })
    }

    /// Escape while the button is down puts the old level back; false when nothing is dragged.
    pub(crate) fn cancel(drag: &Entity<Self>, cx: &mut App) -> bool {
        drag.update(cx, |drag, _| drag.at.take().is_some())
    }
}

/// How a slider looks in its owner's surface.
#[derive(Clone, Copy)]
pub(crate) struct EffortLook {
    pub(crate) text: Hsla,
    pub(crate) muted: Hsla,
    /// The surface's contrast colour, washed for the pill and its dots.
    pub(crate) ink: Hsla,
    pub(crate) scale: f32,
    pub(crate) disabled: bool,
    /// The arrow keys move it once it has focus (forms). A menu moves its level itself.
    pub(crate) takes_focus: bool,
}

/// `on_set` hears the level and whether it was a right-click, a picker's "other scope".
pub(crate) type EffortSet = Rc<dyn Fn(usize, bool, &mut Window, &mut App)>;

/// The pill with the level's name on its right, filling the row's free width. `none` stands in the
/// name's place while no level is set.
#[allow(clippy::too_many_arguments)]
pub(crate) fn effort_slider(
    id: impl Into<ElementId>,
    steps: Vec<EffortStep>,
    current: Option<usize>,
    none: impl Into<SharedString>,
    drag: &Entity<EffortDrag>,
    look: EffortLook,
    on_set: EffortSet,
    window: &Window,
    cx: &App,
) -> AnyElement {
    let scale = look.scale;
    let steps = Rc::new(steps);
    let live = !look.disabled && !steps.is_empty();
    let state = drag.read(cx);
    let shown = state.at.filter(|_| live).or(current);
    let dragging = state.at.is_some();
    let focused = look.takes_focus && state.focus.is_focused(window);
    let name = shown.and_then(|index| steps.get(index));
    let name_text = name.map_or_else(
        || none.into(),
        |step| SharedString::from(step.label.clone()),
    );
    let at = stops(&steps);

    // Everything on the track hangs in this box, whose edges are the first and the last stop.
    let mut line = div()
        .absolute()
        .top_0()
        .bottom_0()
        .left(px(INSET * scale))
        .right(px(INSET * scale));
    if let Some(stop) = shown.and_then(|index| at.get(index)) {
        line = line.child(
            div()
                .absolute()
                .top_0()
                .bottom_0()
                .left_0()
                .right(relative(1.0 - stop))
                .ml(px(-INSET * scale))
                .mr(px(-INSET * scale))
                .rounded_full()
                .bg(look.ink.opacity(0.17)),
        );
    }
    for (index, stop) in at.iter().enumerate() {
        line = line.child(
            div()
                .absolute()
                .top(px((TRACK_HEIGHT - DOT) / 2.0 * scale))
                .left(relative(*stop))
                .ml(px(-DOT / 2.0 * scale))
                .size(px(DOT * scale))
                .rounded_full()
                .bg(look
                    .ink
                    .opacity(if steps[index].blocked { 0.18 } else { 0.45 })),
        );
    }
    if let Some(stop) = shown.and_then(|index| at.get(index)) {
        line = line.child(
            div()
                .absolute()
                .top(px((TRACK_HEIGHT - KNOB) / 2.0 * scale))
                .left(relative(*stop))
                .ml(px(-KNOB / 2.0 * scale))
                .size(px(KNOB * scale))
                .rounded_full()
                .bg(gpui::white())
                .shadow(vec![
                    gpui::BoxShadow {
                        color: gpui::black().opacity(0.3),
                        offset: point(px(0.0), px(1.0)),
                        blur_radius: px(3.0),
                        spread_radius: px(0.0),
                        inset: false,
                    },
                    gpui::BoxShadow {
                        color: gpui::black().opacity(0.14),
                        offset: point(px(0.0), px(0.0)),
                        blur_radius: px(0.0),
                        spread_radius: px(1.0),
                        inset: false,
                    },
                ]),
        );
    }
    // One press area per level, side by side, so each has its own tooltip and no dot has to be hit.
    if live {
        for (index, step) in steps.iter().enumerate() {
            let left = if index == 0 {
                0.0
            } else {
                (at[index - 1] + at[index]) / 2.0
            };
            let right = at
                .get(index + 1)
                .map_or(1.0, |next| (at[index] + next) / 2.0);
            // The name beside the pill already says the level it is on.
            let tip = match (current == Some(index), step.note.is_empty()) {
                (true, _) => step.note.clone(),
                (false, true) => step.label.clone(),
                (false, false) => format!("{}\n{}", step.label, step.note),
            };
            let (press, press_steps) = (drag.clone(), steps.clone());
            let (other, blocked) = (on_set.clone(), step.blocked);
            line = line.child(
                div()
                    .id(("effort-step", index))
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .left(relative(left))
                    .right(relative(1.0 - right))
                    .when(index == 0, |area| area.ml(px(-INSET * scale)))
                    .when(index + 1 == steps.len(), |area| area.mr(px(-INSET * scale)))
                    .when(blocked, |area| area.cursor_default())
                    .when(!blocked, |area| area.cursor_pointer())
                    .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                        cx.stop_propagation();
                        window.prevent_default();
                        if press_steps[index].blocked {
                            return;
                        }
                        press.update(cx, |drag, _| drag.at = Some(index));
                        if look.takes_focus {
                            let focus = press.read(cx).focus.clone();
                            focus.focus(window, cx);
                        }
                        window.refresh();
                    })
                    .on_mouse_down(MouseButton::Right, move |_, window, cx| {
                        cx.stop_propagation();
                        if !blocked {
                            other(index, true, window, cx);
                        }
                    })
                    .when(!tip.is_empty() && !dragging, |area| {
                        area.tooltip(move |window, cx| {
                            let tip = tip.clone();
                            gpui_component::tooltip::Tooltip::element(move |_, _| {
                                div()
                                    .max_w(px(TIP_WIDTH * scale))
                                    .whitespace_normal()
                                    .line_clamp(gpui_component::tooltip::TOOLTIP_MAX_LINES)
                                    .text_ellipsis()
                                    .child(tip.clone())
                            })
                            .build(window, cx)
                        })
                    }),
            );
        }
    }

    let (measure, moving, letting_go) = (drag.clone(), drag.clone(), drag.clone());
    let (move_steps, key_steps, key_drag) = (steps.clone(), steps.clone(), drag.clone());
    let (set, key_set) = (on_set.clone(), on_set);
    let track = div()
        .id(id)
        .relative()
        .flex_1()
        .min_w_0()
        .h(px(TRACK_HEIGHT * scale))
        .rounded_full()
        .bg(look.ink.opacity(0.11))
        .role(gpui::Role::Slider)
        .aria_label("Effort")
        .aria_value(name_text.clone())
        .when(look.takes_focus && live, |track| {
            track
                .track_focus(&state.focus)
                // An outline of its own: a shadow would shine through the clear pill, a border
                // would move the dots.
                .when(focused, |track| {
                    track.child(
                        div()
                            .absolute()
                            .inset_0()
                            .rounded_full()
                            .border_1()
                            .border_color(look.muted.opacity(0.6)),
                    )
                })
                .on_key_down(move |event: &KeyDownEvent, window, cx| {
                    // Escape gives up the drag, not the form around it.
                    if event.keystroke.key == "escape" && EffortDrag::cancel(&key_drag, cx) {
                        cx.stop_propagation();
                        window.prevent_default();
                        window.refresh();
                        return;
                    }
                    let usable = |index: &usize| !key_steps[*index].blocked;
                    let from = current.unwrap_or(0);
                    let next = match event.keystroke.key.as_str() {
                        "left" | "down" => (0..from).rev().find(usable),
                        "right" | "up" if current.is_none() => (0..key_steps.len()).find(usable),
                        "right" | "up" => (from + 1..key_steps.len()).find(usable),
                        "home" => (0..key_steps.len()).find(usable),
                        "end" => (0..key_steps.len()).rev().find(usable),
                        _ => return,
                    };
                    cx.stop_propagation();
                    window.prevent_default();
                    if let Some(next) = next.filter(|next| current != Some(*next)) {
                        key_set(next, false, window, cx);
                    }
                })
        })
        .child(line)
        .child(
            // The drag goes on outside the pill, so the window's own moves and release are heard.
            canvas(
                move |bounds, _, cx| measure.update(cx, |drag, _| drag.track = bounds),
                move |_, _, window, _| {
                    if !live {
                        return;
                    }
                    window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
                        if !phase.bubble() || moving.read(cx).at.is_none() {
                            return;
                        }
                        // The release happened where this window could not hear it.
                        if event.pressed_button != Some(MouseButton::Left) {
                            EffortDrag::cancel(&moving, cx);
                            window.refresh();
                            return;
                        }
                        let track = moving.read(cx).track;
                        let inset = px(INSET * scale);
                        let room = (track.size.width - inset * 2.0).max(px(1.0));
                        let at = (event.position.x - track.origin.x - inset) / room;
                        let next = nearest(&move_steps, at);
                        if next.is_some() && next != moving.read(cx).at {
                            moving.update(cx, |drag, _| drag.at = next);
                            window.refresh();
                        }
                    });
                    window.on_mouse_event(move |event: &MouseUpEvent, phase, window, cx| {
                        if !phase.bubble() || event.button != MouseButton::Left {
                            return;
                        }
                        let Some(next) = letting_go.update(cx, |drag, _| drag.at.take()) else {
                            return;
                        };
                        window.refresh();
                        // Also on the level the knob stood on: that can be one the owner only holds
                        // (moved by a key, or for another model) and the chat doesn't run on yet.
                        set(next, false, window, cx);
                    });
                },
            )
            .absolute()
            .size_full(),
        );
    div()
        .flex_1()
        .min_w_0()
        .flex()
        .items_center()
        .gap(px(7.0 * scale))
        .when(!live, |row| row.opacity(0.42))
        .child(track)
        .child(
            div()
                .flex_shrink_0()
                .w(px(NAME_WIDTH * scale))
                .truncate()
                .text_size(px(12.5 * scale))
                .font_weight(gpui::FontWeight::MEDIUM)
                .text_color(if name.is_some() {
                    look.text
                } else {
                    look.muted
                })
                .child(name_text),
        )
        .into_any_element()
}
