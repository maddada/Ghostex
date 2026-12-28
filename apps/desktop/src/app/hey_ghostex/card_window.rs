//! The card's window: one for the whole talk, over the pictures of the screens and after them.
//!
//! CDXC:HeyGhostex 2026-12-26 WHY: the window keeps one place and one size, with room for the biggest card, and the card moves in it. It used to be as big as the card, and a second card was drawn on the pictures of the screens: a window that grows shows its old content stretched or cut for a frame, and the card jumped from the one window into the other. Only the card takes clicks (`platform::set_window_regions`).

use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use ghostex_hey_ghostex::words;
use gpui::prelude::*;
use gpui::{
    App, Bounds, Context, Entity, FocusHandle, KeyDownEvent, Keystroke, Pixels, Point,
    ScrollHandle, Subscription, Task, WeakEntity, Window, WindowBackgroundAppearance, div, point,
    px, size,
};
use gpui_component::input::{
    IndentInline, InlineToken, InputContent, InputEvent, Position, TextareaState,
};
use image::RgbaImage;

use super::card::{self, Card, Colors, Motion, Next};
use super::card_list;
use super::card_scene::{List, Mark, Scene};
use super::drawing::{Stroke, Tool};
use super::floating::{Floating, Piece};
use super::screens;
use super::state::{Stage, Talk};
use crate::GhostexGpuiApp;
use crate::app::ghostex_capture::{grab, own_window, platform};
use crate::app::helpers::{
    FrozenGlass, POINTS_PER_PIXEL, chrome_uses_light_appearance, frosted_surface_blur,
    window_glass_active,
};
use crate::app::panel_motion::panel_motion_duration;

/// Around the card, for its shadow.
pub(super) const AROUND: f32 = 36.0;
/// The card's gap to the bottom of the screen.
const FROM_BOTTOM: f32 = 28.0;
/// The biggest card and what is around it.
const HIGH: f32 = 650.0;
/// While only the ring and the bars run.
const SOON: Duration = Duration::from_millis(33);
/// The most the card moves on in one frame, in seconds: after a late frame it goes on from where it
/// was, a little longer, instead of jumping.
const LONGEST_STEP: f32 = 1.0 / 30.0;
/// So a card that goes is seen going.
const LAST_STEP: f32 = 0.05;
/// A card opens without the picture behind it when that takes longer.
const GLASS_WITHIN: Duration = Duration::from_millis(250);
/// The card makes way for a line this near.
const NEAR: f32 = 28.0;

#[derive(Default)]
pub(super) struct CardWindow {
    window: Option<Floating<gpui_component::Root>>,
    view: Option<Entity<CardView>>,
    opening: bool,
    /// Where the window is, for the whole talk.
    frame: Option<Bounds<Pixels>>,
    /// The user clicked: keys go to the card as soon as it is there.
    pub(super) keyboard: bool,
    /// It has the keyboard only for the tools, and gives it back when they go.
    pub(super) keys_for_tools: bool,
    #[cfg(target_os = "linux")]
    watched: bool,
    glass: Option<FrozenGlass>,
    /// Not in the pictures of the screens that are being taken.
    pub(super) hidden: bool,
    /// Nothing of it shows any more.
    unseen: bool,
    /// The message is on its way, and the card says so as it goes.
    pub(super) sent: bool,
}

impl CardWindow {
    pub(super) fn is_open(&self) -> bool {
        self.window.is_some()
    }

    pub(super) fn unseen(&self) -> bool {
        self.window.is_none() || self.unseen
    }

    pub(super) fn close(&mut self, cx: &mut App) {
        if let Some(window) = std::mem::take(self).window {
            window.close(cx);
        }
    }

    /// Over the pictures of the screens, which opened after it.
    pub(super) fn raise(&self) {
        if let Some(window) = &self.window {
            platform::raise_window(window.native);
        }
    }
}

fn frame_on(screen: Bounds<Pixels>) -> Bounds<Pixels> {
    let extent = size(
        px(card::WIDE + 2.0 * AROUND).min(screen.size.width),
        px(HIGH).min(screen.size.height),
    );
    Bounds::new(
        point(
            screen.center().x - extent.width / 2.0,
            screen.bottom() - extent.height,
        ),
        extent,
    )
}

