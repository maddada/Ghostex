//! The reports that could not go out when they were sent: gxserver keeps them and sends them by itself
//! (CDXC:Feedback 2026-12-31 DECISION in server/src/feedback/outbox.rs). The pop-up says so right
//! after Send, and lists them at the top of its first page until their link was opened.

use super::state::{FeedbackStep, GpuiFeedbackModalWindow};
use crate::app::gx_store::gx_rpc;
use crate::app::window::native_modal_kit::*;
use gpui::{
    AnyElement, App, ClipboardItem, Context, InteractiveElement as _, IntoElement,
    ParentElement as _, StatefulInteractiveElement as _, Styled as _, Window, div, px, size,
};
use gpui_component::v_flex;
use serde_json::{Value, json};
use std::cell::Cell;
use std::rc::Rc;

const MAY_BE_POSTED: &str =
    "It may be on GitHub already, so please look there before you send it again.";
const MAY_BE_POSTED_AND_COPIED: &str = "It may be on GitHub already, so please look there before you send it again. Its text is on your clipboard.";
const WAITING_ENDPOINT: &str = "/api/feedbackWaiting";

pub(super) enum ReportState {
    Waiting,
    Sending,
    Sent { url: String },
    Refused,
}

/// The first page fills a window of a fixed height and its text box takes what is left. So the
/// window grows by what comes and goes on it: the list would squeeze that box flat, and an error
/// would stand below the edge, where nobody sees that something failed.
#[derive(Clone, Default)]
pub(super) struct ExtraRoom {
    list: Rc<Cell<f32>>,
    trouble: Rc<Cell<f32>>,
    /// The window's height without them.
    opened: Rc<Cell<Option<f32>>>,
    asked: Rc<Cell<Option<f32>>>,
}

#[derive(Clone, Copy)]
enum ExtraPart {
    List,
    Trouble,
}

impl ExtraRoom {
    /// `block` as one part of the page, with room made for it.
    fn around(&self, part: ExtraPart, block: impl IntoElement) -> AnyElement {
        let room = self.clone();
        div()
            .w_full()
            .flex_shrink_0()
            .on_children_prepainted(move |bounds, window, cx| {
                if let Some(block) = bounds.first() {
                    let height = f32::from(block.size.height) + MODAL_SECTION_GAP;
                    room.make(part, height, window, cx);
                }
            })
            .child(block)
            .into_any_element()
    }

    fn make(&self, part: ExtraPart, height: f32, window: &mut Window, cx: &mut App) {
        match part {
            ExtraPart::List => self.list.set(height),
            ExtraPart::Trouble => self.trouble.set(height),
        }
        let extra = self.list.get() + self.trouble.get();
        let opened = match self.opened.get() {
            Some(opened) => opened,
            None if extra == 0.0 => return,
            None => {
                let opened = f32::from(window.viewport_size().height).round();
                self.opened.set(Some(opened));
                opened
            }
        };
        let limit = modal_height_limit(window, cx).unwrap_or(f32::MAX);
        let height = (opened + extra).round().min(limit.max(opened));
        if self.asked.get().unwrap_or(opened) == height {
            return;
        }
        self.asked.set(Some(height));
        let handle = window.window_handle();
        let width = window.viewport_size().width;
        cx.defer(move |cx| {
            let _ = handle.update(cx, |_root, window, _cx| {
                window.resize(size(width, px(height)));
            });
        });
    }
}

pub(super) struct KeptReport {
    id: String,
    title: String,
    /// When it goes out, where it is, or why it can't go out.
    line: String,
    state: ReportState,
}

impl KeptReport {
    fn from_json(report: &Value) -> Option<Self> {
        let text = |key: &str| report[key].as_str().unwrap_or_default().to_string();
        let (state, line) = match report["status"].as_str()? {
            "waiting" => (ReportState::Waiting, text("why")),
            "sending" => (ReportState::Sending, "Being sent right now.".to_string()),
            "sent" => (
                ReportState::Sent {
                    url: text("issueUrl"),
                },
                format!(
                    "Sent. It is issue #{} on GitHub.",
                    report["issueNumber"].as_u64().unwrap_or_default()
                ),
            ),
            "refused" => (ReportState::Refused, text("why")),
            _ => return None,
        };
        Some(Self {
            id: text("id"),
            title: text("title"),
            line,
            state,
        })
    }
}

