//! What is on the ground around the islands: in the overview each lane's name over it, the button
//! for one more lane and the word over the ungrouped chats; at rest what an empty lane says, and the
//! name of a lane as it comes into view.

use ghostex_islands_core::metrics::{HEADER_H, NEW_LANE_H, OVERVIEW_LABEL, RADIUS};
use ghostex_islands_core::{Frame, LaneId, Making, Rect, RowFrame, geom::lerp};
use gpui::{
    AnyElement, Context, Corners, Div, Hsla, InteractiveElement as _, IntoElement as _,
    MouseButton, ParentElement as _, Role, StatefulInteractiveElement as _, Styled as _, Window,
    div, prelude::FluentBuilder as _, px,
};
use gpui_component::input::{Escape, Input};
use gpui_component::{Sizable as _, Size as ComponentSize};

use super::element::at;
use super::lanes::{Naming, lane_name};
use super::stage::IslandsStage;
use crate::app::helpers::*;

const TEXT: f32 = 13.0;
/// The widest the field for a lane's name gets.
const FIELD: f32 = 280.0;

/// `card` as a piece that floats over the strip: over the theme's blurred artwork when it has one.
pub(super) fn floating(card: Div, radius: f32, window: &Window) -> Div {
    let fill = titlebar_popup_menu_background();
    let backdrop = floating_glass_active(window)
        .then(|| {
            let radii = Corners::all(px(radius));
            floating_glass_backdrop(radii, fill, chrome_uses_light_appearance())
        })
        .flatten();
    card.rounded(px(radius))
        .shadow_lg()
        .border_1()
        .when(backdrop.is_none(), |card| card.bg(fill.opacity(1.0)))
        .children(backdrop)
}

fn text(words: impl Into<String>, size: f32, color: Hsla) -> Div {
    div()
        .min_w_0()
        .truncate()
        .text_size(px(size))
        .text_color(color)
        .child(words.into())
}

