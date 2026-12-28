//! The pill ("tab" in code) at the screen's edge: there while Hey Ghostex is on, so the user always
//! sees that the microphone is open. `tab_look.rs` draws it.
//!
//! CDXC:HeyGhostex 2026-12-24 DECISION: User picked "Tab at the screen edge" (Q2474): a small tab that can be dragged to any height, the same on every computer; a click pauses listening.
//!
//! CDXC:HeyGhostex 2026-12-27 DECISION: User: "please let me close the hey ghostex pill on the side of screen". Picked on the Live page: a × on it while the mouse is on it (Q3109), which turns Hey Ghostex off until the user turns it on again (Q3110); a note with Undo stays for six seconds. The rail has its button (`rail.rs`).

use std::time::{Duration, Instant};

use gpui::{
    App, AppContext as _, Bounds, Context, Font, Pixels, Point, TextRun,
    WindowBackgroundAppearance, WindowTextSystem, point, px, size,
};

use super::floating::{Floating, Piece};
use super::screens;
use super::tab_look::{self, TabView};
use crate::GhostexGpuiApp;
use crate::app::ghostex_capture::placement::Screen;
use crate::app::ghostex_capture::platform::NativeWindow;
use crate::app::ghostex_capture::{grab, own_window, platform};
use crate::app::helpers::{
    FrozenGlass, chrome_uses_light_appearance, frosted_surface_blur, window_glass_active,
};

/// A press that moves less is a click.
const DRAG: f32 = 4.0;
/// Its window, with room for the widest pill.
///
/// CDXC:HeyGhostex 2026-12-27 WHY: the window keeps its size and the pill moves in it, as the card does (`card_window.rs`): a window that grows was black for a frame. Only the pill takes clicks.
const WINDOW_WIDE: f32 = 400.0;
const HOVER_LEAVE: Duration = Duration::from_millis(250);
const OPENS_FOR: Duration = Duration::from_millis(180);
/// The system blurs what is behind the pill, in the pill's shape.
///
/// CDXC:HeyGhostex 2026-12-28 WHY: Windows blurs only whole windows, and rounds them by 8 points, or not at all (Windows 10, and Windows 11 without a graphics card). The pill's corners are rounder, so each showed a dark piece beside it. There the glass is a picture, as on Linux.
pub(super) const SYSTEM_BLURS: bool = cfg!(target_os = "macos");
/// It opens without its glass when the picture takes longer.
const GLASS_WITHIN: Duration = Duration::from_millis(120);
/// What the pill says with the mouse on its ×.
const CLOSES: &str = "Turn it off";
/// A frame or two, for the pill's new side to be drawn before its window is there.
const REDRAWN: Duration = Duration::from_millis(40);
/// How long the note with Undo stays, and how soon it looks again while the mouse is on it.
const NOTE_FOR: Duration = Duration::from_secs(6);
const NOTE_AGAIN: Duration = Duration::from_secs(1);

#[derive(Default)]
pub(super) struct Tab {
    window: Option<Floating<TabView>>,
    opening: bool,
    hidden: bool,
    press: Option<Press>,
    pub(super) hovered: bool,
    /// Counts the hovers, so an old one's end doesn't close a new one.
    hovers: u64,
    pub(super) on_left: bool,
    /// Hey Ghostex was just turned off: it says so, with Undo.
    pub(super) note: bool,
    /// Counts the notes, as `hovers`.
    notes: u64,
    /// The mouse is on its ×.
    pub(super) over_close: bool,
    /// It is open, or on its way.
    pub(super) wide: bool,
    /// Nothing is drawn while it goes to the other side of the screen.
    pub(super) away: bool,
    /// It is in the middle of its window: macOS shows a window on the screen that has most of it,
    /// so the pill would vanish on its way to another one.
    pub(super) centered: bool,
    /// Its way open or shut.
    slide: Slide,
    /// What is behind the open pill, where the system doesn't blur it (`SYSTEM_BLURS`).
    pub(super) glass: Option<FrozenGlass>,
}

