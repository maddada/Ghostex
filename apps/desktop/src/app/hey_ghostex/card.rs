//! The card: the words as they are spoken, the circled parts, and what happens next. Drawn on the
//! screen being drawn on (`pen.rs`) or in its own window (`card_window.rs`).

use std::sync::Arc;
use std::time::{Duration, Instant};

use ghostex_hey_ghostex::words::{self, Ending};
use gpui::prelude::*;
use gpui::{
    AnyElement, App, Bounds, Context, Div, FontWeight, Hsla, ImageSource, MouseButton, PathBuilder,
    Pixels, RenderImage, SharedString, Stateful, WeakEntity, canvas, div, img, point, px, rgb,
};

use super::picture::INK;
use super::state::{Picked, Stage, Talk};
use crate::GhostexGpuiApp;
use crate::app::ghostex_capture::app_icon_image;
use crate::app::ghostex_capture::glass::SolidPalette;
use crate::app::screenshot_mode::masked_string;

/// A circled part on the card, in points.
pub(super) const PREVIEW: (f32, f32) = (70.0, 44.0);
/// A card whose message is on its way is gone after this.
pub(super) const FADE: Duration = Duration::from_millis(160);
/// The card's gap to the bottom of the screen.
pub(super) const FROM_BOTTOM: f32 = 28.0;
const WIDE: f32 = 620.0;
const SLIM: f32 = 440.0;
/// The words shown: the last ones, some four lines.
const WORDS_SHOWN: usize = 48;
const PREVIEWS_SHOWN: usize = 4;

const PEN_ICON: &str = "titlebar/pencil.svg";
const MOUSE_ICON: &str = "titlebar/pointer.svg";
const CLOSE_ICON: &str = "titlebar/x.svg";
const SEND_ICON: &str = "titlebar/arrow-up.svg";
const COUNTDOWN: &str = "hey-ghostex-countdown";

type Act = fn(&mut GhostexGpuiApp, &mut Context<GhostexGpuiApp>);

pub(super) fn width(stage: &Stage) -> f32 {
    match stage {
        // CDXC:HeyGhostex 2026-12-26 WHY: one width from the first word to the last second, in one window. A narrower card for "Going to" needed a window of its own, and between the two the card was gone for a moment.
        Stage::Talking
        | Stage::Finishing { .. }
        | Stage::Choosing { .. }
        | Stage::Going { .. }
        | Stage::Moving { .. }
        | Stage::Failed { .. } => WIDE,
        Stage::Leaving { was, .. } => width(was),
        Stage::Note { .. } => SLIM,
    }
}

/// A circle's number.
pub(super) fn badge(number: u32, extent: f32, text: f32) -> Div {
    div()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .min_w(px(extent))
        .h(px(extent))
        .px(px(3.0))
        .rounded(px(extent / 2.0))
        .bg(rgb(INK))
        .text_size(px(text))
        .line_height(px(extent))
        .font_weight(FontWeight::BOLD)
        .text_color(gpui::white())
        .child(number.to_string())
}

pub(super) struct Card<'a> {
    pub(super) c: SolidPalette,
    owner: &'a WeakEntity<GhostexGpuiApp>,
}

