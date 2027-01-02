//! What the sidebar's status dots mean, in words, and the tooltip that says it.
//!
//! CDXC:SessionStatus 2027-01-02 DECISION:
//! User, of a hollow blue ring they could not read: "we need tooltips on these dots to explain all of them when user hovers on them pls". From the page's pictures they picked the tooltip on the dot itself: the dot stays while the pointer is over its row or header, at its place on the right edge, and what hovering adds (the buttons, a heading's count) stands left of it. They also asked to call a coordinator's unread news "Updates" here. Supersedes the 2026-11-14 decision that a row's dots give way to its hover buttons and the 2026-11-24 one that hovering a section heading swaps its dots for the count.

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, InteractiveElement as _, IntoElement as _, ParentElement as _, Styled as _, div,
};
use gpui_component::tooltip::{ManagedTooltipExt as _, ManagedTooltipPlacement};

use super::appearance::SidebarAppearance;
use crate::GhostexGpuiApp;

/// One thing a status dot can say.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DotMeaning {
    Approval,
    /// Blocked, failed or stuck: the red dot that is not an approval.
    Stuck,
    /// A coordinator's red dot for a worker that waits on the user alone.
    WorkerNeedsYou,
    Question,
    /// Stopped and waits for the user's reply.
    NeedsReply,
    Finished,
    Updates,
    Working,
    WorkersWorking,
    BackgroundWork,
}

impl DotMeaning {
    /// What an agent's `attention` means: a finished turn, or one that stopped to ask something.
    pub(crate) fn attention(needs_input: bool) -> Self {
        if needs_input {
            Self::NeedsReply
        } else {
            Self::Finished
        }
    }

    pub(crate) fn words(self) -> String {
        match self {
            Self::Approval => ghostex_i18n::tr("Waiting for your approval"),
            Self::Stuck => ghostex_i18n::tr("Blocked or stuck. Open it to see why"),
            Self::WorkerNeedsYou => ghostex_i18n::tr("One of its workers needs you"),
            Self::Question => ghostex_i18n::tr("Has a question for you"),
            Self::NeedsReply => ghostex_i18n::tr("Waiting for your reply"),
            Self::Finished => ghostex_i18n::tr("Finished, and you haven't read it yet"),
            Self::Updates => ghostex_i18n::tr("Updates in this chat you haven't read yet"),
            Self::Working => ghostex_i18n::tr("Working now"),
            Self::WorkersWorking => ghostex_i18n::tr("Its workers are working"),
            Self::BackgroundWork => ghostex_i18n::tr("Something still runs in the background"),
        }
        .to_string()
    }
}

/// The words of a row's pink dot, with the dot `question_indicator` draws behind it.
pub(crate) fn question_words(activity: &str) -> String {
    match activity {
        "working" => ghostex_i18n::tr("Has a question for you, and is working").to_string(),
        "attention" => ghostex_i18n::tr("Has a question for you, and has finished").to_string(),
        _ => DotMeaning::Question.words(),
    }
}

/// The words of `status::activity_indicator`'s dot, `None` where it draws none.
pub(crate) fn activity_words(
    activity: &str,
    needs_input: bool,
    has_background_work: bool,
    failed: bool,
) -> Option<String> {
    let meaning = match activity {
        _ if failed => DotMeaning::Stuck,
        "working" => DotMeaning::Working,
        "attention" => DotMeaning::attention(needs_input),
        _ if has_background_work => DotMeaning::BackgroundWork,
        _ => return None,
    };
    Some(meaning.words())
}

/// The words of overlapping dots, a line for each dot `status::stack_colors` draws, the front one
/// first. `red` and `yellow` say what those two stand for in this stack.
pub(crate) fn stack_words(
    [working, attention, background_work, question, approval]: [bool; 5],
    red: DotMeaning,
    yellow: DotMeaning,
) -> String {
    [
        (approval, red),
        (question, DotMeaning::Question),
        (!working && attention, DotMeaning::Finished),
        (working, yellow),
        (!working && background_work, DotMeaning::BackgroundWork),
    ]
    .into_iter()
    .filter(|(shown, _)| *shown)
    .map(|(_, meaning)| meaning.words())
    .collect::<Vec<_>>()
    .join("\n")
}

