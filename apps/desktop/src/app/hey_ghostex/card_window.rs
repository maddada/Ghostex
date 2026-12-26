//! The card in a window of its own, while the mouse is free and after the talk.

use gpui::prelude::*;
use gpui::{
    App, Bounds, Context, FocusHandle, KeyDownEvent, MouseButton, Pixels, ScrollHandle,
    Subscription, WeakEntity, Window, WindowBackgroundAppearance, canvas, div, point, px, size,
};

use super::card;
use super::floating::{Floating, watch};
use super::screens;
use super::state::Stage;
use crate::GhostexGpuiApp;
use crate::app::ghostex_capture::platform;

#[derive(Default)]
pub(super) struct CardWindow {
    window: Option<Floating<CardView>>,
    opening: bool,
    /// The screen it is on, kept for the whole talk.
    screen: Option<Bounds<Pixels>>,
    /// The user clicked: keys go to the card as soon as it is there.
    pub(super) keyboard: bool,
    /// The list of chats.
    pub(super) rows: ScrollHandle,
}

impl CardWindow {
    pub(super) fn close(&mut self, cx: &mut App) {
        self.opening = false;
        if let Some(window) = self.window.take() {
            window.close(cx);
        }
    }
}

fn place(screen: Bounds<Pixels>, extent: gpui::Size<Pixels>) -> Bounds<Pixels> {
    Bounds::new(
        point(
            screen.center().x - extent.width / 2.0,
            screen.bottom() - px(card::FROM_BOTTOM) - extent.height,
        ),
        extent,
    )
}

impl GhostexGpuiApp {
    /// Shows the card by itself, or lets the open one draw its new stage.
    pub(super) fn show_hey_ghostex_card(&mut self, cx: &mut Context<Self>) {
        self.redraw_hey_ghostex(cx);
        let scale = self.hey_ghostex_scale();
        let Some(talk) = self.hey_ghostex.talk.as_mut() else {
            return;
        };
        if talk.window.window.is_some() || talk.window.opening || !talk.screens.is_empty() {
            return;
        }
        let screen = match talk.window.screen {
            Some(screen) => screen,
            None => {
                let all = screens::all(scale, cx);
                let Some(screen) = all.get(screens::with_pointer(&all, scale)) else {
                    return;
                };
                screen.visible
            }
        };
        talk.window.screen = Some(screen);
        talk.window.opening = true;
        let height = match talk.stage {
            Stage::Talking | Stage::Finishing { .. } => talk.card_height.unwrap_or(px(126.0)),
            Stage::Choosing { .. } => px(380.0),
            _ => px(112.0),
        };
        let frame = place(screen, size(px(card::width(&talk.stage)), height));
        let app = cx.weak_entity();
        cx.defer(move |cx| {
            let owner = app.clone();
            let window = Floating::open(
                frame,
                WindowBackgroundAppearance::Transparent,
                cx,
                move |_, cx| {
                    cx.new(|cx| CardView {
                        keys: cx.focus_handle(),
                        _observe: watch(&owner, cx),
                        app: owner.clone(),
                    })
                },
            );
            let (Some(window), Some(app)) = (window, app.upgrade()) else {
                return;
            };
            app.update(cx, |app, cx| {
                match app
                    .hey_ghostex
                    .talk
                    .as_mut()
                    .filter(|talk| talk.window.opening)
                {
                    Some(talk) => {
                        talk.window.opening = false;
                        talk.window.window = Some(window);
                        if talk.window.keyboard {
                            app.give_hey_ghostex_keyboard(cx);
                        }
                    }
                    None => window.close(cx),
                }
                app.redraw_hey_ghostex(cx);
            });
        });
    }

    /// After a click that opens the list, the arrow keys, Enter, Escape and the numbers work on it.
    ///
    /// CDXC:HeyGhostex 2026-12-26 WHY: never by itself. The card shows over whatever app the user types in, and an Enter meant for that app would send a message.
    pub(super) fn give_hey_ghostex_keyboard(&mut self, cx: &mut Context<Self>) {
        let Some(talk) = self.hey_ghostex.talk.as_mut() else {
            return;
        };
        talk.window.keyboard = true;
        let Some(window) = &talk.window.window else {
            return;
        };
        let (handle, native) = (window.handle, window.native);
        cx.defer(move |cx| {
            // No window manager looks after this window on Linux, so none gives it the keyboard.
            #[cfg(target_os = "linux")]
            platform::show_window(native, true);
            #[cfg(not(target_os = "linux"))]
            platform::focus_window(native);
            let _ = handle.update(cx, |view, window, cx| view.keys.focus(window, cx));
        });
    }