impl Card<'_> {
    pub(super) fn pressable(
        &self,
        id: impl Into<gpui::ElementId>,
        act: impl Fn(&mut GhostexGpuiApp, &mut Context<GhostexGpuiApp>) + 'static,
    ) -> Stateful<Div> {
        let owner = self.owner.clone();
        let hover = self.c.control_hover;
        div()
            .id(id.into())
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .h(px(30.0))
            .rounded(px(7.0))
            .cursor_pointer()
            .hover(move |style| style.bg(hover))
            .on_click(move |_, _, cx| {
                let _ = owner.update(cx, |app, cx| act(app, cx));
            })
    }

    fn icon(
        &self,
        id: &'static str,
        icon: &'static str,
        tip: &'static str,
        on: bool,
        act: Act,
    ) -> Stateful<Div> {
        let color = if on { self.c.strong } else { self.c.muted };
        self.pressable(id, act)
            .w(px(30.0))
            .when(on, |button| button.bg(self.c.control))
            .aria_label(tip)
            .child(gpui::svg().path(icon).size(px(16.0)).text_color(color))
    }

    fn button(
        &self,
        id: impl Into<gpui::ElementId>,
        label: impl Into<SharedString>,
        filled: bool,
        act: impl Fn(&mut GhostexGpuiApp, &mut Context<GhostexGpuiApp>) + 'static,
    ) -> Stateful<Div> {
        self.pressable(id, act)
            .px(px(12.0))
            .text_size(px(13.0))
            .font_weight(FontWeight::MEDIUM)
            .text_color(if filled { self.c.strong } else { self.c.muted })
            .when(filled, |button| button.bg(self.c.control))
            .child(label.into())
    }

    pub(super) fn cancel(&self) -> Stateful<Div> {
        self.icon(
            "hey-ghostex-cancel",
            CLOSE_ICON,
            "Cancel",
            false,
            |app, cx| app.cancel_hey_ghostex(cx),
        )
    }

    pub(super) fn title(&self, before: &str, name: &str) -> Div {
        div()
            .flex()
            .min_w_0()
            .gap(px(4.0))
            .text_size(px(13.0))
            .text_color(self.c.strong)
            .when(!before.is_empty(), |title| {
                title.child(div().flex_none().child(before.to_string()))
            })
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(name.to_string()),
            )
    }

    pub(super) fn detail(&self, text: &str) -> Div {
        div()
            .text_size(px(12.0))
            .text_color(self.c.muted)
            .child(text.to_string())
    }

    /// The words, with each circle's number where it was drawn.
    fn words(&self, text: &str) -> Div {
        let row = div()
            .flex()
            .flex_1()
            .flex_wrap()
            .content_start()
            .min_w_0()
            .min_h(px(44.0))
            .gap_x(px(4.0))
            .text_size(px(14.0))
            .line_height(px(21.0))
            .text_color(self.c.strong);
        if text.is_empty() {
            return row.text_color(self.c.muted).child("I'm listening.");
        }
        let all: Vec<&str> = text.split_whitespace().collect();
        let skipped = all.len().saturating_sub(WORDS_SHOWN);
        let shown = all[skipped..]
            .iter()
            .filter(|word| **word != "[Image")
            .map(
                |word| match word.strip_prefix('#').and_then(|word| word.split_once(']')) {
                    Some((number, _)) => div().h(px(21.0)).flex().items_center().child(badge(
                        number.parse().unwrap_or(0),
                        16.0,
                        11.0,
                    )),
                    None => div().child(word.to_string()),
                },
            );
        row.when(skipped > 0, |row| row.child("\u{2026}"))
            .children(shown)
    }

    fn previews(&self, pictures: &[(u32, Arc<RenderImage>)]) -> Div {
        let skipped = pictures.len().saturating_sub(PREVIEWS_SHOWN);
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(6.0))
            .when(skipped > 0, |row| {
                row.child(self.detail(&format!("+{skipped}")))
            })
            .children(pictures[skipped..].iter().map(|(number, picture)| {
                div()
                    .relative()
                    .w(px(PREVIEW.0))
                    .h(px(PREVIEW.1))
                    .rounded(px(7.0))
                    .overflow_hidden()
                    .border_1()
                    .border_color(self.c.hairline)
                    .child(
                        img(ImageSource::Render(picture.clone()))
                            .w(px(PREVIEW.0))
                            .h(px(PREVIEW.1)),
                    )
                    .child(
                        badge(*number, 16.0, 11.0)
                            .absolute()
                            .left(px(3.0))
                            .top(px(3.0)),
                    )
            }))
    }

    /// Four bars that follow the voice.
    fn level(&self, talk: &Talk) -> Div {
        let level = talk
            .recording
            .as_ref()
            .map_or(0.0, |recording| recording.level());
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(2.0))
            .h(px(18.0))
            .children([0.65, 1.0, 0.8, 0.5].map(|share| {
                div()
                    .w(px(3.0))
                    .h(px(5.0 + 12.0 * (level * share).clamp(0.0, 1.0)))
                    .rounded(px(2.0))
                    .bg(self.c.body)
            }))
    }

    fn talking(&self, talk: &Talk) -> Div {
        let over = matches!(words::ending(&talk.words), Ending::Over(_)) && talk.stroke.is_none();
        let foot = if over {
            let now = Instant::now();
            let due = now + talk.wait.saturating_sub(talk.quiet(now));
            let left = talk.goes_at(due) - now;
            self.done(talk, left)
        } else {
            let hint = if talk.no_pen {
                "Say \u{201c}over\u{201d} when you're done. Drawing doesn't work on this screen"
            } else {
                "Say \u{201c}over\u{201d} when you're done"
            };
            let pen = !talk.screens.is_empty() || talk.opening_pen;
            self.foot()
                .child(self.level(talk))
                .child(self.detail(hint).flex_1().min_w_0().truncate())
                .child(self.button("hey-ghostex-send", "Send", false, |app, cx| {
                    app.finish_hey_ghostex_talk(Instant::now(), cx)
                }))
                .when(!talk.no_pen, |foot| {
                    foot.child(
                        self.icon("hey-ghostex-pen", PEN_ICON, "Pen", pen, |app, cx| {
                            app.hey_ghostex_pen(cx)
                        }),
                    )
                    .child(self.icon(
                        "hey-ghostex-mouse",
                        MOUSE_ICON,
                        "Use the mouse",
                        !pen,
                        |app, cx| app.hey_ghostex_mouse(cx),
                    ))
                })
                .child(self.cancel())
        };
        div().child(self.said(talk)).child(foot)
    }

    /// The user is done talking: which chat it goes to, and in how long.
    fn done(&self, talk: &Talk, left: Duration) -> Div {
        let picked = talk.pick.as_ref().and_then(|pick| pick.answer.as_ref());
        let countdown = self.countdown(left, talk.wait);
        if let Some(Picked::One(target)) = picked {
            return self.going(self.chat(talk, countdown, "Going to", &target.id, &target.title));
        }
        // The list comes next.
        self.foot()
            .child(countdown)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(self.title("Then you pick a chat", ""))
                    .child(self.detail("Keep talking to add more")),
            )
            .child(self.cancel())
    }

    /// The row under the words while the countdown runs, the same from "over" to the last second.
    fn going(&self, chat: Div) -> Div {
        let pressed = self.owner.clone();
        self.foot()
            .gap(px(8.0))
            .child(chat.flex_1().min_w_0())
            // CDXC:HeyGhostex 2026-12-26 DECISION: User: "the word is not undo. You need another word, not undo, when I'm at the stage of it's already at the stage of sending it." Nothing was sent yet, so this is Change; "undo" is for a message a chat has.
            .child(
                self.button("hey-ghostex-change", "Change", false, |app, cx| {
                    app.change_hey_ghostex(cx)
                })
                // At the press: the card moves into another window right after the last word, and a click that begins in one and ends in the other is no click. The message would go to the wrong chat.
                .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                    let _ = pressed.update(cx, |app, cx| app.change_hey_ghostex(cx));
                }),
            )
            .child(self.button("hey-ghostex-now", "Send now", true, |app, cx| {
                app.skip_hey_ghostex_wait(cx)
            }))
    }

    /// The seconds until the message goes out, in a ring that empties. A click sends it now, as on
    /// the chat's Unsend: under the pointer the number turns into Send's arrow.
    fn countdown(&self, left: Duration, whole: Duration) -> Stateful<Div> {
        self.pressable(COUNTDOWN, |app, cx| app.skip_hey_ghostex_wait(cx))
            .group(COUNTDOWN)
            .relative()
            .w(px(30.0))
            .rounded_full()
            .aria_label("Send now")
            .text_size(px(12.0))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(self.c.strong)
            .child(
                ring(left, whole, self.c.strong, self.c.hairline)
                    .absolute()
                    .inset_0(),
            )
            .child(
                div()
                    .group_hover(COUNTDOWN, |style| style.opacity(0.0))
                    .child(left.as_secs_f32().ceil().to_string()),
            )
            .child(
                gpui::svg()
                    .path(SEND_ICON)
                    .absolute()
                    .inset(px(7.0))
                    .size(px(16.0))
                    .text_color(self.c.strong)
                    .opacity(0.0)
                    .group_hover(COUNTDOWN, |style| style.opacity(1.0)),
            )
    }

    /// The row under the words, below a hairline.
    fn foot(&self) -> Div {
        self.row()
            .mt(px(10.0))
            .pt(px(10.0))
            .border_t_1()
            .border_color(self.c.hairline)
    }

    fn said(&self, talk: &Talk) -> Div {
        let circles: Vec<(u32, usize)> = talk
            .circles
            .iter()
            .map(|circle| (circle.number, circle.after))
            .collect();
        let pictures: Vec<_> = talk
            .circles
            .iter()
            .map(|circle| (circle.number, circle.preview.clone()))
            .collect();
        self.said_so(&words::with_circles(&talk.words, &circles), &pictures)
    }

    /// The words, with `[Image #n]` where a circle was drawn, and the circled parts.
    pub(super) fn said_so(&self, text: &str, pictures: &[(u32, Arc<RenderImage>)]) -> Div {
        self.row()
            .items_start()
            .child(app_icon(30.0))
            .child(self.words(text))
            .when(!pictures.is_empty(), |row| {
                row.child(self.previews(pictures))
            })
    }

    /// The chat a message goes to, behind `mark`.
    fn chat(
        &self,
        talk: &Talk,
        mark: impl IntoElement,
        before: &str,
        id: &str,
        title: &str,
    ) -> Div {
        let look = talk.looks.get(id);
        let place = look.map(|look| look.place.clone());
        let title = masked_string(title.to_string());
        self.row()
            .child(mark)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(self.title(before, &title))
                    .children(place.map(|place| self.detail(&masked_string(place)).truncate())),
            )
            .children(look.and_then(|look| self.computer(look)))
    }

    pub(super) fn row(&self) -> Div {
        div().flex().items_center().gap(px(12.0))
    }

    fn body(&self, talk: &Talk, stage: &Stage) -> Div {
        match stage {
            Stage::Talking => self.talking(talk),
            Stage::Finishing { .. } => {
                let due = talk.due.unwrap_or_else(Instant::now);
                let left = talk.goes_at(due).saturating_duration_since(Instant::now());
                div().child(self.said(talk)).child(self.done(talk, left))
            }
            Stage::Choosing {
                targets,
                picked,
                why,
                ..
            } => self.choosing(talk, targets, *picked, why),
            Stage::Going { message, at } => {
                let left = at.saturating_duration_since(Instant::now());
                let countdown = self.countdown(left, talk.wait);
                let words = talk.shown.as_ref();
                // The words stay as they were.
                div()
                    .children(words.map(|shown| self.said_so(&shown.text, &shown.pictures)))
                    .child(self.going(self.chat(
                        talk,
                        countdown,
                        "Going to",
                        &message.target,
                        &message.title,
                    )))
            }
            Stage::Moving { message, .. } => self.chat(
                talk,
                app_icon(30.0),
                "Moving to",
                &message.target,
                &message.title,
            ),
            Stage::Leaving { was, .. } => self.body(talk, was),
            Stage::Failed {
                message, problem, ..
            } => div()
                .child(
                    self.row()
                        .child(app_icon(30.0))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .child(self.title(
                                    "Couldn't send to",
                                    &masked_string(message.title.clone()),
                                ))
                                .child(self.detail(problem)),
                        )
                        .child(self.cancel()),
                )
                .child(
                    self.foot()
                        .gap(px(8.0))
                        .justify_end()
                        .child(self.button(
                            "hey-ghostex-other",
                            "Another chat",
                            false,
                            |app, cx| {
                                app.undo_hey_ghostex(cx);
                                app.give_hey_ghostex_keyboard(cx)
                            },
                        ))
                        .child(
                            self.button("hey-ghostex-again", "Try again", true, |app, cx| {
                                app.send_hey_ghostex_now(false, cx)
                            }),
                        ),
                ),
            Stage::Note { title, detail, .. } => self
                .row()
                .child(app_icon(30.0))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(self.title(title, ""))
                        .child(self.detail(detail)),
                )
                .child(self.cancel()),
        }
    }
}

