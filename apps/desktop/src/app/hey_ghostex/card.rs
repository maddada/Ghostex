//! The card: the words as they are spoken, the circled parts, and what happens next. Drawn on the
//! screen being drawn on (`pen.rs`) or in its own window (`card_window.rs`).

use std::time::{Duration, Instant};

use ghostex_hey_ghostex::words::{self, Ending};
use gpui::prelude::*;
use gpui::{
    AnyElement, App, Bounds, Context, Div, FontWeight, Hsla, ImageSource, MouseButton, PathBuilder,
    Pixels, SharedString, Stateful, WeakEntity, canvas, div, img, point, px, rgb,
};

use super::flow::OVER_PAUSE;
use super::picture::INK;
use super::send::UNDO_FOR;
use super::state::{Picked, Stage, Talk};
use crate::GhostexGpuiApp;
use crate::app::ghostex_capture::app_icon_image;
use crate::app::ghostex_capture::glass::SolidPalette;

/// A circled part on the card, in points.
pub(super) const PREVIEW: (f32, f32) = (70.0, 44.0);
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

type Act = fn(&mut GhostexGpuiApp, &mut Context<GhostexGpuiApp>);

pub(super) fn width(stage: &Stage) -> f32 {
    match stage {
        Stage::Talking | Stage::Finishing { .. } | Stage::Choosing { .. } => WIDE,
        // Room for a long name.
        Stage::Going { message, .. } => {
            (300.0 + 7.5 * message.title.chars().count() as f32).clamp(SLIM, WIDE)
        }
        _ => SLIM,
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

struct Card<'a> {
    c: SolidPalette,
    owner: &'a WeakEntity<GhostexGpuiApp>,
}

impl Card<'_> {
    fn pressable(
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

    fn cancel(&self) -> Stateful<Div> {
        self.icon(
            "hey-ghostex-cancel",
            CLOSE_ICON,
            "Cancel",
            false,
            |app, cx| app.cancel_hey_ghostex(cx),
        )
    }

    fn title(&self, before: &str, name: &str) -> Div {
        div()
            .flex()
            .min_w_0()
            .gap(px(4.0))
            .text_size(px(13.0))
            .text_color(self.c.strong)
            .child(div().flex_none().child(before.to_string()))
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(name.to_string()),
            )
    }

    fn detail(&self, text: &str) -> Div {
        div()
            .text_size(px(12.0))
            .text_color(self.c.muted)
            .child(text.to_string())
    }

    /// The words, with each circle's number where it was drawn.
    fn words(&self, talk: &Talk) -> Div {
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
        let circles: Vec<(u32, usize)> = talk
            .circles
            .iter()
            .map(|circle| (circle.number, circle.after))
            .collect();
        if talk.words.is_empty() && circles.is_empty() {
            return row.text_color(self.c.muted).child("I'm listening.");
        }
        let text = words::with_circles(&talk.words, &circles);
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

    fn previews(&self, talk: &Talk) -> Div {
        let skipped = talk.circles.len().saturating_sub(PREVIEWS_SHOWN);
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(6.0))
            .when(skipped > 0, |row| {
                row.child(self.detail(&format!("+{skipped}")))
            })
            .children(talk.circles[skipped..].iter().map(|circle| {
                div()
                    .relative()
                    .w(px(PREVIEW.0))
                    .h(px(PREVIEW.1))
                    .rounded(px(7.0))
                    .overflow_hidden()
                    .border_1()
                    .border_color(self.c.hairline)
                    .child(
                        img(ImageSource::Render(circle.preview.clone()))
                            .w(px(PREVIEW.0))
                            .h(px(PREVIEW.1)),
                    )
                    .child(
                        badge(circle.number, 16.0, 11.0)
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
        let left = OVER_PAUSE.saturating_sub(talk.quiet(Instant::now()));
        let foot = self.foot();
        let foot = if over {
            let picked = talk.pick.as_ref().and_then(|pick| pick.answer.as_ref());
            let sending = match picked {
                Some(Picked::One(target)) => self.title("Sending to", &target.title),
                _ => self.title("Sending", ""),
            };
            foot.child(ring(left, OVER_PAUSE, self.c.strong, self.c.hairline))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(sending)
                        .child(self.detail("Keep talking to add more")),
                )
                .child(self.cancel())
        } else {
            let hint = if talk.no_pen {
                "Say \u{201c}over\u{201d} when you're done. Drawing doesn't work on this screen"
            } else {
                "Say \u{201c}over\u{201d} when you're done"
            };
            let pen = !talk.screens.is_empty() || talk.opening_pen;
            foot.child(self.level(talk))
                .child(self.detail(hint).flex_1().min_w_0().truncate())
                .child(self.button("hey-ghostex-send", "Send", false, |app, cx| {
                    app.finish_hey_ghostex_talk(cx)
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

    /// The row under the words, below a hairline.
    fn foot(&self) -> Div {
        self.row()
            .mt(px(10.0))
            .pt(px(10.0))
            .border_t_1()
            .border_color(self.c.hairline)
    }

    fn said(&self, talk: &Talk) -> Div {
        self.row()
            .items_start()
            .child(app_icon(30.0))
            .child(self.words(talk))
            .when(!talk.circles.is_empty(), |row| {
                row.child(self.previews(talk))
            })
    }

    fn row(&self) -> Div {
        div().flex().items_center().gap(px(12.0))
    }

    fn body(&self, talk: &Talk) -> Div {
        match &talk.stage {
            Stage::Talking => self.talking(talk),
            Stage::Finishing { .. } => div().child(self.said(talk)).child(
                self.foot()
                    .child(self.detail("Writing it down").flex_1())
                    .child(self.cancel()),
            ),
            Stage::Choosing { targets, .. } => div()
                .child(
                    self.row()
                        .child(app_icon(30.0))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .child(self.title("Which project is this for?", ""))
                                .child(self.detail("Click one, or say its name")),
                        )
                        .child(self.cancel()),
                )
                .child(div().flex().flex_wrap().gap(px(8.0)).mt(px(12.0)).children(
                    targets.iter().enumerate().map(|(index, target)| {
                        // The project tells them apart, unless two are in the same one.
                        let same = targets
                            .iter()
                            .filter(|other| other.project == target.project)
                            .count();
                        let label = if same > 1 {
                            &target.title
                        } else {
                            &target.project
                        };
                        let target = target.clone();
                        self.button(
                            ("hey-ghostex-target", index),
                            label.clone(),
                            true,
                            move |app, cx| app.choose_hey_ghostex_target(target.clone(), cx),
                        )
                    }),
                )),
            Stage::Going { message, at } => {
                let left = at.saturating_duration_since(Instant::now());
                self.row()
                    .child(ring(left, UNDO_FOR, self.c.strong, self.c.hairline))
                    .child(self.title("Sent to", &message.title).flex_1())
                    .child(self.button("hey-ghostex-open", "Open", true, |app, cx| {
                        app.open_hey_ghostex_message(cx)
                    }))
                    .child(self.button("hey-ghostex-undo", "Undo", false, |app, cx| {
                        app.cancel_hey_ghostex(cx)
                    }))
            }
            Stage::Failed { message, problem } => self
                .row()
                .child(app_icon(30.0))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(self.title("Couldn't send to", &message.title))
                        .child(self.detail(problem)),
                )
                .child(
                    self.button("hey-ghostex-again", "Try again", true, |app, cx| {
                        app.send_hey_ghostex_now(cx)
                    }),
                )
                .child(self.cancel()),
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

fn app_icon(extent: f32) -> Div {
    div()
        .flex_none()
        .size(px(extent))
        .children(app_icon_image().map(|icon| img(ImageSource::Render(icon)).size(px(extent))))
}

/// The time that is left, as a ring that empties.
fn ring(left: Duration, whole: Duration, ink: Hsla, track: Hsla) -> impl IntoElement {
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
    Some(
        div()
            .id("hey-ghostex-card")
            // The pen doesn't draw through it.
            .occlude()
            .cursor_default()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .w(px(width(&talk.stage)))
            .px(px(16.0))
            .py(px(14.0))
            .rounded(px(16.0))
            .bg(card.c.surface)
            .border_1()
            .border_color(card.c.edge)
            .child(card.body(talk))
            .into_any_element(),
    )
}
