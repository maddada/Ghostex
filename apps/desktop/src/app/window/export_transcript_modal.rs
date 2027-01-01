//! Native GPUI Export dialog: what goes in the chat's Markdown file, then the saved file.
//!
//! CDXC:TranscriptExport 2026-12-23 DECISION:
//! User (Q2393): "i don't need this handoff interface to be shown i think. we need to just call it export and put it bit hidden in the menus. to actually switch between machines or switch agents it's all done from the machine picker pill or the model picker ui". The dialog only saves the file. Supersedes Handoff / Export's two cards, its Continue with and its Destination (2026-09-15, 2026-10-31).
//!
//! CDXC:TranscriptExport 2026-09-15 DECISION:
//! User: the React app modals do not fill their GPUI child window and need a hand-tuned window height, so they are being rebuilt in GPUI one at a time, starting with this one. It measures its own first layout and sizes the window to it instead of trusting a constant.
//! SEE-ALSO: apps/desktop/src/app/window/native_modal_kit/ (shared chrome and controls), apps/desktop/src/app/export_transcript_modal_lifecycle.rs (open, close, commands), apps/mobile/app/src/chat/native/composer/ExportSheet.tsx (the phone's), apps/desktop/src/bin/native_modal_demo.rs (standalone preview).
use super::native_modal_kit::*;
use ghostex_gx_core::handoff_prefs::{
    HANDOFF_HISTORY_STOPS, HandoffHistory, HandoffInclude, HandoffPrefs, handoff_history_estimate,
    handoff_history_label, handoff_history_stop_index, handoff_include_summary, handoff_prefs_json,
    parse_handoff_prefs,
};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, Bounds, ClickEvent, Context, FocusHandle, FontWeight, InteractiveElement as _,
    IntoElement, KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent, ParentElement as _,
    Pixels, Render, StatefulInteractiveElement as _, Styled as _, Window, div, px, relative,
};
use gpui_component::{h_flex, v_flex};
use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

/// The React dialog opens on the Rename Session width (`APP_MODAL_HOST_EXPORT_TRANSCRIPT_RESULT_WINDOW_WIDTH`).
pub(crate) const EXPORT_TRANSCRIPT_MODAL_WIDTH: f32 = 570.0;
/// First-frame height only. The window is resized to the measured layout as soon as the first prepaint reports it.
pub(crate) const EXPORT_TRANSCRIPT_MODAL_INITIAL_HEIGHT: f32 = 520.0;

const ICON_CHECK_BUTTON: &str = "modals/export-transcript/check-button.svg";
const ICON_COPY: &str = "modals/export-transcript/copy.svg";
const ICON_FOLDER_SEARCH: &str = "modals/export-transcript/folder-search.svg";
const ICON_CIRCLE_CHECK: &str = "modals/export-transcript/circle-check-filled.svg";
const ICON_CHEVRON_RIGHT: &str = "titlebar/chevron-right.svg";

const TITLE: &str = "Export";
const DESCRIPTION: &str =
    "Ghostex writes this chat to a Markdown file in its exports folder. Pick what to include.";
const INCLUDE: &str = "Include";
const INCLUDE_NOTHING: &str = "Messages only";
const INCLUDE_ROWS: [(&str, &str); 4] = [
    (
        "Commands & output",
        "Terminal commands the agent ran, with the tail of their output.",
    ),
    ("File changes", "The patches the agent applied to files."),
    ("Reasoning", "The agent's own reasoning sections."),
    (
        "Final answers only",
        "Keep only your prompts and each turn's closing answer, omitting mid-turn chatter.",
    ),
];
const HISTORY: &str = "History";
const WHOLE_CONVERSATION: &str = "Whole conversation";
const WHOLE_CONVERSATION_DESCRIPTION: &str =
    "Off, the file keeps the last turns and lists what you asked before them.";
const SAVED_AS_MARKDOWN: &str = "Saved as Markdown";
const OPEN_FILE_LOCATION: &str = "Open Location";
const EXPORT_FAILED: &str = "The transcript export failed.";