pub(super) fn app_icon(extent: f32) -> Div {
    div()
        .flex_none()
        .size(px(extent))
        .children(app_icon_image().map(|icon| img(ImageSource::Render(icon)).size(px(extent))))
}

/// The time that is left, as a ring that empties.
fn ring(left: Duration, whole: Duration, ink: Hsla, track: Hsla) -> gpui::Canvas<()> {
    let share = (left.as_secs_f32() / whole.as_secs_f32()).clamp(0.0, 1.0);
    canvas(
        |_, _, _| (),
        move |bounds: Bounds<Pixels>, _, window, _| {
            let radius = f32::from(bounds.size.width) / 2.0 - 2.0;
            for (share, color) in [(1.0, track), (share, ink)] {
                let steps = (share * 60.0_f32).ceil() as usize;
                let mut path = PathBuilder::stroke(px(3.0));
                for step in 0..=steps {
                    let angle = (step as f32 / 60.0).min(share) * std::f32::consts::TAU
                        - std::f32::consts::FRAC_PI_2;
                    let at =
                        bounds.center() + point(px(angle.cos() * radius), px(angle.sin() * radius));
                    if step == 0 {
                        path.move_to(at)
                    } else {
                        path.line_to(at)
                    }
                }
                if steps > 0
                    && let Ok(path) = path.build()
                {
                    window.paint_path(path, color);
                }
            }
        },
    )
    .flex_none()
    .size(px(30.0))
}

