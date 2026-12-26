//! "How often do you use agents in the terminal?", asked once before the agents, so the agents
//! that only run there are offered only to those who pick Daily.
//!
//! CDXC:Onboarding 2026-12-27 DECISION:
//! User, on where the question goes: "if we can somehow do this as a separate step or before the
//! agents step at least", and on its look: "i want it to be 1 row pls if possible and smaller for
//! the 3 buttons". So it is a screen of its own between the look and the agents, with one small
//! row. Continue without a pick keeps Rarely, which the first run saves (mod.rs
//! `apply_first_run_defaults`). The words are the settings catalog's
//! (packages/settings-catalog/src/agents_in_terminal.rs).
use super::super::native_modal_kit::words::tr_text;
use super::super::native_modal_kit::{
    ModalSegmentedItem, bind_press, hsla, modal_segmented_control,
};
use super::{GpuiOnboardingWindow, Screen, footer_row, ui};
use ghostex_settings_catalog::agents_in_terminal::{self, Answer};
use gpui::{AnyElement, Context, IntoElement as _, ParentElement as _, Styled as _, div, px};
use serde_json::Value;

/// The line under the row for each answer.
fn note(answer: Answer) -> &'static str {
    match answer {
        Answer::Rarely => {
            "You talk to agents in Ghostex's chat. A terminal is still one click away."
        }
        Answer::Sometimes => agents_in_terminal::SOMETIMES_NOTE,
        Answer::Daily => {
            "Ghostex shows the agents that only run in a terminal, and every chat can switch to one. New chats still start as chats."
        }
    }
}

impl GpuiOnboardingWindow {
    pub(super) fn render_terminal_question(
        &mut self,
        cx: &mut Context<Self>,
    ) -> (AnyElement, AnyElement) {
        let p = self.palette;
        let answer = self.settings.agents_in_terminal.unwrap_or(Answer::Rarely);
        let items: Vec<ModalSegmentedItem> = Answer::ALL
            .into_iter()
            .map(|answer| ModalSegmentedItem {
                icon: None,
                label: answer.label(),
            })
            .collect();
        let selected = Answer::ALL
            .iter()
            .position(|option| *option == answer)
            .unwrap_or(0);
        let body = div()
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .child(ui::title(agents_in_terminal::QUESTION))
            .child(
                div()
                    .mt(px(28.0))
                    .w(px(320.0))
                    .child(modal_segmented_control(
                        &p,
                        "onboarding-agents-in-terminal",
                        &items,
                        selected,
                        |this: &mut Self, index, _, cx| {
                            if let Some(answer) = Answer::ALL.get(index) {
                                this.update_one(
                                    agents_in_terminal::KEY,
                                    Value::from(answer.id()),
                                    cx,
                                );
                            }
                        },
                        cx,
                    )),
            )
            .child(
                div()
                    .mt(px(18.0))
                    .w_full()
                    .max_w(px(460.0))
                    // Three lines, so the row above does not move as the answer changes.
                    .min_h(px(60.0))
                    .text_center()
                    .text_size(px(14.0))
                    .line_height(px(20.0))
                    .text_color(hsla(p.muted))
                    .child(tr_text(note(answer))),
            )
            .into_any_element();
        let back = ui::back_button(
            &p,
            "onboarding-terminal-back",
            bind_press(cx, |this: &mut Self, _, cx| this.back(cx)),
        );
        let next = ui::continue_button(
            &p,
            "onboarding-terminal-next",
            "Continue",
            false,
            false,
            bind_press(cx, |this: &mut Self, _, cx| this.go(Screen::Pick, cx)),
        );
        (body, footer_row(Some(back), vec![next]))
    }
}
