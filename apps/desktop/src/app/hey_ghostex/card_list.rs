//! The list on the card: the chats a message can go to.

use ghostex_hey_ghostex::words::Target;
use gpui::prelude::*;
use gpui::{AnyElement, Div, FontWeight, Hsla, div, px, rgb};

use super::card::{Card, app_icon};
use super::chats::{Look, Mark};
use super::state::{Talk, Why};
use crate::app::helpers::{chrome_agent_icon_color, workspace_tab_agent_icon_path};
use crate::app::native_sidebar::threads::{
    COORDINATOR_ROW_ICON, MAIN_COORDINATOR_GOLD_DARK, MAIN_COORDINATOR_GOLD_LIGHT,
};
use crate::app::screenshot_mode::masked_string;

/// Six rows and a half, so it shows that there are more.
const LIST_HEIGHT: f32 = 302.0;
const ROW_HEIGHT: f32 = 46.0;
/// The rows with a number, which can be said.
const NUMBERED: usize = 9;
const RUNNING: u32 = 0x34c759;

impl Card<'_> {
    pub(super) fn choosing(
        &self,
        talk: &Talk,
        targets: &[Target],
        picked: usize,
        why: &Why,
    ) -> Div {
        let how = if talk.recording.is_some() {
            "Say \u{201c}send it\u{201d}, a name or a number"
        } else if talk.window.keyboard {
            "Click one, or press Enter"
        } else {
            "Click one"
        };
        let shown = talk.shown.as_ref();
        let head = match shown {
            None => self.row().child(app_icon(30.0)).child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(self.title("Who is this for?", ""))
                    .child(self.detail(how)),
            ),
            Some(shown) => self.said_so(&shown.text, &shown.pictures),
        };
        let where_to = shown.map(|_| {
            let said = match why {
                Why::Moving(from) => format!(
                    "{} will be told to drop it. Send it to:",
                    masked_string(from.title.clone())
                ),
                Why::Back => "Nothing was sent. Send it to:".to_string(),
                Why::Unsure => {
                    let title = targets.get(picked).map(|target| target.title.clone());
                    format!("Send it to {}?", masked_string(title.unwrap_or_default()))
                }
                Why::Again => "Send it to:".to_string(),
            };
            self.row()
                .mt(px(10.0))
                .pt(px(10.0))
                .border_t_1()
                .border_color(self.c.hairline)
                .justify_between()
                .child(self.detail(&said).min_w_0().truncate())
                .child(self.detail(how).flex_none())
        });
        let rows = targets.iter().enumerate().map(|(index, target)| {
            let look = talk.looks.get(&target.id);
            self.choice(index, target, look, index == picked)
        });
        div()
            .child(head.child(self.cancel()))
            .children(where_to)
            .child(
                div()
                    .id("hey-ghostex-chats")
                    .mt(px(8.0))
                    // The rows' wash reaches to the card's edge.
                    .mx(px(-8.0))
                    .max_h(px(LIST_HEIGHT))
                    .overflow_y_scroll()
                    .track_scroll(&talk.window.rows)
                    .children(rows),
            )
    }

    fn choice(
        &self,
        index: usize,
        target: &Target,
        look: Option<&Look>,
        picked: bool,
    ) -> AnyElement {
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
        .justify_start()
        .h(px(ROW_HEIGHT))
        .w_full()
        .px(px(8.0))
        .gap(px(10.0))
        // The one "send it" sends to. The outline tells it from the row under the mouse.
        .border_1()
        .border_color(gpui::transparent_black())
        .when(picked, |row| {
            row.bg(self.c.hairline)
                .border_color(self.c.muted.opacity(0.45))
        })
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
        .children(look.and_then(|look| self.computer(look)))
        .when(picked, |row| {
            row.child(
                div()
                    .flex_none()
                    .px(px(10.0))
                    .py(px(4.0))
                    .rounded(px(7.0))
                    .bg(self.c.control)
                    .text_size(px(12.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(self.c.strong)
                    .child("Send it"),
            )
        })
        .into_any_element()
    }

    /// Its computer's icon, without a name.
    pub(super) fn computer(&self, look: &Look) -> Option<AnyElement> {
        Some(look.computer?.element(15.0, 1.0, self.c.muted))
    }

    fn mark(&self, mark: Option<&Mark>) -> AnyElement {
        let icon = |path: &'static str, color: Hsla| {
            gpui::svg()
                .path(path)
                .flex_none()
                .size(px(16.0))
                .text_color(color)
                .into_any_element()
        };
        match mark {
            Some(Mark::Crown { leads: true }) => {
                let gold = if self.c.light {
                    MAIN_COORDINATOR_GOLD_LIGHT
                } else {
                    MAIN_COORDINATOR_GOLD_DARK
                };
                icon(COORDINATOR_ROW_ICON, rgb(gold).into())
            }
            Some(Mark::Crown { leads: false }) => icon(COORDINATOR_ROW_ICON, self.c.body),
            Some(Mark::Agent(agent)) => match workspace_tab_agent_icon_path(agent) {
                Some(path) => icon(path, chrome_agent_icon_color(agent).into()),
                None => div().flex_none().size(px(16.0)).into_any_element(),
            },
            None => div().flex_none().size(px(16.0)).into_any_element(),
        }
    }
}
