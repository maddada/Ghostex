//! The dialog that sets up dictation with Hex: what Hex is and Install, the download with its
//! progress, the microphone question, a try and "Dictation is ready", with a state for everything
//! that can go wrong. It draws [`HexSetupContent`] and reports presses; the setup itself is
//! gxserver's (server/src/managed_tools/hex_setup/).
//!
//! CDXC:Dictate 2026-12-24 DECISION: The user approved this dialog (Q2459 "Build it") after "I had to click Install Hex, then it took me to settings and didn't do anything. It should automatically start the download or install or something ... Maybe even show a dialog that explains what Hex is and why we are installing it": Install does everything, with no website, no trip to Settings and no prompt of Ghostex's own (Q2460 "Install is enough").
//! SEE-ALSO: apps/desktop/src/app/hex_setup.rs (open, follow, answers),
//! apps/desktop/src/bin/native_modal_demo/hex_setup.rs (preview).

use super::native_modal_kit::*;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, Context, FocusHandle, FontWeight, InteractiveElement as _, IntoElement,
    KeyDownEvent, ParentElement as _, Render, StatefulInteractiveElement as _, Styled as _, Window,
    div, px, relative, svg,
};
use gpui_component::{h_flex, v_flex};
use std::rc::Rc;

pub(crate) const HEX_SETUP_MODAL_WIDTH: f32 = 440.0;
/// First-frame height only; the window is resized to the measured layout on the first prepaint.
pub(crate) const HEX_SETUP_MODAL_INITIAL_HEIGHT: f32 = 340.0;
/// The try-it microphone, and the room its ring grows in at the loudest voice.
const MICROPHONE_BUTTON: f32 = 56.0;
const MICROPHONE_AREA: f32 = 88.0;

const HEX_ICON: &str = "modals/hex-setup/hex.webp";
const ICON_LOCK: &str = "titlebar/lock.svg";
const ICON_DOWNLOAD: &str = "titlebar/download.svg";
const ICON_MICROPHONE: &str = "titlebar/microphone.svg";
const ICON_STOP: &str = "titlebar/player-stop.svg";
const ICON_DONE: &str = "titlebar/circle-check.svg";
const ICON_WAITING: &str = "titlebar/circle.svg";

const TRY_SENTENCE: &str = "Hello Ghostex, this is my first dictation.";

/// What a press asks the host to do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum HexSetupCommand {
    /// Install, Continue or Try again: start the setup or carry on.
    Install,
    /// Add it: carry on and let the system ask for the password that adds the missing parts.
    AddParts,
    /// Stop the setup, keep what was downloaded and close.
    Cancel,
    /// Close; the setup carries on.
    Hide,
    /// Delete what a stopped setup kept and close.
    RemoveSaved,
    /// Copy the command that adds the missing parts.
    CopyCommand,
    OpenSite,
    ToggleMicrophone,
    OpenMicrophoneSettings,
    /// Settings, to pick OpenAI or xAI where Hex can't run.
    ChooseProvider,
    DictationSettings,
    SkipTry,
    Close,
}

pub(crate) type HexSetupHost = Rc<dyn Fn(HexSetupCommand, &mut App)>;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum HexSetupPart {
    #[default]
    Waiting,
    Running,
    Done,
}

/// A download's row.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct HexSetupDownload {
    pub(crate) part: HexSetupPart,
    pub(crate) bytes: u64,
    pub(crate) total: u64,
}

/// The setup's three rows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct HexSetupProgress {
    pub(crate) app: HexSetupDownload,
    pub(crate) check: HexSetupPart,
    pub(crate) model: HexSetupDownload,
}

