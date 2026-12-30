use super::super::feedback_modal::{AttachedImages, TakesImages, github_username};
use super::super::native_modal_kit::*;
use gpui::{
    App, AppContext as _, Context, Entity, FocusHandle, KeyDownEvent, SharedString, Subscription,
    Window,
};
use gpui_component::input::{InputEvent, InputState, TextareaState};
use serde_json::Value;
use std::rc::Rc;

pub(crate) const DOWNGRADE_MODAL_WIDTH: f32 = 560.0;
pub(crate) const DOWNGRADE_MODAL_INITIAL_HEIGHT: f32 = 520.0;

/// What the window asks its host to do.
pub(crate) enum DowngradeCommand {
    Close,
    /// The report step's Back.
    BackToWhatsNew,
    Send(WrittenReport),
    /// Go on although the report could not be sent.
    SkipReport,
    LoadVersions,
    Start(String),
    /// Stop a downgrade that is still copying or downloading.
    Cancel,
    /// Open a terminal with that shown command for `version`, and close.
    RunInTerminal {
        id: String,
        version: String,
    },
}

pub(crate) type DowngradeHost = Rc<dyn Fn(DowngradeCommand, &mut App)>;

/// The report as it was written; its pictures are the `[{ name, dataBase64 }]` list.
pub(crate) struct WrittenReport {
    pub(crate) text: String,
    pub(crate) github: Option<String>,
    pub(crate) images: Vec<Value>,
    pub(crate) with_agent: bool,
}

/// One version of the list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct VersionRow {
    pub(crate) version: String,
    /// "The one before · 312 MB", or why it can't be picked.
    pub(crate) note: String,
    pub(crate) usable: bool,
    /// Ghostex can't install it here; its download page opens instead.
    pub(crate) opens_page: bool,
    /// It can't go on with the Native chats that run now, so they go to sleep first.
    pub(crate) native_chats_sleep: bool,
    /// It doesn't know that an account can keep its chats apart.
    pub(crate) mixes_accounts: bool,
}

/// The versions to go back to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Versions {
    Loading,
    Here(Vec<VersionRow>),
    Failed(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum StepState {
    Done,
    Now,
    Later,
}

/// One line of a downgrade under way.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct ProgressLine {
    pub(crate) state: StepState,
    pub(crate) text: String,
    /// 0 to 1, for a download whose size is known.
    pub(crate) part: Option<f32>,
}

/// What became of the report, as the version step says it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ReportNote {
    Sent,
    /// An agent adds to it.
    AgentAdds,
    /// It is kept and goes out later.
    Kept,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum DowngradeStep {
    Report {
        sending: bool,
    },
    /// The report didn't go out.
    NotSent {
        why: String,
        /// It was turned down as it is, so sending it again as it is changes nothing.
        refused: bool,
        /// It left this computer, but no answer came.
        unsure: bool,
    },
    Version(Option<ReportNote>),
    Going {
        to: String,
        lines: Vec<ProgressLine>,
        can_cancel: bool,
    },
    /// The package manager installs it: the command to run.
    Command {
        to: String,
        command: String,
        run_in_terminal: Option<String>,
        copied: bool,
        /// Run in terminal was pressed; the terminal opens once the Native chats sleep.
        starting: bool,
    },
    Failed {
        to: String,
        why: String,
        /// It can be tried again from here.
        again: bool,
    },
    /// The first start after a downgrade.
    Arrived {
        from: String,
    },
}

pub(crate) struct DowngradeModalConfig {
    pub(crate) palette: ModalPalette,
    /// The version that runs.
    pub(crate) current: String,
    pub(crate) step: DowngradeStep,
    /// Back goes to What's New, from where it was opened.
    pub(crate) from_whats_new: bool,
    /// The GitHub username the last report named.
    pub(crate) github: String,
    /// What Ghostex adds to the report.
    pub(crate) added: Vec<String>,
    /// The user's words as they become public (downgrade_report::cleaned).
    pub(crate) cleaned: Rc<dyn Fn(&str) -> String>,
    /// Chats go on while Ghostex is replaced.
    pub(crate) chats_go_on: bool,
}

