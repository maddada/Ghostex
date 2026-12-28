//! Draws the card. From the top: the strip with the tools over it, the words, the pictures, the chats
//! to pick from, and the row with where it goes and the buttons.
//!
//! CDXC:HeyGhostex 2026-12-26 WHY: the bottom row stays where it is on the screen, with every button in one place, and the card only grows upward from it. When the buttons moved with each state, a click could land on another one.

use std::time::{Duration, Instant};

use ghostex_islands_core::spring::Spring;
use gpui::prelude::*;
use gpui::{
    AnyElement, Bounds, BoxShadow, Div, Entity, FontWeight, Hsla, ImageSource, MouseButton,
    ObjectFit, PathBuilder, Pixels, Stateful, WeakEntity, Window, canvas, div, hsla, img,
    linear_color_stop, linear_gradient, point, px, rgb,
};

use gpui_component::input::{Textarea, TextareaState};

use super::card_motion::{Swap, fades, goes, moves, send};
use super::card_scene::{Beside, List, Main, Mark, Scene, Small, Title, Tools};
use super::card_words::{self, BADGE, BADGE_TEXT, LINE, Words};
use super::drawing::Tool;
use super::picture::INK;
use crate::GhostexGpuiApp;
use crate::app::ghostex_capture::app_icon_image;
use crate::app::helpers::{CardPlace, FrozenGlass, card_glass, window_glass_active};
use crate::app::window::native_modal_kit::{ButtonFills, ModalPalette};

/// The most a picture takes on the card, in points.
pub(super) const PREVIEW: (f32, f32) = (112.0, 70.0);
const REMOVE: f32 = 20.0;
pub(super) const WIDE: f32 = 600.0;
pub(super) const RADIUS: f32 = 16.0;
const SIDE: f32 = 16.0;
const TOP: f32 = 14.0;
const BOTTOM: f32 = 12.0;
/// The bottom row, its buttons and the round place on its left.
const ROW: f32 = 36.0;
const BUTTON: f32 = 32.0;
const SLOT: f32 = 32.0;
/// The words and the names begin here.
pub(super) const TEXT_LEFT: f32 = SIDE + SLOT + 12.0;
const ICON: f32 = 28.0;
/// The line between the words and the bottom row, with the space around it.
const DIVIDER: f32 = 23.0;
const MAIN: f32 = 92.0;
const BETWEEN: f32 = 6.0;
/// The place of the seconds in the main button.
const SECONDS: f32 = 15.0;
/// The strip with the tools: its buttons, what is around them, and its gap to the card.
const TOOL: f32 = 50.0;
const STRIP_PAD: f32 = 3.0;
const STRIP_HIGH: f32 = BUTTON + 2.0 * STRIP_PAD;
const STRIP_GAP: f32 = 8.0;
pub(super) const STRIP_RADIUS: f32 = 12.0;
/// The buttons, and what Tab does beside them.
const TAB: f32 = 82.0;
const CAPTION_LINE: f32 = 17.0;
const CAPTION_TEXT: f32 = 12.0;
const PREVIEWS_SHOWN: usize = 4;
/// The number can change its digits without moving.
const COUNT_TEXT: f32 = 13.0;
/// The countdown is over for this long and the message isn't out: the ring turns.
const LATE: Duration = Duration::from_millis(250);
const ARC: f32 = 0.22;
/// Seconds for one turn.
const TURN: f32 = 1.3;
/// How far the card rises as it comes.
const RISE: f32 = 14.0;
const SINK: f32 = 8.0;
/// Seen by nobody any more.
const GONE: f32 = 0.02;

const MOUSE_ICON: &str = "titlebar/pointer.svg";
const MICROPHONE_ICON: &str = "titlebar/microphone.svg";
const CLOSE_ICON: &str = "titlebar/x.svg";
const CHECK_ICON: &str = "titlebar/check-bold.svg";
const FAILED_ICON: &str = "titlebar/alert-triangle.svg";

type Act = fn(&mut GhostexGpuiApp, &mut gpui::Context<GhostexGpuiApp>);

