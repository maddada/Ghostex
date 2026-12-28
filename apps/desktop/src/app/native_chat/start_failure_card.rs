//! The card in the place of a chat or a terminal that did not start: what happened, Details, Try
//! again and Close, in the look of a chat's own notices. It is a view of its own, for there is no
//! chat behind it. What its buttons do is told to it by who shows it.
//!
//! SEE-ALSO: packages/gx-core/src/start_failure.rs (its words and the user's decision),
//! apps/desktop/src/app/gx_store/create/failed_start.rs (a start that failed),
//! apps/desktop/src/app/islands/terminal_pane.rs (a terminal that could not be attached).

use std::cell::Cell;
use std::rc::Rc;

use ghostex_gx_core::StartFailureWords;
use ghostex_i18n::{tr, tr_sent};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, AppContext as _, Context, Entity, FocusHandle, InteractiveElement as _,
    IntoElement, KeyDownEvent, ParentElement as _, Render, StatefulInteractiveElement as _,
    Styled as _, Window, div, px,
};

use super::appearance::ChatAppearance;
use super::cursor::ChatCursor as _;
use super::tone_card::{
    ToneButton, ToneCardParts, details_box, draw_tone_button, draw_tone_card, tone_look,
};

/// As wide as a chat's notices get (unscaled).
const WIDEST: f32 = 640.0;

pub(crate) type StartFailureAct = Rc<dyn Fn(&mut Window, &mut App)>;

/// The card where it stands, and what gives it the keyboard.
#[derive(Clone)]
pub(crate) struct StartFailurePane {
    pub(crate) card: Entity<StartFailureCard>,
    pub(crate) focus: FocusHandle,
}

impl StartFailurePane {
    pub(crate) fn new(
        words: StartFailureWords,
        try_again: StartFailureAct,
        close: StartFailureAct,
        cx: &mut App,
    ) -> Self {
        let card = cx.new(|cx| StartFailureCard::new(words, try_again, close, cx));
        let focus = card.read(cx).focus.clone();
        Self { card, focus }
    }
}

pub(crate) struct StartFailureCard {
    words: StartFailureWords,
    /// Text of the user's that waits for the chat and has no message box to be seen in.
    waits: Option<String>,
    /// It is being tried again: the card stays until that is answered.
    trying: bool,
    details_open: bool,
    try_again: StartFailureAct,
    close: StartFailureAct,
    /// The card itself, for whoever hands it the keyboard: Enter tries again.
    focus: FocusHandle,
    painted_focused: Cell<bool>,
}

impl StartFailureCard {
    fn new(
        words: StartFailureWords,
        try_again: StartFailureAct,
        close: StartFailureAct,
        cx: &mut Context<Self>,
    ) -> Self {
        Self {
            words,
            waits: None,
            trying: false,
            details_open: false,
            try_again,
            close,
            focus: cx.focus_handle(),
            painted_focused: Cell::default(),
        }
    }

    /// `None` while it is being tried again.
    pub(crate) fn say(&mut self, words: Option<StartFailureWords>, cx: &mut Context<Self>) {
        self.trying = words.is_none();
        if let Some(words) = words {
            self.words = words;
        }
        cx.notify();
    }

    pub(crate) fn show_waiting_text(&mut self, text: Option<String>, cx: &mut Context<Self>) {
        self.waits = text;
        cx.notify();
    }

    pub(crate) fn focus_handle(&self) -> FocusHandle {
        self.focus.clone()
    }

    pub(crate) fn painted_focused(&self) -> bool {
        self.painted_focused.get()
    }

    pub(crate) fn set_painted_focused(&self, focused: bool) {
        self.painted_focused.set(focused);
    }

    /// As a press on Try again.
    pub(crate) fn try_again(&self) -> Option<StartFailureAct> {
        (!self.trying).then(|| self.try_again.clone())
    }