/// The part of `picture`, a picture of `screen`, that is behind `frame`, as `FrozenGlass` wants it.
pub(super) fn behind(
    picture: &RgbaImage,
    screen: Bounds<Pixels>,
    frame: Bounds<Pixels>,
) -> RgbaImage {
    let scale = picture.width() as f32 / f32::from(screen.size.width).max(1.0);
    let pixels = |value: Pixels| (f32::from(value) * scale).round().max(0.0) as u32;
    let at = frame.origin - screen.origin;
    let part = image::imageops::crop_imm(
        picture,
        pixels(at.x),
        pixels(at.y),
        pixels(frame.size.width),
        pixels(frame.size.height),
    )
    .to_image();
    let small = |value: Pixels| (f32::from(value) / POINTS_PER_PIXEL).round().max(1.0) as u32;
    let mut part = own_window::shrink(&part, small(frame.size.width), small(frame.size.height));
    for pixel in part.pixels_mut() {
        pixel.0.swap(0, 2);
        pixel.0[3] = 255;
    }
    part
}

fn glass_of(
    frame: Bounds<Pixels>,
    take: impl FnOnce() -> Option<RgbaImage> + Send + 'static,
) -> FrozenGlass {
    let glass = FrozenGlass::clear(frame, chrome_uses_light_appearance());
    glass.take_in_background(frosted_surface_blur(), take);
    glass
}

/// The number of a drawing in the field: one piece to the cursor and to Backspace, drawn as a red dot
/// (`Card::words`).
fn mark(piece: &str) -> InlineToken {
    let number = piece.trim_matches(['[', ']']).to_string();
    InlineToken::new(piece.to_string(), piece.to_string()).with_label(number)
}

fn with_marks(words: String, marks: &[String]) -> InputContent {
    marks
        .iter()
        .fold(InputContent::new(words), |content, piece| {
            let Some(at) = content.text().find(piece.as_str()) else {
                return content;
            };
            let marked = content
                .clone()
                .with_token(at..at + piece.len(), mark(piece));
            marked.unwrap_or(content)
        })
}

impl GhostexGpuiApp {
    /// Shows the card, or lets the open one flow into what it shows now.
    pub(super) fn show_hey_ghostex_card(&mut self, cx: &mut Context<Self>) {
        self.redraw_hey_ghostex(cx);
        let scale = self.hey_ghostex_scale();
        let hey = &mut self.hey_ghostex;
        let Some(talk) = hey.talk.as_ref() else {
            return;
        };
        if hey.card.window.is_some() || hey.card.opening || talk.opening_pen {
            return;
        }
        let all = screens::all(scale, cx);
        let Some(screen) = all.get(screens::with_pointer(&all, scale)) else {
            return;
        };
        let frame = frame_on(screen.visible);
        hey.card.frame = Some(frame);
        hey.card.opening = true;
        // The one behind it is on the picture that is drawn on already.
        let shot = talk
            .screens
            .iter()
            .find(|entry| entry.screen.bounds.contains(&frame.center()))
            .map(|entry| (entry.shot.clone(), entry.screen.bounds));
        if !window_glass_active() {
            return self.open_hey_ghostex_card(cx);
        }
        if let Some((shot, screen)) = shot {
            hey.card.glass = Some(glass_of(frame, move || Some(behind(&shot, screen, frame))));
            return self.open_hey_ghostex_card(cx);
        }
        if !grab::screen_access(false) {
            return self.open_hey_ghostex_card(cx);
        }
        let executor = cx.background_executor().clone();
        let picture = executor.spawn(async move { grab::grab_area(frame, scale) });
        cx.spawn(async move |this, cx| {
            let late = executor.timer(GLASS_WITHIN);
            let picture = match futures::future::select(picture, late).await {
                futures::future::Either::Left((picture, _)) => picture,
                futures::future::Either::Right(_) => None,
            };
            let _ = this.update(cx, |app, cx| {
                if !app.hey_ghostex.card.opening {
                    return;
                }
                app.hey_ghostex.card.glass = picture
                    .map(|picture| glass_of(frame, move || Some(behind(&picture, frame, frame))));
                app.open_hey_ghostex_card(cx);
            });
        })
        .detach();
    }