/// A number, where something was drawn.
pub(super) fn badge(number: &str, extent: f32, text: f32) -> Div {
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

/// The card's colours: the notices' and dialogs' (helpers/frozen_glass.rs).
#[derive(Clone, Copy)]
pub(super) struct Colors {
    pub(super) light: bool,
    solid: Hsla,
    pub(super) strong: Hsla,
    pub(super) muted: Hsla,
    pub(super) hairline: Hsla,
    pub(super) raised: Hsla,
    pub(super) hover: Hsla,
    edge: Hsla,
    main: ButtonFills,
    main_text: Hsla,
    wrong: Hsla,
}

impl Colors {
    pub(super) fn of(palette: &ModalPalette) -> Self {
        let ink = if palette.light {
            gpui::black()
        } else {
            gpui::white()
        };
        Self {
            light: palette.light,
            solid: palette.solid_surface.into(),
            strong: palette.foreground.into(),
            // More of the glass's light is behind the small text than on a dialog.
            muted: if window_glass_active() {
                Hsla::from(palette.foreground).opacity(0.78)
            } else {
                palette.muted.into()
            },
            hairline: palette.hairline.into(),
            raised: palette.raised.into(),
            hover: palette.raised_hover.into(),
            edge: ink.opacity(if palette.light { 0.12 } else { 0.14 }),
            main: palette.primary_button_fills(),
            main_text: palette.primary_button_text().into(),
            wrong: palette.destructive.into(),
        }
    }
}

/// Everything on the card that moves.
pub(super) struct Motion {
    /// How much of the card is there, and how far below its place it is.
    shown: Spring,
    drop: Spring,
    head: Spring,
    pictures: Spring,
    caption: Spring,
    pub(super) list: Spring,
    /// The space of the line above the bottom row.
    divider: Spring,
    /// The chat that is picked, by its row.
    pub(super) picked: Spring,
    /// Where the list scrolls to by itself.
    pub(super) scroll: Option<Spring>,
    words: Words,
    waits: Swap<()>,
    said: bool,
    mark: Swap<Mark>,
    number: Swap<u32>,
    label: Swap<String>,
    title: Swap<Title>,
    beside: Swap<Beside>,
    main: Swap<Main>,
    /// How much the words, the pictures and the list show. Not from their height: a line more
    /// would dim the ones that are there.
    parts: [Spring; 3],
    main_here: Spring,
    /// The seconds in the main button, and how much of their place is there.
    seconds: Swap<u32>,
    counts: Spring,
    /// How much of the strip is there, and which of its buttons is on.
    strip: Spring,
    tool: Spring,
    tools: Option<Tools>,
    captions: Swap<(String, bool)>,
    /// The seconds the ring shows. It runs to the true ones when those change.
    left: Option<f32>,
    /// It should have gone out already: the ring turns until it does.
    late: bool,
    waiting: Spring,
    level: f32,
    began: Instant,
}

impl Default for Motion {
    fn default() -> Self {
        let length = || Spring::new(0.0, moves());
        Self {
            shown: Spring::unit(0.0, fades()),
            drop: Spring::new(RISE, moves()),
            head: length(),
            pictures: length(),
            caption: length(),
            list: length(),
            divider: length(),
            picked: length(),
            scroll: None,
            words: Words::default(),
            waits: Swap::default(),
            said: false,
            mark: Swap::default(),
            number: Swap::default(),
            label: Swap::default(),
            title: Swap::default(),
            beside: Swap::default(),
            main: Swap::default(),
            parts: std::array::from_fn(|_| Spring::unit(0.0, fades())),
            main_here: Spring::unit(0.0, fades()),
            seconds: Swap::default(),
            counts: Spring::unit(0.0, fades()),
            strip: Spring::unit(0.0, fades()),
            tool: length(),
            tools: None,
            captions: Swap::default(),
            left: None,
            late: false,
            waiting: Spring::unit(0.0, fades()),
            level: 0.0,
            began: Instant::now(),
        }
    }
}

/// What the next frame needs.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Next {
    /// Something moves.
    Frame,
    /// The ring or the bars run on, which needs no more than thirty frames a second.
    Soon,
    Nothing,
}

impl Motion {
    pub(super) fn gone(&self) -> bool {
        self.shown.target == 0.0 && self.shown.value < GONE
    }

    /// Sends everything to where `scene` has it. `room` is the card's width and the height there is.
    pub(super) fn aim(
        &mut self,
        scene: &Scene,
        room: (f32, f32),
        still: bool,
        now: Instant,
        window: &Window,
    ) {
        // A card that was gone comes as it is: only what changes from here on flows.
        let comes = self.shown.target == 0.0 && self.shown.value < GONE;
        let still = still || comes;
        let wide = room.0 - TEXT_LEFT - SIDE;
        // The field breaks a line a little earlier than the card would.
        let types = scene.mark == Mark::Microphone;
        let wide = if types { wide - 10.0 } else { wide };
        if let Some(said) = &scene.said {
            let at_once = !self.said;
            self.words.set(said, wide, at_once, still, now, window);
        }
        self.said = scene.said.is_some();
        self.waits
            .show((self.said && self.words.is_empty()).then_some(()), still);
        let head = match self.said {
            true => ICON.max(3.0 + self.words.lines() as f32 * LINE),
            false => 0.0,
        };
        let pictures = match scene.pictures.is_empty() {
            true => 0.0,
            false => PREVIEW.1 + 10.0,
        };
        let caption = scene.caption.as_ref().map_or(0.0, |(text, _)| {
            let above = if head > 0.0 { 9.0 } else { 0.0 };
            above + caption_lines(text, wide, window) as f32 * CAPTION_LINE
        });
        let divider = if head + caption > 0.0 { DIVIDER } else { 0.0 };
        let others = TOP + head + pictures + caption + divider + ROW + BOTTOM;
        let list = scene
            .list
            .as_ref()
            .map_or(0.0, |list| super::card_list::height(list, room.1 - others));
        for (spring, target) in [
            (&mut self.head, head),
            (&mut self.pictures, pictures),
            (&mut self.caption, caption),
            (&mut self.list, list),
            (&mut self.divider, divider),
        ] {
            send(spring, target, moves(), still);
        }
        for (part, high) in self.parts.iter_mut().zip([head, pictures, list]) {
            let here = high > 0.0;
            send(
                part,
                f32::from(here),
                if here { fades() } else { goes() },
                still,
            );
        }
        if let Some(list) = &scene.list {
            let opens = self.list.value < 1.0;
            let row = super::card_list::row_top(list.picked);
            send(&mut self.picked, row, moves(), still || opens);
        }
        self.captions.show(scene.caption.clone(), still);
        self.mark.show(Some(scene.mark), still);
        self.label.show(scene.label.clone(), still);
        self.title.show(Some(scene.title.clone()), still);
        self.beside.show(scene.beside, still);
        // Its label changes in the button; without one the button itself goes.
        if scene.main.is_some() {
            let first = self.main_here.value < GONE;
            self.main.show(scene.main, still || first);
        }
        let here = f32::from(scene.main.is_some());
        send(&mut self.main_here, here, fades(), still);
        let here = scene.tools.is_some();
        if let Some(tools) = scene.tools {
            let opens = self.strip.value < GONE;
            send(
                &mut self.tool,
                place_of(tools.tool),
                moves(),
                still || opens,
            );
            self.tools = Some(tools);
        }
        let how = if here { fades() } else { goes() };
        send(&mut self.strip, f32::from(here), how, still);
    }

    /// The card comes, or goes.
    pub(super) fn show(&mut self, here: bool, sent: bool, still: bool) {
        // Long enough to see that it was sent.
        let goes = if sent { fades() } else { goes() };
        if here {
            send(&mut self.shown, 1.0, fades(), still);
            send(&mut self.drop, 0.0, moves(), still);
        } else {
            send(&mut self.shown, 0.0, goes, still);
            send(&mut self.drop, SINK, goes, still);
            if self.gone() {
                self.shown.snap(0.0);
                self.drop.snap(RISE);
            }
        }
    }

