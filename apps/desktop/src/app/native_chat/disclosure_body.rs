//! The body of an open disclosure: the vertical rail down its left and the
//! indent that hangs its content off that rail.
//!
//! React drew it with `SessionChatExpansion` (session-chat-expansion.tsx) and
//! the `.ghostex-chat-expansion*` rules in styles/chat.css (both deleted on
//! 2026-09-25): a two-pixel line in
//! `muted-foreground` at 42%, stretched over the whole body, with the content
//! starting a fixed distance to the right of it. Everything that opens onto
//! more rows uses it, so a reader can see at a glance which rows belong to the
//! heading they expanded: a reasoning row's
//! detail and tool run, an expanded tool's arguments and result, and the
//! "+N previous tool calls" and "N tool calls" groups. Pressing the rail closes
//! the disclosure it belongs to, as React's `.ghostex-chat-expansion-rail`
//! button did. A finished turn's "Worked for" log has no rail since 2026-11-10
//! (completed_work_row.rs).

use super::appearance::ChatAppearance;
use super::state::NativeChatView;
use crate::app::native_chat::cursor::ChatCursor as _;
use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, div, px,
};

/// Where the rail hangs, measured from the left edge of the row that owns it.
#[derive(Clone, Copy)]
pub(super) enum DisclosureRail {
    /// A body opened by a line of words, which starts at the row's own left edge and has its
    /// arrow behind it (words_arrow.rs): a reply's or a thought's tool calls, a tool group. The
    /// line stands under the first letter.
    Words,
    /// A body opened by a header with a glyph slot at its left: a card, a folded tool run.
    /// React's `.ghostex-chat-expansion` with no override.
    Marker,
    /// One tool row's own detail, indented past the tool rows around it.
    /// React's `.ghostex-chat-work-detail`.
    ToolDetail,
}

impl DisclosureRail {
    /// Where the body's first column of content starts, from the left edge of the row that owns
    /// the rail. These are React's positions (the marker rail's `-5px` inset plus the box and the
    /// `calc(0.75rem - 5px)` gap, and `.ghostex-chat-work-detail`'s own override); they are kept
    /// as they were so moving the line never moves the content.
    fn content_x(self) -> f32 {
        match self {
            Self::Words => 8.0,
            Self::Marker => 17.0,
            Self::ToolDetail => 29.5,
        }
    }

    /// The centre of the line, from the left edge of the row that owns the rail.
    fn line_x(self) -> f32 {
        match self {
            Self::Words => RAIL_LINE_WIDTH / 2.0,
            Self::Marker | Self::ToolDetail => SLOT_CENTRE,
        }
    }
}

/// The width of every disclosure rail's line.
///
/// CDXC:SessionChat 2026-10-12 DECISION: the user pointed at the thin, subtle line down an opened
/// "Worked" fold and the thicker, brighter line beside a tool group's rows and said "make the line
/// in B look like the one at A". Every rail (the fold's, a tool group's, one tool's detail) is that
/// hairline at `RAIL_LINE_OPACITY` of the foreground; the phone's `DisclosureBody` and
/// `theme.ink(0.1)` in `apps/mobile/app/src/chat/native/transcript/Disclosure.tsx` match it.
const RAIL_LINE_WIDTH: f32 = 1.0;

/// How much of the foreground colour a disclosure rail's line shows at rest.
const RAIL_LINE_OPACITY: f32 = 0.1;

/// The centre of the line under a header with a glyph slot, from the left edge of the row that owns
/// the rail: the centre of that slot (an inset of 2 plus half of its 16 pixels). One value for
/// every depth, so each line runs straight down from
/// the middle of the icon above it; React's lines sat at 2.5 and 15, 7.5 left and 5 right of it.
const SLOT_CENTRE: f32 = 2.0 + 16.0 / 2.0;

/// The rail's hit target: the line is centred in it, and it stays inside the row's
/// content column (its right edge is the marker rail's content start), so the reader does not
/// have to land on two pixels to close the body.
const RAIL_BOX: f32 = 14.0;

/// Hovering the rail's box lights the line inside it, as React's `:hover::before` did.
const RAIL_GROUP: &str = "native-chat-disclosure-rail";