    fn open_hey_ghostex_card(&mut self, cx: &mut Context<Self>) {
        let app = cx.weak_entity();
        let (Some(frame), Some(redraw)) =
            (self.hey_ghostex.card.frame, self.hey_ghostex.redraw.clone())
        else {
            return;
        };
        cx.defer(move |cx| {
            let owner = app.clone();
            // The talk ended before its card was there.
            let wanted = app.upgrade().is_some_and(|app| {
                let hey = &app.read(cx).hey_ghostex;
                hey.card.opening && hey.talk.is_some()
            });
            let mut card_view = None;
            let made: Rc<RefCell<Option<Entity<CardView>>>> = Default::default();
            let window = wanted.then(|| {
                let made = made.clone();
                Floating::open(
                    Piece::Card,
                    frame,
                    WindowBackgroundAppearance::Transparent,
                    cx,
                    move |window, cx| {
                        let view = cx.new(|cx| CardView::new(owner, &redraw, window, cx));
                        *made.borrow_mut() = Some(view.clone());
                        // A field to type in needs it.
                        cx.new(|cx| {
                            gpui_component::Root::new(view, window, cx)
                                .bg(gpui::transparent_black())
                        })
                    },
                )
            });
            if let Some(view) = made.borrow_mut().take() {
                card_view = Some(view);
            }
            let Some(app) = app.upgrade() else {
                return;
            };
            app.update(cx, |app, cx| {
                let card = &mut app.hey_ghostex.card;
                card.opening = false;
                let (Some(window), Some(view)) = (window.flatten(), card_view) else {
                    return card.close(cx);
                };
                card.view = Some(view.clone());
                let (handle, native, scale) = (window.handle, window.native, window.scale);
                // Nothing of it takes a click until it is drawn.
                platform::set_window_regions(native, &[], scale);
                card.window = Some(window);
                card.raise();
                let keyboard = card.keyboard;
                cx.defer(move |cx| {
                    let _ = handle.update(cx, |_, _, cx| {
                        view.update(cx, |view, cx| {
                            view.native = Some((native, scale));
                            cx.notify();
                        })
                    });
                });
                if keyboard {
                    app.give_hey_ghostex_keyboard(cx);
                }
            });
        });
    }

    /// The app's zoom is `by` times what it was, with Hey Ghostex on the screen.
    pub(crate) fn zoom_hey_ghostex(&mut self, by: f32, cx: &mut Context<Self>) {
        self.zoom_hey_ghostex_tab(by, cx);
        let card = &mut self.hey_ghostex.card;
        let Some(window) = card.window.as_mut() else {
            return;
        };
        window.follow_zoom(by, cx);
        card.frame = Some(window.frame);
        let native = Some((window.native, window.scale));
        if let Some(view) = &card.view {
            view.update(cx, |view, cx| {
                view.native = native;
                cx.notify();
            });
        }
    }

    /// The card has faded away: its window closes, unless it is to come back.
    fn hey_ghostex_card_gone(&mut self, cx: &mut Context<Self>) {
        let hey = &mut self.hey_ghostex;
        if hey.talk.is_none() {
            hey.card.close(cx);
        } else if hey.card.hidden {
            hey.card.unseen = true;
        }
    }

    /// The card goes for the pictures of the screens (`pen.rs`).
    pub(super) fn hide_hey_ghostex_card(&mut self, cx: &mut Context<Self>) {
        self.hey_ghostex.card.hidden = true;
        self.hey_ghostex.card.unseen = false;
        self.redraw_hey_ghostex(cx);
    }

    /// The pictures are taken: it comes back over them, with what is behind it now.
    pub(super) fn unhide_hey_ghostex_card(&mut self, cx: &mut Context<Self>) {
        let hey = &mut self.hey_ghostex;
        if hey.card.window.is_some()
            && let (Some(talk), Some(frame)) = (hey.talk.as_ref(), hey.card.frame)
            && let Some(entry) = talk
                .screens
                .iter()
                .find(|entry| entry.screen.bounds.contains(&frame.center()))
            && window_glass_active()
        {
            let (shot, screen) = (entry.shot.clone(), entry.screen.bounds);
            let glass = glass_of(frame, move || Some(behind(&shot, screen, frame)));
            if let Some(old) = hey.card.glass.replace(glass) {
                old.forget(cx);
            }
        }
        hey.card.hidden = false;
        self.redraw_hey_ghostex(cx);
    }

