//! The list on the card: the chats a message can go to. The one that is picked is named in the
//! bottom row too, beside the button that sends it there.

use ghostex_hey_ghostex::words::Target;
use gpui::prelude::*;
use gpui::{AnyElement, Div, FontWeight, Hsla, ScrollHandle, div, px, rgb};

use super::card::Card;
use super::card_scene::List;
use super::chats::{Look, Mark};
use crate::app::helpers::{chrome_agent_icon_color, workspace_tab_agent_icon_path};
use crate::app::native_sidebar::threads::{
    COORDINATOR_ROW_ICON, MAIN_COORDINATOR_GOLD_DARK, MAIN_COORDINATOR_GOLD_LIGHT,
};
use crate::app::screenshot_mode::masked_string;

const ROW: f32 = 44.0;
/// Six rows and a half, so it shows that there are more.
const MOST: f32 = 6.5 * ROW;
const LEAST: f32 = 2.5 * ROW;
const ABOVE: f32 = 6.0;
/// From the card's edge to the rows' wash.
const SIDE: f32 = 8.0;
/// The rows with a number, which can be said.
const NUMBERED: usize = 9;
const RUNNING: u32 = 0x34c759;

/// How high the list is with `room` for it.
pub(super) fn height(list: &List, room: f32) -> f32 {
    let rows = list.targets.len() as f32 * ROW;
    ABOVE + rows.min(MOST).min((room - ABOVE).max(LEAST))
}

pub(super) fn row_top(index: usize) -> f32 {
    index as f32 * ROW
}

/// Where the list has to be scrolled to, so the row `index` shows whole.
pub(super) fn scrolled_to(index: usize, scrolled: f32, high: f32) -> f32 {
    let top = row_top(index);
    let high = high - ABOVE;
    if top < scrolled {
        top
    } else if top + ROW > scrolled + high {
        top + ROW - high
    } else {
        scrolled
    }
}

impl Card<'_> {
    pub(super) fn chats(&self, list: &List, rows: &ScrollHandle) -> impl IntoElement + use<> {
        let chats = list
            .targets
            .iter()
            .enumerate()
            .map(|(index, target)| self.choice(index, target, list.looks.get(&target.id)));
        let high = self.motion.list.target.max(self.motion.list.value) - ABOVE;
        div()
            .id("hey-ghostex-chats")
            .absolute()
            .left(px(SIDE))
            .right(px(SIDE))
            .top(px(ABOVE))
            .h(px(high.max(0.0)))
            .overflow_y_scroll()
            .track_scroll(rows)
            .child(
                div()
                    .relative()
                    // The one "Send it" sends to.
                    .child(
                        div()
                            .absolute()
                            .left_0()
                            .right_0()
                            .top(px(self.motion.picked.value))
                            .h(px(ROW))
                            .rounded(px(9.0))
                            .bg(self.c.raised)
                            .border_1()
                            .border_color(self.c.hairline),
                    )
                    .children(chats),
            )
    }

    fn choice(&self, index: usize, target: &Target, look: Option<&Look>) -> AnyElement {
        let place = look.map_or(target.project.as_str(), |look| look.place.as_str());
        let number = div()
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(px(18.0))
            .text_size(px(11.0))
            .text_color(self.c.muted)
            .when(index < NUMBERED, |number| {
                number
                    .rounded(px(5.0))
                    .border_1()
                    .border_color(self.c.hairline)
                    .child((index + 1).to_string())
            });
        let title = masked_string(target.title.clone());
        self.pressable(("hey-ghostex-chat", index), move |app, cx| {
            app.confirm_hey_ghostex(index, cx)
        })
        .aria_label(title.clone())
        .relative()
        .justify_start()
        .h(px(ROW))
        .w_full()
        .rounded(px(9.0))
        .pl(px(14.0))
        .pr(px(12.0))
        .gap(px(12.0))
        .child(number)
        .child(self.mark(look.map(|look| &look.mark)))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .text_size(px(13.0))
                        .line_height(px(18.0))
                        .text_color(self.c.strong)
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(div().min_w_0().truncate().child(title))
                        .when(look.is_some_and(|look| look.running), |name| {
                            name.child(
                                div()
                                    .flex_none()
                                    .size(px(7.0))
                                    .rounded_full()
                                    .bg(rgb(RUNNING)),
                            )
                        }),
                )
                .child(self.detail(&masked_string(place.to_string())).truncate()),
        )
        // Its computer's icon, without a name.
        .children(
            look.and_then(|look| look.computer)
                .map(|glyph| glyph.element(15.0, 1.0, self.c.muted)),
        )
        .into_any_element()
    }

    pub(super) fn mark(&self, mark: Option<&Mark>) -> AnyElement {
        let icon = |path: &'static str, color: Hsla| {
            gpui::svg()
                .path(path)
                .flex_none()
                .size(px(16.0))
                .text_color(color)
                .into_any_element()
        };
        let none = || -> Div { div().flex_none().size(px(16.0)) };
        match mark {
            Some(Mark::Crown { leads: true }) => {
                let gold = if self.c.light {
                    MAIN_COORDINATOR_GOLD_LIGHT
                } else {
                    MAIN_COORDINATOR_GOLD_DARK
                };
                icon(COORDINATOR_ROW_ICON, rgb(gold).into())
            }
            Some(Mark::Crown { leads: false }) => icon(COORDINATOR_ROW_ICON, self.c.muted),
            Some(Mark::Agent(agent)) => match workspace_tab_agent_icon_path(agent) {
                Some(path) => icon(path, chrome_agent_icon_color(agent).into()),
                None => none().into_any_element(),
            },
            None => none().into_any_element(),
        }
    }
}