impl HexSetupProgress {
    fn left(&self) -> u64 {
        [self.app, self.model]
            .iter()
            .map(|part| part.total.saturating_sub(part.bytes))
            .sum()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum HexSetupTry {
    Idle,
    Recording,
    Transcribing,
}

/// Why the setup stopped (gxserver's `failure`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct HexSetupFailure {
    pub(crate) code: String,
    pub(crate) message: String,
    /// The exact reason, behind Details.
    pub(crate) detail: Option<String>,
    pub(crate) parts: Vec<String>,
    /// The command that adds `parts`, when that computer can't ask for a password itself.
    pub(crate) command: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum HexSetupStep {
    /// What Hex is, and Install. `bytes` is `None` until gxserver said how much it downloads.
    Intro {
        bytes: Option<u64>,
        asks_microphone: bool,
    },
    Working(HexSetupProgress),
    /// The network is gone; the setup carries on by itself once it is back.
    Offline(HexSetupProgress),
    /// Stopped halfway, or Hex is there without its speech model. `saved` offers to delete what
    /// was kept.
    Unfinished {
        progress: HexSetupProgress,
        saved: bool,
    },
    Failed(HexSetupFailure),
    /// The system's own microphone question is up.
    Microphone,
    /// The system refused the microphone; `sentence` says where to allow it, `settings` names the
    /// button that opens that place.
    MicrophoneOff {
        sentence: String,
        settings: Option<&'static str>,
    },
    Try {
        state: HexSetupTry,
        /// The microphone's level now, 0 to 1.
        level: f32,
        heard: String,
        note: Option<String>,
    },
    /// `words` is what the try heard, `hotkey` the Dictate hotkey with how it is used.
    Ready {
        words: Option<String>,
        hotkey: Option<String>,
    },
}

/// What the dialog shows; the host sends a new one whenever something changes.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct HexSetupContent {
    pub(crate) step: HexSetupStep,
    /// The other computer Hex is set up on; `None` for this one.
    pub(crate) computer: Option<String>,
}

pub(crate) struct GpuiHexSetupModalWindow {
    host: HexSetupHost,
    palette: ModalPalette,
    content: HexSetupContent,
    details_shown: bool,
    fit: ModalFit,
    focus_handle: FocusHandle,
    /// The footer's buttons, left to right.
    buttons: [FocusHandle; 3],
}

struct FooterButton {
    id: &'static str,
    label: &'static str,
    command: Option<HexSetupCommand>,
    primary: bool,
}

/// A byte count in the megabytes a download page shows.
fn megabytes(bytes: u64) -> u64 {
    (bytes + 500_000) / 1_000_000
}

/// The downloads line's size, rounded to ten so it reads as the estimate it is.
fn about_megabytes(bytes: u64) -> u64 {
    (megabytes(bytes) + 5) / 10 * 10
}

fn failure_title(failure: &HexSetupFailure) -> &'static str {
    match failure.code.as_str() {
        "unsupported" => "Hex doesn't run on this computer",
        "unverified" => "That wasn't the official Hex",
        "missingParts" if failure.parts.len() > 1 => "Hex needs a few more system parts",
        "missingParts" => "Hex needs one more system part",
        "disk" => "Not enough free space",
        "model" => "The speech model didn't download",
        "open" => "Hex didn't open",
        _ => "Hex couldn't be installed",
    }
}

fn listed(parts: &[String]) -> String {
    match parts {
        [] => "a part Hex needs".to_string(),
        [one] => one.clone(),
        [first @ .., last] => format!("{} and {last}", first.join(", ")),
    }
}

impl GpuiHexSetupModalWindow {
    pub(crate) fn new(
        content: HexSetupContent,
        palette: ModalPalette,
        host: HexSetupHost,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus_handle = cx.focus_handle();
        focus_handle.focus(window, cx);
        Self {
            host,
            palette,
            content,
            details_shown: false,
            fit: ModalFit::any_blocks(),
            focus_handle,
            buttons: std::array::from_fn(|index| {
                cx.focus_handle()
                    .tab_index(index as isize + 1)
                    .tab_stop(true)
            }),
        }
    }

    pub(crate) fn set_content(&mut self, content: HexSetupContent, cx: &mut Context<Self>) {
        if self.content == content {
            return;
        }
        // Each step has its own height; a step that only moves on keeps its window.
        if std::mem::discriminant(&self.content.step) != std::mem::discriminant(&content.step) {
            self.fit.refit();
            self.details_shown = false;
        }
        self.content = content;
        cx.notify();
    }

    /// The preview binary opens Details without a click.
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn show_details(&mut self, cx: &mut Context<Self>) {
        self.details_shown = true;
        self.fit.refit();
        cx.notify();
    }

