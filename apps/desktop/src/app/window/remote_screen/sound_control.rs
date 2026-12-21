//! The speaker button and volume in the remote screen window's top bar (top_bar.rs).
//!
//! CDXC:RemoteScreen 2026-12-17 DECISION: the user asked "we need to allow listening to audio on
//! the screen we're accessing". Sound starts off and the choice is remembered on this computer;
//! the computer being viewed captures no sound until a viewer turns it on.

use gpui::{
    AppContext as _, Context, Entity, InteractiveElement as _, IntoElement, ParentElement as _,
    Styled as _, Subscription, Window, div, px, relative, rgba,
};
use gpui_base::{Slider, SliderIndicator, SliderThumb, SliderTrack};
use gpui_component::slider::{SliderEvent, SliderState};

use super::top_bar::{BarEvent, ICON, ScreenBar, ScreenCommand};

const DEFAULT_VOLUME: u32 = 80;

pub(super) struct SoundControl {
    pub(super) on: bool,
    volume: u32,
    slider: Entity<SliderState>,
    /// The viewer said what was chosen last time; from then on this control is the choice.
    known: bool,
    _slider_changes: Subscription,
}

impl SoundControl {
    pub(super) fn new(cx: &mut Context<ScreenBar>) -> Self {
        let slider = cx.new(|_| SliderState::new().max(100.0).step(1.0).default_value(0.0));
        let changes = cx.subscribe(&slider, |bar, _, event: &SliderEvent, cx| {
            let (value, released) = match event {
                SliderEvent::Change(value) => (value.end(), false),
                SliderEvent::Release(value) => (value.end(), true),
            };
            let value = (value.round() as u32).min(100);
            bar.sound.on = value > 0;
            if value > 0 {
                bar.sound.volume = value;
            }
            cx.emit(BarEvent::Command(bar.sound.command(released)));
            if released {
                cx.emit(BarEvent::Refocus);
            }
            cx.notify();
        });
        Self {
            on: false,
            volume: DEFAULT_VOLUME,
            slider,
            known: false,
            _slider_changes: changes,
        }
    }

    fn command(&self, settled: bool) -> ScreenCommand {
        ScreenCommand::Sound {
            on: self.on,
            volume: self.volume,
            settled,
        }
    }

    /// The choice the viewer remembered, once it is known.
    pub(super) fn remembered(
        &mut self,
        on: bool,
        volume: u32,
        window: &mut Window,
        cx: &mut Context<ScreenBar>,
    ) {
        if std::mem::replace(&mut self.known, true) {
            return;
        }
        self.on = on;
        self.volume = volume.clamp(1, 100);
        self.show_level(window, cx);
    }

    #[cfg(target_os = "linux")]
    pub(super) fn failed(&mut self, window: &mut Window, cx: &mut Context<ScreenBar>) {
        self.on = false;
        self.show_level(window, cx);
    }

    fn show_level(&self, window: &mut Window, cx: &mut Context<ScreenBar>) {
        let level = if self.on { self.volume as f32 } else { 0.0 };
        self.slider
            .update(cx, |slider, cx| slider.set_value(level, window, cx));
    }

    pub(super) fn toggle(&mut self, window: &mut Window, cx: &mut Context<ScreenBar>) {
        self.on = !self.on;
        self.show_level(window, cx);
        cx.emit(BarEvent::Command(self.command(true)));
        cx.notify();
    }

    pub(super) fn render_volume(&self, cx: &mut Context<ScreenBar>) -> impl IntoElement {
        let level = relative(self.slider.read(cx).percentage().end);
        let fill = || {
            div()
                .absolute()
                .left_0()
                .top(px(8.0))
                .h(px(4.0))
                .rounded_full()
        };
        div()
            .flex_none()
            // The bar behind it moves the window when dragged; this drags the volume.
            .occlude()
            .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .ml(px(2.0))
            .mr(px(8.0))
            .child(
                Slider::new(&self.slider).w(px(72.0)).h(px(20.0)).child(
                    SliderTrack::new(&self.slider)
                        .relative()
                        .w_full()
                        .h(px(20.0))
                        .cursor_pointer()
                        .child(fill().right_0().bg(rgba(0xffffff29)))
                        // Under the thumb's left half, which the filled part starts after.
                        .children(self.on.then(|| fill().w(px(8.0)).bg(gpui::rgb(ICON))))
                        .child(
                            SliderIndicator::new(&self.slider)
                                .absolute()
                                .top_0()
                                .bottom_0()
                                .left(px(6.0))
                                .right(px(6.0))
                                .child(fill().w(level).bg(gpui::rgb(ICON)))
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