/// The include-toggles; user and agent messages are never optional, so only the three optional
/// record families are here. All off until the user changes them
/// (`ghostex_gx_core::handoff_prefs`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct ExportTranscriptIncludeOptions {
    pub(crate) commands: bool,
    pub(crate) patches: bool,
    pub(crate) reasoning: bool,
    pub(crate) final_answer_only: bool,
}

/// What the dialog remembers between opens. A per-client UI preference, so repeat exports reopen
/// exactly as they were left without involving gxserver.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct ExportTranscriptModalPrefs {
    pub(crate) include: ExportTranscriptIncludeOptions,
    pub(crate) include_open: bool,
    pub(crate) history: HandoffHistory,
}

impl ExportTranscriptModalPrefs {
    fn from_saved(value: &serde_json::Value) -> Self {
        let saved = parse_handoff_prefs(value);
        Self {
            include: ExportTranscriptIncludeOptions {
                commands: saved.include.commands,
                patches: saved.include.patches,
                reasoning: saved.include.reasoning,
                final_answer_only: saved.include.final_answer_only,
            },
            include_open: saved.include_open,
            history: saved.history,
        }
    }

    fn to_saved(&self) -> serde_json::Value {
        handoff_prefs_json(&HandoffPrefs {
            include: HandoffInclude {
                commands: self.include.commands,
                patches: self.include.patches,
                reasoning: self.include.reasoning,
                final_answer_only: self.include.final_answer_only,
            },
            include_open: self.include_open,
            history: self.history,
        })
    }
}

pub(crate) fn load_export_transcript_modal_prefs(path: &Path) -> ExportTranscriptModalPrefs {
    let value = read_saved_prefs(path)
        .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
        .unwrap_or(serde_json::Value::Null);
    ExportTranscriptModalPrefs::from_saved(&value)
}

pub(crate) fn persist_export_transcript_modal_prefs(
    path: &Path,
    prefs: &ExportTranscriptModalPrefs,
) {
    write_saved_prefs(path, &prefs.to_saved().to_string());
}

#[cfg(not(ghostex_web))]
fn read_saved_prefs(path: &Path) -> Option<String> {
    std::fs::read_to_string(path).ok()
}

#[cfg(not(ghostex_web))]
fn write_saved_prefs(path: &Path, text: &str) {
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let _ = std::fs::write(path, text);
}

/// A page has no files of its own, so its dialog remembers in the browser's storage.
#[cfg(ghostex_web)]
fn read_saved_prefs(path: &Path) -> Option<String> {
    web_sys::window()?
        .local_storage()
        .ok()??
        .get_item(&path.to_string_lossy())
        .ok()?
}

#[cfg(ghostex_web)]
fn write_saved_prefs(path: &Path, text: &str) {
    if let Some(Ok(Some(storage))) = web_sys::window().map(|window| window.local_storage()) {
        let _ = storage.set_item(&path.to_string_lossy(), text);
    }
}

/// The dialog's lifecycle, owned by the host: choose what to include, watch
/// the daemon write the file, then show where it is. `Failed` keeps the
/// dialog open with the daemon's message and a way back to the export.
#[derive(Clone, Debug)]
pub(crate) enum ExportTranscriptStage {
    Options,
    Exporting,
    Done {
        can_reveal: bool,
        path: String,
        /// The other computer the file is on.
        computer: Option<String>,
    },
    Failed {
        message: String,
    },
}

/// The computer's count for the History hint (`/api/countSessionTranscriptTurns`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum ExportTranscriptTurnCount {
    Counted {
        turns: usize,
        whole_bytes: usize,
        /// Index `i` is the file's size with the last `i + 1` turns.
        last_turns_bytes: Vec<usize>,
    },
    /// That computer's Ghostex is from before the slider: its export would ignore `lastTurns`,
    /// so the dialog hides History rather than promise a cut it won't make.
    Unsupported,
    Failed,
}

