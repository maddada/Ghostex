//! How a sound's player looks: one row, Play at its left, the name over the line to drag, the
//! position, the length and Download at its right.

use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, Bounds, Context, Entity, Hsla, InteractiveElement as _, IntoElement,
    MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, ParentElement as _, Pixels, Point,
    Render, RenderOnce, SharedString, StatefulInteractiveElement as _, Styled as _, Subscription,
    Window, canvas, div, px, relative, svg,
};

use ghostex_gx_protocol::sound_file::clock;

use super::{SoundPhase, SoundSource, SoundStage};
use crate::app::helpers::ThrottledAnimationExt as _;
use crate::app::window::native_modal_kit::{ModalPalette, hsla};

/// The player's colours and size, from the surface it is on.
#[derive(Clone, PartialEq)]
pub(crate) struct SoundLook {
    pub(crate) fill: Hsla,
    pub(crate) border: Hsla,
    pub(crate) foreground: Hsla,
    pub(crate) muted: Hsla,
    /// The Play button and the played part of the line.
    pub(crate) accent: Hsla,
    pub(crate) on_accent: Hsla,
    pub(crate) error: Hsla,
    pub(crate) scale: f32,
    /// Off where the name already stands beside the player (a Media Gen card's title).
    pub(crate) shows_name: bool,
}

impl SoundLook {
    /// The look on a dialog, a card or a view drawn with the app's palette.
    pub(crate) fn of_palette(p: &ModalPalette) -> Self {
        Self {
            fill: hsla(p.raised),
            border: hsla(p.hairline),
            foreground: hsla(p.foreground),
            muted: hsla(p.muted),
            accent: hsla(p.primary),
            on_accent: hsla(p.primary_foreground),
            error: hsla(p.destructive),
            scale: 1.0,
            shows_name: true,
        }
    }
}

/// The player for `source`, as wide as its parent and at most 420 points.
pub(crate) fn sound_player(source: SoundSource, look: SoundLook) -> AnyElement {
    SoundPlayer { source, look }.into_any_element()
}

#[derive(IntoElement)]
struct SoundPlayer {
    source: SoundSource,
    look: SoundLook,
}

impl RenderOnce for SoundPlayer {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        player_view(self.source, self.look, window, cx)
    }
}

fn player_view(
    source: SoundSource,
    look: SoundLook,
    window: &mut Window,
    cx: &mut App,
) -> Entity<SoundPlayerView> {
    let id = SharedString::from(format!("ghostex-sound-player:{}", source.key));
    let view = window.use_keyed_state(id, cx, |_, cx| {
        let stage = SoundStage::global(cx);
        SoundPlayerView {
            _changes: cx.observe(&stage, |view: &mut SoundPlayerView, stage, cx| {
                let now = stage.read(cx).phase(&view.source.key);
                // Another sound moving on is nothing this row shows.
                if now != SoundPhase::Still
                    || view.was != SoundPhase::Still
                    || view.waits(&stage, cx)
                {
                    view.was = now;
                    cx.notify();
                }
            }),
            stage,
            source: source.clone(),
            look: look.clone(),
            was: SoundPhase::Still,
            shown_failure: false,
            shown_length: false,
            line: Rc::default(),
            dragged: None,
        }
    });
    view.update(cx, |view, cx| {
        view.source = source;
        view.look = look;
        let source = view.source.clone();
        view.stage
            .update(cx, |stage, cx| stage.learn_length(&source, cx));
    });
    view
}

struct SoundPlayerView {
    stage: Entity<SoundStage>,
    source: SoundSource,
    look: SoundLook,
    /// The phase it was last drawn in.
    was: SoundPhase,
    shown_failure: bool,
    shown_length: bool,
    /// Where the line is, for a press on it.
    line: Rc<Cell<Bounds<Pixels>>>,
    /// Where on the line the pointer holds the knob, 0 to 1.
    dragged: Option<f32>,
    _changes: Subscription,
}