/// From how far open to how far, and since when.
#[derive(Clone, Copy, Default)]
struct Slide {
    from: f32,
    to: f32,
    since: Option<Instant>,
}

impl Slide {
    /// How far open it is now, and whether it still moves.
    fn now(&self) -> (f32, bool) {
        let gone = self.since.map_or(1.0, |since| {
            (since.elapsed().as_secs_f32() / OPENS_FOR.as_secs_f32()).min(1.0)
        });
        let eased = 1.0 - (1.0 - gone).powi(3);
        (self.from + (self.to - self.from) * eased, gone < 1.0)
    }

    fn go(&mut self, to: f32, still: bool) {
        *self = Self {
            from: self.now().0,
            to,
            since: (!still).then(Instant::now),
        };
    }
}

impl Tab {
    pub(super) fn open_now(&self) -> (f32, bool) {
        self.slide.now()
    }
}

/// What it says while it is open: one thing, and what a click does.
pub(super) struct Says {
    pub(super) title: String,
    pub(super) detail: Option<&'static str>,
}

struct Press {
    pointer: Point<Pixels>,
    dragging: bool,
}

/// Without a compositor its window is black where the pill has not come yet, so it opens at once.
fn stands_still(cx: &App) -> bool {
    cx.reduce_motion() || !own_window::see_through_windows()
}

impl GhostexGpuiApp {
    /// How many pixels a point is on the tab's screen. The tab has no window while only the shortcut
    /// opens Hey Ghostex.
    pub(super) fn hey_ghostex_scale(&self) -> f32 {
        self.hey_ghostex
            .tab
            .window
            .as_ref()
            .map_or_else(crate::app::app_zoom::main_window_scale, |window| {
                window.scale
            })
    }

    pub(super) fn hey_ghostex_tab_window(&self) -> Option<(NativeWindow, f32)> {
        let window = self.hey_ghostex.tab.window.as_ref()?;
        Some((window.native, window.scale))
    }

    pub(super) fn hey_ghostex_says(&self) -> Says {
        let mut says = self.hey_ghostex_says_by_itself();
        if self.hey_ghostex.tab.over_close {
            says.detail = Some(CLOSES);
        }
        says
    }

    fn hey_ghostex_says_by_itself(&self) -> Says {
        let hey = &self.hey_ghostex;
        let (title, detail) = if hey.tab.note {
            let back = if super::rail::in_view() {
                "Turn it on in the rail"
            } else {
                "Turn it on in Settings > Dictation"
            };
            ("Hey Ghostex is off", Some(back))
        } else if hey.saved.paused {
            ("Paused", Some("Click to listen again"))
        } else if let Some(problem) = &hey.problem {
            return Says {
                title: problem.clone(),
                detail: None,
            };
        } else if hey.checking {
            ("I heard something", None)
        } else {
            (
                "Listening for \u{201c}Hey Ghostex\u{201d}",
                Some("Click to pause"),
            )
        };
        Says {
            title: title.to_string(),
            detail,
        }
    }

    /// How wide the open pill is: as wide as its words.
    pub(super) fn hey_ghostex_tab_width(&self, cx: &App) -> f32 {
        let says = self.hey_ghostex_says_by_itself();
        let text = WindowTextSystem::new(cx.text_system().clone());
        let wide = |words: &str, font: Font| {
            let words = ghostex_i18n::tr(words).to_string();
            let run = TextRun {
                len: words.len(),
                font,
                color: gpui::black(),
                background_color: None,
                underline: None,
                strikethrough: None,
            };
            let line = text.shape_line(words.into(), px(tab_look::TEXT), &[run], None);
            f32::from(line.width)
        };
        let title = wide(&says.title, tab_look::font(true));
        // The words change with the mouse on the ×, and the pill keeps its size: the × would move away
        // from under the mouse.
        let closes = (!self.hey_ghostex.tab.note).then_some(CLOSES);
        let detail = (says.detail.into_iter().chain(closes))
            .map(|detail| wide(detail, tab_look::font(false)))
            .fold(0.0, f32::max);
        (tab_look::around_words(self.hey_ghostex.tab.note) + title.max(detail).ceil())
            .min(WINDOW_WIDE)
    }