impl IslandsStage {
    /// Under the islands: the place of every empty lane on screen.
    pub(super) fn empty_lanes(&self, frame: &Frame) -> Vec<Div> {
        let zoomed = frame.overview;
        let ink = Hsla::from(chrome_ink());
        frame
            .rows
            .iter()
            .filter(|row| row.empty && !row.ungrouped)
            .map(|row| {
                let hint = (1.0 - zoomed * 3.0).max(0.0);
                at(row.rect)
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px((RADIUS * row.rect.h / self.scene.view().h).max(6.0)))
                    .border_1()
                    .border_color(ink.opacity(if row.active { 0.32 } else { 0.14 } * zoomed))
                    .when(hint > 0.0, |lane| {
                        let words = ghostex_i18n::tr_args(
                            "This lane is empty. Drag chats into it in the overview ({keys}).",
                            &[(
                                "keys",
                                &crate::hotkey_label::terminal_overlay_hotkey_chord_label(
                                    "cmd+alt+o",
                                ),
                            )],
                        );
                        let color = titlebar_text_color().opacity(0.6);
                        lane.child(text(words, 14.0, color).opacity(hint))
                    })
            })
            .collect()
    }

    /// Over the islands: the overview's names and buttons, and the name of a lane just gone to.
    pub(super) fn lane_names(
        &self,
        frame: &Frame,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let mut out = Vec::new();
        // They come with the last half of the way out, when there is room for them.
        let shown = ((frame.overview - 0.4) / 0.6).clamp(0.0, 1.0);
        if shown > 0.0 {
            for row in &frame.rows {
                let Some(place) = row.label else { continue };
                if !row.ungrouped {
                    out.push(self.lane_label(row, place, shown, cx));
                }
            }
            out.extend(self.ungrouped_label(frame, shown));
            // Later still: until then the islands are on their way over its place.
            let shown = ((frame.overview - 0.8) / 0.2).clamp(0.0, 1.0);
            if let Some(place) = frame.new_lane.filter(|_| shown > 0.0) {
                let making = frame.making == Some(Making::Lane);
                out.push(self.new_lane_button(place, making, shown, window, cx));
            }
        }
        out.extend(self.arrived(frame, window));
        out
    }

    fn lane_label(
        &self,
        row: &RowFrame,
        place: Rect,
        shown: f32,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = row.lane;
        // Nothing is beside it, however narrow the islands under it are.
        let room = self.scene.view().right() - place.x;
        let place = Rect {
            w: place.w.max(FIELD.min(room)),
            ..place
        };
        let label = at(place).flex().items_center().gap(px(4.0)).opacity(shown);
        if let Some(naming) = self.naming.as_ref().filter(|naming| naming.lane == id) {
            return label
                .child(self.name_field(naming, place, cx))
                .into_any_element();
        }
        let Some(lane) = self.scene.lanes.get(id) else {
            return label.into_any_element();
        };
        let color = if row.active {
            titlebar_active_text_color()
        } else {
            titlebar_text_color()
        };
        let name = lane_name(lane);
        let tip = ghostex_i18n::tr("Rename lane").to_string();
        label
            .child(
                div()
                    .id(("lane-name", id.0))
                    .role(Role::Button)
                    .aria_label(format!("{tip}: {name}"))
                    .min_w_0()
                    .h(px(24.0))
                    // The word itself is in line with the islands under it.
                    .ml(px(-7.0))
                    .px(px(7.0))
                    .rounded(px(6.0))
                    .flex()
                    .items_center()
                    .cursor_pointer()
                    .hover(|name| name.bg(titlebar_button_hover_color()))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(move |stage, _, window, cx| {
                        stage.name_lane(id, window, cx);
                    }))
                    .tooltip(move |window, cx| titlebar_tooltip(tip.clone(), window, cx))
                    .child(text(name.to_string(), TEXT, color)),
            )
            .when(self.can_delete_lane(id), |label| {
                label.child(self.delete_button(id, cx))
            })
            .into_any_element()
    }

    fn delete_button(&self, id: LaneId, cx: &mut Context<Self>) -> AnyElement {
        super::bar::button(
            "delete-lane",
            "titlebar/x.svg",
            13.0,
            22.0,
            "Delete lane",
            "",
        )
        .on_click(cx.listener(move |stage, _, _, cx| {
            stage.delete_lane(id, cx);
        }))
        .into_any_element()
    }

    fn name_field(&self, naming: &Naming, place: Rect, cx: &mut Context<Self>) -> Div {
        div()
            .w(px(place.w.min(FIELD)))
            .h(px(24.0))
            // The name being typed is where it was read.
            .ml(px(-8.0))
            .px(px(7.0))
            .flex()
            .items_center()
            .rounded(px(6.0))
            .border_1()
            .border_color(titlebar_text_color().opacity(0.5))
            .bg(workspace_column_background())
            // Neither moves the window, and the field's own right-click menu opens.
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
            .on_action(cx.listener(|stage, _: &Escape, _, cx| {
                cx.stop_propagation();
                stage.end_naming(false, cx);
            }))
            .child(
                Input::new(&naming.input)
                    .with_size(ComponentSize::Small)
                    .appearance(false)
                    .bordered(false)
                    .focus_bordered(false)
                    .w_full()
                    .p(px(0.0))
                    .text_size(px(TEXT))
                    .text_color(titlebar_active_text_color()),
            )
    }

    /// Over the first ungrouped chat, or where that would be while something is dragged there.
    fn ungrouped_label(&self, frame: &Frame, shown: f32) -> Option<AnyElement> {
        let making = frame.making == Some(Making::Ungrouped);
        let first = frame.rows.iter().filter(|row| row.ungrouped);
        let place = first.filter_map(|row| row.label).next().or_else(|| {
            let button = frame.new_lane.filter(|_| making)?;
            let y = button.y + NEW_LANE_H + 14.0;
            Some(Rect::new(button.x, y, button.w, OVERVIEW_LABEL))
        })?;
        let color = if making {
            titlebar_active_text_color()
        } else {
            titlebar_text_color()
        };
        let word = text(ghostex_i18n::tr("No project"), TEXT, color);
        let label = at(Rect {
            w: place.w.max(120.0),
            ..place
        });
        Some(
            label
                .flex()
                .items_center()
                .opacity(shown)
                .child(word)
                .into_any_element(),
        )
    }

    /// On top of everything, as the lanes may go on under it past the window's end.
    fn new_lane_button(
        &self,
        place: Rect,
        making: bool,
        shown: f32,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let ink = Hsla::from(chrome_ink());
        let label = ghostex_i18n::tr("New lane").to_string();
        let color = if making {
            titlebar_active_text_color()
        } else {
            titlebar_text_color()
        };
        let button = floating(div().relative(), 7.0, window)
            .border_color(ink.opacity(if making { 0.75 } else { 0.14 }))
            .id("new-lane")
            .role(Role::Button)
            .aria_label(label.clone())
            .h_full()
            .cursor_pointer()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(|stage, _, window, cx| stage.new_lane(window, cx)))
            .child(
                div()
                    .relative()
                    .h_full()
                    .pl(px(8.0))
                    .pr(px(11.0))
                    .rounded(px(6.0))
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .hover(|row| row.bg(titlebar_button_hover_color()))
                    .child(titlebar_svg_icon("titlebar/plus.svg", 14.0, color))
                    .child(text(label, TEXT, color)),
            );
        at(place)
            .flex()
            .opacity(shown)
            .child(button)
            .into_any_element()
    }

    /// Which lane this is now, for a moment, at the top of the strip.
    fn arrived(&self, frame: &Frame, window: &Window) -> Option<AnyElement> {
        let (lane, shown) = frame.arrived?;
        let name = lane_name(self.scene.lanes.get(lane)?);
        let view = self.scene.view();
        let y = view.y + HEADER_H + lerp(4.0, 12.0, shown);
        let ink = Hsla::from(chrome_ink());
        let card = floating(div().relative(), 10.0, window)
            .border_color(ink.opacity(0.14))
            .h(px(32.0))
            .max_w(px(view.w * 0.6))
            .px(px(16.0))
            .flex()
            .items_center()
            .child(text(name.to_string(), 13.5, titlebar_active_text_color()).relative());
        Some(
            at(Rect::new(view.x, y, view.w, 32.0))
                .flex()
                .justify_center()
                .opacity(shown)
                .child(card)
                .into_any_element(),
        )
    }
}