/// Wrap an open disclosure's rows in the rail that says they belong to the
/// heading above them. `gap` is the spacing between those rows, which stays
/// whatever the surrounding column already used. `key` is the disclosure the
/// heading toggles; pressing the rail closes it and records the close against
/// verbose mode's default, which is inert for the rows that default to closed.
/// `label` is React's `aria-label` for that rail.
#[allow(clippy::too_many_arguments)]
pub(super) fn disclosure_body(
    p: &ChatAppearance,
    rail: DisclosureRail,
    gap: f32,
    key: String,
    label: impl Into<SharedString>,
    row: Option<super::row_details::RowRef>,
    children: impl IntoIterator<Item = AnyElement>,
    cx: &Context<NativeChatView>,
) -> AnyElement {
    let s = p.scale;
    let (line_width, line_color) = (RAIL_LINE_WIDTH, p.foreground.opacity(RAIL_LINE_OPACITY));
    div()
        .flex()
        .min_w_0()
        .ml(px((rail.line_x() - RAIL_BOX / 2.0) * s))
        .gap(px((rail.content_x() - rail.line_x() - RAIL_BOX / 2.0) * s))
        .child(
            div()
                .id(SharedString::from(format!("rail:{key}")))
                .group(RAIL_GROUP)
                .role(gpui::Role::Button)
                .aria_label(label)
                .w(px(RAIL_BOX * s))
                .flex_shrink_0()
                .flex()
                .justify_center()
                .chat_cursor_pointer()
                .child(
                    div()
                        .w(px(line_width * s))
                        .rounded(px(line_width / 2.0 * s))
                        .bg(line_color)
                        .group_hover(RAIL_GROUP, |style| style.bg(p.foreground)),
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.toggle_marker_disclosure(key.clone(), true, row, cx);
                    cx.stop_propagation();
                })),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .gap(px(gap * s))
                .children(children),
        )
        .into_any_element()
}

/// What pressing an opened card's line does: close that card.
pub(super) type FoldClose = std::rc::Rc<dyn Fn(&mut NativeChatView, &mut Context<NativeChatView>)>;

/// How far left of a one-line card's body line its press target reaches (unscaled): the empty
/// column under the header's tile, so the body's own text never moves.
const CARD_RAIL_HIT: f32 = 12.0;

/// Hovering a card's body line lights it.
const CARD_RAIL_GROUP: &str = "native-chat-card-rail";

impl NativeChatView {
    /// An opened one-line card's body (the "Message to …" card, a plan, a thought, a tool group):
    /// indented under the header with the line down its left that closes the card, as the header
    /// does. The line sits where `SingleLineCard::open_body` drew its hairline, at the middle of the
    /// header's tile, and its press target is the line plus the empty column to its left, so the
    /// body keeps its place.
    ///
    /// CDXC:SessionChat 2026-12-08 DECISION: User, of the line down an opened card's left: "make clicking on the line on the left collapse it please". The line is a button that closes its card (pointer and a brighter line under the pointer); the phone's line closes it on a tap (singleLineCard.tsx `SingleLineOpenBody`).
    pub(super) fn card_fold_body(
        &self,
        key: &str,
        body: AnyElement,
        p: &ChatAppearance,
        cx: &Context<NativeChatView>,
    ) -> AnyElement {
        let close_key = key.to_string();
        let row = self.current_disclosure_row();
        let close: FoldClose = std::rc::Rc::new(move |this, cx| {
            this.toggle_marker_disclosure(close_key.clone(), true, row, cx)
        });
        self.card_fold_body_with(key, body, close, p, cx)
    }

    /// `card_fold_body` for a card that closes some other way (a question form's core action).
    pub(super) fn card_fold_body_with(
        &self,
        key: &str,
        body: AnyElement,
        close: FoldClose,
        p: &ChatAppearance,
        cx: &Context<NativeChatView>,
    ) -> AnyElement {
        let s = p.scale;
        let shape = &*super::cards::SINGLE_LINE_CARD;
        let rest = shape.hairline(p);
        let lit = p.foreground.opacity(0.35);
        div()
            .flex()
            .min_w_0()
            .ml(px(
                (shape.body_indent() + RAIL_LINE_WIDTH - CARD_RAIL_HIT) * s
            ))
            .child(
                div()
                    .id(SharedString::from(format!("card-rail:{key}")))
                    .group(CARD_RAIL_GROUP)
                    .role(gpui::Role::Button)
                    .aria_label("Collapse")
                    .w(px(CARD_RAIL_HIT * s))
                    .flex_shrink_0()
                    .flex()
                    .justify_end()
                    .chat_cursor_pointer()
                    .child(
                        div()
                            .w(px(RAIL_LINE_WIDTH * s))
                            .bg(rest)
                            .group_hover(CARD_RAIL_GROUP, move |style| style.bg(lit)),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        close(this, cx);
                        cx.stop_propagation();
                    })),
            )
            .child(div().flex().flex_col().flex_1().min_w_0().child(body))
            .into_any_element()
    }
}

