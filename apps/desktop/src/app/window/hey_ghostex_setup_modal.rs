//! The dialog that turns Hey Ghostex on: it hears the user say the name three times, asks macOS for
//! the screen, and says how to use it. It draws [`HeyGhostexSetupStep`] and reports presses.
//!
//! CDXC:HeyGhostex 2026-12-24 DECISION: The user approved Hey Ghostex on its Live page (Q2472 "Build it"), which promised that setup has them say the name three times, so the listener knows their voice.
//! SEE-ALSO: apps/desktop/src/app/hey_ghostex/setup.rs (the host).

use super::native_modal_kit::*;
use gpui::{
    AnyElement, App, Context, FocusHandle, FontWeight, IntoElement, KeyDownEvent,
    ParentElement as _, Render, Styled as _, Window, div, px, svg,
};
use gpui_component::{h_flex, v_flex};
use std::rc::Rc;

pub(crate) const HEY_GHOSTEX_SETUP_MODAL_WIDTH: f32 = 440.0;
/// First-frame height only; the window is resized to the measured layout on the first prepaint.
pub(crate) const HEY_GHOSTEX_SETUP_MODAL_INITIAL_HEIGHT: f32 = 320.0;

const ICON_LOCK: &str = "titlebar/lock.svg";
const ICON_FORGET: &str = "titlebar/trash.svg";
const ICON_MICROPHONE: &str = "titlebar/microphone.svg";
const ICON_DONE: &str = "titlebar/circle-check.svg";
const TRY_SIZE: f32 = 52.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum HeyGhostexSetupCommand {
    SetUpHex,
    /// Look at the microphone again.
    TryMicrophone,
    OpenMicrophoneSettings,
    /// Ghostex's own microphone picker.
    ChooseMicrophone,
    AllowScreen,
    /// Go on without pictures of the screen.
    SkipScreen,
    Close,
}

pub(crate) type HeyGhostexSetupHost = Rc<dyn Fn(HeyGhostexSetupCommand, &mut App)>;

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum HeyGhostexSetupStep {
    NeedsHex,
    /// The microphone can't be used; `settings` names the button that opens the place to allow it.
    MicrophoneOff {
        sentence: String,
        settings: Option<&'static str>,
    },
    /// It may be used, but doesn't work.
    MicrophoneFails {
        sentence: String,
    },
    /// `heard` of `of` times so far.
    Say {
        heard: usize,
        of: usize,
        hint: Option<String>,
    },
    /// macOS lets no app see the screen before the user allows it.
    Screen,
    Ready,
}

pub(crate) struct GpuiHeyGhostexSetupModalWindow {
    host: HeyGhostexSetupHost,
    palette: ModalPalette,
    step: HeyGhostexSetupStep,
    fit: ModalFit,
    focus_handle: FocusHandle,
    /// The footer's buttons, left to right.
    buttons: [FocusHandle; 2],
}

type Button = (&'static str, &'static str, HeyGhostexSetupCommand);

impl GpuiHeyGhostexSetupModalWindow {
    pub(crate) fn new(
        step: HeyGhostexSetupStep,
        palette: ModalPalette,
        host: HeyGhostexSetupHost,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus_handle = cx.focus_handle();
        focus_handle.focus(window, cx);
        Self {
            host,
            palette,
            step,
            fit: ModalFit::any_blocks(),
            focus_handle,
            buttons: std::array::from_fn(|index| {
                cx.focus_handle()
                    .tab_index(index as isize + 1)
                    .tab_stop(true)
            }),
        }
    }

    pub(crate) fn set_step(&mut self, step: HeyGhostexSetupStep, cx: &mut Context<Self>) {
        if self.step == step {
            return;
        }
        // Each step has its own height, and the hint adds a line.
        self.fit.refit();
        self.step = step;
        cx.notify();
    }