/// What the dialog asks its host to do. The dialog removes its own window
/// before sending any command other than `RunExport`.
pub(crate) enum ExportTranscriptModalCommand {
    RunExport {
        include: ExportTranscriptIncludeOptions,
        /// History's last N turns; `None` is the whole conversation.
        last_turns: Option<usize>,
    },
    /// Count the conversation's turns under this Include, for History's hint; the host answers
    /// with [`GpuiExportTranscriptModalWindow::set_turn_count`].
    CountTurns(ExportTranscriptIncludeOptions),
    Cancel,
    Reveal,
    /// The exported file's path was just written to the clipboard; the host gives the copy feedback.
    PathCopied,
}

pub(crate) type ExportTranscriptModalHost = Rc<dyn Fn(ExportTranscriptModalCommand, &mut App)>;

pub(crate) struct ExportTranscriptModalConfig {
    pub(crate) palette: ModalPalette,
    pub(crate) prefs_path: Option<PathBuf>,
}

pub(crate) struct GpuiExportTranscriptModalWindow {
    host: ExportTranscriptModalHost,
    palette: ModalPalette,
    prefs_path: Option<PathBuf>,
    include: ExportTranscriptIncludeOptions,
    stage: ExportTranscriptStage,
    copied: bool,
    copied_generation: u64,
    include_open: bool,
    history: HandoffHistory,
    /// The last count and the Include it was made for; a count for another Include is stale.
    turn_count: Option<(ExportTranscriptIncludeOptions, ExportTranscriptTurnCount)>,
    /// The Include the host was last asked to count, so a repeat asks nothing.
    counted_include: Option<ExportTranscriptIncludeOptions>,
    slider_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    slider_dragging: bool,
    fit: ModalFit,
    focus_handle: FocusHandle,
    _click_away: Vec<gpui::Subscription>,
}

impl GpuiExportTranscriptModalWindow {
    pub(crate) fn new(
        config: ExportTranscriptModalConfig,
        host: ExportTranscriptModalHost,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let prefs = config
            .prefs_path
            .as_deref()
            .map(load_export_transcript_modal_prefs)
            .unwrap_or_default();
        let focus_handle = cx.focus_handle();
        focus_handle.focus(window, cx);
        let mut this = Self {
            host,
            palette: config.palette,
            prefs_path: config.prefs_path,
            include: prefs.include,
            stage: ExportTranscriptStage::Options,
            copied: false,
            copied_generation: 0,
            include_open: prefs.include_open,
            history: prefs.history,
            turn_count: None,
            counted_include: None,
            slider_bounds: Rc::new(Cell::new(None)),
            slider_dragging: false,
            fit: ModalFit::new(),
            focus_handle,
            _click_away: super::popup_dismissal::close_app_modal_on_click_away(window, cx),
        };
        this.ask_turn_count(cx);
        this
    }

    /// Asks the host to count the conversation under the current Include, once per Include.
    fn ask_turn_count(&mut self, cx: &mut Context<Self>) {
        if self.counted_include == Some(self.include) {
            return;
        }
        self.counted_include = Some(self.include);
        (self.host)(ExportTranscriptModalCommand::CountTurns(self.include), cx);
    }

    /// The host's answer to `CountTurns`.
    pub(crate) fn set_turn_count(
        &mut self,
        include: ExportTranscriptIncludeOptions,
        count: ExportTranscriptTurnCount,
        cx: &mut Context<Self>,
    ) {
        if include != self.include && count != ExportTranscriptTurnCount::Unsupported {
            return;
        }
        self.turn_count = Some((include, count));
        self.fit.refit();
        cx.notify();
    }

    /// Whether the computer can cut the file to the last turns.
    fn history_supported(&self) -> bool {
        !matches!(
            self.turn_count,
            Some((_, ExportTranscriptTurnCount::Unsupported))
        )
    }

