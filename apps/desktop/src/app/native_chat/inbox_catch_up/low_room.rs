//! Where Catch up has little room, for a chat's and the full Inbox's: a card's text and a long list
//! of answers fade out where they go on below, with a More button that scrolls on, and in a low
//! window the answers share a line.
//!
//! CDXC:Coordinators 2026-12-26 DECISION:
//! User, shown that a small window had room for nothing but an approval's title over its answers, with "Buttons side by side" (A) and "Buttons under each other", whose text scrolls under a fade with More (B): "I like B too let's do A + B please so the text shows that more when there isn't space". So a text that does not fit always says that it goes on, in any window, and a low one puts the answers side by side, keeps less around the card and has the last answer's Undo beside its title instead of in a room of its own.

use super::super::appearance::{ChatAppearance, ChatFilledButton as _};
use super::super::cursor::ChatCursor as _;
use super::look::page_background;
use crate::app::helpers::{LivePageGlass, layer_over};
use gpui::{
    AnyElement, Corners, Hsla, InteractiveElement as _, IntoElement as _, ParentElement as _,
    Pixels, ScrollHandle, StatefulInteractiveElement as _, Styled as _, div, px, svg,
};
use std::cell::Cell;
use std::rc::Rc;

/// A window lower than this has no room to spare around a card.
const LOW: f32 = 600.0;
/// In a window narrower than this every text takes more lines, so it is low up to `LOW_NARROW`.
const NARROW: f32 = 600.0;
const LOW_NARROW: f32 = 760.0;
/// How much lower than its window the full Inbox's page is.
pub(crate) const AROUND_PAGE: f32 = 56.0;
/// What a low window keeps around the panel.
pub(super) const LOW_MARGIN: f32 = 12.0;
/// The answers' share of the room they have together with the card, at most.
pub(crate) const ANSWERS_SHARE: f32 = 0.5;

/// Whether a window of this size has little room.
pub(crate) fn is_low(width: f32, height: f32) -> bool {
    height < LOW || (width < NARROW && height < LOW_NARROW)
}

const FADE: f32 = 44.0;
const FADE_STEPS: usize = 22;

/// A scrolled part of Catch up, and whether it goes on below what is seen of it.
#[derive(Clone, Default)]
pub(crate) struct ReadOn {
    handle: ScrollHandle,
    more: Rc<Cell<bool>>,
    /// One-shot vertical scroll position (pixels from top) to restore after a restart once layout
    /// knows the card's scrollable height.
    restore_y: Rc<Cell<Option<f32>>>,
}

/// What lies under a [`ReadOn`]'s text, which it fades into.
pub(crate) struct FadeInto<'a> {
    pub(crate) glass: Option<&'a LivePageGlass>,
    /// The colour over the window's picture there.
    pub(crate) wash: Hsla,
    /// How far the fade stays off the sides, whose corners are round.
    pub(crate) side: f32,
}

impl ReadOn {
    /// `content` as tall as it is or as its place lets it be, and scrolled then. `id` is new for
    /// each card, which starts at its top; `edge` is the empty edge under the content's last line.
    pub(crate) fn around(
        &self,
        id: impl Into<gpui::ElementId>,
        content: gpui::Div,
        edge: f32,
        into: FadeInto<'_>,
        p: &ChatAppearance,
        redraw: impl Fn(&mut gpui::App) + 'static,
    ) -> gpui::Div {
        let id = id.into();
        let more = gpui::ElementId::from((id.clone(), "more"));
        self.scrolled(id, content, edge, p, redraw)
            .children(self.more.get().then(|| self.fade(more, into, p)))
    }

    /// [`Self::around`] with More alone and no fade, for a menu: its window's own picture is not
    /// there to fade into.
    pub(crate) fn in_menu(
        &self,
        id: impl Into<gpui::ElementId>,
        content: gpui::Div,
        edge: f32,
        p: &ChatAppearance,
        redraw: impl Fn(&mut gpui::App) + 'static,
    ) -> gpui::Div {
        let id = id.into();
        let more = gpui::ElementId::from((id.clone(), "more"));
        self.scrolled(id, content, edge, p, redraw)
            .children(self.more.get().then(|| {
                // The button's fill is thin, and what it covers would show through its word.
                div()
                    .absolute()
                    .bottom(px(6.0 * p.scale))
                    // At the right end, where a choice's row has no words.
                    .right(px((edge + 8.0) * p.scale))
                    .child(
                        div()
                            .rounded_full()
                            .bg(p.menu_opaque())
                            .child(self.more_button(more, px(36.0 * p.scale), p)),
                    )
            }))
    }