    /// After a click that opens the list, the arrow keys, Enter, Escape and the numbers work on it.
    ///
    /// CDXC:HeyGhostex 2026-12-26 WHY: never by itself. The card shows over whatever app the user types in, and an Enter meant for that app would send a message.
    pub(super) fn give_hey_ghostex_keyboard(&mut self, cx: &mut Context<Self>) {
        if self.hey_ghostex.talk.is_none() {
            return;
        }
        self.hey_ghostex.card.keyboard = true;
        self.redraw_hey_ghostex(cx);
        let types = self.hey_ghostex.talk.as_ref();
        let types = types.is_some_and(|talk| talk.types() && !talk.draws);
        let card = &self.hey_ghostex.card;
        let (Some(window), Some(view)) = (&card.window, card.view.clone()) else {
            return;
        };
        let (handle, native) = (window.handle, window.native);
        #[cfg(target_os = "linux")]
        let once = self.hey_ghostex_cursor();
        #[cfg(target_os = "linux")]
        self.watch_hey_ghostex_presses(cx);
        cx.defer(move |cx| {
            // No window manager looks after this window on Linux, so none gives it the keyboard.
            #[cfg(target_os = "linux")]
            {
                platform::show_window(native, true);
                crate::linux_hyprland::keyboard::take(once);
            }
            #[cfg(not(target_os = "linux"))]
            platform::focus_window(native);
            let _ = handle.update(cx, |_, window, cx| {
                view.update(cx, |view, cx| view.take_keys(types, window, cx))
            });
        });
    }