/// Hover and press state shared across every segment of one quiet fold's rail (`closing_rail`).
///
/// CDXC:SessionChat 2026-11-22 WHY: An opened Quiet View group spans multiple transcript list rows (`line.start..line.end`), so each row draws its own vertical segment of the rail. Giving every segment the same element id (`quiet-rail:{key}`) caused GPUI's `list` (which does not scope element ids per row) to share one `InteractiveElementState::pending_mouse_down` across rows: on mouse-up, the first row's capture listener ran first, saw it was not hovered, and cleared `pending_mouse_down` before the lower row's listener ran, so clicking any segment after the first did nothing. Per-segment `.group(RAIL_GROUP)` also lit only the hovered row's segment, visually splitting the rail at row boundaries. Each segment now carries a unique element id while sharing hover and press state keyed by the disclosure `key`, so hovering anywhere lights the whole rail together and clicking anywhere (including pressing on one row and releasing on another) collapses the group.
#[derive(Default)]
pub(super) struct ClosingRailState {
    /// Segments currently under the pointer: `(disclosure key, segment part, list row index)`.
    hovered: Vec<(String, String, Option<usize>)>,
    /// Segment that received a left mouse-down: `(disclosure key, segment part)`.
    pressed: Option<(String, String)>,
}

impl ClosingRailState {
    pub(super) fn is_hovered(&self, key: &str) -> bool {
        self.hovered.iter().any(|(k, _, _)| k == key)
    }

    pub(super) fn is_empty(&self) -> bool {
        self.hovered.is_empty()
    }

    pub(super) fn set_hovered(
        &mut self,
        key: &str,
        part: &str,
        row: Option<usize>,
        hovered: bool,
    ) -> bool {
        let before = self.is_hovered(key);
        if hovered {
            if !self.hovered.iter().any(|(k, p, _)| k == key && p == part) {
                self.hovered.push((key.to_string(), part.to_string(), row));
            }
        } else {
            self.hovered.retain(|(k, p, _)| !(k == key && p == part));
        }
        self.is_hovered(key) != before
    }

    pub(super) fn press(&mut self, key: &str, part: &str) {
        self.pressed = Some((key.to_string(), part.to_string()));
    }

    /// Consumes a press on `key`; returns `true` when mouse-down began on a different segment of
    /// the same rail, so releasing across a row boundary still collapses the group as one hit area
    /// while same-segment clicks stay handled by `.on_click`.
    pub(super) fn release_other_part(&mut self, key: &str, part: &str) -> bool {
        let cross_segment = self
            .pressed
            .as_ref()
            .is_some_and(|(k, p)| k == key && p != part);
        if self.pressed.as_ref().is_some_and(|(k, _)| k == key) {
            self.pressed = None;
        }
        cross_segment
    }

    pub(super) fn clear_pressed(&mut self, key: &str, part: &str) {
        if self
            .pressed
            .as_ref()
            .is_some_and(|(k, p)| k == key && p == part)
        {
            self.pressed = None;
        }
    }

    pub(super) fn clear_key(&mut self, key: &str) {
        self.hovered.retain(|(k, _, _)| k != key);
        if self.pressed.as_ref().is_some_and(|(k, _)| k == key) {
            self.pressed = None;
        }
    }

    pub(super) fn clear(&mut self) {
        self.hovered.clear();
        self.pressed = None;
    }

    pub(super) fn retain_rows(&mut self, mut keep: impl FnMut(usize) -> bool) -> bool {
        let before = self.hovered.len();
        self.hovered.retain(|(_, _, row)| row.is_none_or(&mut keep));
        self.hovered.len() != before
    }
}