impl GpuiFeedbackModalWindow {
    pub(super) fn load_kept_reports(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            // A gxserver that doesn't answer has nothing to list; sending says what is wrong.
            let Ok(answer) = gx_rpc(None, WAITING_ENDPOINT, json!({})).await else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                this.kept = answer["reports"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(KeptReport::from_json)
                    .collect();
                cx.notify();
            });
        })
        .detach();
    }

    /// Cancel on the page after Send: the text is still here, so it goes back to the review.
    pub(super) fn cancel_sending(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let FeedbackStep::Waiting { id, .. } = &self.step else {
            return;
        };
        let id = id.clone();
        self.busy = true;
        self.error = None;
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            let result = gx_rpc(None, WAITING_ENDPOINT, json!({ "cancel": id })).await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.busy = false;
                match result {
                    // It went out while this page was open.
                    Ok(report) if report["status"] == "sent" => {
                        this.step = FeedbackStep::Sent {
                            number: report["issueNumber"].as_u64().unwrap_or_default(),
                            url: report["issueUrl"].as_str().unwrap_or_default().to_string(),
                        };
                        this.focus_handle.focus(window, cx);
                    }
                    Ok(report) => {
                        this.step = FeedbackStep::Review;
                        this.error =
                            (report["mayBePosted"] == true).then(|| MAY_BE_POSTED.to_string());
                        this.title_input
                            .update(cx, |input, cx| input.focus(window, cx));
                    }
                    Err(error) => this.error = Some(error.message),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Clears a sent report from the list.
    fn dismiss(&mut self, id: String, cx: &mut Context<Self>) {
        self.kept_notice = None;
        cx.spawn(async move |this, cx| {
            let _ = gx_rpc(None, WAITING_ENDPOINT, json!({ "dismiss": id })).await;
            let _ = this.update(cx, |this, cx| this.load_kept_reports(cx));
        })
        .detach();
    }

    /// Takes a report that was not sent out of the list, and leaves its text on the clipboard.
    fn take_back(&mut self, id: String, cx: &mut Context<Self>) {
        self.kept_notice = None;
        cx.spawn(async move |this, cx| {
            let result = gx_rpc(None, WAITING_ENDPOINT, json!({ "cancel": id })).await;
            let _ = this.update(cx, |this, cx| {
                match result {
                    // It went out just now, which the list shows, or its text could not be read any more.
                    Ok(report) if !report["body"].is_string() => {}
                    Ok(report) => {
                        let text = |key: &str| report[key].as_str().unwrap_or_default();
                        cx.write_to_clipboard(ClipboardItem::new_string(format!(
                            "{}\n\n{}",
                            text("title"),
                            text("body")
                        )));
                        this.kept_notice = Some(
                            if report["mayBePosted"] == true {
                                MAY_BE_POSTED_AND_COPIED
                            } else {
                                "It won't be sent. Its text is on your clipboard."
                            }
                            .to_string(),
                        );
                    }
                    Err(error) => this.kept_notice = Some(error.message),
                }
                this.load_kept_reports(cx);
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn render_kept_reports(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if self.kept.is_empty() && self.kept_notice.is_none() {
            self.extra_room.make(ExtraPart::List, 0.0, window, cx);
            return None;
        }
        let p = self.palette;
        let rows = self.kept.iter().enumerate().map(|(index, report)| {
            let id = report.id.clone();
            let control = match &report.state {
                ReportState::Sending => div().into_any_element(),
                ReportState::Waiting => modal_natural_action_button(
                    &p,
                    "feedback-kept-cancel",
                    "Cancel",
                    ModalButtonTone::Neutral,
                    move |this: &mut Self, _window, cx| this.take_back(id.clone(), cx),
                    cx,
                ),
                ReportState::Refused => modal_natural_action_button(
                    &p,
                    "feedback-kept-copy",
                    "Copy Text",
                    ModalButtonTone::Neutral,
                    move |this: &mut Self, _window, cx| this.take_back(id.clone(), cx),
                    cx,
                ),
                ReportState::Sent { url } => {
                    let url = url.clone();
                    modal_natural_action_button(
                        &p,
                        "feedback-kept-open",
                        "Open Issue",
                        ModalButtonTone::Primary,
                        move |this: &mut Self, _window, cx| {
                            crate::app::helpers::gpui_open_external_url(&url, cx);
                            this.dismiss(id.clone(), cx);
                        },
                        cx,
                    )
                }
            };
            modal_panel_row(
                &p,
                report.title.clone(),
                Some(report.line.clone()),
                div().flex_shrink_0().child(control).into_any_element(),
                index > 0,
            )
            .id(("feedback-kept", index))
        });
        let list = v_flex()
            .w_full()
            .gap(px(8.0))
            .child(modal_section_title(&p, "Reports you sent earlier"))
            .children((!self.kept.is_empty()).then(|| {
                modal_panel(&p).child(
                    div()
                        .id("feedback-kept-list")
                        .max_h(px(150.0))
                        .overflow_y_scroll()
                        .children(rows),
                )
            }))
            .children(
                self.kept_notice
                    .clone()
                    .map(|notice| modal_hint(&p, notice)),
            );
        Some(self.extra_room.around(ExtraPart::List, list))
    }

    /// What went wrong on the first page, and the way around it.
    pub(super) fn render_trouble(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let error = self
            .error
            .clone()
            .map(|error| modal_error(&self.palette, error));
        let offer = self.render_offline_offer(cx);
        if error.is_none() && offer.is_none() {
            self.extra_room.make(ExtraPart::Trouble, 0.0, window, cx);
            return None;
        }
        let trouble = v_flex()
            .w_full()
            .gap(px(MODAL_SECTION_GAP))
            .children(error)
            .children(offer);
        Some(self.extra_room.around(ExtraPart::Trouble, trouble))
    }

    pub(super) fn render_waiting(&self, message: &str) -> Vec<AnyElement> {
        let p = self.palette;
        let mut content = vec![modal_header(
            &p,
            "Your feedback is saved",
            Some(message.to_string()),
        )];
        content.extend(self.error.clone().map(|error| modal_error(&p, error)));
        content
    }
}