    fn send(&mut self, command: HexSetupCommand, window: &mut Window, cx: &mut Context<Self>) {
        if matches!(
            command,
            HexSetupCommand::Cancel
                | HexSetupCommand::Hide
                | HexSetupCommand::RemoveSaved
                | HexSetupCommand::ChooseProvider
                | HexSetupCommand::DictationSettings
                | HexSetupCommand::Close
        ) {
            window.remove_window();
        }
        (self.host)(command, cx);
    }

    /// Escape and the corner's X: a running setup carries on, as with Hide.
    fn dismiss(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let command = match self.content.step {
            HexSetupStep::Working(_) | HexSetupStep::Offline(_) => HexSetupCommand::Hide,
            _ => HexSetupCommand::Close,
        };
        self.send(command, window, cx);
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event.keystroke.key.as_str() {
            "escape" => self.dismiss(window, cx),
            // A focused button takes Enter itself.
            "enter" if self.focus_handle.is_focused(window) => {
                let Some(command) = self
                    .footer_buttons()
                    .into_iter()
                    .find(|button| button.primary)
                    .and_then(|button| button.command)
                else {
                    return;
                };
                self.send(command, window, cx);
            }
            _ => return,
        }
        cx.stop_propagation();
    }

    fn footer_buttons(&self) -> Vec<FooterButton> {
        let button = |id, label, command| FooterButton {
            id,
            label,
            command: Some(command),
            primary: false,
        };
        let primary = |id, label, command| FooterButton {
            id,
            label,
            command: Some(command),
            primary: true,
        };
        use HexSetupCommand as C;
        match &self.content.step {
            HexSetupStep::Intro { .. } => vec![
                button("hex-setup-not-now", "Not now", C::Close),
                primary("hex-setup-install", "Install", C::Install),
            ],
            HexSetupStep::Working(_) => vec![
                button("hex-setup-cancel", "Cancel", C::Cancel),
                primary("hex-setup-hide", "Hide", C::Hide),
            ],
            HexSetupStep::Offline(_) => vec![
                button("hex-setup-cancel", "Cancel", C::Cancel),
                primary("hex-setup-again", "Try again", C::Install),
            ],
            HexSetupStep::Unfinished { saved, .. } => vec![
                if *saved {
                    button("hex-setup-forget", "Remove what's saved", C::RemoveSaved)
                } else {
                    button("hex-setup-not-now", "Not now", C::Close)
                },
                primary("hex-setup-continue", "Continue", C::Install),
            ],
            HexSetupStep::Failed(failure) if failure.code == "unsupported" => vec![
                button("hex-setup-not-now", "Not now", C::Close),
                primary(
                    "hex-setup-provider",
                    "Choose OpenAI or xAI",
                    C::ChooseProvider,
                ),
            ],
            HexSetupStep::Failed(failure) if failure.code == "missingParts" => {
                if failure.command.is_some() {
                    vec![
                        button("hex-setup-copy", "Copy command", C::CopyCommand),
                        primary("hex-setup-again", "Try again", C::Install),
                    ]
                } else {
                    vec![
                        button("hex-setup-cancel", "Cancel", C::Close),
                        primary(
                            "hex-setup-parts",
                            if failure.parts.len() > 1 {
                                "Add them"
                            } else {
                                "Add it"
                            },
                            C::AddParts,
                        ),
                    ]
                }
            }
            HexSetupStep::Failed(failure) => {
                let mut buttons = Vec::new();
                if failure.detail.is_some() {
                    buttons.push(FooterButton {
                        id: "hex-setup-details",
                        label: if self.details_shown {
                            "Hide details"
                        } else {
                            "Details"
                        },
                        command: None,
                        primary: false,
                    });
                }
                buttons.push(button("hex-setup-close", "Close", C::Close));
                buttons.push(primary("hex-setup-again", "Try again", C::Install));
                buttons
            }
            HexSetupStep::Microphone => {
                vec![button("hex-setup-not-now", "Not now", C::Close)]
            }
            HexSetupStep::MicrophoneOff { settings, .. } => vec![
                button("hex-setup-not-now", "Not now", C::Close),
                match settings {
                    Some(label) => primary("hex-setup-settings", label, C::OpenMicrophoneSettings),
                    None => primary("hex-setup-again", "Try again", C::ToggleMicrophone),
                },
            ],
            HexSetupStep::Try { .. } => vec![button("hex-setup-skip", "Skip", C::SkipTry)],
            HexSetupStep::Ready { .. } => vec![primary("hex-setup-done", "Done", C::Close)],
        }
    }