impl NativeChatView {
    /// A quiet fold's rail: an opened Quiet View line's rows (quiet_view.rs) and an opened Reduced
    /// or Agent work Quiet line's steps (quiet_work.rs). The 1px line stays where it was drawn,
    /// `line_x` in from the row's left edge with the content starting at `content_x`; a click
    /// anywhere from the row's left edge up to the content shuts the fold `key` as its header
    /// does, with a pointer and the whole rail drawn stronger while any segment of it is hovered.
    /// `part` distinguishes each segment of a multi-row rail so GPUI keeps independent hit state
    /// and a11y nodes per row while coordinating hover and clicks across the group. `bottom` is
    /// space under the rows that the line runs down through.
    ///
    /// CDXC:SessionChat 2026-11-11 DECISION:
    /// User, of the thin line down an opened Quiet View fold: "make clicking on this line collapse". Every rail in the chat closes its fold when clicked, as the disclosure rails already did (`disclosure_body`): Quiet View's folds and Reduced and Agent work Quiet's opened steps now too, with a pointer and the line drawn stronger while hovered. The chat keeps the header where it is as the fold shuts (`anchor_disclosure_toggle`).
    ///
    /// CDXC:SessionChat 2026-11-11 WHY: the target first was a 12px box centred on the line, with a 10px empty gap between it and the content; a checker's clicks just beside the line landed in that gap or on the card and did nothing or opened the card. The target now runs from the row's left edge to the content's edge, about 6px left and 16px right of the line, so no click near the line falls between the two.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn closing_rail(
        &self,
        p: &ChatAppearance,
        key: String,
        part: impl Into<String>,
        row: Option<usize>,
        line_x: f32,
        content_x: f32,
        gap: f32,
        bottom: f32,
        children: impl IntoIterator<Item = AnyElement>,
        cx: &Context<Self>,
    ) -> AnyElement {
        let s = p.scale;
        let part = part.into();
        let line_color = if self.closing_rail.is_hovered(&key) {
            p.foreground.opacity(0.35)
        } else {
            p.foreground.opacity(RAIL_LINE_OPACITY)
        };
        let id = SharedString::from(format!("quiet-rail:{key}:{part}"));
        let hover_key = key.clone();
        let hover_part = part.clone();
        let down_key = key.clone();
        let down_part = part.clone();
        let up_key = key.clone();
        let up_part = part.clone();
        let out_key = key.clone();
        let out_part = part;
        let click_key = key;
        let disclosure_row = self.current_disclosure_row();
        div()
            .flex()
            .min_w_0()
            .child(
                div()
                    .id(id)
                    .role(gpui::Role::Button)
                    .aria_label("Collapse")
                    .w(px(content_x * s))
                    .pl(px(line_x * s))
                    .flex_shrink_0()
                    .flex()
                    .chat_cursor_pointer()
                    .child(div().w(px(RAIL_LINE_WIDTH * s)).bg(line_color))
                    .on_hover(cx.listener(move |this, is_hovered: &bool, _, cx| {
                        if this
                            .closing_rail
                            .set_hovered(&hover_key, &hover_part, row, *is_hovered)
                        {
                            cx.notify();
                        }
                    }))
                    .on_mouse_down(
                        gpui::MouseButton::Left,
                        cx.listener(move |this, _, _, _| {
                            this.closing_rail.press(&down_key, &down_part);
                        }),
                    )
                    .on_mouse_up(
                        gpui::MouseButton::Left,
                        cx.listener(move |this, _, _, cx| {
                            if this.closing_rail.release_other_part(&up_key, &up_part) {
                                this.closing_rail.clear_key(&up_key);
                                this.toggle_marker_disclosure(
                                    up_key.clone(),
                                    true,
                                    disclosure_row,
                                    cx,
                                );
                                cx.stop_propagation();
                            }
                        }),
                    )
                    .on_mouse_up_out(
                        gpui::MouseButton::Left,
                        cx.listener(move |_, _, window, cx| {
                            let key = out_key.clone();
                            let part = out_part.clone();
                            let chat = cx.weak_entity();
                            window.defer(cx, move |_, cx| {
                                let _ = chat.update(cx, |this, _| {
                                    this.closing_rail.clear_pressed(&key, &part);
                                });
                            });
                        }),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.closing_rail.clear_key(&click_key);
                        this.toggle_marker_disclosure(click_key.clone(), true, disclosure_row, cx);
                        cx.stop_propagation();
                    })),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .pb(px(bottom * s))
                    .gap(px(gap * s))
                    .children(children),
            )
            .into_any_element()
    }
}
