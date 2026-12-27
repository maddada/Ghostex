//! "How often do you use agents in the terminal?" on Pick your agents, under More agents: agents
//! that only run there are in that list only for those who pick Daily.
//!
//! CDXC:Onboarding 2026-12-27 DECISION:
//! User, shown the whole setup with the question on a screen of its own: "yes add but please put it in same screen as this screen: [Pick your agents] with separator line between them"; earlier, on its look: "i want it to be 1 row pls if possible and smaller for the 3 buttons"; and of the first version, a label with a line under the whole row: "the subtitle [...] needs to be way better and the layout of the label and selections there needs to be better i dont like the subtitle text there being not aligned with anything". So the row is laid out like the agent cards above it: its icon under their logos, the question and what the answer means under their names, the buttons ending where their check marks do. Continue without a pick keeps Rarely, which the first run saves (mod.rs `apply_first_run_defaults`). The words are the settings catalog's (packages/settings-catalog/src/agents_in_terminal.rs).
use super::super::native_modal_kit::words::tr_text;
use super::super::native_modal_kit::{
    ModalSegmentedItem, hsla, modal_icon, modal_segmented_control,
};
use super::GpuiOnboardingWindow;
use ghostex_settings_catalog::agents_in_terminal::{self, Answer};
use gpui::{AnyElement, Context, IntoElement as _, ParentElement as _, Styled as _, div, px};
use serde_json::Value;

/// The logo tile of the agent cards (pick.rs), so the icon and the words line up with theirs.
const TILE: f32 = 48.0;

/// What `answer` means, under the question.
fn note(answer: Answer) -> &'static str {
    match answer {
        Answer::Rarely => "You only see chats. Agents that need a terminal stay hidden.",
        Answer::Sometimes => {
            "You see chats, which we recommend. Coordinators, the Inbox and Live pages need them."
        }
        Answer::Daily => "You see chats and terminals, and the agents that only run in a terminal.",
    }
}

impl GpuiOnboardingWindow {
    pub(super) fn render_terminal_row(&mut self, cx: &mut Context<Self>) -> AnyElement {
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
        div()
            .mt(px(22.0))
            .pt(px(18.0))
            .w_full()
            .border_t_1()
            .border_color(hsla(p.hairline))
            .child(
                div()
                    .w_full()
                    .px(px(20.0))
                    .flex()
                    .items_center()
                    .gap(px(16.0))
                    .child(
                        div()
                            .flex_none()
                            .size(px(TILE))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(10.0))
                            .bg(hsla(p.raised))
                            .child(modal_icon("titlebar/terminal-2.svg", 24.0, p.foreground)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(4.0))
                            .child(
                                div()
                                    .text_size(px(15.0))
                                    .line_height(px(20.0))
                                    .child(tr_text(agents_in_terminal::QUESTION)),
                            )
                            .child(
                                div()
                                    // Two lines, so nothing moves as the answer changes.
                                    .min_h(px(36.0))
                                    .text_size(px(13.0))
                                    .line_height(px(18.0))
                                    .text_color(hsla(p.muted))
                                    .child(tr_text(note(answer))),
                            ),
                    )
                    .child(
                        div()
                            .flex_none()
                            .w(px(256.0))
                            .child(modal_segmented_control(
                                &p,
                                "onboarding-agents-in-terminal",
                                &items,
                                selected,
                                |this: &mut Self, index, _, cx| {
                                    if let Some(answer) = Answer::ALL.get(index) {
                                        this.answer_terminal_question(*answer, cx);
                                    }
                                },
                                cx,
                            )),
                    ),
            )
            .into_any_element()
    }

    /// Saves the answer. Agents it hides are unpicked, so Continue never sets up an agent that is
    /// not on the screen.
    fn answer_terminal_question(&mut self, answer: Answer, cx: &mut Context<Self>) {
        self.update_one(agents_in_terminal::KEY, Value::from(answer.id()), cx);
        if !answer.shows_agents_in_terminal() {
            let hidden: Vec<String> = self
                .more_agents
                .iter()
                .flatten()
                .filter(|agent| agent.terminal_only)
                .map(|agent| agent.agent_id.clone())
                .collect();
            self.picked.retain(|picked| !hidden.contains(picked));
        }
        self.checkpoint();
        cx.notify();
    }
}