    /// While the user talks with the cursor, a press beside the card gives the keyboard back.
    ///
    /// CDXC:HeyGhostex 2026-12-28 WHY: X11 lets the card keep the keyboard after a click into an app that is in front already: no window manager looks after the card, so nothing tells anybody that the user is in the app now. What they typed there chose tools.
    #[cfg(target_os = "linux")]
    fn watch_hey_ghostex_presses(&mut self, cx: &mut Context<Self>) {
        const EVERY: std::time::Duration = std::time::Duration::from_millis(16);
        if std::mem::replace(&mut self.hey_ghostex.card.watched, true) {
            return;
        }
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(EVERY).await;
                let more = this.update(cx, |app, cx| {
                    if app.hey_ghostex.talk.is_none() {
                        app.hey_ghostex.card.watched = false;
                        return false;
                    }
                    let window = app.hey_ghostex.card.window.as_ref();
                    if let Some(native) = window.map(|window| window.native)
                        && app.hey_ghostex_cursor()
                        && platform::pressed_beside(native)
                    {
                        app.hey_ghostex_card_left(cx);
                        // Whatever the card thinks: X11 may have given it back meanwhile.
                        platform::give_keyboard_back(native);
                    }
                    true
                });
                if !more.unwrap_or(false) {
                    return;
                }
            }
        })
        .detach();
    }

    /// The app the user is in has the keyboard again, and the card stays.
    pub(super) fn take_hey_ghostex_keyboard(&mut self, cx: &mut Context<Self>) {
        let card = &mut self.hey_ghostex.card;
        card.keys_for_tools = false;
        if !std::mem::replace(&mut card.keyboard, false) {
            return;
        }
        if let Some(native) = card.window.as_ref().map(|window| window.native) {
            cx.defer(move |_| platform::give_keyboard_back(native));
        }
    }

    pub(super) fn hey_ghostex_tools_leave_keys(&mut self, cx: &mut Context<Self>) {
        if self.hey_ghostex.card.keys_for_tools {
            self.take_hey_ghostex_keyboard(cx);
        }
    }

    /// Puts `piece` into what is typed, where the cursor is.
    pub(super) fn type_hey_ghostex_piece(&mut self, piece: String, cx: &mut Context<Self>) {
        let card = &self.hey_ghostex.card;
        let (Some(window), Some(view)) = (&card.window, card.view.clone()) else {
            if let Some(talk) = self.hey_ghostex.talk.as_mut() {
                talk.words = super::typing::joined(&talk.words, &piece);
            }
            return;
        };
        let handle = window.handle;
        cx.defer(move |cx| {
            let _ = handle.update(cx, |_, window, cx| {
                view.update(cx, |view, cx| view.type_piece(&piece, window, cx))
            });
        });
    }

    /// The mouse moved over the card, or left it.
    pub(super) fn hey_ghostex_card_pointed(&mut self, at: Option<Point<Pixels>>) {
        if let Some(talk) = self.hey_ghostex.talk.as_mut() {
            talk.point(at);
        }
    }

    /// A press on the tools or the card: nothing goes by itself just now, and a list the user works
    /// in stays until they answer.
    pub(super) fn hey_ghostex_touched(&mut self) {
        if let Some(talk) = self.hey_ghostex.talk.as_mut() {
            talk.touch();
            if matches!(talk.stage, Stage::Choosing { .. }) {
                talk.by_itself = None;
            }
        }
    }

    /// A click anywhere on the card while it asks where the message goes.
    pub(super) fn hey_ghostex_card_pressed(&mut self, cx: &mut Context<Self>) {
        self.hey_ghostex_touched();
        let asks = self
            .hey_ghostex
            .talk
            .as_ref()
            .is_some_and(|talk| matches!(talk.stage, Stage::Choosing { .. }));
        if asks && !self.hey_ghostex.card.keyboard {
            self.give_hey_ghostex_keyboard(cx);
        }
    }

    /// "Send it", for the chat that is picked.
    pub(super) fn confirm_picked_hey_ghostex(&mut self, cx: &mut Context<Self>) {
        let picked = match self.hey_ghostex.talk.as_ref().map(|talk| &talk.stage) {
            Some(Stage::Choosing { picked, .. }) => *picked,
            _ => return,
        };
        self.confirm_hey_ghostex(picked, cx);
    }

    pub(super) fn hey_ghostex_key(&mut self, stroke: &Keystroke, cx: &mut Context<Self>) {
        self.hey_ghostex_touched();
        let Some(talk) = self.hey_ghostex.talk.as_mut() else {
            return;
        };
        let key = stroke.key.as_str();
        let held = &stroke.modifiers;
        if matches!(talk.stage, Stage::Talking) {
            // Otherwise the letters are the text's.
            let tools = talk.draws || !talk.types();
            match key {
                "escape" if talk.stroke.take().is_some() => {
                    return self.redraw_hey_ghostex_ink(cx);
                }
                "escape" if talk.opening_pen || !talk.screens.is_empty() => {
                    return self.hey_ghostex_mouse(cx);
                }
                "tab" => return self.switch_hey_ghostex_keys(cx),
                "z" if tools && !held.alt => return self.undo_hey_ghostex_drawing(cx),
                _ if held.control || held.alt || held.platform => return,
                "backspace" if tools => return self.undo_hey_ghostex_drawing(cx),
                "x" if tools => return self.next_hey_ghostex_picture(cx),
                "v" if tools => return self.hey_ghostex_mouse(cx),
                _ if tools => {
                    if let Some(tool) = Tool::of_key(key) {
                        return self.use_hey_ghostex_tool(tool, cx);
                    }
                }
                _ => {}
            }
            // What a stray Enter would send.
            if key == "enter" && talk.words.is_empty() && talk.pictures.is_empty() {
                return;
            }
        }
        let Some(talk) = self.hey_ghostex.talk.as_mut() else {
            return;
        };
        match &mut talk.stage {
            Stage::Choosing {
                targets, picked, ..
            } => match key {
                "down" => {
                    *picked = (*picked + 1).min(targets.len() - 1);
                    self.redraw_hey_ghostex(cx);
                }
                "up" => {
                    *picked = picked.saturating_sub(1);
                    self.redraw_hey_ghostex(cx);
                }
                "escape" => self.cancel_hey_ghostex(cx),
                "enter" => self.confirm_picked_hey_ghostex(cx),
                _ => {
                    let number = key.parse::<usize>().ok();
                    let row = number.and_then(|number| number.checked_sub(1));
                    if let Some(target) = row.and_then(|row| targets.get(row)).cloned() {
                        self.choose_hey_ghostex_target(target, false, cx);
                    }
                }
            },
            Stage::Going { .. } if key == "enter" => self.send_hey_ghostex_now(true, cx),
            Stage::Going { .. } if key == "escape" => self.undo_hey_ghostex(cx),
            Stage::Talking if key == "escape" => self.cancel_hey_ghostex(cx),
            Stage::Talking if key == "enter" => self.finish_hey_ghostex_talk(Instant::now(), cx),
            _ => {}
        }
    }
}