    /// History's hint, once the computer has counted this Include.
    fn history_estimate(&self) -> Option<String> {
        match &self.turn_count {
            Some((
                include,
                ExportTranscriptTurnCount::Counted {
                    turns,
                    whole_bytes,
                    last_turns_bytes,
                },
            )) if *include == self.include => Some(handoff_history_estimate(
                &self.history,
                *turns,
                *whole_bytes,
                last_turns_bytes,
            )),
            _ => None,
        }
    }

    /// The store's answer to `RunExport` (gx_store/git/export_transcript.rs).
    pub(crate) fn receive_result(
        &mut self,
        ok: bool,
        path: Option<String>,
        can_reveal: bool,
        computer: Option<String>,
        error: Option<String>,
        cx: &mut Context<Self>,
    ) {
        match (ok, path) {
            (true, Some(path)) => {
                self.stage = ExportTranscriptStage::Done {
                    can_reveal,
                    path,
                    computer,
                };
            }
            _ => {
                self.stage = ExportTranscriptStage::Failed {
                    message: error
                        .map(|message| message.trim().to_string())
                        .filter(|message| !message.is_empty())
                        .unwrap_or_else(|| EXPORT_FAILED.to_string()),
                };
            }
        }
        self.fit.refit();
        cx.notify();
    }

    fn is_done(&self) -> bool {
        matches!(self.stage, ExportTranscriptStage::Done { .. })
    }

    fn is_exporting(&self) -> bool {
        matches!(self.stage, ExportTranscriptStage::Exporting)
    }

    fn controls_disabled(&self) -> bool {
        self.is_exporting() || self.is_done()
    }

