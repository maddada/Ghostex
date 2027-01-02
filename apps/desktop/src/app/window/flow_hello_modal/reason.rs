//! "Something keeps me on Classic": the page of "Say hello to Ghostex Flow" where someone writes why,
//! and sends it. What sends it is the host's (app/flow_hello/reason.rs).

use super::super::native_modal_kit::*;
use super::window::{GpuiFlowHelloModalWindow, Page};
use gpui::{
    AnyElement, App, AppContext as _, Context, Div, Entity, FocusHandle, Focusable as _,
    FontWeight, IntoElement as _, ParentElement as _, SharedString, Styled as _, Subscription,
    Task, Window, div, px,
};
use gpui_component::input::{
    Enter, Escape, IndentInline, InputEvent, OutdentInline, TextareaState,
};
use gpui_component::v_flex;
use std::rc::Rc;
use std::sync::Mutex;

/// What was written and not sent yet, so closing the window loses nothing while Ghostex runs.
static UNSENT: Mutex<String> = Mutex::new(String::new());

fn unsent() -> std::sync::MutexGuard<'static, String> {
    UNSENT
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// What became of the words.
pub(crate) enum SentReason {
    /// The issue they are.
    Posted { number: u64, url: String },
    /// They can't go out now: gxserver keeps them and sends them by itself
    /// (server/src/feedback/outbox.rs). Says when.
    Kept(String),
}

/// Where the words go.
pub(crate) struct ReasonPost {
    /// Files them, or answers why it could not.
    pub(crate) send: Rc<dyn Fn(String, &mut App) -> Task<Result<SentReason, String>>>,
    /// Opens a filled-in issue in the browser, and answers what to say then.
    pub(crate) in_browser: Rc<dyn Fn(&str, &mut App) -> &'static str>,
    pub(crate) open_issue: Rc<dyn Fn(&str, &mut App)>,
}

pub(super) struct Reason {
    input: Entity<TextareaState>,
    text: String,
    sending: bool,
    failed: Option<String>,
    /// Said once the browser has it.
    notice: Option<&'static str>,
    sent: Option<SentReason>,
    _changes: Subscription,
}

impl Reason {
    fn can_send(&self) -> bool {
        !self.sending && !self.text.trim().is_empty()
    }
}

impl GpuiFlowHelloModalWindow {
    pub(super) fn open_reason(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.reason.is_none() {
            let text = unsent().clone();
            let input = cx.new(|cx| {
                TextareaState::new(window, cx)
                    .placeholder(tr_text(
                        "What do you miss in Flow, or what does it do worse?",
                    ))
                    .default_value(text.clone())
            });
            let changes = cx.subscribe_in(
                &input,
                window,
                |this: &mut Self, input, event: &InputEvent, _, cx| {
                    if matches!(event, InputEvent::Change)
                        && let Some(reason) = &mut this.reason
                    {
                        reason.text = input.read(cx).value().to_string();
                        unsent().clone_from(&reason.text);
                        cx.notify();
                    }
                },
            );
            self.reason = Some(Reason {
                input,
                text,
                sending: false,
                failed: None,
                notice: None,
                sent: None,
                _changes: changes,
            });
        }
        self.page = Page::Reason;
        if let Some(reason) = &self.reason {
            reason.input.update(cx, |input, cx| input.focus(window, cx));
        }
        cx.notify();
    }

    fn back_to_film(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.page = Page::Film;
        self.focus_handle.focus(window, cx);
        cx.notify();
    }

