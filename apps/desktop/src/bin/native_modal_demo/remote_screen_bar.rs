//! Preview of Remote screen's shared-screen bar (app/window/remote_screen/shared_bar.rs) across the
//! top of a window, over a plain work area. Stop sharing is printed. State `locked`: a remote screen
//! window with its "This computer is locked" strip above the screen. State `listening`: the viewer
//! has its sound on. States `mic` and `mic-muted`: the phone's microphone is live or muted. State
//! `agent`: only an agent uses the screen.
use super::remote_screen_shared_bar::{
    SharedBarColors, SharedBarState, locked_strip, shared_screen_bar,
};
use gpui::{
    App, AppContext as _, Context, Hsla, IntoElement, ParentElement as _, Render, Styled as _,
    Window, div, px, rgb,
};
use gpui_component::v_flex;

struct BarPreview {
    palette: super::ModalPalette,
    locked: bool,
    listening: bool,
    mic_active: bool,
    mic_muted: bool,
    agent: bool,
}

impl Render for BarPreview {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.palette;
        if self.locked {
            // The remote screen window: black, the strip, then the (dark) locked screen.
            return v_flex()
                .size_full()
                .bg(rgb(0x000000))
                .child(locked_strip())
                .child(
                    div()
                        .flex_1()
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_size(px(13.0))
                        .text_color(rgb(0x55585f))
                        .child("(the computer's lock screen)"),
                );
        }
        let text: Hsla = p.foreground.into();
        let mic_active = self.mic_active;
        let mic_muted = self.mic_muted;
        let on_toggle = (mic_active || mic_muted).then(|| {
            Box::new(|_: &gpui::ClickEvent, _: &mut Window, _: &mut App| {
                eprintln!("Toggle session mic mute");
            }) as Box<dyn Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static>
        });
        v_flex()
            .size_full()
            .bg(p.surface)
            .child(shared_screen_bar(
                SharedBarState {
                    viewer: (!self.agent).then_some("Pixel 9 Pro"),
                    other_viewers: 0,
                    scope_label: (!self.agent).then_some("Display 1"),
                    scope_is_window: false,
                    listening: self.listening,
                    mic_active,
                    mic_muted_for_session: mic_muted,
                },
                SharedBarColors {
                    text,
                    muted: p.muted.into(),
                    wash: text.opacity(0.06),
                },
                12.0,
                on_toggle,
                |_, _, _| eprintln!("Stop sharing"),
            ))
            .child(
                div()
                    .flex_1()
                    .p(px(24.0))
                    .text_size(px(13.0))
                    .text_color(p.muted)
                    .child("The work area continues underneath."),
            )
    }
}

pub(super) fn open(demo: &super::DemoEnv, cx: &mut App) {
    let palette = demo.palette;
    let locked = demo.state == "locked";
    let listening = demo.state == "listening" || demo.state == "mic" || demo.state == "mic-muted";
    let mic_active = demo.state == "mic";
    let mic_muted = demo.state == "mic-muted";
    let agent = demo.state == "agent";
    super::open_modal_window(
        1650.0,
        962.0,
        move |_, cx| {
            cx.new(|_| BarPreview {
                palette,
                locked,
                listening,
                mic_active,
                mic_muted,
                agent,
            })
        },
        cx,
    );
}