pub(crate) struct DowngradeModalWindow {
    pub(super) host: DowngradeHost,
    pub(super) config: DowngradeModalConfig,
    pub(super) step: DowngradeStep,
    pub(super) message_input: Entity<TextareaState>,
    pub(super) message: String,
    pub(super) github_input: Entity<InputState>,
    pub(super) github: String,
    pub(super) attached: AttachedImages,
    pub(super) with_agent: bool,
    pub(super) shows_sent: bool,
    pub(super) versions: Versions,
    pub(super) picked: Option<String>,
    /// Native chats in the middle of an answer right now.
    pub(super) working: usize,
    /// An account here keeps its chats apart.
    pub(super) account_apart: bool,
    /// A database here was damaged before the copy, so its copy is too.
    pub(super) damaged_copy: bool,
    pub(super) fit: ModalFit,
    pub(super) focus_handle: FocusHandle,
    _subscriptions: Vec<Subscription>,
}

impl TakesImages for DowngradeModalWindow {
    fn attached(&self) -> &AttachedImages {
        &self.attached
    }

    fn attached_mut(&mut self) -> &mut AttachedImages {
        &mut self.attached
    }

    fn writing(&self) -> bool {
        self.step == DowngradeStep::Report { sending: false }
    }

    fn images_palette(&self) -> ModalPalette {
        self.config.palette
    }
}