impl SoundPlayerView {
    /// Whether the stage knows something this still row does not show yet.
    fn waits(&self, stage: &Entity<SoundStage>, cx: &App) -> bool {
        let stage = stage.read(cx);
        stage.failure(&self.source.key).is_some() != self.shown_failure
            || stage.length(&self.source).is_some() != self.shown_length
    }

    fn part_at(&self, position: Point<Pixels>) -> f32 {
        let line = self.line.get();
        if line.size.width <= px(0.0) {
            return 0.0;
        }
        ((position.x - line.origin.x) / line.size.width).clamp(0.0, 1.0)
    }

    fn let_go(&mut self, position: Point<Pixels>, cx: &mut Context<Self>) {
        if self.dragged.take().is_none() {
            return;
        }
        let part = self.part_at(position);
        let source = self.source.clone();
        self.stage.update(cx, |stage, cx| {
            if let Some(length) = stage.length(&source) {
                stage.seek(&source, length.mul_f32(part), cx);
            }
        });
        cx.notify();
    }

    fn button(&self, phase: SoundPhase, cx: &mut Context<Self>) -> AnyElement {
        let (look, s) = (&self.look, self.look.scale);
        let (icon, label) = match phase {
            SoundPhase::Still => ("titlebar/player-play.svg", ghostex_i18n::tr("Play")),
            SoundPhase::Paused => ("titlebar/player-play.svg", ghostex_i18n::tr("Resume")),
            SoundPhase::Playing => ("titlebar/player-pause.svg", ghostex_i18n::tr("Pause")),
            SoundPhase::Loading => ("titlebar/loader2.svg", ghostex_i18n::tr("Cancel")),
        };
        let label = label.to_string();
        let glyph = svg()
            .path(icon)
            .size(px(15.0 * s))
            .text_color(look.on_accent);
        div()
            .id("sound-play")
            .role(gpui::Role::Button)
            .aria_label(SharedString::from(format!("{label} {}", self.source.name)))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .size(px(32.0 * s))
            .rounded_full()
            .bg(look.accent)
            .cursor_pointer()
            .hover(|button| button.opacity(0.88))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(|view, _, _, cx| {
                cx.stop_propagation();
                let source = view.source.clone();
                view.stage.update(cx, |stage, cx| stage.press(&source, cx));
            }))
            .child(if phase == SoundPhase::Loading {
                glyph
                    .with_throttled_animation(
                        "sound-loading",
                        Duration::from_secs(1),
                        |glyph, progress| {
                            glyph.with_transformation(gpui::Transformation::rotate(
                                gpui::percentage(progress),
                            ))
                        },
                    )
                    .into_any_element()
            } else {
                glyph.into_any_element()
            })
            .into_any_element()
    }

    /// The line: how much has played, and the knob a press or drag moves.
    fn line(&self, part: f32, seekable: bool, cx: &mut Context<Self>) -> AnyElement {
        let (look, s) = (&self.look, self.look.scale);
        let knob = 10.0 * s;
        let bounds = self.line.clone();
        let view = cx.entity().downgrade();
        let holds = self.dragged.is_some();
        div()
            .id("sound-line")
            .role(gpui::Role::Slider)
            .aria_label(ghostex_i18n::tr("Position").to_string())
            .aria_min_numeric_value(0.0)
            .aria_max_numeric_value(100.0)
            .aria_numeric_value(f64::from(part * 100.0).round())
            .relative()
            .w_full()
            // Taller than it looks, so it is easy to grab.
            .h(px(16.0 * s))
            .flex()
            .items_center()
            .when(seekable, |line| {
                line.cursor_pointer().on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|view, event: &MouseDownEvent, _, cx| {
                        // The chat would start selecting text under the drag.
                        cx.stop_propagation();
                        view.dragged = Some(view.part_at(event.position));
                        cx.notify();
                    }),
                )
            })
            .child(
                canvas(
                    move |area, _, _| bounds.set(area),
                    move |_, _, window, _| {
                        if !holds {
                            return;
                        }
                        // The pointer may leave the line while it holds the knob.
                        let moving = view.clone();
                        window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
                            if phase.capture() {
                                let _ = moving.update(cx, |view, cx| {
                                    if event.pressed_button == Some(MouseButton::Left) {
                                        view.dragged = Some(view.part_at(event.position));
                                    } else {
                                        // Let go outside the window, where nobody said so.
                                        view.dragged = None;
                                    }
                                    cx.notify();
                                });
                                cx.stop_propagation();
                            }
                        });
                        let view = view.clone();
                        window.on_mouse_event(move |event: &MouseUpEvent, phase, _, cx| {
                            if phase.capture() && event.button == MouseButton::Left {
                                let _ = view.update(cx, |view, cx| view.let_go(event.position, cx));
                            }
                        });
                    },
                )
                .absolute()
                .size_full(),
            )
            .child(
                div()
                    .w_full()
                    .h(px(4.0 * s))
                    .rounded_full()
                    .bg(look.muted.opacity(0.28))
                    .child(
                        div()
                            .h_full()
                            .w(relative(part))
                            .rounded_full()
                            .bg(look.accent),
                    ),
            )
            .when(seekable, |line| {
                line.child(
                    div()
                        .absolute()
                        .left(relative(part))
                        .ml(px(-knob * part))
                        .size(px(knob))
                        .rounded_full()
                        .bg(look.accent),
                )
            })
            .into_any_element()
    }
}