    /// Its message is on its way: the countdown turns into a check as the card goes.
    pub(super) fn sent(&mut self, still: bool) {
        self.mark.show(Some(Mark::Sent), still);
    }

    /// The list scrolls from `at` to `to`.
    pub(super) fn scroll_to(&mut self, at: f32, to: f32, still: bool) {
        let mut scroll = self.scroll.take().unwrap_or(Spring::new(at, moves()));
        send(&mut scroll, to, moves(), still);
        self.scroll = Some(scroll);
    }

    pub(super) fn step(
        &mut self,
        dt: f32,
        count: Option<(Instant, Duration)>,
        sends: Option<Instant>,
        level: Option<f32>,
        still: bool,
        now: Instant,
    ) -> Next {
        if let Some(at) = sends {
            let left = at.saturating_duration_since(now).as_secs_f32();
            self.seconds.show(Some((left.ceil() as u32).max(1)), still);
        }
        // The number goes with its place.
        let counts = f32::from(sends.is_some());
        send(&mut self.counts, counts, fades(), still);
        let mut moving = false;
        for spring in [
            &mut self.shown,
            &mut self.drop,
            &mut self.head,
            &mut self.pictures,
            &mut self.caption,
            &mut self.list,
            &mut self.divider,
            &mut self.picked,
            &mut self.main_here,
            &mut self.counts,
            &mut self.strip,
            &mut self.tool,
            &mut self.waiting,
        ] {
            moving |= spring.step(dt);
        }
        for part in &mut self.parts {
            moving |= part.step(dt);
        }
        if let Some(scroll) = &mut self.scroll {
            moving |= scroll.step(dt);
        }
        match count {
            Some((at, whole)) => {
                let true_left = at.saturating_duration_since(now).as_secs_f32();
                // The ring is whole as it comes.
                let left = self.left.unwrap_or(whole.as_secs_f32()) - dt;
                let way = if still { 1.0 } else { 1.0 - (-dt * 11.0).exp() };
                self.left = Some((left + (true_left - left) * way).max(0.0));
                // Its time is over, and Hex is still writing down the last words.
                self.late = now.saturating_duration_since(at) >= LATE;
                let number = (!self.late).then_some((true_left.ceil() as u32).max(1));
                self.number.show(number, still);
                send(&mut self.waiting, f32::from(self.late), fades(), still);
            }
            None => {
                self.left = None;
                self.waiting.snap(0.0);
            }
        }
        // Up at once with the voice, and down slowly.
        let target = level.unwrap_or(0.0).clamp(0.0, 1.0);
        let pace = if target > self.level { 22.0 } else { 7.0 };
        self.level += (target - self.level) * (1.0 - (-dt * pace).exp());
        let layers = self.waits.step(dt)
            | self.mark.step(dt)
            | self.number.step(dt)
            | self.seconds.step(dt)
            | self.label.step(dt)
            | self.title.step(dt)
            | self.beside.step(dt)
            | self.main.step(dt)
            | self.captions.step(dt)
            | self.words.step(dt, now);
        if moving || layers {
            Next::Frame
        } else if !still && (count.is_some() || self.level > 0.03) {
            Next::Soon
        } else {
            Next::Nothing
        }
    }

    pub(super) fn tools_here(&self) -> bool {
        self.strip.target > 0.0
    }

    /// Where the card is in a window `wide` and `high`, on whole pixels.
    pub(super) fn frame(
        &self,
        window: gpui::Size<Pixels>,
        bottom: f32,
        scale: f32,
    ) -> Bounds<Pixels> {
        let high = TOP
            + self.head.value
            + self.pictures.value
            + self.caption.value
            + self.list.value
            + self.divider.value
            + ROW
            + BOTTOM;
        let snap = |value: f32| (value * scale).round() / scale;
        let wide = card_width(window.width);
        let top = f32::from(window.height) - bottom - high + self.drop.value;
        Bounds::new(
            point((window.width - px(wide)) / 2.0, px(snap(top))),
            gpui::size(px(wide), px(snap(high))),
        )
    }
}

/// Which of the strip's buttons it is.
fn place_of(tool: Option<Tool>) -> f32 {
    let place = tool.and_then(|tool| Tool::ALL.iter().position(|one| *one == tool));
    place.map_or(0.0, |place| place as f32 + 1.0)
}

/// Where the strip can be, over a card at `card`.
pub(super) fn strip_over(card: Bounds<Pixels>) -> Bounds<Pixels> {
    let wide = px((Tool::ALL.len() + 1) as f32 * TOOL + TAB + 2.0 * STRIP_PAD);
    Bounds::new(
        point(
            card.center().x - wide / 2.0,
            card.top() - px(STRIP_GAP + STRIP_HIGH),
        ),
        gpui::size(wide, px(STRIP_HIGH)),
    )
}

/// In a window that wide, with room for the shadow.
pub(super) fn card_width(window: Pixels) -> f32 {
    (f32::from(window) - 2.0 * super::card_window::AROUND).min(WIDE)
}

fn caption_lines(text: &str, wide: f32, window: &Window) -> usize {
    let run = window.text_style().to_run(text.len());
    let lines = window.text_system().shape_text(
        text.to_string().into(),
        px(CAPTION_TEXT),
        &[run],
        Some(px(wide)),
        Some(3),
    );
    lines.map_or(1, |lines| {
        lines
            .iter()
            .map(|line| line.wrap_boundaries().len() + 1)
            .sum::<usize>()
            .clamp(1, 3)
    })
}

pub(super) struct Card<'a> {
    pub(super) c: Colors,
    pub(super) owner: &'a WeakEntity<GhostexGpuiApp>,
    /// Its buttons work. A card that goes only fades.
    pub(super) works: bool,
    pub(super) motion: &'a Motion,
    /// To type in, in place of the words.
    pub(super) field: Option<&'a Entity<TextareaState>>,
    pub(super) now: Instant,
}