    /// The pill in its window: `open` from the small one to the open one.
    pub(super) fn hey_ghostex_pill(&self, open: f32, cx: &App) -> Bounds<Pixels> {
        let tab = &self.hey_ghostex.tab;
        let grown = |from: f32, to: f32| px(from + (to - from) * open);
        let wide = if open > 0.0 {
            self.hey_ghostex_tab_width(cx)
        } else {
            tab_look::WIDE
        };
        let extent = size(
            grown(tab_look::WIDE, wide),
            grown(tab_look::HIGH, tab_look::OPEN_HIGH),
        );
        let free = px(WINDOW_WIDE) - extent.width;
        let left = if tab.centered {
            free / 2.0
        } else if tab.on_left {
            px(0.0)
        } else {
            free
        };
        Bounds::new(
            point(left, (px(tab_look::OPEN_HIGH) - extent.height) / 2.0),
            extent,
        )
    }

    fn hey_ghostex_tab_frame(&self, screens: &[Screen]) -> Option<(Bounds<Pixels>, bool)> {
        let saved = &self.hey_ghostex.saved;
        let screen = saved
            .tab_screen
            .as_ref()
            .and_then(|key| screens.iter().find(|screen| screen.key == *key))
            .or_else(|| screens.first())?
            .visible;
        let extent = size(px(WINDOW_WIDE), px(tab_look::OPEN_HIGH));
        let middle =
            screen.top() + screen.size.height * saved.tab_at.unwrap_or(0.44).clamp(0.0, 1.0);
        let half = px(tab_look::OPEN_HIGH / 2.0);
        let middle = middle.clamp(screen.top() + half, screen.bottom() - half);
        let left = if saved.tab_left {
            screen.left()
        } else {
            screen.right() - extent.width
        };
        Some((
            Bounds::new(point(left, middle - extent.height / 2.0), extent),
            saved.tab_left,
        ))
    }

    pub(super) fn open_hey_ghostex_tab(&mut self, cx: &mut Context<Self>) {
        self.redraw_hey_ghostex(cx);
        if self.hey_ghostex.tab.window.is_some() {
            return self.place_hey_ghostex_tab(cx);
        }
        if self.hey_ghostex.tab.opening {
            return;
        }
        // The scale is known once a window is open: the place is set again then.
        let screens = screens::all(1.0, cx);
        let Some((frame, on_left)) = self.hey_ghostex_tab_frame(&screens) else {
            return;
        };
        self.hey_ghostex.tab.opening = true;
        self.hey_ghostex.tab.on_left = on_left;
        let app = cx.weak_entity();
        cx.defer(move |cx| {
            let owner = app.clone();
            let window = Floating::open(
                Piece::Pill,
                frame,
                None,
                WindowBackgroundAppearance::Transparent,
                cx,
                move |_, cx| cx.new(|cx| TabView::new(owner, cx)),
            );
            let Some(app) = app.upgrade() else {
                return;
            };
            app.update(cx, |app, cx| {
                let wanted = std::mem::take(&mut app.hey_ghostex.tab.opening);
                match window {
                    Some(window) if wanted => {
                        app.hey_ghostex.tab.window = Some(window);
                        app.place_hey_ghostex_tab(cx);
                        // Its window is known now, for what takes clicks.
                        app.redraw_hey_ghostex(cx);
                        if app.hey_ghostex.tab.hidden {
                            app.hey_ghostex.tab.hidden = false;
                            app.hide_hey_ghostex_tab(cx);
                        }
                    }
                    Some(window) => window.close(cx),
                    None => {}
                }
            });
        });
    }