impl Render for SoundPlayerView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (phase, length, position, failure) = {
            let stage = self.stage.read(cx);
            (
                stage.phase(&self.source.key),
                stage.length(&self.source),
                stage.position(&self.source.key),
                stage.failure(&self.source.key).map(|why| why.words()),
            )
        };
        self.was = phase;
        self.shown_failure = failure.is_some();
        self.shown_length = length.is_some();
        let position = match (self.dragged, length) {
            (Some(part), Some(length)) => length.mul_f32(part),
            _ => position,
        };
        let part = length
            .filter(|length| !length.is_zero())
            .map_or(0.0, |length| {
                (position.as_secs_f32() / length.as_secs_f32()).clamp(0.0, 1.0)
            });
        let time = match (phase, length) {
            (SoundPhase::Still, Some(length)) if self.dragged.is_none() => clock(length),
            (_, Some(length)) => format!("{} / {}", clock(position.min(length)), clock(length)),
            (SoundPhase::Still, None) => String::new(),
            (_, None) => clock(position),
        };
        let button = self.button(phase, cx);
        let line = self.line(part, length.is_some(), cx);
        let (look, s) = (&self.look, self.look.scale);
        div()
            .id("sound-player")
            .flex()
            .items_center()
            .gap(px(12.0 * s))
            .w_full()
            .max_w(px(420.0 * s))
            .px(px(12.0 * s))
            .py(px(9.0 * s))
            .rounded(px(10.0 * s))
            .border_1()
            .border_color(look.border)
            .bg(look.fill)
            .child(button)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(1.0 * s))
                    .when(look.shows_name, |column| {
                        column.child(
                            div()
                                .w_full()
                                .truncate()
                                .text_size(px((13.0 * s).max(11.0)))
                                .line_height(relative(1.35))
                                .text_color(look.foreground)
                                .child(self.source.name.clone()),
                        )
                    })
                    .child(match failure {
                        Some(words) => div()
                            .w_full()
                            .text_size(px((12.0 * s).max(11.0)))
                            .line_height(relative(1.35))
                            .text_color(look.error)
                            .child(words)
                            .into_any_element(),
                        None => line,
                    }),
            )
            .when(!time.is_empty(), |row| {
                row.child(
                    div()
                        .flex_none()
                        .text_size(px((12.0 * s).max(11.0)))
                        .text_color(look.muted)
                        .whitespace_nowrap()
                        .child(time),
                )
            })
            .when_some(self.source.download.clone(), |row, press| {
                row.child(crate::app::helpers::download_button::download_button(
                    "sound-download",
                    &self.source.name,
                    look.muted,
                    s,
                    press,
                ))
            })
    }
}
