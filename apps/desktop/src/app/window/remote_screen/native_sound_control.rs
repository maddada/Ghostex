//! The speaker button and volume at the top right of the Linux remote screen viewer, the page
//! viewer's control drawn in GPUI (apps/screen-helper/vendor/voxl-server-0.4.0/web/index.html,
//! `#snd`): shown for a few seconds when the screen opens and while the mouse is near it, so it
//! covers nothing the person is working on.
//!
//! CDXC:RemoteScreen 2026-12-17 DECISION: the user asked "we need to allow listening to audio on
//! the screen we're accessing". Sound starts off and the choice is remembered on this computer;
//! the computer being viewed captures no sound until a viewer turns it on.

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use gpui::{
    AppContext as _, Bounds, Context, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, Pixels, Point, StatefulInteractiveElement as _, Styled as _, Subscription,
    Window, div, px, relative, rgb, rgba, svg,
};
use gpui_base::{Slider, SliderIndicator, SliderThumb, SliderTrack};
use gpui_component::slider::{SliderEvent, SliderState};

use super::native_viewer::NativeRemoteScreenViewer;
use crate::app::gx_store::{read_preference_value, write_client_document_value};

/// `on:volume` ("1:80"), as the page viewer's cookie holds it.
const STORED_KEY: &str = "ghostex.remoteScreen.sound";
const DEFAULT_VOLUME: u32 = 80;
const SHOWN_ON_OPEN: Duration = Duration::from_secs(4);
/// How near the top right corner the mouse brings the control back.
const NEAR_WIDTH: f32 = 260.0;
const NEAR_HEIGHT: f32 = 72.0;

/// What the viewer's thread reads: whether to ask for sound, how loud to play it, and what the
/// computer being viewed offers.
pub(super) struct SoundSwitch {
    pub(super) on: AtomicBool,
    pub(super) volume: Arc<AtomicU32>,
    pub(super) offered: AtomicBool,
}

pub(super) struct SoundControl {
    pub(super) switch: Arc<SoundSwitch>,
    slider: Entity<SliderState>,
    near: bool,
    opened: Option<Instant>,
    _slider_changes: Subscription,
}

impl SoundControl {
    pub(super) fn new(cx: &mut Context<NativeRemoteScreenViewer>) -> Self {
        let stored = read_preference_value(STORED_KEY).ok().flatten();
        let (on, volume) = stored
            .as_deref()
            .and_then(|raw| raw.split_once(':'))
            .unwrap_or_default();
        let on = on == "1";
        let volume = volume
            .parse()
            .ok()
            .filter(|volume| (1..=100).contains(volume))
            .unwrap_or(DEFAULT_VOLUME);
        let slider = cx.new(|_| {
            SliderState::new()
                .max(100.0)
                .step(1.0)
                .default_value(if on { volume as f32 } else { 0.0 })
        });
        let changes = cx.subscribe(&slider, |viewer, _, event: &SliderEvent, cx| {
            let (value, released) = match event {
                SliderEvent::Change(value) => (value.end(), false),
                SliderEvent::Release(value) => (value.end(), true),
            };
            let value = value.round() as u32;
            let switch = &viewer.sound.switch;
            switch.on.store(value > 0, Ordering::Relaxed);
            if value > 0 {
                switch.volume.store(value, Ordering::Relaxed);
            }
            if released {
                viewer.sound.save(cx);
            }
            cx.notify();
        });
        Self {
            switch: Arc::new(SoundSwitch {
                on: AtomicBool::new(on),
                volume: Arc::new(AtomicU32::new(volume)),
                offered: AtomicBool::new(false),
            }),
            slider,
            near: false,
            opened: None,
            _slider_changes: changes,
        }
    }

    fn save(&self, cx: &gpui::App) {
        let switch = self.switch.clone();
        cx.background_executor()
            .spawn(async move {
                // One at a time, each with the choice as it is by then, so the last one wins.
                static SAVING: Mutex<()> = Mutex::new(());
                let _saving = SAVING.lock().unwrap_or_else(|e| e.into_inner());
                let raw = format!(
                    "{}:{}",
                    u8::from(switch.on.load(Ordering::Relaxed)),
                    switch.volume.load(Ordering::Relaxed)
                );
                let _ = write_client_document_value(STORED_KEY, Some(&raw));
            })
            .detach();
    }

