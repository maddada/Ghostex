//! The small arrow of a line that opens, right behind its last word.
//!
//! CDXC:SessionChat 2026-12-25 DECISION: User picked C of the three pictures for the dot that squeezed or moved a reply: "No dots at all. Every text starts at the left and stays there. A step that ran something has its small arrow behind the words instead of before them." So no reply, thought or short note has a dot, every line of words starts at the chat's left edge while it is written and after it ended, and a line that opens (a reply with tool calls, a thought's headline, a long note, a tool group) carries its arrow behind its last word. It replaces the 2026-10-09 rule that only a turn's final reply lost its dot while commentary kept a dot and a step kept its arrow before the words. The phone matches (wordsArrow.tsx).
//!
//! CDXC:SessionChat 2026-12-25 WHY: the arrow comes when a step's first call starts, under words that are already there, so it takes no part in their wrapping: it is placed after the words are laid out (`collect_last_line` in the gpui-component fork says where they end) and behind a full last line it hangs in the row's side padding. As a character or an inline element at the end of the text it would push a last word that just fits onto a new line.

use gpui::{
    AnyElement, App, AvailableSpace, Bounds, Element, ElementId, GlobalElementId,
    InspectorElementId, IntoElement, LayoutId, Pixels, Styled as _, TextLayout, Window, point, px,
    size,
};
use gpui_component::text::{LastLine, collect_last_line};

use super::appearance::ChatAppearance;

/// The arrow's box (unscaled). Its glyph fills the middle half, so the box itself is the space
/// between the last word and the arrow.
const ARROW: f32 = 14.0;
/// The space between the last word and that box: with it the arrow still fits the 16 pixels a row
/// keeps free beside its column (`transcript_row_column`).
const ARROW_GAP: f32 = 2.0;
/// One line of the chat's text, the height the arrow's box takes.
const LINE_HEIGHT: f32 = 22.75;

/// How far the hover fill of a line that opens reaches past its words on both sides, into the row's
/// side padding, so the words themselves stay on the column's edge.
pub(super) const WORDS_BLEED: f32 = 12.0;

/// What tells where the words end.
enum Words {
    /// Markdown: its text views report their last line while they are laid out.
    Markdown,
    /// A plain label.
    Label(TextLayout),
}

/// `words` with `arrow` behind the last of them. `arrow` builds the arrow; its argument says the
/// words read right to left, so the arrow stands at their left and points away from them.
pub(super) struct WordsArrow {
    child: AnyElement,
    words: Words,
    arrow: Option<Box<dyn FnOnce(bool) -> AnyElement>>,
    scale: f32,
}

impl WordsArrow {
    pub(super) fn markdown(
        child: AnyElement,
        p: &ChatAppearance,
        arrow: impl FnOnce(bool) -> AnyElement + 'static,
    ) -> Self {
        Self {
            child,
            words: Words::Markdown,
            arrow: Some(Box::new(arrow)),
            scale: p.scale,
        }
    }

    pub(super) fn label(
        label: gpui::StyledText,
        p: &ChatAppearance,
        arrow: impl FnOnce(bool) -> AnyElement + 'static,
    ) -> Self {
        Self {
            words: Words::Label(label.layout().clone()),
            child: label.into_any_element(),
            arrow: Some(Box::new(arrow)),
            scale: p.scale,
        }
    }

    /// The box the arrow is centred in, `bounds` being the words' own.
    fn arrow_bounds(
        &self,
        line: Option<LastLine>,
        bounds: Bounds<Pixels>,
    ) -> (Bounds<Pixels>, bool) {
        let s = self.scale;
        let line_height = px(LINE_HEIGHT * s);
        // Words that end in something else (a code block, a table, a picture under the text) have
        // no last word at their end: the arrow stands beside that block's last line.
        let line = line.filter(|line| bounds.bottom() - line.bounds.bottom() < line_height * 0.75);
        let (left, middle, right_to_left) = match line {
            Some(line) => {
                let gap = px(ARROW_GAP * s);
                let left = if line.right_to_left {
                    line.bounds.left() - gap - px(ARROW * s)
                } else {
                    line.bounds.right() + gap
                };
                (left, line.bounds.center().y, line.right_to_left)
            }
            None => (
                bounds.right() + px(ARROW_GAP * s),
                bounds.bottom() - line_height / 2.0,
                false,
            ),
        };
        (
            Bounds::new(
                point(left, middle - line_height / 2.0),
                size(px(ARROW * s), line_height),
            ),
            right_to_left,
        )
    }
}

impl IntoElement for WordsArrow {
    type Element = Self;

    fn into_element(self) -> Self::Element {
        self
    }
}

impl Element for WordsArrow {
    type RequestLayoutState = ();
    type PrepaintState = Option<AnyElement>;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        (self.child.request_layout(window, cx), ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let ((), line) = collect_last_line(|| {
            self.child.prepaint(window, cx);
        });
        let line = match &self.words {
            Words::Markdown => line,
            Words::Label(layout) => layout.position_for_index(layout.len()).map(|end| LastLine {
                bounds: Bounds::new(end, size(px(0.0), layout.line_height())),
                right_to_left: false,
            }),
        };
        let (at, right_to_left) = self.arrow_bounds(line, bounds);
        let mut arrow = self.arrow.take()?(right_to_left);
        arrow.prepaint_as_root(at.origin, at.size.map(AvailableSpace::Definite), window, cx);
        Some(arrow)
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        arrow: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        self.child.paint(window, cx);
        if let Some(arrow) = arrow {
            arrow.paint(window, cx);
        }
    }
}

/// The arrow itself, `turn` of the way from shut (0) to open (1).
pub(super) fn arrow_glyph(turn: f32, right_to_left: bool, p: &ChatAppearance) -> gpui::Svg {
    let glyph = super::disclosure_motion::turned_chevron(turn, true)
        .size(px(ARROW * p.scale))
        .text_color(p.primary);
    if right_to_left {
        glyph.with_transformation(gpui::Transformation::rotate(gpui::radians(
            (180.0 - 90.0 * turn).to_radians(),
        )))
    } else {
        glyph
    }
}

/// The arrow's box, filling the place it is given behind the words.
pub(super) fn arrow_slot() -> gpui::Div {
    gpui::div()
        .size_full()
        .flex()
        .items_center()
        .justify_center()
}