    fn key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let modifiers = event.keystroke.modifiers;
        if modifiers.control || modifiers.alt || modifiers.platform {
            return;
        }
        match event.keystroke.key.as_str() {
            "tab" if modifiers.shift => window.focus_prev(cx),
            "tab" => window.focus_next(cx),
            // A button that has the focus answers for itself.
            "enter" if self.focus.is_focused(window) && !self.trying => {
                // It has this card say that it is trying.
                let try_again = self.try_again.clone();
                window.defer(cx, move |window, cx| try_again(window, cx));
            }
            _ => return,
        }
        window.prevent_default();
        cx.stop_propagation();
    }

    fn details(&self, p: &ChatAppearance, cx: &mut Context<Self>) -> Option<AnyElement> {
        let details = self.words.details.as_ref()?;
        let lines: Vec<String> = details.lines().map(str::to_string).collect();
        let s = p.scale;
        let open = self.details_open;
        let toggle = div()
            .id("start-failure-details")
            .tab_index(0)
            .role(gpui::Role::Button)
            .aria_label(tr(if open { "Hide details" } else { "Show details" }))
            .flex()
            .items_center()
            .self_start()
            .gap(px(4.0 * s))
            .chat_cursor_pointer()
            .h(px(22.0 * s))
            .text_size(px(13.0 * s))
            .text_color(p.muted)
            .hover(|style| style.text_color(p.foreground))
            .focus_visible(|style| style.text_color(p.foreground))
            .child(tr("Details"))
            .child(
                gpui::svg()
                    .path("titlebar/chevron-right.svg")
                    .size(px(12.0 * s))
                    .text_color(p.muted)
                    .when(open, |chevron| {
                        chevron.with_transformation(gpui::Transformation::rotate(gpui::percentage(
                            0.25,
                        )))
                    }),
            )
            .on_click(cx.listener(|card, _, _, cx| {
                card.details_open = !card.details_open;
                cx.notify();
            }));
        let body = div()
            .flex()
            .flex_col()
            .gap(px(8.0 * s))
            .child(toggle)
            .when(open, |body| {
                body.child(details_box("start-failure", &lines, p))
            });
        Some(body.into_any_element())
    }

    fn waiting_text(&self, p: &ChatAppearance) -> Option<AnyElement> {
        let text = self.waits.clone()?;
        let s = p.scale;
        let label = div()
            .text_size(px(13.0 * s))
            .text_color(p.muted)
            .child(tr("Your unsent text"));
        let text = div().line_clamp(3).child(text);
        let both = div().flex().flex_col().gap(px(2.0 * s));
        Some(both.child(label).child(text).into_any_element())
    }

    fn card(&self, p: &ChatAppearance, cx: &mut Context<Self>) -> AnyElement {
        let button = |id, label, kind, act: &StartFailureAct, disabled| {
            let act = act.clone();
            draw_tone_button(id, label, None, kind, None, disabled, None, p)
                .when(!disabled, |button| {
                    button
                        .tab_index(0)
                        .focus_visible(|style| style.border_color(p.ring))
                        .on_click(move |_, window, cx| act(window, cx))
                })
                .into_any_element()
        };
        let again = if self.trying {
            tr("Trying again…")
        } else {
            tr("Try again")
        };
        let buttons = vec![
            button(
                "start-failure-try-again",
                again,
                ToneButton::Primary,
                &self.try_again,
                self.trying,
            ),
            button(
                "start-failure-close",
                tr("Close"),
                ToneButton::Secondary,
                &self.close,
                false,
            ),
        ];
        let sentence = div()
            .child(tr_sent(&self.words.sentence))
            .into_any_element();
        let parts = ToneCardParts {
            look: tone_look("error", p),
            title: tr_sent(&self.words.title),
            detail: String::new(),
            trailing: Vec::new(),
            body: std::iter::once(sentence)
                .chain(self.waiting_text(p))
                .chain(self.details(p, cx))
                .collect(),
            footer_start: Vec::new(),
            footer_note: None,
            footer_end: buttons,
        };
        draw_tone_card(parts, None, None, |body| body, None, None, p)
    }
}

impl Render for StartFailureCard {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.painted_focused
            .set(self.focus.contains_focused(window, cx));
        let glass = crate::app::helpers::window_glass_active_in(window);
        let p = ChatAppearance::current_with_glass(&serde_json::Value::Null, glass);
        let s = p.scale;
        let card = self.card(&p, cx);
        div()
            .id("start-failure")
            .role(gpui::Role::Alert)
            .aria_label(format!("{}. {}", self.words.title, self.words.sentence))
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key_down))
            .size_full()
            .overflow_y_scroll()
            .font_family(p.font.clone())
            .child(
                div()
                    .min_h_full()
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .p(px(16.0 * s))
                    .child(div().w_full().max_w(px(WIDEST * s)).child(card)),
            )
    }
}