    pub(super) fn close_hey_ghostex_tab(&mut self, cx: &mut Context<Self>) {
        let tab = std::mem::take(&mut self.hey_ghostex.tab);
        if let Some(window) = tab.window {
            window.close(cx);
        }
    }

    pub(super) fn place_hey_ghostex_tab(&mut self, cx: &mut Context<Self>) {
        let screens = screens::all(self.hey_ghostex_scale(), cx);
        let Some((frame, on_left)) = self.hey_ghostex_tab_frame(&screens) else {
            return;
        };
        let tab = &mut self.hey_ghostex.tab;
        tab.on_left = on_left;
        tab.centered = false;
        if let Some(window) = tab.window.as_mut() {
            window.place(frame, cx);
        }
    }

    pub(super) fn zoom_hey_ghostex_tab(&mut self, by: f32, cx: &mut Context<Self>) {
        if let Some(window) = self.hey_ghostex.tab.window.as_mut() {
            window.follow_zoom(by, cx);
            self.place_hey_ghostex_tab(cx);
        }
    }

    pub(super) fn hide_hey_ghostex_tab(&mut self, cx: &mut Context<Self>) {
        let tab = &mut self.hey_ghostex.tab;
        if !std::mem::replace(&mut tab.hidden, true)
            && let Some(window) = &tab.window
        {
            platform::hide_window(window.native);
        }
        self.redraw_hey_ghostex(cx);
    }

    pub(super) fn show_hey_ghostex_tab(&mut self, cx: &mut Context<Self>) {
        let tab = &mut self.hey_ghostex.tab;
        if std::mem::replace(&mut tab.hidden, false)
            && let Some(window) = &tab.window
        {
            platform::show_window(window.native, false);
        }
        self.redraw_hey_ghostex(cx);
    }

    pub(super) fn hey_ghostex_tab_pressed(&mut self) {
        let tab = &mut self.hey_ghostex.tab;
        if tab.note {
            return;
        }
        let Some(window) = &tab.window else {
            return;
        };
        tab.press = platform::pointer(window.scale).map(|pointer| Press {
            pointer,
            dragging: false,
        });
    }

    pub(super) fn hey_ghostex_tab_dragged(&mut self, cx: &mut Context<Self>) {
        let scale = self.hey_ghostex_scale();
        let tab = &mut self.hey_ghostex.tab;
        let (Some(pointer), Some(press)) = (platform::pointer(scale), tab.press.as_mut()) else {
            return;
        };
        let moved = pointer - press.pointer;
        if !press.dragging && f32::from(moved.x).hypot(f32::from(moved.y)) < DRAG {
            return;
        }
        // Only the microphone goes along, held in its middle.
        if !std::mem::replace(&mut press.dragging, true) {
            tab.wide = false;
            tab.over_close = false;
            tab.slide.go(0.0, true);
            if let Some(glass) = tab.glass.take() {
                glass.forget(cx);
            }
        }
        if cfg!(target_os = "macos") && !tab.centered {
            let screens = screens::all(scale, cx);
            let from = tab.window.as_ref().map(|window| window.frame.center());
            tab.centered =
                from.and_then(|from| screens::at(&screens, from)) != screens::at(&screens, pointer);
        }
        let middle = self.hey_ghostex_pill(0.0, cx).center();
        if let Some(window) = self.hey_ghostex.tab.window.as_mut() {
            window.place(Bounds::new(pointer - middle, window.frame.size), cx);
        }
        self.redraw_hey_ghostex(cx);
    }