    /// Back to the first line, for the next thing it shows.
    pub(crate) fn to_top(&self) {
        self.restore_y.set(None);
        self.handle.set_offset(gpui::point(px(0.0), px(0.0)));
        self.more.set(false);
    }

    /// Current vertical scroll position in pixels from the top.
    #[cfg(not(ghostex_web))]
    pub(crate) fn scroll_y(&self) -> f32 {
        (-f32::from(self.handle.offset().y)).max(0.0)
    }

    /// Restores a saved scroll position as soon as the scrolled card lays out.
    #[cfg(not(ghostex_web))]
    pub(crate) fn restore_scroll_y(&self, y: f32) {
        if y.is_finite() && y > 0.5 {
            self.restore_y.set(Some(y));
        } else {
            self.restore_y.set(None);
        }
    }

    fn scrolled(
        &self,
        id: gpui::ElementId,
        content: gpui::Div,
        edge: f32,
        p: &ChatAppearance,
        redraw: impl Fn(&mut gpui::App) + 'static,
    ) -> gpui::Div {
        div()
            .relative()
            .w_full()
            .min_h_0()
            .flex()
            .flex_col()
            .child(
                content
                    .id(id)
                    .w_full()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&self.handle),
            )
            .child(self.watch(px(edge * p.scale), redraw))
    }

    /// Looks after each layout whether it goes on below, and draws again when that changed.
    fn watch(&self, edge: Pixels, redraw: impl Fn(&mut gpui::App) + 'static) -> AnyElement {
        let (handle, more, restore_y) = (
            self.handle.clone(),
            self.more.clone(),
            self.restore_y.clone(),
        );
        let redraw = Rc::new(redraw);
        gpui::canvas(
            move |_, _, cx| {
                if let Some(target) = restore_y.get() {
                    let max_y = f32::from(handle.max_offset().y);
                    if max_y > 0.5 {
                        restore_y.set(None);
                        let current_y = (-f32::from(handle.offset().y)).max(0.0);
                        // Respect the reader if they already scrolled before restore fired.
                        if current_y < 1.0 {
                            let y = target.min(max_y).max(0.0);
                            handle.set_offset(gpui::point(px(0.0), px(-y)));
                            let redraw = redraw.clone();
                            cx.defer(move |cx| redraw(cx));
                        }
                    }
                }
                let below = handle.max_offset().y + handle.offset().y > edge;
                if more.replace(below) != below {
                    let redraw = redraw.clone();
                    cx.defer(move |cx| redraw(cx));
                }
            },
            |_, _, _, _| {},
        )
        .absolute()
        .size_0()
        .into_any_element()
    }

    /// The fade and More. The fade is the window's own picture and `wash` again, slice by slice: one
    /// colour would show as a band over an art theme's picture.
    fn fade(&self, id: gpui::ElementId, into: FadeInto<'_>, p: &ChatAppearance) -> AnyElement {
        let s = p.scale;
        let seen = f32::from(self.handle.bounds().size.height);
        // Whole points each, or the slices' edges would show as lines.
        let step = (FADE * s / FADE_STEPS as f32).ceil();
        let steps = ((FADE * s).min(seen * 0.45) / step).floor().max(1.0) as usize;
        let height = steps as f32 * step;
        let slices = (0..steps).map(|at| {
            let shown = ((at + 1) as f32 / (steps as f32 * 0.8)).min(1.0);
            let slice = div().relative().w_full().h(px(step)).flex_shrink_0();
            match into.glass {
                Some(glass) => slice.child(glass.under(Corners::default(), into.wash, shown)),
                None => slice
                    .bg(Hsla::from(layer_over(
                        into.wash,
                        gpui::Rgba::from(page_background(p.light)),
                    )))
                    .opacity(shown),
            }
        });
        div()
            .absolute()
            .left(px(into.side * s))
            .right(px(into.side * s))
            .bottom_0()
            .h(px(height))
            .flex()
            .flex_col()
            .children(slices)
            .child(
                div()
                    .absolute()
                    .bottom(px(6.0 * s))
                    .left_0()
                    .w_full()
                    .flex()
                    .justify_center()
                    .child(self.more_button(id, px(height), p)),
            )
            .into_any_element()
    }

    /// More: scrolls on by what is seen, less the `covered` end of it.
    fn more_button(&self, id: gpui::ElementId, covered: Pixels, p: &ChatAppearance) -> AnyElement {
        let s = p.scale;
        let handle = self.handle.clone();
        div()
            .id(id)
            .role(gpui::Role::Button)
            .aria_label("More below")
            // An answer under it is not pressed with it.
            .block_mouse_except_scroll()
            .h(px(24.0 * s))
            .pl(px(10.0 * s))
            .pr(px(8.0 * s))
            .flex()
            .items_center()
            .gap(px(4.0 * s))
            .rounded_full()
            .text_size(px(12.0 * s))
            .line_height(px(16.0 * s))
            .text_color(p.foreground)
            .chat_filled(p.neutral_button_fills(), true)
            .chat_cursor_pointer()
            .child("More")
            .child(
                svg()
                    .path("titlebar/chevron-down.svg")
                    .size(px(12.0 * s))
                    .text_color(p.card_muted),
            )
            .on_click(move |_, window, cx| {
                cx.stop_propagation();
                // What was in the fade is on top then.
                let on = (handle.bounds().size.height - covered).max(px(24.0));
                let mut to = handle.offset();
                to.y = (to.y - on).max(-handle.max_offset().y);
                handle.set_offset(to);
                window.refresh();
            })
            .into_any_element()
    }
}