pub(super) struct CardView {
    keys: FocusHandle,
    /// What is typed, and whether it is shown.
    field: Entity<TextareaState>,
    types: bool,
    /// While the user types: the keys are the tools' now.
    draws: bool,
    _typed: Subscription,
    app: WeakEntity<GhostexGpuiApp>,
    /// The window and its scale, once the app knows it.
    native: Option<(platform::NativeWindow, f32)>,
    /// Whether what is behind the window shows through it.
    see_through: bool,
    motion: Motion,
    scene: Option<Scene>,
    /// Something changed since `scene` was made.
    stale: bool,
    /// Kept while they close.
    list: Option<List>,
    rows: ScrollHandle,
    picked: usize,
    drawn: Instant,
    rested: bool,
    /// What takes clicks now.
    places: Vec<(Bounds<Pixels>, f32)>,
    soon: Option<Task<()>>,
    _left: Subscription,
    _observe: Subscription,
}

impl CardView {
    fn new(
        app: WeakEntity<GhostexGpuiApp>,
        redraw: &gpui::Entity<super::floating::Redraw>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let field = cx.new(|cx| {
            TextareaState::new(window, cx)
                .submit_on_enter(true)
                .placeholder("What should an agent do?")
        });
        let typed = cx.subscribe_in(
            &field,
            window,
            |this: &mut Self, field, event: &InputEvent, _, cx| {
                let app = this.app.clone();
                match event {
                    InputEvent::Change => {
                        let text = field.read(cx).value().to_string();
                        let _ = app.update(cx, |app, cx| app.hey_ghostex_typed(text, cx));
                    }
                    // A click on the text, while the keys were the tools'.
                    InputEvent::Focus => {
                        let _ = app.update(cx, |app, cx| {
                            if let Some(talk) = app.hey_ghostex.talk.as_mut()
                                && std::mem::replace(&mut talk.draws, false)
                            {
                                app.redraw_hey_ghostex(cx);
                            }
                        });
                    }
                    InputEvent::PressEnter { shift: false, .. } => {
                        let _ = app.update(cx, |app, cx| app.send_typed_hey_ghostex(cx));
                    }
                    _ => {}
                }
            },
        );
        Self {
            keys: cx.focus_handle(),
            field,
            types: false,
            draws: false,
            _typed: typed,
            app,
            native: None,
            see_through: own_window::see_through_windows(),
            motion: Motion::default(),
            scene: None,
            stale: true,
            list: None,
            rows: ScrollHandle::new(),
            picked: 0,
            drawn: Instant::now(),
            rested: true,
            places: Vec::new(),
            soon: None,
            _left: cx.observe_window_activation(window, |this: &mut Self, window, cx| {
                // On Linux it comes and goes while Hyprland and X11 settle it, and a press tells it.
                if !cfg!(target_os = "linux") && !window.is_window_active() {
                    let _ = this.app.update(cx, |app, cx| app.hey_ghostex_card_left(cx));
                }
            }),
            _observe: cx.observe(redraw, |this, _, cx| {
                this.stale = true;
                cx.notify();
            }),
        }
    }

    fn take_keys(&mut self, types: bool, window: &mut Window, cx: &mut Context<Self>) {
        if types {
            self.field.update(cx, |field, cx| field.focus(window, cx));
        } else {
            self.keys.focus(window, cx);
        }
    }