    pub(super) fn hey_ghostex_tab_released(&mut self, cx: &mut Context<Self>) {
        let Some(press) = self.hey_ghostex.tab.press.take() else {
            return;
        };
        if !press.dragging {
            return self.toggle_hey_ghostex_pause(cx);
        }
        self.hey_ghostex.tab.hovered = false;
        let Some(frame) = self
            .hey_ghostex
            .tab
            .window
            .as_ref()
            .map(|window| window.frame)
        else {
            return;
        };
        let center = frame.origin + self.hey_ghostex_pill(0.0, cx).center();
        let screens = screens::all(self.hey_ghostex_scale(), cx);
        if let Some(screen) = screens::at(&screens, center).and_then(|index| screens.get(index)) {
            let visible = screen.visible;
            let saved = &mut self.hey_ghostex.saved;
            saved.tab_screen = Some(screen.key.clone());
            saved.tab_at = Some((center.y - visible.top()) / visible.size.height);
            saved.tab_left = center.x < visible.center().x;
            saved.save();
        }
        let tab = &self.hey_ghostex.tab;
        if tab.on_left == self.hey_ghostex.saved.tab_left && !tab.centered {
            self.place_hey_ghostex_tab(cx);
            return self.redraw_hey_ghostex(cx);
        }
        // Its window and what is drawn in it don't change in the same frame.
        self.hey_ghostex.tab.away = true;
        self.redraw_hey_ghostex(cx);
        cx.spawn(async move |this, cx| {
            for comes in [false, true] {
                cx.background_executor().timer(REDRAWN).await;
                let _ = this.update(cx, |app, cx| {
                    app.hey_ghostex.tab.away = !comes;
                    if !comes {
                        app.place_hey_ghostex_tab(cx);
                    }
                    app.redraw_hey_ghostex(cx);
                });
            }
        })
        .detach();
    }