    fn hey_ghostex_key(&mut self, key: &str, cx: &mut Context<Self>) {
        let Some(talk) = self.hey_ghostex.talk.as_mut() else {
            return;
        };
        match &mut talk.stage {
            Stage::Choosing {
                targets, picked, ..
            } => {
                let place = match key {
                    "down" => (*picked + 1).min(targets.len() - 1),
                    "up" => picked.saturating_sub(1),
                    "escape" => return self.cancel_hey_ghostex(cx),
                    _ => {
                        if key == "enter" {
                            let row = *picked;
                            return self.confirm_hey_ghostex(row, cx);
                        }
                        let number = key.parse::<usize>().ok();
                        let row = number.and_then(|number| number.checked_sub(1));
                        if let Some(target) = row.and_then(|row| targets.get(row)).cloned() {
                            self.choose_hey_ghostex_target(target, false, cx);
                        }
                        return;
                    }
                };
                *picked = place;
                talk.window.rows.scroll_to_item(place);
                self.redraw_hey_ghostex(cx);
            }
            Stage::Going { .. } if key == "enter" => self.send_hey_ghostex_now(true, cx),
            Stage::Going { .. } if key == "escape" => self.undo_hey_ghostex(cx),
            _ => {}
        }
    }

    /// The window is as big as the card in it, so it covers nothing it doesn't show.
    fn fit_hey_ghostex_card(&mut self, drawn: gpui::Size<Pixels>, cx: &mut Context<Self>) {
        let Some(talk) = self.hey_ghostex.talk.as_mut() else {
            return;
        };
        if let (Some(window), Some(screen)) = (talk.window.window.as_mut(), talk.window.screen) {
            window.place(place(screen, drawn), cx);
        }
    }
}

pub(super) struct CardView {
    keys: FocusHandle,
    app: WeakEntity<GhostexGpuiApp>,
    _observe: Subscription,
}

impl Render for CardView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let owner = self.app.clone();
        let app = self.app.upgrade();
        let drawn = app
            .as_ref()
            .and_then(|app| card::card(app.read(cx), &self.app, cx));
        let talk = app
            .as_ref()
            .and_then(|app| app.read(cx).hey_ghostex.talk.as_ref());
        if talk.is_some_and(|talk| matches!(talk.stage, Stage::Leaving { .. })) {
            window.request_animation_frame();
        }
        // Taller than the window at first: the card is measured, then the window follows it.
        let keys = self.app.clone();
        let pressed = self.app.clone();
        div()
            .track_focus(&self.keys)
            .on_key_down(move |event: &KeyDownEvent, _, cx| {
                let key = event.keystroke.key.clone();
                cx.stop_propagation();
                let _ = keys.update(cx, |app, cx| app.hey_ghostex_key(&key, cx));
            })
            // A click on the list is for the keys too.
            .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                let _ = pressed.update(cx, |app, cx| {
                    let talk = app.hey_ghostex.talk.as_ref();
                    if talk.is_some_and(|talk| matches!(talk.stage, Stage::Choosing { .. })) {
                        app.give_hey_ghostex_keyboard(cx);
                    }
                });
            })
            .size_full()
            .relative()
            .child(
                div()
                    .absolute()
                    .top(px(0.0))
                    .left(px(0.0))
                    .children(drawn)
                    .child(
                        canvas(
                            move |bounds: Bounds<Pixels>, _, cx: &mut App| {
                                let drawn =
                                    size(bounds.size.width.ceil(), bounds.size.height.ceil());
                                cx.defer(move |cx| {
                                    let _ = owner
                                        .update(cx, |app, cx| app.fit_hey_ghostex_card(drawn, cx));
                                });
                            },
                            |_, _, _, _| (),
                        )
                        .absolute()
                        .inset_0(),
                    ),
            )
    }
}