    fn type_piece(&mut self, piece: &str, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.field.update(cx, |field, cx| {
            let text = field.value().to_string();
            let (before, after) = text.split_at(field.cursor().min(text.len()));
            let space = |needs: bool| if needs { " " } else { "" };
            let front = space(!before.is_empty() && !before.ends_with(char::is_whitespace));
            // On with the next word at once.
            let back = space(!after.starts_with(char::is_whitespace));
            field.insert(front, window, cx);
            if field.replace_with_token(mark(piece), window, cx).is_err() {
                field.insert(piece.to_string(), window, cx);
            }
            field.insert(back, window, cx);
            field.value().to_string()
        });
        let _ = self
            .app
            .update(cx, |app, cx| app.hey_ghostex_typed(text, cx));
    }

    /// The field shows what the app has, such as words that were spoken, and hands the keys over when
    /// it goes.
    fn sync_field(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(app) = self.app.upgrade() else {
            return;
        };
        let hey = &app.read(cx).hey_ghostex;
        let talk = hey.talk.as_ref().filter(|talk| talk.types());
        let draws = talk.is_some_and(|talk| talk.draws);
        let (words, keyboard) = (talk.map(|talk| talk.words.clone()), hey.card.keyboard);
        let marks: Vec<String> = talk
            .into_iter()
            .flat_map(|talk| &talk.drawings)
            .filter(|drawing| drawing.typed)
            .map(|drawing| words::mark_piece(drawing.number))
            .collect();
        let types = words.is_some();
        if let Some(words) = words
            && *self.field.read(cx).value() != *words
        {
            let end = words.split('\n').count().saturating_sub(1) as u32;
            self.field.update(cx, |field, cx| {
                field.set_value(with_marks(words, &marks), window, cx);
                // Ready to go on typing behind what was said.
                field.set_cursor_position(Position::new(end, u32::MAX), window, cx);
            });
            if draws && keyboard {
                // Moving the cursor took them.
                self.take_keys(false, window, cx);
            }
        }
        if std::mem::replace(&mut self.types, types) != types && keyboard {
            self.take_keys(types && !draws, window, cx);
        }
        self.draws = draws;
    }

    /// Takes over what changed and moves everything on. Answers whether the card works.
    fn step(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(app) = self.app.upgrade() else {
            return false;
        };
        let app = app.read(cx);
        let hey = &app.hey_ghostex;
        let talk = hey.talk.as_ref();
        let still = cx.reduce_motion() || panel_motion_duration().is_zero();
        let now = Instant::now();
        let view = window.viewport_size();
        if self.stale {
            self.stale = false;
            if let Some(scene) = Scene::of(app) {
                let room = (
                    card::card_width(view.width),
                    f32::from(view.height) - FROM_BOTTOM - AROUND,
                );
                self.motion.aim(&scene, room, still, now, window);
                self.follow(&scene, still);
                self.scene = Some(scene);
            } else if let Some(scene) = self.scene.as_mut().filter(|_| hey.card.sent) {
                scene.mark = Mark::Sent;
                self.motion.sent(still);
            }
        }
        // Out of the way of a line that comes near it, so something under it can be pointed at.
        let over = |stroke: &Stroke| {
            let screen = talk.and_then(|talk| talk.screens.get(stroke.screen));
            let (Some(screen), Some(at)) = (screen, hey.card.frame) else {
                return false;
            };
            let card = self.motion.frame(view, FROM_BOTTOM, 1.0);
            let mut near = card.union(&card::strip_over(card)).dilate(px(NEAR));
            near.origin += at.origin - screen.screen.bounds.origin;
            let shape = &stroke.shape;
            shape.outline().iter().any(|point| near.contains(point))
        };
        let draws = talk.and_then(|talk| talk.stroke.as_ref()).is_some_and(over);
        let here = talk.is_some() && !hey.card.hidden && !draws && self.native.is_some();
        self.motion
            .show(here, hey.card.sent, still || !self.see_through);
        let level = talk
            .filter(|_| here)
            .and_then(|talk| talk.recording.as_ref())
            .map(|recording| recording.level());
        let count = self
            .scene
            .as_ref()
            .and_then(|scene| scene.count)
            .filter(|_| here);
        let sends = self.scene.as_ref().and_then(|scene| scene.sends);
        let sends = sends.filter(|_| here);
        let passed = now.duration_since(self.drawn).as_secs_f32();
        let dt = if self.rested {
            0.0
        } else {
            passed.min(if here { LONGEST_STEP } else { LAST_STEP })
        };
        self.drawn = now;
        let next = self.motion.step(dt, count, sends, level, still, now);
        self.rested = next == Next::Nothing;
        self.soon = None;
        match next {
            Next::Frame => window.request_animation_frame(),
            Next::Soon => {
                self.soon = Some(cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(SOON).await;
                    let _ = this.update(cx, |_, cx| cx.notify());
                }));
            }
            Next::Nothing => {}
        }
        if self.motion.gone() && self.native.is_some() {
            let app = self.app.clone();
            cx.defer(move |cx| {
                let _ = app.update(cx, |app, cx| app.hey_ghostex_card_gone(cx));
            });
        }
        here
    }

    /// The list opens at its top, and follows the row the keys pick.
    fn follow(&mut self, scene: &Scene, still: bool) {
        let Some(list) = &scene.list else {
            return;
        };
        if self.list.is_none() {
            self.rows.set_offset(point(px(0.0), px(0.0)));
            self.motion.scroll = None;
        } else if self.picked != list.picked {
            let at = -f32::from(self.rows.offset().y);
            let to = card_list::scrolled_to(list.picked, at, self.motion.list.target);
            self.motion.scroll_to(at, to, still);
        }
        self.picked = list.picked;
        self.list = Some(list.clone());
    }

    /// Clicks beside the card and its strip go to the app under them.
    fn takes_clicks(&mut self, places: Vec<(Bounds<Pixels>, f32)>, cx: &mut Context<Self>) {
        let Some((native, scale)) = self.native.filter(|_| self.places != places) else {
            return;
        };
        let regions: Vec<platform::Region> = places
            .iter()
            .map(|(bounds, radius)| platform::Region {
                bounds: *bounds,
                radius: px(*radius),
                around: px(AROUND - 8.0),
                see_through: self.see_through,
            })
            .collect();
        self.places = places;
        cx.defer(move |_| platform::set_window_regions(native, &regions, scale));
    }
}