    pub(super) fn hey_ghostex_tab_hovered(&mut self, hovered: bool, cx: &mut Context<Self>) {
        let tab = &mut self.hey_ghostex.tab;
        tab.hovers += 1;
        if hovered {
            tab.hovered = true;
            if tab.press.is_none() {
                self.widen_hey_ghostex_tab(cx);
            }
            return;
        }
        let hovers = tab.hovers;
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(HOVER_LEAVE).await;
                let stays = this.update(cx, |app, cx| {
                    let tab = &app.hey_ghostex.tab;
                    if tab.hovers != hovers || tab.press.is_some() {
                        return false;
                    }
                    // A click ends the hover for GPUI, until the mouse moves again.
                    let pill = app.hey_ghostex_pill(if tab.wide { 1.0 } else { 0.0 }, cx);
                    let on_it = tab.window.as_ref().is_some_and(|window| {
                        platform::pointer(window.scale)
                            .is_some_and(|pointer| pill.contains(&(pointer - window.frame.origin)))
                    });
                    if on_it {
                        return true;
                    }
                    let tab = &mut app.hey_ghostex.tab;
                    tab.hovered = false;
                    tab.over_close = false;
                    app.shut_hey_ghostex_tab(cx);
                    false
                });
                if !matches!(stays, Ok(true)) {
                    break;
                }
            }
        })
        .detach();
    }

    pub(super) fn hey_ghostex_close_hovered(&mut self, hovered: bool, cx: &mut Context<Self>) {
        self.hey_ghostex.tab.over_close = hovered;
        self.redraw_hey_ghostex(cx);
    }

    /// Opens it for its words.
    ///
    /// CDXC:HeyGhostex 2026-12-27 WHY: only macOS blurs what is behind the pill by itself (`SYSTEM_BLURS`). Elsewhere the glass is a picture of what is there, as the card's is, so it has to be taken before the pill grows over it; the small pill, which is on it, is filled with what is beside it.
    fn widen_hey_ghostex_tab(&mut self, cx: &mut Context<Self>) {
        if self.hey_ghostex.tab.wide {
            return self.grow_hey_ghostex_tab(cx);
        }
        let scale = self.hey_ghostex_scale();
        let screens = screens::all(scale, cx);
        let frame = self
            .hey_ghostex_tab_frame(&screens)
            .filter(|_| !SYSTEM_BLURS && window_glass_active());
        let Some((frame, on_left)) = frame else {
            return self.grow_hey_ghostex_tab(cx);
        };
        let executor = cx.background_executor().clone();
        let picture = executor.spawn(async move { grab::grab_area(frame, scale) });
        cx.spawn(async move |this, cx| {
            let late = executor.timer(GLASS_WITHIN);
            let picture = match futures::future::select(picture, late).await {
                futures::future::Either::Left((picture, _)) => picture,
                futures::future::Either::Right(_) => None,
            };
            let _ = this.update(cx, |app, cx| {
                let glass = picture.map(|mut picture| {
                    let glass = FrozenGlass::clear(frame, chrome_uses_light_appearance());
                    glass.take_in_background(frosted_surface_blur(), move || {
                        tab_look::without_pill(&mut picture, scale, on_left);
                        Some(super::card_window::behind(&picture, frame, frame))
                    });
                    glass
                });
                if let Some(old) = std::mem::replace(&mut app.hey_ghostex.tab.glass, glass) {
                    old.forget(cx);
                }
                app.grow_hey_ghostex_tab(cx);
            });
        })
        .detach();
    }

    fn grow_hey_ghostex_tab(&mut self, cx: &mut Context<Self>) {
        let still = stands_still(cx);
        let tab = &mut self.hey_ghostex.tab;
        if tab.press.is_some() || !(tab.hovered || tab.note) {
            return;
        }
        tab.wide = true;
        tab.slide.go(1.0, still);
        self.redraw_hey_ghostex(cx);
    }

    /// It slides shut, and its glass goes once it has.
    fn shut_hey_ghostex_tab(&mut self, cx: &mut Context<Self>) {
        let still = stands_still(cx);
        let tab = &mut self.hey_ghostex.tab;
        if tab.hovered || tab.note {
            return;
        }
        tab.slide.go(0.0, still);
        self.redraw_hey_ghostex(cx);
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(OPENS_FOR).await;
            let _ = this.update(cx, |app, cx| {
                let tab = &mut app.hey_ghostex.tab;
                if tab.hovered || tab.note || tab.press.is_some() || !tab.wide {
                    return;
                }
                tab.wide = false;
                tab.slide.go(0.0, true);
                if let Some(glass) = tab.glass.take() {
                    glass.forget(cx);
                }
                app.redraw_hey_ghostex(cx);
            });
        })
        .detach();
    }

    /// Hey Ghostex goes off: the pill says so and offers Undo, then it goes.
    pub(super) fn note_hey_ghostex_off(&mut self, cx: &mut Context<Self>) {
        let tab = &mut self.hey_ghostex.tab;
        tab.note = true;
        tab.over_close = false;
        tab.notes += 1;
        let notes = tab.notes;
        self.widen_hey_ghostex_tab(cx);
        cx.spawn(async move |this, cx| {
            let mut wait = NOTE_FOR;
            loop {
                cx.background_executor().timer(wait).await;
                wait = NOTE_AGAIN;
                let stays = this.update(cx, |app, cx| {
                    let tab = &mut app.hey_ghostex.tab;
                    if tab.notes != notes || !tab.note {
                        return false;
                    }
                    if tab.hovered {
                        return true;
                    }
                    app.end_hey_ghostex_note(cx);
                    false
                });
                if !matches!(stays, Ok(true)) {
                    break;
                }
            }
        })
        .detach();
    }

    /// The note goes: with the pill, or without it when Hey Ghostex is on again.
    pub(super) fn end_hey_ghostex_note(&mut self, cx: &mut Context<Self>) {
        if !std::mem::replace(&mut self.hey_ghostex.tab.note, false) {
            return;
        }
        if self.hey_ghostex.on {
            self.shut_hey_ghostex_tab(cx);
        } else {
            self.sync_hey_ghostex(cx);
        }
    }
}
