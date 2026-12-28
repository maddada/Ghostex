//! What is on the ground around the islands: in the overview each strip's name over it, and the name of
//! a strip as it comes into view.

use ghostex_islands_core::{Action, Frame, Rect, RowFrame, geom::lerp};
use gpui::{
    AnyElement, App, Context, Corners, Div, Hsla, IntoElement as _, ParentElement as _,
    Styled as _, Window, div, prelude::FluentBuilder as _, px,
};

use super::element::at;
use super::lanes::lane_name;
use super::stage::IslandsStage;
use crate::GhostexGpuiApp;
use crate::app::helpers::chrome_palette::*;
use crate::app::helpers::floating_glass::*;
use crate::app::helpers::titlebar::chrome_colors::*;

const TEXT: f32 = 13.0;
/// The room a strip's name gets, however narrow the islands under it are.
const NAME: f32 = 280.0;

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

impl GhostexGpuiApp {
    pub(super) fn islands_in_overview(&self, cx: &App) -> bool {
        let stage = self.islands.stage.as_ref().filter(|_| self.islands_on());
        stage.is_some_and(|stage| stage.read(cx).scene.in_overview())
    }

    /// Whether the overview is what the window shows, for its button on the rail.
    pub(crate) fn islands_overview_shown(&self, cx: &App) -> bool {
        self.islands_in_overview(cx) && !self.islands_covered()
    }

    pub(crate) fn toggle_islands_overview(&mut self, cx: &mut Context<Self>) {
        self.islands_act(Action::ToggleOverview, cx);
        cx.notify();
    }
}

impl IslandsStage {
    /// Over the islands: the overview's names, and the name of a strip just gone to.
    pub(super) fn lane_names(&self, frame: &Frame, window: &Window) -> Vec<AnyElement> {
        // They come with the last half of the way out, when there is room for them.
        let shown = ((frame.overview - 0.4) / 0.6).clamp(0.0, 1.0);
        let named = frame.rows.iter().filter(|_| shown > 0.0);
        let names = named.filter_map(|row| self.lane_label(row, shown));
        names.chain(self.arrived(frame, window)).collect()
    }

    fn lane_label(&self, row: &RowFrame, shown: f32) -> Option<AnyElement> {
        let place = row.label?;
        // Nothing is beside it.
        let room = self.scene.view().right() - place.x;
        let place = Rect {
            w: place.w.max((NAME * self.scale).min(room)),
            ..place
        };
        let color = if row.active {
            titlebar_active_text_color()
        } else {
            titlebar_text_color()
        };
        let name = lane_name(self.scene.lanes.get(row.lane)?);
        let label = at(place).flex().items_center().opacity(shown);
        Some(
            label
                .child(text(name.to_string(), TEXT * self.scale, color))
                .into_any_element(),
        )
    }

    /// Which lane this is now, for a moment, at the top of the strip.
    fn arrived(&self, frame: &Frame, window: &Window) -> Option<AnyElement> {
        let (lane, shown) = frame.arrived?;
        // An empty one has its name in the middle.
        let lane = self.scene.lanes.get(lane).filter(|lane| !lane.is_empty());
        let name = lane_name(lane?);
        let view = self.scene.view();
        let y = view.y + self.scene.header + lerp(4.0, 12.0, shown);
        let ink = Hsla::from(chrome_ink());
        let height = 32.0 * self.scale;
        let card = floating(div().relative(), 10.0, window)
            .border_color(ink.opacity(0.14))
            .h(px(height))
            .max_w(px(view.w * 0.6))
            .px(px(16.0 * self.scale))
            .flex()
            .items_center()
            .child(
                text(
                    name.to_string(),
                    13.5 * self.scale,
                    titlebar_active_text_color(),
                )
                .relative(),
            );
        Some(
            at(Rect::new(view.x, y, view.w, height))
                .flex()
                .justify_center()
                .opacity(shown)
                .child(card)
                .into_any_element(),
        )
    }
}