    fn title_and_text(&self) -> (&'static str, String) {
        match &self.content.step {
            HexSetupStep::Intro { .. } => (
                "Set up dictation with Hex",
                "Hex is a free app that turns what you say into text. The microphone in your chats uses it.".into(),
            ),
            HexSetupStep::Working(_) => (
                "Setting up dictation",
                "You can hide this and keep working. It carries on.".into(),
            ),
            HexSetupStep::Offline(_) => (
                "You're offline",
                "Hex needs the internet once, to download. This carries on by itself when you're back.".into(),
            ),
            HexSetupStep::Unfinished { progress, .. } => {
                let left = megabytes(progress.left());
                let text = if progress.app.part != HexSetupPart::Done {
                    format!(
                        "{} MB is saved, so {left} MB is left.",
                        megabytes(progress.app.bytes)
                    )
                } else if progress.model.bytes > 0 {
                    format!(
                        "You stopped at the speech model. {} MB is saved, so {left} MB is left.",
                        megabytes(progress.model.bytes)
                    )
                } else {
                    format!("Hex is installed. Only its speech model is missing, {left} MB.")
                };
                ("Finish setting up dictation", text)
            }
            HexSetupStep::Failed(failure) => {
                let text = match failure.code.as_str() {
                    "missingParts" => {
                        let parts = listed(&failure.parts);
                        if failure.command.is_some() {
                            format!("Your Linux doesn't have {parts}. Run this in a terminal, then try again.")
                        } else if failure.parts.len() > 1 {
                            format!("Your Linux doesn't have {parts}. Your computer asks for your password to add them.")
                        } else {
                            format!("Your Linux doesn't have {parts}. Your computer asks for your password to add it.")
                        }
                    }
                    "unsupported" => format!(
                        "{} You can dictate with your own OpenAI or xAI key instead.",
                        failure.message
                    ),
                    _ => failure.message.clone(),
                };
                (failure_title(failure), text)
            }
            HexSetupStep::Microphone => (
                "One question from your computer",
                "Press Allow, so the microphone button can hear you.".into(),
            ),
            HexSetupStep::MicrophoneOff { sentence, .. } => {
                ("The microphone is off for Ghostex", sentence.clone())
            }
            HexSetupStep::Try { .. } => (
                "Try it now",
                format!("Press the microphone and say: \u{201c}{TRY_SENTENCE}\u{201d}"),
            ),
            HexSetupStep::Ready { hotkey, .. } => (
                "Dictation is ready",
                match (&self.content.computer, hotkey) {
                    (Some(computer), _) => {
                        format!("{computer} turns what you say into text now.")
                    }
                    (None, Some(hotkey)) => {
                        format!("Press the microphone in any chat, or {hotkey}, and talk.")
                    }
                    (None, None) => "Press the microphone in any chat, and talk.".into(),
                },
            ),
        }
    }