impl Card<'_> {
    pub(super) fn pressable(
        &self,
        id: impl Into<gpui::ElementId>,
        act: impl Fn(&mut GhostexGpuiApp, &mut gpui::Context<GhostexGpuiApp>) + 'static,
    ) -> Stateful<Div> {
        self.pressable_in(self.c.hover, id, act)
    }

    /// `hover` is its background under the mouse.
    fn pressable_in(
        &self,
        hover: Hsla,
        id: impl Into<gpui::ElementId>,
        act: impl Fn(&mut GhostexGpuiApp, &mut gpui::Context<GhostexGpuiApp>) + 'static,
    ) -> Stateful<Div> {
        let owner = self.owner.clone();
        div()
            .id(id.into())
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .h(px(BUTTON))
            .rounded(px(8.0))
            .when(self.works, |button| {
                button
                    .cursor_pointer()
                    .hover(move |style| style.bg(hover))
                    .on_click(move |_, _, cx| {
                        let _ = owner.update(cx, |app, cx| act(app, cx));
                    })
            })
    }

    fn icon(&self, icon: &'static str, extent: f32, color: Hsla) -> gpui::Svg {
        gpui::svg()
            .path(icon)
            .flex_none()
            .size(px(extent))
            .text_color(color)
    }

    fn words(&self) -> Div {
        if let Some(field) = self.field {
            let field = Textarea::new(field)
                .appearance(false)
                .p_0()
                .w_full()
                .h_full()
                .text_size(px(15.0))
                .line_height(px(LINE))
                .text_color(self.c.strong)
                // CDXC:HeyGhostex 2026-12-26 DECISION: User, of the red dots in the spoken words: "i like how in the image the image shows red dot for each one not like in the actual that we merged hope we can do this in the actual code". Typed words showed "[1]".
                .token(|token, _, _| {
                    div()
                        .flex()
                        .items_center()
                        .h(token.line_height())
                        .when(token.is_selected(), |mark| mark.opacity(0.6))
                        .child(badge(token.token().label(), BADGE, BADGE_TEXT))
                });
            return div()
                .absolute()
                .left(px(TEXT_LEFT))
                .right(px(SIDE))
                .top(px(3.0))
                .bottom_0()
                .child(field);
        }
        let motion = self.motion;
        let drawn = motion.words.drawn(self.now);
        let ink = self.c.strong;
        let waits = motion.waits.layers().map(|(_, shown, _)| {
            div()
                .absolute()
                .left_0()
                .top_0()
                .text_size(px(15.0))
                .line_height(px(LINE))
                .text_color(self.c.muted)
                .opacity(shown)
                .child("I'm listening")
        });
        div()
            .absolute()
            .left(px(TEXT_LEFT))
            .right(px(SIDE))
            .top(px(3.0))
            .bottom_0()
            .children(waits)
            .child(
                canvas(
                    |_, _, _| (),
                    move |bounds, _, window, cx| card_words::paint(&drawn, ink, bounds, window, cx),
                )
                .absolute()
                .inset_0(),
            )
    }

    fn previews(&self, pictures: &[Small]) -> Div {
        let skipped = pictures.len().saturating_sub(PREVIEWS_SHOWN);
        div()
            .absolute()
            .left(px(TEXT_LEFT))
            .top(px(10.0))
            .flex()
            .items_center()
            .gap(px(8.0))
            .children(pictures[skipped..].iter().map(|one| self.preview(one)))
            .when(skipped > 0, |row| {
                row.child(self.detail(&format!("+{skipped}")))
            })
    }

    fn preview(&self, one: &Small) -> Div {
        let edge = if one.open {
            self.c.strong.opacity(0.6)
        } else {
            self.c.edge
        };
        let remove = one.id.map(|picture| {
            let hover = self.c.solid.opacity(1.0);
            self.pressable_in(hover, ("hey-ghostex-remove", picture), move |app, cx| {
                app.remove_hey_ghostex_picture(picture, cx)
            })
            .absolute()
            .right(px(3.0))
            .top(px(3.0))
            .size(px(REMOVE))
            .rounded_full()
            .bg(self.c.solid.opacity(0.92))
            .aria_label("Remove this picture")
            .child(self.icon(CLOSE_ICON, 12.0, self.c.strong))
        });
        div()
            .relative()
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .w(px(PREVIEW.0))
            .h(px(PREVIEW.1))
            .rounded(px(8.0))
            .overflow_hidden()
            .bg(self.c.raised)
            .child(
                // In its own shape: a tall window isn't cut.
                img(ImageSource::Render(one.picture.clone()))
                    .max_w(px(PREVIEW.0))
                    .max_h(px(PREVIEW.1))
                    .object_fit(ObjectFit::Contain),
            )
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .rounded(px(8.0))
                    .border_1()
                    .border_color(edge),
            )
            .child(
                div()
                    .absolute()
                    .left(px(4.0))
                    .top(px(4.0))
                    .max_w(px(PREVIEW.0 - REMOVE - 12.0))
                    .overflow_hidden()
                    .flex()
                    .gap(px(2.0))
                    .children(
                        one.marks
                            .iter()
                            .map(|mark| badge(&mark.to_string(), BADGE, BADGE_TEXT)),
                    ),
            )
            .children(remove)
    }

    pub(super) fn detail(&self, text: &str) -> Div {
        div()
            .text_size(px(12.0))
            .line_height(px(16.0))
            .text_color(self.c.muted)
            .child(text.to_string())
    }

    /// Five bars that follow the voice, and dots while it is quiet.
    fn voice(&self) -> Div {
        let level = self.motion.level;
        let time = self.now.duration_since(self.motion.began).as_secs_f32();
        let bars = [
            (0.5, 7.1),
            (0.8, 9.3),
            (1.0, 8.2),
            (0.75, 10.4),
            (0.45, 6.6),
        ];
        div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .gap(px(3.0))
            .children(bars.iter().enumerate().map(|(index, (share, pace))| {
                let sway = 0.72 + 0.28 * (time * pace + index as f32 * 1.9).sin();
                let high = 4.0 + 20.0 * (level * share * sway).clamp(0.0, 1.0);
                div()
                    .w(px(3.0))
                    .h(px(high))
                    .rounded(px(1.5))
                    .bg(self.c.strong.opacity(0.55 + 0.45 * level.min(1.0)))
            }))
    }

    /// The seconds until the message goes out, in a ring that empties. A click sends it now.
    fn countdown(&self, whole: Duration, on: bool) -> AnyElement {
        let left = self.motion.left.unwrap_or(0.0);
        let share = left / whole.as_secs_f32().max(0.1);
        let time = self.now.duration_since(self.motion.began).as_secs_f32();
        let turned = (time / TURN).fract();
        let numbers = self.motion.number.layers().map(|(number, shown, _)| {
            div()
                .absolute()
                .inset_0()
                .flex()
                .items_center()
                .justify_center()
                .opacity(shown)
                .child(number.to_string())
        });
        let round = div()
            .id("hey-ghostex-countdown")
            .size_full()
            .rounded_full()
            .text_size(px(COUNT_TEXT))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(self.c.strong)
            .child(ring(0.0, share, self.c.strong, self.c.hairline))
            .child(ring(
                turned,
                ARC,
                self.c
                    .strong
                    .opacity(self.motion.waiting.value.clamp(0.0, 1.0)),
                gpui::transparent_black(),
            ))
            .children(numbers);
        if !(on && self.works) {
            return round.into_any_element();
        }
        let owner = self.owner.clone();
        round
            .cursor_pointer()
            .aria_label("Send now")
            .on_click(move |_, _, cx| {
                let _ = owner.update(cx, |app, cx| app.skip_hey_ghostex_wait(cx));
            })
            .into_any_element()
    }

    fn microphone(&self, id: &'static str, label: &'static str, on: bool) -> Stateful<Div> {
        let works = self.works && on;
        let card = Card { works, ..*self };
        card.pressable(id, |app, cx| app.toggle_hey_ghostex_microphone(cx))
            .size_full()
            .rounded_full()
            .aria_label(label)
    }

    fn marks(&self, whole: Duration) -> Div {
        let marks = self.motion.mark.layers().map(|(mark, shown, on)| {
            let round = div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .rounded_full();
            let mark = match mark {
                Mark::Voice => self.voice().into_any_element(),
                Mark::Talks => self
                    .microphone("hey-ghostex-talks", "Turn the microphone off", on)
                    .child(self.voice())
                    .into_any_element(),
                Mark::Microphone => self
                    .microphone("hey-ghostex-microphone", "Talk instead", on)
                    .bg(self.c.raised)
                    .child(self.icon(MICROPHONE_ICON, 17.0, self.c.strong))
                    .into_any_element(),
                Mark::Countdown => self.countdown(whole, on),
                Mark::Ghostex => round.child(app_icon(ICON)).into_any_element(),
                Mark::Nothing => round.into_any_element(),
                Mark::Sent => round
                    .bg(self.c.strong)
                    .child(self.icon(CHECK_ICON, 17.0, self.c.solid.opacity(1.0)))
                    .into_any_element(),
                Mark::Failed => round
                    .bg(self.c.wrong.opacity(0.16))
                    .child(self.icon(FAILED_ICON, 17.0, self.c.wrong))
                    .into_any_element(),
            };
            div().absolute().inset_0().opacity(shown).child(mark)
        });
        div()
            .absolute()
            .left(px(SIDE - 2.0))
            .top(px((ROW - SLOT) / 2.0))
            .size(px(SLOT))
            .children(marks)
    }

    fn title(&self, title: &Title) -> Div {
        let block = div().absolute().left_0().right_0();
        let name = |text: &str, color: Hsla| {
            div()
                .min_w_0()
                .truncate()
                .text_size(px(15.0))
                .line_height(px(20.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(color)
                .child(text.to_string())
        };
        match title {
            Title::Hint(text) => block
                .top_0()
                .bottom_0()
                .flex()
                .items_center()
                .text_size(px(13.0))
                .text_color(self.c.muted)
                .child(div().min_w_0().truncate().child(text.clone())),
            Title::Chat {
                name: title,
                place,
                mark,
                computer,
            } => block
                .top(px(16.0))
                .flex()
                .items_center()
                .gap(px(7.0))
                .children(mark.as_ref().map(|mark| self.mark(Some(mark))))
                .child(
                    // The whole name comes first: a place without room beside it wraps out of sight.
                    div()
                        .min_w_0()
                        .h(px(20.0))
                        .overflow_hidden()
                        .flex()
                        .flex_wrap()
                        .content_start()
                        .gap_x(px(7.0))
                        .child(name(title, self.c.strong).max_w_full())
                        .when(!place.is_empty(), |title| {
                            title.child(self.detail(place).flex_none().pt(px(3.0)))
                        }),
                )
                .children(computer.map(|glyph| glyph.element(15.0, 1.0, self.c.muted))),
            Title::Finding => block
                .top(px(16.0))
                .child(name("Finding the chat\u{2026}", self.c.muted)),
            Title::Note { title, detail } => block
                .top(px(-1.0))
                .child(name(title, self.c.strong).text_size(px(14.0)))
                .child(self.detail(detail).line_height(px(17.0)).truncate()),
        }
    }

    fn titles(&self, right: f32) -> Div {
        let labels = self.motion.label.layers().map(|(label, shown, _)| {
            self.detail(label)
                .absolute()
                .left_0()
                .right_0()
                .top(px(-1.0))
                .truncate()
                .opacity(shown)
        });
        // What comes rises into its place.
        let titles = self.motion.title.layers().map(|(title, shown, on)| {
            let below = if on { 5.0 * (1.0 - shown) } else { 0.0 };
            div()
                .absolute()
                .left_0()
                .right_0()
                .top(px(below))
                .h(px(ROW))
                .opacity(shown)
                .child(self.title(title))
        });
        div()
            .absolute()
            .left(px(TEXT_LEFT))
            .right(px(right))
            .top_0()
            .h(px(ROW))
            .children(labels)
            .children(titles)
    }

    /// The tools, on a strip of their own above the card.
    fn strip(
        &self,
        card: Bounds<Pixels>,
        glass: Option<&FrozenGlass>,
        see_through: bool,
    ) -> Option<Stateful<Div>> {
        let motion = self.motion;
        let tools = motion.tools?;
        let shown = motion.strip.value.clamp(0.0, 1.0);
        let shown = if see_through {
            shown * motion.shown.value.clamp(0.0, 1.0)
        } else {
            shown
        };
        if shown < GONE {
            return None;
        }
        let works = self.works && motion.tools_here();
        let strip = Card { works, ..*self };
        let button = |id: &'static str, icon, label: &'static str, key: &'static str, on: bool| {
            let color = if on { self.c.strong } else { self.c.muted };
            let act: Act = match Tool::of_key(key) {
                Some(Tool::Arrow) => |app, cx| app.use_hey_ghostex_tool(Tool::Arrow, cx),
                Some(Tool::Line) => |app, cx| app.use_hey_ghostex_tool(Tool::Line, cx),
                Some(Tool::Box) => |app, cx| app.use_hey_ghostex_tool(Tool::Box, cx),
                Some(Tool::Area) => |app, cx| app.use_hey_ghostex_tool(Tool::Area, cx),
                None => |app, cx| app.hey_ghostex_mouse(cx),
            };
            strip
                .pressable_in(gpui::transparent_black(), id, act)
                .w(px(TOOL))
                .gap(px(5.0))
                .aria_label(label)
                .child(self.icon(icon, 17.0, color))
                .child(self.key(&key.to_uppercase(), color))
        };
        let is = |tool| tools.tool == Some(tool);
        let row = div()
            .absolute()
            .left(px(STRIP_PAD))
            .top(px(STRIP_PAD))
            .flex()
            .child(
                div()
                    .absolute()
                    .top_0()
                    .left(px(TOOL * motion.tool.value))
                    .w(px(TOOL))
                    .h(px(BUTTON))
                    .rounded(px(9.0))
                    .bg(self.c.hover),
            )
            .child(button(
                "hey-ghostex-mouse",
                MOUSE_ICON,
                "Use the mouse",
                "v",
                tools.tool.is_none(),
            ))
            .child(button(
                "hey-ghostex-arrow",
                "capture/arrow.svg",
                "Arrow",
                "a",
                is(Tool::Arrow),
            ))
            .child(button(
                "hey-ghostex-line",
                "capture/line.svg",
                "Line",
                "l",
                is(Tool::Line),
            ))
            .child(button(
                "hey-ghostex-box",
                "capture/rectangle.svg",
                "Box",
                "r",
                is(Tool::Box),
            ))
            .child(button(
                "hey-ghostex-area",
                "capture/crop.svg",
                "Area: drag it, or click a window",
                "c",
                is(Tool::Area),
            ));
        let whole = strip_over(card);
        // Without a word about Tab it is as wide as its buttons.
        let frame = match tools.tab {
            Some(_) => whole,
            None => Bounds::new(
                whole.origin + point(px(TAB / 2.0), px(0.0)),
                gpui::size(whole.size.width - px(TAB), whole.size.height),
            ),
        };
        let (back, layers) = self.surface(px(STRIP_RADIUS), glass, see_through, shown);
        let pressed = self.owner.clone();
        Some(
            div()
                .id("hey-ghostex-strip")
                .absolute()
                .left(frame.left())
                .top(frame.top())
                .w(frame.size.width)
                .h(frame.size.height)
                .occlude()
                .cursor_default()
                .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                    cx.stop_propagation();
                    let _ = pressed.update(cx, |app, _| app.hey_ghostex_touched());
                })
                .child(back)
                .child(
                    div()
                        .absolute()
                        .inset_0()
                        .opacity(layers)
                        .child(self.light(px(STRIP_RADIUS)))
                        .child(row)
                        .children(tools.tab.map(|tab| {
                            self.detail(tab)
                                .absolute()
                                .right_0()
                                .top_0()
                                .bottom_0()
                                .w(px(TAB))
                                .flex()
                                .items_center()
                                .justify_center()
                        })),
                ),
        )
    }

    /// The letter that does what is beside it.
    fn key(&self, key: &str, color: Hsla) -> Div {
        div()
            .flex_none()
            .text_size(px(11.0))
            .line_height(px(14.0))
            .font_weight(FontWeight::MEDIUM)
            .text_color(color)
            .child(key.to_string())
    }

    fn quiet_button(
        &self,
        id: &'static str,
        label: &'static str,
        act: impl Fn(&mut GhostexGpuiApp, &mut gpui::Context<GhostexGpuiApp>) + 'static,
    ) -> Stateful<Div> {
        self.pressable(id, act)
            .px(px(12.0))
            .bg(self.c.raised)
            .text_size(px(13.0))
            .font_weight(FontWeight::MEDIUM)
            .text_color(self.c.strong)
            .child(label)
    }

    fn beside(&self) -> impl Iterator<Item = Div> {
        self.motion.beside.layers().map(|(beside, shown, on)| {
            let card = Card {
                works: self.works && on,
                ..*self
            };
            let button = match beside {
                Beside::NextPicture => card
                    .quiet_button("hey-ghostex-next", "Next picture", |app, cx| {
                        app.next_hey_ghostex_picture(cx)
                    })
                    .gap(px(7.0))
                    .child(self.key("X", self.c.muted))
                    .into_any_element(),
                Beside::Change => card
                    .quiet_button("hey-ghostex-change", "Change", |app, cx| {
                        app.change_hey_ghostex(cx)
                    })
                    .into_any_element(),
                Beside::AnotherChat => card
                    .quiet_button("hey-ghostex-other", "Another chat", |app, cx| {
                        app.undo_hey_ghostex(cx);
                        app.give_hey_ghostex_keyboard(cx)
                    })
                    .into_any_element(),
            };
            div()
                .absolute()
                .right(px(SIDE - 4.0 + BUTTON + 2.0 * BETWEEN + MAIN))
                .top(px((ROW - BUTTON) / 2.0))
                .opacity(shown)
                .child(button)
        })
    }

    /// The last seconds before the main button presses itself, behind its label.
    fn seconds(&self) -> Div {
        let shown = self.motion.counts.value.clamp(0.0, 1.0);
        let numbers = self.motion.seconds.layers().map(|(number, shown, _)| {
            div()
                .absolute()
                .inset_0()
                .flex()
                .items_center()
                .justify_end()
                .opacity(shown)
                .child(number.to_string())
        });
        div()
            .relative()
            .flex_none()
            .h_full()
            .w(px(SECONDS * shown))
            .overflow_hidden()
            .opacity(shown * 0.7)
            .children(numbers)
    }

    fn main_button(&self) -> Option<Div> {
        let here = self.motion.main_here.value.clamp(0.0, 1.0);
        if here < GONE {
            return None;
        }
        let pressed = self
            .motion
            .main
            .layers()
            .find(|(.., on)| *on)
            .map(|(main, ..)| *main)?;
        let labels = self.motion.main.layers().map(|(main, shown, _)| {
            div()
                .absolute()
                .inset_0()
                .flex()
                .items_center()
                .justify_center()
                .opacity(shown)
                .child(main.label())
                .child(self.seconds())
        });
        let works = self.works && self.motion.main_here.target > 0.0;
        let card = Card { works, ..*self };
        let fills = self.c.main;
        let act: Act = match pressed {
            Main::Send => |app, cx| app.finish_hey_ghostex_talk(Instant::now(), cx),
            Main::SendNow | Main::PickNow => |app, cx| app.skip_hey_ghostex_wait(cx),
            Main::SendIt => |app, cx| app.confirm_picked_hey_ghostex(cx),
            Main::TryAgain => |app, cx| app.send_hey_ghostex_now(false, cx),
        };
        let button = card
            .pressable_in(fills.hover.into(), "hey-ghostex-main", act)
            .relative()
            .w(px(MAIN))
            .bg(fills.rest)
            .when(works, |button| {
                button.active(move |style| style.bg(fills.pressed))
            })
            .aria_label(pressed.label())
            .text_size(px(13.0))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(self.c.main_text)
            .children(labels);
        Some(
            div()
                .absolute()
                .right(px(SIDE - 4.0 + BUTTON + BETWEEN))
                .top(px((ROW - BUTTON) / 2.0))
                .opacity(here)
                .child(button),
        )
    }

    /// The row that never moves.
    fn row(&self, scene: &Scene) -> Div {
        let whole = scene
            .count
            .map_or(Duration::from_secs(1), |(_, whole)| whole);
        let beside = match scene.beside {
            Some(Beside::AnotherChat) => 108.0,
            Some(Beside::NextPicture) => 126.0,
            Some(_) => 72.0,
            None => 0.0,
        };
        let main = scene.main.map_or(0.0, |_| MAIN + BETWEEN);
        div()
            .absolute()
            .left_0()
            .right_0()
            .bottom(px(BOTTOM))
            .h(px(ROW))
            .child(self.marks(whole))
            .child(self.titles(SIDE + BUTTON + main + beside + 14.0))
            .children(self.beside())
            .children(self.main_button())
            .child(
                self.pressable("hey-ghostex-cancel", |app, cx| app.cancel_hey_ghostex(cx))
                    .absolute()
                    .right(px(SIDE - 6.0))
                    .top(px((ROW - BUTTON) / 2.0))
                    .w(px(BUTTON))
                    .aria_label("Cancel")
                    .child(self.icon(CLOSE_ICON, 16.0, self.c.muted)),
            )
    }

    fn captions(&self) -> impl Iterator<Item = Div> {
        self.motion
            .captions
            .layers()
            .map(|((text, wrong), shown, _)| {
                div()
                    .absolute()
                    .left(px(TEXT_LEFT))
                    .right(px(SIDE))
                    .bottom_0()
                    .text_size(px(CAPTION_TEXT))
                    .line_height(px(CAPTION_LINE))
                    .text_color(if *wrong { self.c.wrong } else { self.c.muted })
                    .opacity(shown)
                    .child(text.clone())
            })
    }

    /// What a card or the strip lies on, and how much of what is on it shows.
    fn surface(
        &self,
        radius: Pixels,
        glass: Option<&FrozenGlass>,
        see_through: bool,
        shown: f32,
    ) -> (Div, f32) {
        let back = window_glass_active().then(|| {
            card_glass(
                glass,
                self.c.solid,
                radius,
                self.c.light,
                CardPlace::InWindow,
            )
        });
        let (fill, backdrop) = back.map_or((self.c.solid.opacity(1.0), None), |glass| {
            (glass.fill, glass.backdrop)
        });
        // Each layer covers a part of what is left, so together they fade as one.
        let layers = if backdrop.is_some() { 3.0 } else { 1.0 };
        let under = 1.0 - (1.0 - shown).powf(1.0 / layers);
        let back = div()
            .absolute()
            .inset_0()
            .rounded(radius)
            .opacity(under)
            .when(see_through, |card| {
                card.shadow(vec![BoxShadow {
                    color: hsla(0.0, 0.0, 0.0, if self.c.light { 0.16 } else { 0.36 }),
                    offset: point(px(0.0), px(6.0)),
                    blur_radius: px(20.0),
                    spread_radius: px(0.0),
                    inset: false,
                }])
            })
            .bg(fill)
            .children(backdrop);
        (back, shown)
    }

    /// The light on the glass: it falls on the upper edge and fades down the card.
    ///
    /// CDXC:HeyGhostex 2026-12-26 DECISION: User, of the card in the storyboard's pictures: "pls make the floating thingy look a bit glassy not flat bg colors". It had the dialogs' glass, which nearly covers what is behind it, so it is clearer (`FrozenGlass::clear`) and has this light. Without window transparency it stays solid.
    fn light(&self, radius: Pixels) -> Div {
        let edge = div()
            .absolute()
            .inset_0()
            .rounded(radius)
            .border_1()
            .border_color(self.c.edge);
        if !window_glass_active() {
            return edge;
        }
        let white = |most: f32| gpui::white().opacity(most);
        let (top, rim) = if self.c.light {
            (0.45, 0.9)
        } else {
            (0.09, 0.3)
        };
        let falls = |from: f32| {
            linear_gradient(
                180.0,
                linear_color_stop(white(from), 0.0),
                linear_color_stop(white(0.0), 1.0),
            )
        };
        div()
            .absolute()
            .inset_0()
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .bottom(gpui::relative(0.45))
                    .rounded_t(radius)
                    .bg(falls(top)),
            )
            .child(edge)
            .child(
                div()
                    .absolute()
                    .top(px(1.0))
                    .left(radius)
                    .right(radius)
                    .h(px(1.0))
                    .bg(white(rim)),
            )
    }

    /// The whole card at `frame` in its window, and its strip.
    pub(super) fn draw(
        &self,
        scene: &Scene,
        frame: Bounds<Pixels>,
        glass: Option<&FrozenGlass>,
        list: Option<&List>,
        rows: &gpui::ScrollHandle,
        see_through: bool,
    ) -> Div {
        let motion = self.motion;
        let strip = self.strip(frame, glass, see_through);
        let shown = if see_through {
            motion.shown.value.clamp(0.0, 1.0)
        } else {
            1.0
        };
        let part = |top: f32, high: f32| {
            div()
                .absolute()
                .left_0()
                .right_0()
                .top(px(top))
                .h(px(high.max(0.0)))
                .overflow_hidden()
        };
        let parts = motion
            .parts
            .each_ref()
            .map(|part| part.value.clamp(0.0, 1.0));
        let pictures = TOP + motion.head.value;
        let caption = pictures + motion.pictures.value;
        let below = caption + motion.caption.value;
        let line = (motion.divider.value / DIVIDER).clamp(0.0, 1.0);
        let radius = px(RADIUS);
        let (back, shown) = self.surface(radius, glass, see_through, shown);
        let front = div()
            .absolute()
            .inset_0()
            .opacity(shown)
            .child(self.light(radius))
            .when(motion.head.value > 0.5, |card| {
                card.child(
                    part(TOP, motion.head.value)
                        .opacity(parts[0])
                        .child(
                            div()
                                .absolute()
                                .left(px(SIDE))
                                .top_0()
                                .child(app_icon(ICON)),
                        )
                        .child(self.words()),
                )
            })
            .when(motion.pictures.value > 0.5, |card| {
                card.child(
                    part(pictures, motion.pictures.value)
                        .opacity(parts[1])
                        .child(self.previews(&scene.pictures)),
                )
            })
            .when(motion.caption.value > 0.5, |card| {
                card.child(part(caption, motion.caption.value).children(self.captions()))
            })
            .when_some(list.filter(|_| motion.list.value > 0.5), |card, chats| {
                let works = self.works && scene.list.is_some();
                let chats = Card { works, ..*self }.chats(chats, rows);
                card.child(
                    part(below, motion.list.value)
                        .opacity(parts[2])
                        .child(chats),
                )
            })
            .child(
                div()
                    .absolute()
                    .left(px(SIDE))
                    .right(px(SIDE))
                    .bottom(px(BOTTOM + ROW + (DIVIDER - 1.0) / 2.0))
                    .h(px(1.0))
                    .bg(self.c.hairline)
                    .opacity(line),
            )
            .child(self.row(scene));
        let pressed = self.owner.clone();
        let (over, left, scrolled) = (self.owner.clone(), self.owner.clone(), self.owner.clone());
        let card = div()
            .id("hey-ghostex-card")
            .absolute()
            .left(frame.left())
            .top(frame.top())
            .w(frame.size.width)
            .h(frame.size.height)
            // The pen doesn't draw through it.
            .occlude()
            .cursor_default()
            .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                cx.stop_propagation();
                // A click on the list is for the keys too.
                let _ = pressed.update(cx, |app, cx| app.hey_ghostex_card_pressed(cx));
            })
            .on_scroll_wheel(move |_, _, cx| {
                let _ = scrolled.update(cx, |app, _| app.hey_ghostex_touched());
            })
            .on_mouse_move(move |event, _, cx| {
                let at = Some(event.position);
                let _ = over.update(cx, |app, _| app.hey_ghostex_card_pointed(at));
            })
            .on_hover(move |here, _, cx| {
                if !here {
                    let _ = left.update(cx, |app, _| app.hey_ghostex_card_pointed(None));
                }
            })
            .child(back)
            .child(front);
        div().absolute().inset_0().child(card).children(strip)
    }
}