impl DowngradeModalWindow {
    pub(crate) fn new(
        config: DowngradeModalConfig,
        host: DowngradeHost,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let message_input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .placeholder(ghostex_i18n::tr("What happened, and what did you expect?"))
        });
        let github = config.github.clone();
        let github_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(ghostex_i18n::tr("name or @name"))
                .default_value(github.clone())
        });
        let subscriptions = vec![
            cx.subscribe_in(
                &message_input,
                window,
                |this: &mut Self, input, event: &InputEvent, _, cx| {
                    if matches!(event, InputEvent::Change) {
                        this.message = input.read(cx).value().to_string();
                        cx.notify();
                    }
                },
            ),
            cx.subscribe_in(
                &github_input,
                window,
                |this: &mut Self, input, event: &InputEvent, _, cx| {
                    if matches!(event, InputEvent::Change) {
                        this.github = input.read(cx).value().to_string();
                        cx.notify();
                    }
                },
            ),
        ];
        let focus_handle = cx.focus_handle();
        let step = config.step.clone();
        if matches!(step, DowngradeStep::Report { .. }) {
            message_input.update(cx, |input, cx| input.focus(window, cx));
        } else {
            focus_handle.focus(window, cx);
        }
        let modal = Self {
            host,
            config,
            step,
            message_input,
            message: String::new(),
            github_input,
            github,
            attached: AttachedImages::default(),
            with_agent: true,
            shows_sent: false,
            versions: Versions::Loading,
            picked: None,
            working: 0,
            account_apart: false,
            damaged_copy: false,
            fit: ModalFit::any_blocks(),
            focus_handle,
            _subscriptions: subscriptions,
        };
        if matches!(modal.step, DowngradeStep::Version(_)) {
            modal.ask(DowngradeCommand::LoadVersions, cx);
        }
        modal
    }

    pub(super) fn ask(&self, command: DowngradeCommand, cx: &mut App) {
        (self.host)(command, cx);
    }

    /// Shows another step, the window as high as it needs.
    pub(crate) fn show(&mut self, step: DowngradeStep, cx: &mut Context<Self>) {
        let versions_wanted = matches!(step, DowngradeStep::Version(_))
            && !matches!(self.versions, Versions::Here(_));
        self.step = step;
        self.fit.refit();
        if versions_wanted {
            self.versions = Versions::Loading;
            self.ask(DowngradeCommand::LoadVersions, cx);
        }
        cx.notify();
    }

    /// The report's line changed while the versions are shown.
    pub(crate) fn set_note(&mut self, note: ReportNote, cx: &mut Context<Self>) {
        if let DowngradeStep::Version(shown) = &mut self.step {
            *shown = Some(note);
            self.fit.refit();
            cx.notify();
        }
    }

    /// How far a downgrade is, in the window's same place.
    pub(crate) fn set_progress(&mut self, step: DowngradeStep, cx: &mut Context<Self>) {
        if self.step != step && matches!(self.step, DowngradeStep::Going { .. }) {
            self.step = step;
            cx.notify();
        }
    }

    /// The versions came, with the one to pick at first.
    pub(crate) fn set_versions(
        &mut self,
        versions: Versions,
        first: Option<String>,
        cx: &mut Context<Self>,
    ) {
        self.versions = versions;
        let still_there = self.picked.take().filter(|picked| self.usable(picked));
        self.picked = still_there.or(first.filter(|first| self.usable(first)));
        self.fit.refit();
        cx.notify();
    }

    /// Whether the number of working Native chats is on screen or could be.
    pub(crate) fn shows_versions(&self) -> bool {
        matches!(self.step, DowngradeStep::Version(_))
    }

    pub(crate) fn set_working(&mut self, working: usize, cx: &mut Context<Self>) {
        if self.working != working {
            self.working = working;
            self.fit.refit();
            cx.notify();
        }
    }

    pub(crate) fn set_damaged_copy(&mut self, damaged: bool, cx: &mut Context<Self>) {
        self.damaged_copy = damaged;
        self.fit.refit();
        cx.notify();
    }

    pub(crate) fn set_account_apart(&mut self, cx: &mut Context<Self>) {
        self.account_apart = true;
        self.fit.refit();
        cx.notify();
    }

    fn usable(&self, version: &str) -> bool {
        self.row(version).is_some_and(|row| row.usable)
    }

    pub(super) fn row(&self, version: &str) -> Option<&VersionRow> {
        match &self.versions {
            Versions::Here(rows) => rows.iter().find(|row| row.version == version),
            _ => None,
        }
    }

    pub(super) fn pick(&mut self, version: String, cx: &mut Context<Self>) {
        if self.usable(&version) {
            self.picked = Some(version);
            cx.notify();
        }
    }

    pub(super) fn can_send(&self) -> bool {
        self.writing()
            && self.attached.pending == 0
            && !self.message.trim().is_empty()
            && github_username(&self.github).is_ok()
    }

    pub(super) fn send_report(&mut self, cx: &mut Context<Self>) {
        if !self.can_send() {
            return;
        }
        self.step = DowngradeStep::Report { sending: true };
        let github = github_username(&self.github).ok().flatten();
        let github = github.map(str::to_string);
        let (text, with_agent) = (self.message.trim().to_string(), self.with_agent);
        let images = self.attached.encoded(cx);
        let host = self.host.clone();
        cx.spawn(async move |_, cx| {
            let images = images.await;
            cx.update(|cx| {
                let report = WrittenReport {
                    text,
                    github,
                    images,
                    with_agent,
                };
                host(DowngradeCommand::Send(report), cx)
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn start(&mut self, cx: &mut Context<Self>) {
        let picked = self.picked.clone().filter(|picked| self.usable(picked));
        if let (DowngradeStep::Version(_), Some(version)) = (&self.step, picked) {
            self.ask(DowngradeCommand::Start(version), cx);
        }
    }

    pub(super) fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match &self.step {
            // It is being sent, or Ghostex is about to restart: nothing to leave here.
            DowngradeStep::Report { sending: true }
            | DowngradeStep::Going {
                can_cancel: false, ..
            } => return,
            DowngradeStep::Going { .. } => self.ask(DowngradeCommand::Cancel, cx),
            _ => {}
        }
        window.remove_window();
        self.ask(DowngradeCommand::Close, cx);
    }

    pub(super) fn on_key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if event.keystroke.key.as_str() == "escape" {
            self.close(window, cx);
            cx.stop_propagation();
        }
    }

    pub(super) fn tr(&self, text: &str, version: &str) -> SharedString {
        ghostex_i18n::tr_args(text, &[("version", version)]).into()
    }

    /// For the preview: the report filled in, and "What's sent" open.
    #[allow(dead_code)]
    pub(crate) fn fill_in(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.message = text.to_string();
        self.shows_sent = true;
        let text = text.to_string();
        self.message_input
            .update(cx, |input, cx| input.set_value(text, window, cx));
        cx.notify();
    }
}

impl ModalCornerClose for DowngradeModalWindow {
    fn close_from_corner(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close(window, cx);
    }

    fn shows_corner_close(&self, _cx: &App) -> bool {
        !matches!(
            self.step,
            DowngradeStep::Report { sending: true }
                | DowngradeStep::Going {
                    can_cancel: false,
                    ..
                }
        )
    }
}