    fn render_header(&self) -> AnyElement {
        let p = &self.palette;
        let (title, text) = self.title_and_text();
        let words = v_flex()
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
                    .text_color(hsla(p.muted))
                    .child(crate::app::screenshot_mode::masked_string(text)),
            );
        if !matches!(self.content.step, HexSetupStep::Intro { .. }) {
            return words.w_full().into_any_element();
        }
        h_flex()
            .w_full()
            .items_start()
            .gap(px(14.0))
            .child(
                gpui::img(HEX_ICON)
                    .size(px(48.0))
                    .rounded(px(11.0))
                    .flex_shrink_0(),
            )
            .child(words.flex_1())
            .into_any_element()
    }

    /// One line of what Install does: an icon, what, and the small print.
    fn fact(&self, icon: &'static str, title: String, small: &'static str) -> AnyElement {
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
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .text_size(px(UI_TEXT_BODY))
                            .line_height(px(19.0))
                            .font_weight(FontWeight::MEDIUM)
                            .child(crate::app::screenshot_mode::masked_string(title)),
                    )
                    .child(
                        div()
                            .text_size(px(UI_TEXT_SMALL))
                            .line_height(px(17.0))
                            .text_color(hsla(p.muted))
                            .child(ghostex_i18n::tr(small).to_string()),
                    ),
            )
            .into_any_element()
    }

    fn render_facts(&self, bytes: Option<u64>, asks_microphone: bool) -> AnyElement {
        let place = self.content.computer.as_deref().unwrap_or("this computer");
        v_flex()
            .w_full()
            .gap(px(12.0))
            .child(self.fact(
                ICON_LOCK,
                format!("Your voice stays on {place}"),
                "It works without internet once it's set up.",
            ))
            .child(self.fact(
                ICON_DOWNLOAD,
                match bytes {
                    Some(bytes) => format!("Downloads {} MB, once", about_megabytes(bytes)),
                    None => "Downloads once".to_string(),
                },
                "Usually 1 to 3 minutes. You can keep working.",
            ))
            .when(asks_microphone, |this| {
                this.child(self.fact(
                    ICON_MICROPHONE,
                    "Asks for the microphone".to_string(),
                    "Your computer asks you, near the end.",
                ))
            })
            .into_any_element()
    }

    fn part_icon(&self, part: HexSetupPart) -> AnyElement {
        let p = &self.palette;
        let (icon, color) = match part {
            HexSetupPart::Running => return modal_spinner(p.foreground),
            HexSetupPart::Done => (ICON_DONE, p.foreground),
            HexSetupPart::Waiting => (ICON_WAITING, p.muted),
        };
        svg()
            .path(icon)
            .size(px(15.0))
            .text_color(hsla(color))
            .into_any_element()
    }

    fn progress_row(
        &self,
        part: HexSetupPart,
        label: &'static str,
        download: Option<HexSetupDownload>,
    ) -> AnyElement {
        let p = &self.palette;
        let size = download.map(|download| {
            let total = megabytes(download.total);
            // A stopped or offline download keeps its place too.
            if part != HexSetupPart::Done && download.bytes > 0 {
                format!("{} of {total} MB", megabytes(download.bytes))
            } else {
                format!("{total} MB")
            }
        });
        let bar = download
            .filter(|download| part != HexSetupPart::Done && download.bytes > 0)
            .map(|download| (download.bytes as f32 / download.total.max(1) as f32).min(1.0));
        v_flex()
            .w_full()
            .gap(px(7.0))
            .child(
                h_flex()
                    .w_full()
                    .items_center()
                    .gap(px(10.0))
                    .text_size(px(UI_TEXT_BODY))
                    .line_height(px(19.0))
                    .child(
                        div()
                            .size(px(16.0))
                            .flex()
                            .flex_shrink_0()
                            .items_center()
                            .justify_center()
                            .child(self.part_icon(part)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .when(part == HexSetupPart::Waiting, |this| {
                                this.text_color(hsla(p.muted))
                            })
                            .child(ghostex_i18n::tr(label).to_string()),
                    )
                    .children(size.map(|size| {
                        div()
                            .text_size(px(UI_TEXT_SMALL))
                            .text_color(hsla(p.muted))
                            .child(size)
                    })),
            )
            .children(bar.map(|share| {
                div().pl(px(26.0)).w_full().child(
                    div()
                        .w_full()
                        .h(px(4.0))
                        .rounded_full()
                        .bg(hsla(p.raised))
                        .child(
                            div()
                                .h_full()
                                .w(relative(share))
                                .rounded_full()
                                .bg(hsla(p.foreground)),
                        ),
                )
            }))
            .into_any_element()
    }

    fn render_progress(&self, progress: &HexSetupProgress, resting: bool) -> AnyElement {
        // A stopped or offline setup has nothing turning.
        let rest = |part| match part {
            HexSetupPart::Running if resting => HexSetupPart::Waiting,
            part => part,
        };
        let checked = progress.check == HexSetupPart::Done;
        v_flex()
            .w_full()
            .gap(px(12.0))
            .child(self.progress_row(rest(progress.app.part), "Hex", Some(progress.app)))
            .when(!resting, |this| {
                this.child(self.progress_row(
                    progress.check,
                    if checked {
                        "Signed by Hex's maker"
                    } else {
                        "Check that it's the official one"
                    },
                    None,
                ))
            })
            .child(self.progress_row(
                rest(progress.model.part),
                "Speech model",
                Some(progress.model),
            ))
            .into_any_element()
    }

    /// The box the try's words land in.
    fn words_box(&self, words: Option<String>) -> AnyElement {
        let p = &self.palette;
        let empty = words.is_none();
        modal_raised_box(p)
            .w_full()
            .min_h(px(42.0))
            .px(px(12.0))
            .py(px(11.0))
            .text_size(px(UI_TEXT_BODY))
            .line_height(px(20.0))
            .when(empty, |this| this.text_color(hsla(p.muted)))
            .child(match words {
                Some(words) => crate::app::screenshot_mode::masked_string(words),
                None => ghostex_i18n::tr("Your words appear here").to_string(),
            })
            .into_any_element()
    }

    fn render_try(
        &self,
        state: HexSetupTry,
        level: f32,
        heard: &str,
        note: Option<&str>,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let p = &self.palette;
        let recording = state == HexSetupTry::Recording;
        let fills = p.primary_button_fills();
        let ink = p.primary_button_text();
        // The ring breathes with the voice, so the user sees that it hears them.
        let halo = if recording {
            4.0 + level.clamp(0.0, 1.0) * 12.0
        } else {
            0.0
        };
        let halo_inset = (MICROPHONE_AREA - MICROPHONE_BUTTON) / 2.0 - halo;
        let button = div()
            .id("hex-setup-microphone")
            .role(gpui::Role::Button)
            .aria_label(if recording {
                "Stop and transcribe"
            } else {
                "Start dictating"
            })
            .size(px(MICROPHONE_BUTTON))
            .flex()
            .items_center()
            .justify_center()
            .rounded_full()
            .bg(hsla(fills.rest))
            .map(|this| {
                if state == HexSetupTry::Transcribing {
                    this.child(modal_spinner(ink))
                } else {
                    this.cursor_pointer()
                        .hover(move |this| this.bg(hsla(fills.hover)))
                        .active(move |this| this.bg(hsla(fills.pressed)))
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.send(HexSetupCommand::ToggleMicrophone, window, cx)
                        }))
                        .child(
                            svg()
                                .path(if recording {
                                    ICON_STOP
                                } else {
                                    ICON_MICROPHONE
                                })
                                .size(px(22.0))
                                .text_color(hsla(ink)),
                        )
                }
            });
        let words = (!heard.trim().is_empty()).then(|| heard.trim().to_string());
        let hint = match (state, note) {
            (HexSetupTry::Idle, Some(note)) => Some(note.to_string()),
            (HexSetupTry::Recording, _) => {
                Some(ghostex_i18n::tr("Press it again when you're done.").to_string())
            }
            _ => None,
        };
        let mut blocks = vec![
            div()
                .w_full()
                .flex()
                .justify_center()
                .child(
                    div()
                        .relative()
                        .size(px(MICROPHONE_AREA))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(
                            div()
                                .absolute()
                                .top(px(halo_inset))
                                .left(px(halo_inset))
                                .size(px(MICROPHONE_AREA - halo_inset * 2.0))
                                .rounded_full()
                                .bg(hsla(p.foreground).opacity(0.14)),
                        )
                        .child(button),
                )
                .into_any_element(),
            self.words_box(words),
        ];
        if let Some(hint) = hint {
            blocks.push(modal_hint(p, hint).into_any_element());
        }
        blocks
    }

    /// The command that adds the missing parts, or the failure's exact reason.
    fn mono_box(&self, id: &'static str, text: String) -> AnyElement {
        let p = &self.palette;
        modal_raised_box(p)
            .id(id)
            .w_full()
            .max_h(px(150.0))
            .overflow_y_scroll()
            .px(px(12.0))
            .py(px(10.0))
            .text_size(px(UI_TEXT_SMALL))
            .line_height(px(18.0))
            .text_color(hsla(p.muted))
            .child(crate::app::screenshot_mode::masked_string(text))
            .into_any_element()
    }

    /// A plain link on the footer's left.
    fn footer_link(
        &self,
        id: &'static str,
        label: &'static str,
        command: HexSetupCommand,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = &self.palette;
        div()
            .id(id)
            .role(gpui::Role::Link)
            .aria_label(label)
            .flex_shrink_0()
            .cursor_pointer()
            .text_size(px(UI_TEXT_BODY))
            .line_height(px(20.0))
            .text_color(hsla(p.muted))
            .hover(|this| this.underline())
            .on_click(cx.listener(move |this, _, window, cx| this.send(command, window, cx)))
            .child(ghostex_i18n::tr(label).to_string())
            .into_any_element()
    }

    fn render_footer(&self, cx: &mut Context<Self>) -> AnyElement {
        let p = &self.palette;
        let link = match &self.content.step {
            HexSetupStep::Intro { .. } => Some(self.footer_link(
                "hex-setup-site",
                "About Hex ↗",
                HexSetupCommand::OpenSite,
                cx,
            )),
            HexSetupStep::Ready { .. } if self.content.computer.is_none() => {
                Some(self.footer_link(
                    "hex-setup-dictation-settings",
                    "Dictation settings",
                    HexSetupCommand::DictationSettings,
                    cx,
                ))
            }
            _ => None,
        };
        let buttons: Vec<AnyElement> = self
            .footer_buttons()
            .into_iter()
            .zip(&self.buttons)
            .map(|(button, focus)| {
                modal_focusable_action_button(
                    p,
                    button.id,
                    button.label,
                    if button.primary {
                        ModalButtonTone::Primary
                    } else {
                        ModalButtonTone::Neutral
                    },
                    focus,
                    true,
                    true,
                    move |this: &mut Self, window, cx| match button.command {
                        Some(command) => this.send(command, window, cx),
                        None => {
                            this.details_shown = !this.details_shown;
                            this.fit.refit();
                            cx.notify();
                        }
                    },
                    cx,
                )
            })
            .collect();
        h_flex()
            .w_full()
            .h(px(MODAL_FOOTER_BUTTON_HEIGHT))
            .items_center()
            .gap(px(8.0))
            .children(link)
            .child(div().flex_1())
            .children(buttons)
            .into_any_element()
    }
}