pub(super) fn app_icon(extent: f32) -> Div {
    div()
        .flex_none()
        .size(px(extent))
        .children(app_icon_image().map(|icon| img(ImageSource::Render(icon)).size(px(extent))))
}

/// The time that is left, as a ring that empties. It begins `from` of the way around.
fn ring(from: f32, share: f32, ink: Hsla, track: Hsla) -> impl IntoElement {
    const STEPS: f32 = 96.0;
    canvas(
        |_, _, _| (),
        move |bounds: Bounds<Pixels>, _, window, _| {
            let radius = f32::from(bounds.size.width) / 2.0 - 1.5;
            for (share, color) in [(1.0, track), (share.clamp(0.0, 1.0), ink)] {
                let steps = (share * STEPS).ceil() as usize;
                let mut path = PathBuilder::stroke(px(2.5));
                for step in 0..=steps {
                    let angle = (from + (step as f32 / STEPS).min(share)) * std::f32::consts::TAU
                        - std::f32::consts::FRAC_PI_2;
                    let at =
                        bounds.center() + point(px(angle.cos() * radius), px(angle.sin() * radius));
                    if step == 0 {
                        path.move_to(at)
                    } else {
                        path.line_to(at)
                    }
                }
                if share > 0.002
                    && let Ok(path) = path.build()
                {
                    window.paint_path(path, color);
                }
            }
        },
    )
    .absolute()
    .inset_0()
}