/// The card for where the talk is now; nothing when there is no talk.
pub(super) fn card(
    app: &GhostexGpuiApp,
    owner: &WeakEntity<GhostexGpuiApp>,
    _: &App,
) -> Option<AnyElement> {
    let talk = app.hey_ghostex.talk.as_ref()?;
    let card = Card {
        c: SolidPalette::resolve(),
        owner,
    };
    let shown = match &talk.stage {
        Stage::Leaving { since, .. } => {
            1.0 - (since.elapsed().as_secs_f32() / FADE.as_secs_f32()).min(1.0)
        }
        _ => 1.0,
    };
    let pressed = owner.clone();
    Some(
        div()
            .id("hey-ghostex-card")
            // The pen doesn't draw through it.
            .occlude()
            .cursor_default()
            .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                cx.stop_propagation();
                // A click on the list is for the keys too.
                let _ = pressed.update(cx, |app, cx| {
                    let talk = app.hey_ghostex.talk.as_ref();
                    if talk.is_some_and(|talk| matches!(talk.stage, Stage::Choosing { .. })) {
                        app.give_hey_ghostex_keyboard(cx);
                    }
                });
            })
            .w(px(width(&talk.stage)))
            .px(px(16.0))
            .py(px(14.0))
            .rounded(px(16.0))
            .bg(card.c.surface)
            .border_1()
            .border_color(card.c.edge)
            .opacity(shown)
            .child(card.body(talk, &talk.stage))
            .into_any_element(),
    )
}