impl Render for GpuiHexSetupModalWindow {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.palette;
        let mut blocks = vec![self.render_header()];
        match self.content.step.clone() {
            HexSetupStep::Intro {
                bytes,
                asks_microphone,
            } => blocks.push(self.render_facts(bytes, asks_microphone)),
            HexSetupStep::Working(progress) => blocks.push(self.render_progress(&progress, false)),
            HexSetupStep::Offline(progress) | HexSetupStep::Unfinished { progress, .. } => {
                blocks.push(self.render_progress(&progress, true))
            }
            HexSetupStep::Failed(failure) => {
                if let Some(command) = failure.command {
                    blocks.push(self.mono_box("hex-setup-command", command));
                }
                if let Some(detail) = failure.detail.filter(|_| self.details_shown) {
                    blocks.push(self.mono_box("hex-setup-detail", detail));
                }
            }
            HexSetupStep::Microphone | HexSetupStep::MicrophoneOff { .. } => {}
            HexSetupStep::Try {
                state,
                level,
                heard,
                note,
            } => blocks.extend(self.render_try(state, level, &heard, note.as_deref(), cx)),
            HexSetupStep::Ready { words, .. } => {
                if words.is_some() {
                    blocks.push(self.words_box(words));
                }
            }
        }
        let footer = self.render_footer(cx);
        modal_shell(
            &p,
            "ghostex-gpui-hex-setup-modal",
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

impl ModalCornerClose for GpuiHexSetupModalWindow {
    fn close_from_corner(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.dismiss(window, cx);
    }
}