    fn send(
        &mut self,
        command: HeyGhostexSetupCommand,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if matches!(
            command,
            HeyGhostexSetupCommand::Close
                | HeyGhostexSetupCommand::SetUpHex
                | HeyGhostexSetupCommand::ChooseMicrophone
        ) {
            window.remove_window();
        }
        (self.host)(command, cx);
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event.keystroke.key.as_str() {
            "escape" => self.send(HeyGhostexSetupCommand::Close, window, cx),
            // A focused button takes Enter itself.
            "enter" if self.focus_handle.is_focused(window) => {
                if let (_, Some((_, _, command))) = self.footer() {
                    self.send(command, window, cx);
                }
            }
            _ => return,
        }
        cx.stop_propagation();
    }

    /// The quiet button and the filled one.
    fn footer(&self) -> (Option<Button>, Option<Button>) {
        use HeyGhostexSetupCommand as C;
        let not_now = Some(("hey-ghostex-setup-not-now", "Not now", C::Close));
        match &self.step {
            HeyGhostexSetupStep::NeedsHex => (
                not_now,
                Some(("hey-ghostex-setup-hex", "Set up Hex", C::SetUpHex)),
            ),
            HeyGhostexSetupStep::MicrophoneOff {
                settings: Some(label),
                ..
            } => (
                not_now,
                Some((
                    "hey-ghostex-setup-settings",
                    *label,
                    C::OpenMicrophoneSettings,
                )),
            ),
            HeyGhostexSetupStep::MicrophoneOff { settings: None, .. } => (
                not_now,
                Some(("hey-ghostex-setup-again", "Try again", C::TryMicrophone)),
            ),
            HeyGhostexSetupStep::MicrophoneFails { .. } => (
                not_now,
                Some((
                    "hey-ghostex-setup-choose",
                    "Choose a microphone",
                    C::ChooseMicrophone,
                )),
            ),
            HeyGhostexSetupStep::Say { .. } => (not_now, None),
            HeyGhostexSetupStep::Screen => (
                Some(("hey-ghostex-setup-skip", "Skip", C::SkipScreen)),
                Some(("hey-ghostex-setup-screen", "Allow", C::AllowScreen)),
            ),
            HeyGhostexSetupStep::Ready => {
                (None, Some(("hey-ghostex-setup-done", "Done", C::Close)))
            }
        }
    }

    fn words(&self) -> (&'static str, String) {
        match &self.step {
            HeyGhostexSetupStep::NeedsHex => (
                "Hey Ghostex needs Hex",
                "Hex is the free app that writes down what you say. Set it up first, then turn this on again.".into(),
            ),
            HeyGhostexSetupStep::MicrophoneOff { sentence, .. }
            | HeyGhostexSetupStep::MicrophoneFails { sentence } => {
                ("Ghostex can't hear you", sentence.clone())
            }
            HeyGhostexSetupStep::Say { of, .. } => (
                "Say \u{201c}Hey Ghostex\u{201d}",
                format!("Say it {} times, the way you would later. This is how it learns your voice.", count(*of)),
            ),
            HeyGhostexSetupStep::Screen => (
                "Let Ghostex see your screen",
                "Then you can point at things while you talk, and it sends a picture of them. Your computer asks for Screen Recording.".into(),
            ),
            HeyGhostexSetupStep::Ready => (
                "Hey Ghostex is on",
                match super::settings_modal::tabs::hey_ghostex_shortcut::label() {
                    Some(keys) => format!("In any app, say \u{201c}Hey Ghostex\u{201d}, talk, press A to point at what you mean with an arrow, and end with \u{201c}over\u{201d} or just stop talking. To type instead, press {keys}. Click it in Settings to pick other keys."),
                    None => "In any app, say \u{201c}Hey Ghostex\u{201d}, talk, press A to point at what you mean with an arrow, and end with \u{201c}over\u{201d} or just stop talking.".into(),
                },
            ),
        }
    }