    fn primary_label(&self) -> &'static str {
        match self.stage {
            ExportTranscriptStage::Exporting => "Exporting…",
            ExportTranscriptStage::Failed { .. } => "Try Again",
            _ => "Export",
        }
    }

    fn persist_prefs(&self) {
        if let Some(path) = &self.prefs_path {
            persist_export_transcript_modal_prefs(
                path,
                &ExportTranscriptModalPrefs {
                    include: self.include,
                    include_open: self.include_open,
                    history: self.history,
                },
            );
        }
    }

    fn toggle_include_open(&mut self, cx: &mut Context<Self>) {
        if self.controls_disabled() {
            return;
        }
        self.include_open = !self.include_open;
        self.persist_prefs();
        self.fit.refit();
        cx.notify();
    }

    fn toggle_include(&mut self, index: usize, cx: &mut Context<Self>) {
        if self.controls_disabled() {
            return;
        }
        match index {
            0 => self.include.commands = !self.include.commands,
            1 => self.include.patches = !self.include.patches,
            2 => self.include.reasoning = !self.include.reasoning,
            _ => self.include.final_answer_only = !self.include.final_answer_only,
        }
        self.persist_prefs();
        self.ask_turn_count(cx);
        cx.notify();
    }

    fn toggle_whole_conversation(&mut self, cx: &mut Context<Self>) {
        if self.controls_disabled() {
            return;
        }
        self.history.all = !self.history.all;
        self.persist_prefs();
        self.fit.refit();
        cx.notify();
    }

    /// Moves History's slider to the stop under `x`, a window position.
    fn slide_history_to(&mut self, x: Pixels, cx: &mut Context<Self>) {
        let Some(bounds) = self.slider_bounds.get() else {
            return;
        };
        let width = f32::from(bounds.size.width).max(1.0);
        let fraction = (f32::from(x - bounds.origin.x) / width).clamp(0.0, 1.0);
        let last = HANDOFF_HISTORY_STOPS.len() - 1;
        let index = (fraction * last as f32).round() as usize;
        let turns = HANDOFF_HISTORY_STOPS[index.min(last)];
        if turns != self.history.turns {
            self.history.turns = turns;
            cx.notify();
        }
    }

    fn end_history_slide(&mut self, cx: &mut Context<Self>) {
        if std::mem::take(&mut self.slider_dragging) {
            self.persist_prefs();
            cx.notify();
        }
    }

    fn run(&mut self, cx: &mut Context<Self>) {
        if self.controls_disabled() {
            return;
        }
        self.stage = ExportTranscriptStage::Exporting;
        cx.notify();
        (self.host)(
            ExportTranscriptModalCommand::RunExport {
                include: self.include,
                last_turns: self
                    .history_supported()
                    .then(|| self.history.last_turns())
                    .flatten(),
            },
            cx,
        );
    }

    fn copy_path(&mut self, cx: &mut Context<Self>) {
        let ExportTranscriptStage::Done { path, .. } = &self.stage else {
            return;
        };
        cx.write_to_clipboard(gpui::ClipboardItem::new_string(path.clone()));
        (self.host)(ExportTranscriptModalCommand::PathCopied, cx);
        self.copied = true;
        self.copied_generation = self.copied_generation.wrapping_add(1);
        let generation = self.copied_generation;
        cx.notify();
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(1_500))
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.copied_generation == generation {
                    this.copied = false;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn close_window_and_send(
        &mut self,
        command: ExportTranscriptModalCommand,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        window.remove_window();
        (self.host)(command, cx);
    }

    fn cancel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_window_and_send(ExportTranscriptModalCommand::Cancel, window, cx);
    }

    fn reveal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_window_and_send(ExportTranscriptModalCommand::Reveal, window, cx);
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event.keystroke.key.as_str() {
            "escape" => self.cancel(window, cx),
            "enter" => {
                if event.is_held {
                    return;
                }
                if self.is_done() {
                    self.copy_path(cx);
                } else {
                    self.run(cx);
                }
            }
            _ => return,
        }
        cx.stop_propagation();
    }

    /// CDXC:TranscriptExport 2026-10-31 DECISION:
    /// User: "The 'include' part needs to be collapsed by default". The heading says what is in the file, so a closed section hides nothing that matters.
    fn render_include(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let p = self.palette;
        let disabled = self.controls_disabled();
        let values = [
            self.include.commands,
            self.include.patches,
            self.include.reasoning,
            self.include.final_answer_only,
        ];
        let chosen: Vec<&str> = INCLUDE_ROWS
            .iter()
            .zip(values)
            .filter(|(_, on)| *on)
            .map(|((label, _), _)| *label)
            .collect();
        let include_text = if chosen.is_empty() {
            INCLUDE_NOTHING.to_string()
        } else {
            chosen.join(", ")
        };
        let summary = if self.history_supported() {
            handoff_include_summary(&self.history, &include_text)
        } else {
            include_text
        };
        let include_open = self.include_open;
        let mut elements = vec![
            h_flex()
                .id("export-transcript-include")
                .w_full()
                .min_h(px(MODAL_CONTROL_HEIGHT))
                .items_center()
                .gap(px(6.0))
                .when(!disabled, |this| {
                    this.cursor_pointer().on_click(cx.listener(
                        |this, _: &ClickEvent, _window, cx| {
                            this.toggle_include_open(cx);
                        },
                    ))
                })
                .child(
                    modal_icon(ICON_CHEVRON_RIGHT, 14.0, p.muted).with_transformation(
                        gpui::Transformation::rotate(gpui::percentage(if include_open {
                            0.25
                        } else {
                            0.0
                        })),
                    ),
                )
                .child(modal_section_title(&p, INCLUDE).flex_shrink_0())
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_right()
                        .child(modal_hint(&p, summary)),
                )
                .into_any_element(),
        ];
        if include_open && self.history_supported() {
            elements.push(self.render_history(cx));
        }
        if include_open {
            elements.push(
                modal_panel(&p)
                    .children(INCLUDE_ROWS.iter().enumerate().map(
                        |(index, (label, description))| {
                            modal_panel_row(
                                &p,
                                *label,
                                Some(*description),
                                modal_switch(&p, values[index], disabled),
                                index > 0,
                            )
                            .id(("export-transcript-toggle-row", index))
                            .switch_row_press(
                                switch_row_wash(p.foreground),
                                disabled,
                                bind_press(cx, move |this: &mut Self, _window, cx| {
                                    this.toggle_include(index, cx);
                                }),
                            )
                        },
                    ))
                    .into_any_element(),
            );
        }
        if let ExportTranscriptStage::Failed { message } = &self.stage {
            elements.push(modal_error(&p, message.clone()));
        }
        elements
    }

    /// CDXC:TranscriptExport 2026-11-03 DECISION:
    /// User (Q1150, Q1155, Q1156, Q1158): History sits inside Include: a "Whole conversation" switch, and while it is off a slider over the last 1 to 100 turns with its value on the label's line, and under them what the pick holds ("10 of 120 turns · about 9k tokens (the whole is 87k)"). The slider is drawn here rather than taken from GPUI Kit because this dialog also runs in the web build, which has no `gpui_base`.
    fn render_history(&self, cx: &mut Context<Self>) -> AnyElement {
        let p = self.palette;
        let disabled = self.controls_disabled();
        let whole = self.history.all;
        let mut panel = modal_panel(&p).child(
            modal_panel_row(
                &p,
                WHOLE_CONVERSATION,
                Some(WHOLE_CONVERSATION_DESCRIPTION),
                modal_switch(&p, whole, disabled),
                false,
            )
            .id("export-transcript-whole-conversation")
            .switch_row_press(
                switch_row_wash(p.foreground),
                disabled,
                bind_press(cx, |this: &mut Self, _window, cx| {
                    this.toggle_whole_conversation(cx);
                }),
            ),
        );
        let estimate = self.history_estimate();
        if !whole {
            panel = panel.child(
                v_flex()
                    .w_full()
                    .gap(px(6.0))
                    .px(px(12.0))
                    .py(px(9.0))
                    .border_t_1()
                    .border_color(hsla(p.hairline))
                    .child(
                        h_flex()
                            .w_full()
                            .justify_between()
                            .gap(px(12.0))
                            .text_size(px(13.0))
                            .line_height(px(18.57))
                            .child(div().font_weight(FontWeight::MEDIUM).child(HISTORY))
                            .child(
                                div()
                                    .text_color(hsla(p.muted))
                                    .child(handoff_history_label(&self.history)),
                            ),
                    )
                    .child(self.render_history_slider(disabled, cx))
                    .children(estimate.map(|estimate| modal_hint(&p, estimate))),
            );
        } else if let Some(estimate) = estimate {
            panel = panel.child(
                div()
                    .px(px(12.0))
                    .pb(px(9.0))
                    .child(modal_hint(&p, estimate)),
            );
        }
        panel.into_any_element()
    }

    /// A 4px track with a dot at each stop, filled up to a 16px thumb.
    fn render_history_slider(&self, disabled: bool, cx: &mut Context<Self>) -> AnyElement {
        let p = self.palette;
        let last = (HANDOFF_HISTORY_STOPS.len() - 1) as f32;
        let at = handoff_history_stop_index(self.history.turns) as f32 / last;
        let track = div()
            .id("export-transcript-history-slider")
            .relative()
            .w_full()
            .h(px(20.0))
            .when(disabled, |this| this.opacity(0.5))
            .child(
                div()
                    .absolute()
                    .top(px(8.0))
                    .left_0()
                    .w_full()
                    .h(px(4.0))
                    .rounded(px(2.0))
                    .bg(hsla(p.switch_off)),
            )
            .child(
                div()
                    .absolute()
                    .top(px(8.0))
                    .left_0()
                    .w(relative(at))
                    .h(px(4.0))
                    .rounded(px(2.0))
                    .bg(hsla(p.primary)),
            )
            .children((0..HANDOFF_HISTORY_STOPS.len()).map(|index| {
                let fraction = index as f32 / last;
                div()
                    .absolute()
                    .top(px(8.0))
                    .left(relative(fraction))
                    .ml(px(-2.0))
                    .size(px(4.0))
                    .rounded_full()
                    .bg(hsla(if fraction <= at {
                        p.primary_foreground
                    } else {
                        p.muted
                    }))
                    .opacity(0.6)
            }))
            .child(
                div()
                    .absolute()
                    .top(px(2.0))
                    .left(relative(at))
                    .ml(px(-8.0))
                    .size(px(16.0))
                    .rounded_full()
                    .border_2()
                    .border_color(hsla(p.primary))
                    .bg(hsla(p.background))
                    .shadow_sm(),
            )
            .when(!disabled, |this| {
                this.cursor_pointer()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, event: &MouseDownEvent, _window, cx| {
                            this.slider_dragging = true;
                            this.slide_history_to(event.position.x, cx);
                            cx.stop_propagation();
                        }),
                    )
                    .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, _window, cx| {
                        if !this.slider_dragging {
                            return;
                        }
                        if event.pressed_button != Some(MouseButton::Left) {
                            this.end_history_slide(cx);
                            return;
                        }
                        this.slide_history_to(event.position.x, cx);
                    }))
                    .on_mouse_up(
                        MouseButton::Left,
                        cx.listener(|this, _, _window, cx| this.end_history_slide(cx)),
                    )
                    .on_mouse_up_out(
                        MouseButton::Left,
                        cx.listener(|this, _, _window, cx| this.end_history_slide(cx)),
                    )
            });
        // Pad the ends so the thumb's half past each end stays inside the panel.
        h_flex()
            .w_full()
            .px(px(8.0))
            .on_children_prepainted(capture_child_bounds(self.slider_bounds.clone(), 0))
            .child(track)
            .into_any_element()
    }

    fn render_result(&self, cx: &mut Context<Self>) -> AnyElement {
        let p = self.palette;
        let (path, can_reveal) = match &self.stage {
            ExportTranscriptStage::Done {
                path, can_reveal, ..
            } => (path.clone(), *can_reveal),
            _ => (String::new(), false),
        };
        modal_panel(&p)
            .mt(px(4.0))
            .gap(px(10.0))
            .p(px(12.0))
            .child(
                h_flex()
                    .items_center()
                    .gap(px(8.0))
                    .text_size(px(13.0))
                    .line_height(px(18.57))
                    .font_weight(FontWeight::MEDIUM)
                    .child(modal_icon(ICON_CIRCLE_CHECK, 16.0, p.success))
                    .child(SAVED_AS_MARKDOWN),
            )
            .child(
                modal_raised_box(&p)
                    .flex()
                    .flex_row()
                    .w_full()
                    .items_center()
                    .gap(px(6.0))
                    .pt(px(8.0))
                    .pr(px(8.0))
                    .pb(px(8.0))
                    .pl(px(12.0))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .font_family(MODAL_MONO_FONT)
                            .text_size(px(12.0))
                            .line_height(px(17.4))
                            // A file on this computer opens in Files (CDXC:PathLinks 2026-11-08).
                            .child(if can_reveal {
                                path_link_text("export-transcript-saved-path", path)
                                    .into_any_element()
                            } else {
                                div()
                                    .child(crate::app::screenshot_mode::masked_string(path))
                                    .into_any_element()
                            }),
                    )
                    .when(can_reveal, |this| {
                        this.child(
                            modal_icon_button(
                                &p,
                                "export-transcript-reveal",
                                ICON_FOLDER_SEARCH,
                                15.0,
                                |this, window, cx| this.reveal(window, cx),
                                cx,
                            )
                            .tooltip(|window, cx| {
                                crate::app::screenshot_mode::tooltip(OPEN_FILE_LOCATION)
                                    .build(window, cx)
                            }),
                        )
                    }),
            )
            .into_any_element()
    }

    /// CDXC:TranscriptExport 2026-09-15 DECISION:
    /// User: the dialog is one page, not an options page followed by a result page: Export swaps the include-toggles for the saved path with Copy and Reveal. Reveal is omitted, not disabled, when the file lives on another machine.
    fn render_body(&self, cx: &mut Context<Self>) -> AnyElement {
        let body = v_flex().w_full().gap(px(10.0));
        if self.is_done() {
            body.child(self.render_result(cx))
        } else {
            body.children(self.render_include(cx))
        }
        .into_any_element()
    }

    fn render_footer(&self, cx: &mut Context<Self>) -> AnyElement {
        let p = self.palette;
        let show_result = self.is_done();
        let left = modal_action_button(
            &p,
            "export-transcript-cancel",
            if show_result { "Done" } else { "Cancel" },
            None,
            ModalButtonTone::Neutral,
            false,
            |this, window, cx| this.cancel(window, cx),
            cx,
        );
        let right = if show_result {
            let copied = self.copied;
            let computer = match &self.stage {
                ExportTranscriptStage::Done { computer, .. } => computer.as_deref(),
                _ => None,
            };
            let copy_label = ghostex_gx_core::copy_path::copy_path_row(computer);
            modal_action_button(
                &p,
                "export-transcript-copy",
                if copied { "Path Copied" } else { &copy_label },
                Some(
                    modal_icon(
                        if copied { ICON_CHECK_BUTTON } else { ICON_COPY },
                        15.0,
                        p.primary_button_text(),
                    )
                    .into_any_element(),
                ),
                ModalButtonTone::Primary,
                false,
                |this, _window, cx| this.copy_path(cx),
                cx,
            )
        } else {
            modal_action_button(
                &p,
                "export-transcript-primary",
                self.primary_label(),
                self.is_exporting()
                    .then(|| modal_spinner(p.primary_button_text())),
                ModalButtonTone::Primary,
                self.controls_disabled(),
                |this, _window, cx| this.run(cx),
                cx,
            )
        };
        modal_footer(vec![left, right])
    }
}