/// The words of a heading's dots, which stand for the chats it hides.
pub(crate) fn heading_words(flags: [bool; 5]) -> String {
    stack_words(flags, DotMeaning::Approval, DotMeaning::Working)
}

/// The words of the dot for a Ghostex AI on another computer (`status::elsewhere_indicator`).
pub(crate) fn elsewhere_tooltip(status: ghostex_gx_core::TileStatus) -> String {
    use ghostex_gx_core::TileStatus;
    match status {
        TileStatus::Approval => ghostex_i18n::tr("Waiting for your approval on another computer"),
        TileStatus::Failed => ghostex_i18n::tr("Blocked or stuck on another computer"),
        TileStatus::Question => ghostex_i18n::tr("Has a question for you on another computer"),
        _ => ghostex_i18n::tr("Finished on another computer"),
    }
    .to_string()
}

impl GhostexGpuiApp {
    /// `dot` with `words` as its own tooltip. The wrapper carries the tooltip because GPUI keeps one
    /// hover listener per element, and the row's own tracks which row is hovered.
    pub(crate) fn dot_with_tooltip(
        &self,
        id: String,
        dot: AnyElement,
        words: String,
        appearance: &SidebarAppearance,
        cx: &gpui::App,
    ) -> AnyElement {
        self.dot_with_placed_tooltip(
            id,
            dot,
            words,
            ManagedTooltipPlacement::BelowLeft,
            appearance,
            cx,
        )
    }

    /// [`Self::dot_with_tooltip`] with its tooltip somewhere else than below, growing leftward.
    pub(super) fn dot_with_placed_tooltip(
        &self,
        id: String,
        dot: AnyElement,
        words: String,
        placement: ManagedTooltipPlacement,
        appearance: &SidebarAppearance,
        cx: &gpui::App,
    ) -> AnyElement {
        let shows = self.native_sidebar.pointer_inside
            && self.native_sidebar.menu.is_none()
            && !cx.has_active_drag();
        div()
            .id(gpui::SharedString::from(id))
            .flex_shrink_0()
            .child(dot)
            .when(shows, |dot| {
                dot.managed_discrete_tooltip_with_placement(
                    placement,
                    appearance.tooltip_delay,
                    move |window, cx| {
                        super::tooltips::sidebar_style_tooltip(words.clone(), window, cx)
                    },
                )
            })
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::native_sidebar::status::stack_colors;

    #[test]
    fn a_stack_says_one_line_for_each_dot_it_draws() {
        for bits in 0..32u8 {
            let flags: [bool; 5] = std::array::from_fn(|index| bits & (1 << index) != 0);
            let [working, attention, background_work, question, approval] = flags;
            let dots = stack_colors(working, attention, background_work, question, approval).len();
            let words = heading_words(flags);
            assert_eq!(words.lines().count(), dots, "{flags:?}: {words}");
        }
    }

    #[test]
    fn a_stack_names_its_front_dot_first() {
        let words = stack_words(
            [true, false, false, true, true],
            DotMeaning::WorkerNeedsYou,
            DotMeaning::WorkersWorking,
        );
        assert_eq!(
            words,
            "One of its workers needs you\nHas a question for you\nIts workers are working"
        );
    }

    #[test]
    fn a_blue_dot_tells_a_finished_turn_from_one_that_waits() {
        let words = |needs_input| activity_words("attention", needs_input, false, false);
        assert_eq!(
            words(false).as_deref(),
            Some("Finished, and you haven't read it yet")
        );
        assert_eq!(words(true).as_deref(), Some("Waiting for your reply"));
        assert_eq!(activity_words("idle", false, false, false), None);
    }
}