/// How wide an answer's words are on one line: its label (or its mark, where that is wider), and
/// what picking it means. `key` is what its key takes over a single character's cap.
pub(crate) struct AnswerWords {
    pub(crate) label: f32,
    pub(crate) more: f32,
    pub(crate) key: f32,
}

/// What a key's cap takes over the 18 of a single character, by how wide its words are.
pub(crate) fn key_over(words: f32) -> f32 {
    (words + 10.0 - 18.0).max(0.0)
}

/// How many answers share a line of a low window: all up to four, else two (an odd last one has its
/// line to itself), when each label keeps to one line of its part and what it means to three. `around` is what of a part is not words. All
/// in the same unit.
pub(crate) fn answers_per_line(answers: &[AnswerWords], room: f32, gap: f32, around: f32) -> usize {
    let fits = |count: usize| {
        let part = (room - gap * (count - 1) as f32) / count as f32 - around;
        answers.iter().all(|answer| {
            let words = part - answer.key;
            answer.label <= words && answer.more <= words * 2.7
        })
    };
    let all = answers.len();
    [all, 2]
        .into_iter()
        .find(|count| (2..=4).contains(count) && *count <= all && fits(*count))
        .unwrap_or(1)
}

/// How many answers share a line of a window with room: all of them when they are two or three with
/// nothing to say under their labels, such as Allow and Deny, else one.
///
/// CDXC:Inbox 2026-12-26 DECISION:
/// User, of an approval's card with Allow over Deny: "since this is just allow deny hope we can put them side by side (when text is short and can fit side by side would be better like that". Their order and number keys stay.
/// SEE-ALSO: the phone's `shortAnswersPerLine` (src/chat/native/cards/ReadOn.tsx).
pub(crate) fn short_answers_per_line(
    answers: &[AnswerWords],
    room: f32,
    gap: f32,
    around: f32,
) -> usize {
    let all = answers.len();
    let short = (2..=3).contains(&all) && answers.iter().all(|answer| answer.more == 0.0);
    match short && answers_per_line(answers, room, gap, around) == all {
        true => all,
        false => 1,
    }
}

/// The answers as lines of `per_line`.
pub(crate) fn answer_lines(
    answers: Vec<AnyElement>,
    per_line: usize,
    gap: Pixels,
) -> Vec<AnyElement> {
    if per_line < 2 {
        return answers;
    }
    let mut answers = answers.into_iter().peekable();
    let mut lines = Vec::new();
    while answers.peek().is_some() {
        lines.push(
            div()
                .w_full()
                .flex_shrink_0()
                .flex()
                .items_stretch()
                .gap(gap)
                .children(answers.by_ref().take(per_line))
                .into_any_element(),
        );
    }
    lines
}