impl Render for CardView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.sync_field(window, cx);
        let works = self.step(window, cx);
        let (keys, tab) = (self.app.clone(), self.app.clone());
        let types = self.types && !self.draws;
        let root = div()
            .track_focus(&self.keys)
            .on_key_down(move |event: &KeyDownEvent, _, cx| {
                let stroke = event.keystroke.clone();
                // Every other key is the field's.
                if types && stroke.key != "escape" {
                    return;
                }
                cx.stop_propagation();
                let _ = keys.update(cx, |app, cx| app.hey_ghostex_key(&stroke, cx));
            })
            // In the field Tab would indent the text.
            .capture_action(move |_: &IndentInline, _, cx| {
                cx.stop_propagation();
                let _ = tab.update(cx, |app, cx| app.switch_hey_ghostex_keys(cx));
            })
            .size_full()
            .relative();
        if let Some(scroll) = &self.motion.scroll {
            self.rows.set_offset(point(px(0.0), px(-scroll.value)));
            if scroll.settled() {
                self.motion.scroll = None;
            }
        }
        if self.motion.list.value < 0.5 && self.motion.list.target == 0.0 {
            self.list = None;
        }
        let frame = self
            .motion
            .frame(window.viewport_size(), FROM_BOTTOM, window.scale_factor());
        let gone = self.motion.gone();
        let Some(app) = self.app.upgrade() else {
            return root;
        };
        let colors = Colors::of(&app.read(cx).gpui_native_notice_palette());
        let mut places = Vec::new();
        if !gone {
            places.push((frame, card::RADIUS));
            if self.motion.tools_here() {
                places.push((card::strip_over(frame), card::STRIP_RADIUS));
            }
        }
        self.takes_clicks(places, cx);
        let Some(scene) = self.scene.as_ref().filter(|_| !gone) else {
            return root;
        };
        let card = Card {
            c: colors,
            owner: &self.app,
            works,
            motion: &self.motion,
            field: self.types.then_some(&self.field),
            now: self.drawn,
        };
        let glass = app.read(cx).hey_ghostex.card.glass.clone();
        root.child(card.draw(
            scene,
            frame,
            glass.as_ref(),
            self.list.as_ref(),
            &self.rows,
            self.see_through,
        ))
    }
}