    fn render_header(&self) -> AnyElement {
        let (title, text) = self.words();
        v_flex()
            .w_full()
            .min_w_0()
            .gap(px(4.0))
            .child(
                div()
                    .text_size(px(UI_TEXT_TITLE))
                    .line_height(px(20.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(ghostex_i18n::tr(title).to_string()),
            )
            .child(
                div()
                    .text_size(px(UI_TEXT_BODY))
                    .line_height(px(19.0))
                    .text_color(hsla(self.palette.muted))
                    .child(text),
            )
            .into_any_element()
    }

    /// One microphone for each time, checked once it was heard.
    fn render_tries(&self, heard: usize, of: usize, hint: Option<&str>) -> AnyElement {
        let p = &self.palette;
        let tries = (0..of).map(|index| {
            let done = index < heard;
            div()
                .size(px(TRY_SIZE))
                .flex()
                .items_center()
                .justify_center()
                .rounded_full()
                .border_1()
                .border_color(hsla(if index == heard {
                    p.foreground
                } else {
                    p.hairline
                }))
                .child(
                    svg()
                        .path(if done { ICON_DONE } else { ICON_MICROPHONE })
                        .size(px(22.0))
                        .text_color(hsla(if done || index == heard {
                            p.foreground
                        } else {
                            p.muted
                        })),
                )
        });
        v_flex()
            .w_full()
            .items_center()
            .gap(px(12.0))
            .py(px(8.0))
            .child(h_flex().gap(px(18.0)).children(tries))
            .children(hint.map(|hint| {
                div()
                    .text_size(px(UI_TEXT_SMALL))
                    .line_height(px(17.0))
                    .text_color(hsla(p.muted))
                    .child(hint.to_string())
            }))
            .into_any_element()
    }

    fn fact(&self, icon: &'static str, text: &'static str) -> AnyElement {
        let p = &self.palette;
        h_flex()
            .w_full()
            .items_start()
            .gap(px(11.0))
            .child(
                svg()
                    .path(icon)
                    .size(px(16.0))
                    .mt(px(1.5))
                    .flex_shrink_0()
                    .text_color(hsla(p.muted)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_size(px(UI_TEXT_BODY))
                    .line_height(px(19.0))
                    .child(ghostex_i18n::tr(text).to_string()),
            )
            .into_any_element()
    }

    fn render_footer(&self, cx: &mut Context<Self>) -> AnyElement {
        let p = &self.palette;
        let (quiet, filled) = self.footer();
        let tones = [
            (quiet, ModalButtonTone::Neutral),
            (filled, ModalButtonTone::Primary),
        ];
        let buttons: Vec<AnyElement> = tones
            .into_iter()
            .zip(&self.buttons)
            .filter_map(|((button, tone), focus)| {
                let (id, label, command) = button?;
                Some(modal_focusable_action_button(
                    p,
                    id,
                    label,
                    tone,
                    focus,
                    true,
                    true,
                    move |this: &mut Self, window, cx| this.send(command, window, cx),
                    cx,
                ))
            })
            .collect();
        h_flex()
            .w_full()
            .h(px(MODAL_FOOTER_BUTTON_HEIGHT))
            .items_center()
            .gap(px(8.0))
            .child(div().flex_1())
            .children(buttons)
            .into_any_element()
    }
}

fn count(of: usize) -> &'static str {
    match of {
        1 => "one",
        2 => "two",
        _ => "three",
    }
}

impl Render for GpuiHeyGhostexSetupModalWindow {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.palette;
        let mut blocks = vec![self.render_header()];
        if let HeyGhostexSetupStep::Say { heard, of, hint } = &self.step {
            blocks.push(self.render_tries(*heard, *of, hint.as_deref()));
            blocks.push(
                v_flex()
                    .w_full()
                    .gap(px(10.0))
                    .child(self.fact(
                        ICON_LOCK,
                        "Your microphone stays on, and only this computer listens.",
                    ))
                    .child(self.fact(
                        ICON_FORGET,
                        "What it hears is thrown away until you say the name.",
                    ))
                    .into_any_element(),
            );
        }
        let footer = self.render_footer(cx);
        modal_shell(
            &p,
            "ghostex-gpui-hey-ghostex-setup-modal",
            &self.focus_handle,
            &self.fit,
            Self::on_key_down,
            blocks,
            footer,
            None,
            cx,
        )
    }
}

impl ModalCornerClose for GpuiHeyGhostexSetupModalWindow {
    fn close_from_corner(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.send(HeyGhostexSetupCommand::Close, window, cx);
    }
}
