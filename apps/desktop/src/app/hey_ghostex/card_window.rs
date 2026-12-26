//! The card in a window of its own, while the mouse is free and after the talk.

use gpui::prelude::*;
use gpui::{
    App, Bounds, Context, Pixels, Subscription, WeakEntity, Window, WindowBackgroundAppearance,
    canvas, div, point, px, size,
};

use super::card;
use super::floating::{Floating, watch};
use super::screens;
use super::state::Stage;
use crate::GhostexGpuiApp;

#[derive(Default)]
pub(super) struct CardWindow {
    window: Option<Floating<CardView>>,
    opening: bool,
    /// The screen it is on, kept for the whole talk.
    screen: Option<Bounds<Pixels>>,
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
                    }
                    None => window.close(cx),
                }
                app.redraw_hey_ghostex(cx);
            });
        });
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
        div().size_full().relative().child(
            div()
                .absolute()
                .top(px(0.0))
                .left(px(0.0))
                .children(drawn)
                .child(
                    canvas(
                        move |bounds: Bounds<Pixels>, _, cx: &mut App| {
                            let drawn = size(bounds.size.width.ceil(), bounds.size.height.ceil());
                            cx.defer(move |cx| {
                                let _ =
                                    owner.update(cx, |app, cx| app.fit_hey_ghostex_card(drawn, cx));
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