    fn send_reason(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(reason), Some(post)) = (&mut self.reason, &self.config.post) else {
            return;
        };
        if !reason.can_send() {
            return;
        }
        reason.sending = true;
        reason.failed = None;
        reason.notice = None;
        let sending = (post.send)(reason.text.trim().to_string(), cx);
        // Send takes no keys meanwhile, so the window does.
        self.focus_handle.focus(window, cx);
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            let answer = sending.await;
            // Also when the window was closed meanwhile.
            if answer.is_ok() {
                unsent().clear();
            }
            let _ = this.update_in(cx, |this, window, cx| {
                let Some(reason) = &mut this.reason else {
                    return;
                };
                reason.sending = false;
                match answer {
                    Ok(sent) => {
                        reason.sent = Some(sent);
                        // The field is gone, so the window takes the keys.
                        this.focus_handle.focus(window, cx);
                    }
                    Err(why) => {
                        reason.failed = Some(why);
                        if this.page == Page::Reason {
                            reason.input.update(cx, |input, cx| input.focus(window, cx));
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn reason_in_browser(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // Its button goes.
        self.focus_handle.focus(window, cx);
        if let (Some(reason), Some(post)) = (&mut self.reason, &self.config.post) {
            reason.notice = Some((post.in_browser)(reason.text.trim(), cx));
            cx.notify();
        }
    }

    /// Escape goes back to the picture, and from what was sent it closes.
    pub(super) fn leave_reason(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.reason_sent() {
            self.close(window, cx);
        } else {
            self.back_to_film(window, cx);
        }
    }

    fn reason_sent(&self) -> bool {
        self.reason
            .as_ref()
            .is_some_and(|reason| reason.sent.is_some())
    }

    /// What the Tab key goes through on this page, in the order it stands there.
    fn stops(&self, cx: &App) -> Vec<FocusHandle> {
        let Some(reason) = &self.reason else {
            return Vec::new();
        };
        let [browser, back, send] = &self.button_focus;
        if reason.sent.is_some() {
            return vec![back.clone(), send.clone()];
        }
        let mut stops = Vec::new();
        if !reason.sending {
            stops.push(reason.input.focus_handle(cx));
        }
        if reason.failed.is_some() && reason.notice.is_none() {
            stops.push(browser.clone());
        }
        stops.push(back.clone());
        if reason.can_send() {
            stops.push(send.clone());
        }
        stops
    }

    pub(super) fn go_to_stop(&self, backwards: bool, window: &mut Window, cx: &mut App) {
        let stops = self.stops(cx);
        let last = stops.len().saturating_sub(1);
        let here = stops.iter().position(|stop| stop.is_focused(window));
        let next = match (here, backwards) {
            (Some(0) | None, true) => last,
            (Some(here), true) => here - 1,
            (Some(here), false) if here < last => here + 1,
            _ => 0,
        };
        if let Some(stop) = stops.get(next) {
            stop.focus(window, cx);
        }
    }

    /// The field would write a tab.
    pub(super) fn on_tab_action(
        &mut self,
        _: &IndentInline,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        cx.stop_propagation();
        self.go_to_stop(false, window, cx);
    }

    pub(super) fn on_shift_tab_action(
        &mut self,
        _: &OutdentInline,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        cx.stop_propagation();
        self.go_to_stop(true, window, cx);
    }

    /// Enter is a new line, and Enter with Cmd or Ctrl sends. The field would take both first.
    pub(super) fn on_enter_action(
        &mut self,
        enter: &Enter,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !enter.secondary || self.page != Page::Reason {
            cx.propagate();
            return;
        }
        cx.stop_propagation();
        self.send_reason(window, cx);
    }

    pub(super) fn on_escape_action(
        &mut self,
        _: &Escape,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.page != Page::Reason {
            cx.propagate();
            return;
        }
        cx.stop_propagation();
        self.leave_reason(window, cx);
    }

    /// The page and its buttons.
    pub(super) fn render_reason(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> (AnyElement, Vec<AnyElement>) {
        match &self.reason {
            Some(Reason {
                sent: Some(sent), ..
            }) => self.render_sent(sent, cx),
            Some(reason) => self.render_writing(reason, window, cx),
            None => (div().into_any_element(), Vec::new()),
        }
    }

    fn render_writing(
        &self,
        reason: &Reason,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> (AnyElement, Vec<AnyElement>) {
        let p = self.config.palette;
        let [browser, back, send] = &self.button_focus;
        let failed = reason.failed.clone().map(|why| {
            v_flex()
                .w_full()
                .flex_none()
                .gap(px(8.0))
                .child(modal_error(
                    &p,
                    "It could not be sent. Your text is still here.",
                ))
                .child(modal_hint(&p, why))
                .child(match reason.notice {
                    Some(notice) => modal_hint(&p, notice).into_any_element(),
                    None => modal_focusable_action_button(
                        &p,
                        "flow-hello-reason-browser",
                        "Open a GitHub issue in your browser",
                        ModalButtonTone::Neutral,
                        browser,
                        true,
                        false,
                        Self::reason_in_browser,
                        cx,
                    ),
                })
        });
        let page = v_flex()
            .size_full()
            .min_h_0()
            .gap(px(14.0))
            .child(
                title("What keeps you on Classic?").child(says(
                    &p,
                    "Classic goes away in a coming version. Write what you still need it for.",
                )),
            )
            .child(modal_text_area(
                &p,
                &reason.input,
                None,
                reason.sending,
                window,
                cx,
            ))
            .child(
                modal_hint(
                    &p,
                    "Your text will be public on GitHub, with your Ghostex version and your system. Nothing else is sent.",
                )
                .flex_none(),
            )
            .children(failed)
            .into_any_element();
        let buttons = vec![
            modal_focusable_action_button(
                &p,
                "flow-hello-reason-back",
                "Back",
                ModalButtonTone::Neutral,
                back,
                true,
                false,
                Self::back_to_film,
                cx,
            ),
            match reason.can_send() {
                true => modal_focusable_action_button(
                    &p,
                    "flow-hello-reason-send",
                    "Send",
                    ModalButtonTone::Primary,
                    send,
                    true,
                    false,
                    Self::send_reason,
                    cx,
                ),
                false => modal_action_button(
                    &p,
                    "flow-hello-reason-send",
                    "Send",
                    reason
                        .sending
                        .then(|| modal_spinner(p.primary_button_text())),
                    ModalButtonTone::Primary,
                    true,
                    Self::send_reason,
                    cx,
                ),
            },
        ];
        (page, buttons)
    }

    fn render_sent(
        &self,
        sent: &SentReason,
        cx: &mut Context<Self>,
    ) -> (AnyElement, Vec<AnyElement>) {
        let p = self.config.palette;
        let page = v_flex().size_full().justify_center().child(match sent {
            SentReason::Posted { number, .. } => {
                let number = number.to_string();
                title("Thank you, it is sent").child(says(
                    &p,
                    ghostex_i18n::tr_args(
                        "It is issue #{number} on GitHub now. You can follow it there.",
                        &[("number", number.as_str())],
                    ),
                ))
            }
            SentReason::Kept(message) => {
                title("Thank you, it is saved").child(says(&p, message.clone()))
            }
        });
        let page = page.into_any_element();
        let [_, done, open] = &self.button_focus;
        let mut buttons = vec![modal_focusable_action_button(
            &p,
            "flow-hello-reason-done",
            "Done",
            ModalButtonTone::Neutral,
            done,
            true,
            false,
            Self::close,
            cx,
        )];
        if let SentReason::Posted { url, .. } = sent {
            let url = url.clone();
            buttons.push(modal_focusable_action_button(
                &p,
                "flow-hello-reason-open",
                "Open Issue",
                ModalButtonTone::Primary,
                open,
                true,
                false,
                move |this: &mut Self, _, cx| {
                    if let Some(post) = &this.config.post {
                        (post.open_issue)(&url, cx);
                    }
                },
                cx,
            ));
        }
        (page, buttons)
    }
}

/// The window's headline, in the middle, with what goes under it.
pub(super) fn title(text: &'static str) -> Div {
    v_flex()
        .w_full()
        .flex_none()
        .items_center()
        .gap(px(7.0))
        .child(
            div()
                .w_full()
                .text_center()
                .text_size(px(21.0))
                .line_height(px(27.0))
                .font_weight(FontWeight::SEMIBOLD)
                .child(tr_text(text)),
        )
}

pub(super) fn says(p: &ModalPalette, text: impl Into<SharedString>) -> Div {
    div()
        .max_w(px(580.0))
        .text_center()
        .text_size(px(14.0))
        .line_height(px(21.0))
        .text_color(hsla(p.muted))
        .child(tr_text(text))
}