impl Render for GpuiExportTranscriptModalWindow {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.palette;
        let content = vec![
            modal_header(&p, TITLE, Some(DESCRIPTION)),
            self.render_body(cx),
        ];
        let footer = self.render_footer(cx);
        modal_shell(
            &p,
            "ghostex-gpui-export-transcript-modal",
            &self.focus_handle,
            &self.fit,
            Self::on_key_down,
            content,
            footer,
            None,
            cx,
        )
    }
}

impl ModalCornerClose for GpuiExportTranscriptModalWindow {
    fn close_from_corner(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.cancel(window, cx);
    }

    /// Only the result closes on a click away; the options and a running export stay.
    fn keeps_open_on_click_away(&self, _window: &Window, _cx: &App) -> bool {
        matches!(
            self.stage,
            ExportTranscriptStage::Options | ExportTranscriptStage::Exporting
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn prefs_from(text: &str) -> ExportTranscriptModalPrefs {
        ExportTranscriptModalPrefs::from_saved(&serde_json::from_str(text).unwrap())
    }

    #[test]
    fn include_starts_closed_and_off_even_with_the_old_dialogs_saved_switches() {
        let prefs = prefs_from(
            r#"{"mode":"handoff","includeCommands":true,"includePatches":true,"includeReasoning":false}"#,
        );
        assert_eq!(prefs.include, ExportTranscriptIncludeOptions::default());
        assert!(!prefs.include_open);
    }

    #[test]
    // Desktop only: the web build keeps these preferences in the page, not in a file (the GPUI web build runs this file's tests too).
    #[cfg(not(ghostex_web))]
    fn what_the_user_changes_round_trips_through_the_prefs_file() {
        let dir =
            std::env::temp_dir().join(format!("ghostex-export-modal-prefs-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("prefs.json");
        let prefs = ExportTranscriptModalPrefs {
            include: ExportTranscriptIncludeOptions {
                commands: true,
                patches: false,
                reasoning: true,
                final_answer_only: false,
            },
            include_open: true,
            history: HandoffHistory {
                all: false,
                turns: 50,
            },
        };
        persist_export_transcript_modal_prefs(&path, &prefs);
        assert_eq!(load_export_transcript_modal_prefs(&path), prefs);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