    /// Whether the control appears or goes with this move over the screen drawn at `screen`.
    pub(super) fn mouse_moved(&mut self, position: Point<Pixels>, screen: Bounds<Pixels>) -> bool {
        let near = position.x > screen.right() - px(NEAR_WIDTH)
            && position.y < screen.top() + px(NEAR_HEIGHT);
        std::mem::replace(&mut self.near, near) != near
    }

    pub(super) fn visible(&self, window: &Window) -> bool {
        self.switch.offered.load(Ordering::Relaxed)
            && (self.near && window.is_window_hovered()
                || self.opened.is_some_and(|at| at.elapsed() < SHOWN_ON_OPEN))
    }

    /// The screen opened with sound to offer: show the control, then take it away again.
    pub(super) fn opened(&mut self, cx: &mut Context<NativeRemoteScreenViewer>) {
        if self.opened.is_some() {
            return;
        }
        self.opened = Some(Instant::now());
        cx.spawn(async move |viewer, cx| {
            cx.background_executor().timer(SHOWN_ON_OPEN).await;
            let _ = viewer.update(cx, |_, cx| cx.notify());
        })
        .detach();
    }

    fn toggle(&mut self, window: &mut Window, cx: &mut Context<NativeRemoteScreenViewer>) {
        let on = !self.switch.on.load(Ordering::Relaxed);
        self.switch.on.store(on, Ordering::Relaxed);
        let level = if on {
            self.switch.volume.load(Ordering::Relaxed) as f32
        } else {
            0.0
        };
        self.slider
            .update(cx, |slider, cx| slider.set_value(level, window, cx));
        self.save(cx);
        cx.notify();
    }

    pub(super) fn render(&self, cx: &mut Context<NativeRemoteScreenViewer>) -> impl IntoElement {
        let on = self.switch.on.load(Ordering::Relaxed);
        let level = relative(self.slider.read(cx).percentage().end);
        let bright = rgb(0xe6e6e6);
        let fill = || {
            div()
                .absolute()
                .left_0()
                .top(px(8.0))
                .h(px(4.0))
                .rounded_full()
        };
        div()
            .id("remote-screen-sound")
            // The mouse is the control's while it is over it, not the remote computer's.
            .occlude()
            .on_hover(cx.listener(|viewer, hovered: &bool, _, _| {
                // The viewer's own mouse handler does not see the mouse here; it notices it leave.
                if *hovered {
                    viewer.sound.near = true;
                }
            }))
            .absolute()
            .top(px(12.0))
            .right(px(12.0))
            .flex()
            .items_center()
            .p(px(4.0))
            .rounded(px(12.0))
            .bg(rgba(0x212121e6))
            .border_1()
            .border_color(rgba(0xffffff1a))
            .child(
                div()
                    .id("remote-screen-sound-toggle")
                    .size(px(28.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(8.0))
                    .cursor_pointer()
                    .hover(|this| this.bg(rgba(0xffffff14)))
                    .child(
                        svg()
                            .path(if on {
                                "titlebar/volume.svg"
                            } else {
                                "titlebar/volume-off.svg"
                            })
                            .size(px(16.0))
                            .text_color(bright),
                    )
                    .on_click(cx.listener(|viewer, _, window, cx| viewer.sound.toggle(window, cx))),
            )
            .child(
                Slider::new(&self.slider)
                    .w(px(72.0))
                    .h(px(20.0))
                    .ml(px(4.0))
                    .mr(px(8.0))
                    .child(
                        SliderTrack::new(&self.slider)
                            .relative()
                            .w_full()
                            .h(px(20.0))
                            .cursor_pointer()
                            .child(fill().right_0().bg(rgba(0xffffff29)))
                            // Under the thumb's left half, which the filled part starts after.
                            .children(on.then(|| fill().w(px(8.0)).bg(bright)))
                            .child(
                                SliderIndicator::new(&self.slider)
                                    .absolute()
                                    .top_0()
                                    .bottom_0()
                                    .left(px(6.0))
                                    .right(px(6.0))
                                    .child(fill().w(level).bg(bright))
                                    .child(
                                        SliderThumb::new(&self.slider)
                                            .absolute()
                                            .top(px(4.0))
                                            .left(level)
                                            .ml(px(-6.0))
                                            .size(px(12.0))
                                            .rounded_full()
                                            .bg(gpui::white()),
                                    ),
                            ),
                    ),
            )
    }
}
