//! The transcript minimap: one dash per user prompt, down the right side of the chat.
//!
//! Layout is a real sibling column of the list, never a layer on top of it: each
//! dash owns a strip of the rail, the strips tile without overlapping, and the
//! visible dash is itself the click target. A gutter of the same width on the
//! left keeps the transcript centered on the composer, which a rail on one side
//! alone would pull off center.
//!
//! What a dash means, how wide it gets near the pointer, how long a preview runs
//! and how far apart the dashes sit come from packages/gx-chat-core/visual/minimap.json
//! (read by `extras/minimap_rail.rs` in the core). The rows themselves are
//! projected once per change in packages/gx-chat-core/src/extras/minimap.rs.

use super::{appearance::ChatAppearance, state::NativeChatView};
use crate::app::native_chat::cursor::ChatCursor as _;
use gpui::{
    AnyElement, App, Bounds, Context, FontWeight, Hsla, InteractiveElement as _, IntoElement,
    ParentElement as _, Pixels, SharedString, StatefulInteractiveElement as _, StyleRefinement,
    Styled as _, div, prelude::FluentBuilder as _, px, rems,
};
use gpui_component::{ActiveTheme as _, text::TextView};
use serde::Deserialize;
use serde_json::Value;
use std::{cell::Cell, ops::Range, rc::Rc, sync::Arc, sync::LazyLock};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct MinimapSpec {
    minimum_turns: usize,
    scale: f32,
    spacing: f32,
    dash_height: f32,
    rail_width: f32,
    line_offset: f32,
    column_width: f32,
    padding_block: f32,
    top_clearance: f32,
    max_height: f32,
    min_step: f32,
    dash_widths: Vec<f32>,
    preview_lines: usize,
    preview_max_width: f32,
    preview_font_size: f32,
    preview_line_height: f32,
}

static SPEC: LazyLock<MinimapSpec> = LazyLock::new(|| {
    serde_json::from_str(include_str!(
        "../../../../../packages/gx-chat-core/visual/minimap.json"
    ))
    .expect("shared minimap geometry")
});

/// The space between an arrow and the dashes, the design's 6px.
const MINIMAP_ARROW_GAP: f32 = 6.0;

/// The arrow's square hover box and click target.
const MINIMAP_ARROW_SIZE: f32 = 22.0;

pub(crate) struct MinimapMarker {
    /// The transcript row this dash jumps to.
    item: usize,
    /// The hover card's Markdown: the prompt's first lines, then what is left of the reply.
    prompt: SharedString,
    reply: SharedString,
}

#[derive(Default)]
pub(crate) struct MinimapState {
    markers: Arc<Vec<MinimapMarker>>,
    /// True while the pointer is over the minimap column; dashes and arrows are only built while
    /// hovered so scrolling a long chat does not construct 100+ invisible interactive divs.
    column_hovered: bool,
    /// The dash under the pointer, which widens its neighbours and names the turn.
    hovered: Option<usize>,
    /// The column's last measured height, which decides how far apart the dashes sit.
    bounds: Rc<Cell<Bounds<Pixels>>>,
}

impl MinimapState {
    /// Adopt the rows the host shipped; it sends them only when they changed.
    pub(crate) fn adopt(&mut self, rows: &Value) {
        self.markers = Arc::new(
            rows.as_array()
                .map(|rows| {
                    rows.iter()
                        .map(|row| MinimapMarker {
                            item: row["item"].as_u64().unwrap_or(0) as usize,
                            prompt: row["prompt"].as_str().unwrap_or_default().to_owned().into(),
                            reply: row["reply"].as_str().unwrap_or_default().to_owned().into(),
                        })
                        .collect()
                })
                .unwrap_or_default(),
        );
        // One past the last dash is the bottom tick (`minimap_bottom_tick`).
        if self.hovered.is_some_and(|index| index > self.markers.len()) {
            self.hovered = None;
        }
    }
}

impl NativeChatView {
    pub(super) fn minimap_visible(&self) -> bool {
        self.minimap.markers.len() >= SPEC.minimum_turns
    }

    /// The width of the rail's column and of the gutter mirroring it on the left, when the rail
    /// shows beside the rows (`minimap_row`): only when the column the rows are capped at
    /// (transcript.rs `transcript_column_cap`) still fits between them, so the rail eats margin only.
    pub(super) fn minimap_gutter(&self, p: &ChatAppearance) -> Option<Pixels> {
        self.minimap_gutter_in(px(self.pane_width()), p)
    }

    /// The same in a pane as wide as `pane`.
    pub(super) fn minimap_gutter_in(&self, pane: Pixels, p: &ChatAppearance) -> Option<Pixels> {
        if self.list.item_count() == 0 || !self.minimap_visible() {
            return None;
        }
        let content = px(self.transcript_column_cap(p)).min(pane);
        let width = px(SPEC.column_width * SPEC.scale * p.scale);
        ((pane - content) / 2.0 >= width).then_some(width)
    }

    /// The turns whose prompt row is on screen, which the rail draws in the
    /// foreground tone. Following the tail answers from the follow state, because
    /// the list anchors past its last row then and has no bounds to ask.
    fn minimap_in_view(&self, markers: &[MinimapMarker]) -> Range<usize> {
        if markers.is_empty() {
            return 0..0;
        }
        if self.list.is_following_tail() {
            return markers.len() - 1..markers.len();
        }
        let start = markers
            .partition_point(|marker| self.list.item_is_above_viewport(marker.item) == Some(true));
        let mut end = start;
        while end < markers.len()
            && self.list.item_is_below_viewport(markers[end].item) == Some(false)
        {
            end += 1;
        }
        start..end
    }

    /// Scroll the transcript so the chosen prompt starts the viewport, the
    /// `align: 'start'` React's rail used. Aiming at a row before the end also
    /// releases the list's tail follow.
    fn minimap_jump(&mut self, item: usize, cx: &mut Context<Self>) {
        self.release_answer_hold();
        self.list.scroll_to(gpui::ListOffset {
            item_ix: item,
            offset_in_item: px(0.0),
        });
        cx.notify();
    }

    /// The prompt row one step up or down from where the transcript is scrolled: up is the nearest
    /// prompt that starts above the top of the view (the one the view is inside of, when it is cut
    /// off at the top), down the next prompt after it. Nothing past the first or the last prompt.
    fn minimap_step_target(&self, previous: bool) -> Option<usize> {
        let markers = &self.minimap.markers;
        let top = self.list.logical_scroll_top();
        if previous {
            markers.iter().rev().map(|marker| marker.item).find(|item| {
                *item < top.item_ix || (*item == top.item_ix && top.offset_in_item > px(0.5))
            })
        } else {
            markers
                .iter()
                .map(|marker| marker.item)
                .find(|item| *item > top.item_ix)
        }
    }

    /// The Previous Prompt and Next Prompt hotkeys (`focused_chat_hotkeys.rs`): the minimap's
    /// arrows, also on a pane too narrow to show the minimap. False when there is no prompt that
    /// way, so the key keeps its ordinary meaning.
    pub(crate) fn step_prompt_from_hotkey(
        &mut self,
        previous: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(item) = self.minimap_step_target(previous) else {
            return false;
        };
        self.minimap_jump(item, cx);
        true
    }

    /// An arrow above or below the dashes that steps one prompt up or down.
    ///
    /// CDXC:SessionChat 2026-11-28 DECISION:
    /// User (Q5390 "Arrows show with the minimap", Q134 "No keys by default"): a previous and a next prompt arrow sit above and below the minimap's dashes, each chevron centred on the resting dashes' centre line, and show only with the minimap (it stays hidden until the pointer is over it, CDXC:SessionChat 2026-09-18). Each steps one prompt; the Previous Prompt and Next Prompt hotkeys do the same and have no key until one is set in Settings > Hotkeys. An arrow with no prompt that way is dimmed and does nothing.
    fn minimap_arrow(&self, previous: bool, p: &ChatAppearance, cx: &Context<Self>) -> AnyElement {
        let target = self.minimap_step_target(previous);
        let (id, label, icon) = if previous {
            (
                "chat-minimap-previous",
                "Previous prompt",
                "titlebar/chevron-up.svg",
            )
        } else {
            (
                "chat-minimap-next",
                "Next prompt",
                "titlebar/chevron-down.svg",
            )
        };
        let group = SharedString::from(id);
        let hover = p.neutral_button_fills().hover;
        let foreground = p.foreground;
        let size = MINIMAP_ARROW_SIZE * p.scale;
        // The dashes are right-aligned, so a resting dash's centre sits half its width in from
        // the rail's right edge. Pulling the box right by the difference puts the chevron on that
        // line without changing the box or the rail; the shift lands in the column's own right
        // padding, so nothing is clipped.
        let resting_dash = SPEC.dash_widths.last().copied().unwrap_or(0.0) * SPEC.scale * p.scale;
        let shift = (size - resting_dash).max(0.0) / 2.0;
        div()
            .w_full()
            .flex()
            .flex_shrink_0()
            .justify_end()
            .child(
                div()
                    .id(id)
                    .group(group.clone())
                    .role(gpui::Role::Button)
                    .aria_label(label)
                    .size(px(size))
                    .mr(px(-shift))
                    .rounded(px(6.0 * p.scale))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child({
                        let glyph = gpui::svg()
                            .path(icon)
                            .size(px(14.0 * p.scale))
                            .text_color(p.muted);
                        if target.is_some() {
                            glyph.group_hover(group, move |style| style.text_color(foreground))
                        } else {
                            glyph
                        }
                    })
                    .map(|arrow| match target {
                        Some(item) => arrow
                            .chat_cursor_pointer()
                            .hover(move |style| style.bg(hover))
                            .on_click(
                                cx.listener(move |chat, _, _, cx| chat.minimap_jump(item, cx)),
                            )
                            .into_any_element(),
                        None => arrow.opacity(0.4).into_any_element(),
                    }),
            )
            .into_any_element()
    }

    fn minimap_dash_color(&self, distance: usize, in_view: bool, p: &ChatAppearance) -> Hsla {
        // React painted in-view over hovered: both rules had the same weight and
        // the in-view one came last in session-chat-minimap.css.
        if in_view {
            p.foreground.opacity(0.9)
        } else if distance == 0 {
            p.muted.opacity(0.75)
        } else {
            p.muted.opacity(0.35)
        }
    }

    /// One more dash under the prompts' dashes that scrolls the transcript to its very bottom, as
    /// the "Scroll to bottom" pill does. It is drawn and coloured like the other dashes (in the
    /// foreground tone while the view is at the bottom) and widens with them near the pointer.
    ///
    /// CDXC:SessionChat 2026-12-05 DECISION:
    /// User, of the minimap's dashes: "when i click on the bottom one here then we need to scroll to the bottom of the chat please (add 1 extra one here at the bottom that scrolls me to bottom)". The newest prompt's dash scrolls to the end of the chat rather than to that prompt's top, and an extra dash below it always does; its tooltip is the pill's "Scroll to bottom". The phone has no minimap, so it has neither.
    fn minimap_notify_target(&self, cx: &Context<Self>) -> gpui::EntityId {
        self.transcript_host
            .as_ref()
            .map(|host| host.entity_id())
            .unwrap_or_else(|| cx.entity_id())
    }

    fn minimap_bottom_tick(
        &self,
        index: usize,
        step: Pixels,
        dash_height: Pixels,
        p: &ChatAppearance,
        cx: &Context<Self>,
    ) -> AnyElement {
        let s = p.scale * SPEC.scale;
        let distance = self
            .minimap
            .hovered
            .map_or(usize::MAX, |active| active.abs_diff(index));
        let dash_width = SPEC.dash_widths[distance.min(SPEC.dash_widths.len() - 1)];
        let at_bottom = !super::scroll_bottom::transcript_left_bottom(
            &self.list,
            &self.spliced_height,
            p.scale,
        );
        let color = self.minimap_dash_color(distance, at_bottom, p);
        let label = super::scroll_bottom::label();
        let notify_target = self.minimap_notify_target(cx);
        div()
            .id("chat-minimap-bottom")
            .role(gpui::Role::Button)
            .aria_label(label)
            .h(step)
            .w_full()
            .flex()
            .items_center()
            .justify_end()
            .chat_cursor_pointer()
            .on_hover(cx.listener(move |chat, hovered: &bool, _, cx| {
                let next = hovered.then_some(index);
                if chat.minimap.hovered != next && (*hovered || chat.minimap.hovered == Some(index))
                {
                    chat.minimap.hovered = next;
                    gpui::App::notify(cx, notify_target);
                }
            }))
            .on_click(cx.listener(|chat, _, _, cx| chat.jump_to_bottom(cx)))
            .tooltip(move |window, cx| {
                crate::app::screenshot_mode::tooltip(label).build(window, cx)
            })
            .child(
                div()
                    .h(dash_height)
                    .w(px(dash_width * s))
                    .rounded_full()
                    .bg(color),
            )
            .into_any_element()
    }

    fn render_minimap_column(
        &self,
        p: &ChatAppearance,
        width: Pixels,
        cx: &Context<Self>,
    ) -> AnyElement {
        let bounds = self.minimap.bounds.clone();
        let notify_target = self.minimap_notify_target(cx);
        let column = div()
            // Hidden until the reader hovers this column, the rule session-chat-minimap.css
            // carries as a user decision. The column keeps its width either way, so
            // revealing the rail never moves the transcript under it; when not hovered we skip
            // building the arrows, dashes and list offset queries completely.
            .id("chat-minimap")
            .relative()
            .flex()
            .flex_col()
            .justify_center()
            .flex_shrink_0()
            .w(width)
            .h_full()
            .overflow_hidden()
            .on_hover(cx.listener(move |chat, hovered: &bool, _, cx| {
                if chat.minimap.column_hovered != *hovered {
                    chat.minimap.column_hovered = *hovered;
                    if !*hovered {
                        chat.minimap.hovered = None;
                    }
                    gpui::App::notify(cx, notify_target);
                }
            }));
        if !self.minimap.column_hovered {
            return column
                .child(
                    gpui::canvas(move |rect, _, _| bounds.set(rect), |_, _, _, _| {})
                        .absolute()
                        .size_full(),
                )
                .into_any_element();
        }
        let markers = self.minimap.markers.clone();
        let s = p.scale * SPEC.scale;
        let in_view = self.minimap_in_view(&markers);
        let hovered = self.minimap.hovered;
        let padding = px(SPEC.padding_block * p.scale);
        let top_padding = px(SPEC.top_clearance * p.scale);
        // The two arrows and their gaps above and below the dashes.
        let arrows = px(2.0 * (MINIMAP_ARROW_SIZE + MINIMAP_ARROW_GAP) * p.scale);
        let available = (self.minimap.bounds.get().size.height - padding - top_padding - arrows)
            .max(px(0.0))
            .as_f32();
        let cap = SPEC.max_height * s;
        let height = if available > 0.0 {
            available.min(cap)
        } else {
            cap
        };
        // The bottom tick takes one step of the rail, so the prompts' dashes share what is left.
        let min_step = SPEC.min_step * s;
        let slots = minimap_slots(markers.len(), (height - min_step).max(min_step), min_step);
        let step = px((SPEC.spacing * s).min(height / (slots.len() + 1) as f32));
        let dash_height = px(SPEC.dash_height * s).min(step);
        let mut rail = div()
            .relative()
            .flex()
            .flex_col()
            .flex_shrink_0()
            .w(px(SPEC.rail_width * s))
            .child(
                // The hairline React drew behind the dashes; visual only.
                div()
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .right(px(SPEC.line_offset * s))
                    .w(px(1.0))
                    .bg(p.border.opacity(0.15)),
            );
        let bottom_index = slots.len();
        for (index, turns) in slots.into_iter().enumerate() {
            let distance = hovered.map_or(usize::MAX, |active| active.abs_diff(index));
            // The newest prompt's dash goes to the very bottom (`minimap_bottom_tick`).
            let newest = turns.end == markers.len();
            let dash_width = SPEC.dash_widths[distance.min(SPEC.dash_widths.len() - 1)];
            let shown = turns.start < in_view.end && in_view.start < turns.end;
            let color = self.minimap_dash_color(distance, shown, p);
            // A dash that stands for several turns jumps to, and previews, the first of them.
            let first = turns.start;
            let marker = &markers[first];
            let item = marker.item;
            let prompt = marker.prompt.clone();
            let reply = marker.reply.clone();
            let appearance = p.clone();
            rail = rail.child(
                div()
                    .id(("chat-minimap-dash", index))
                    .h(step)
                    .w_full()
                    .flex()
                    .items_center()
                    .justify_end()
                    .chat_cursor_pointer()
                    .on_hover(cx.listener(move |chat, hovered: &bool, _, cx| {
                        let next = hovered.then_some(index);
                        if chat.minimap.hovered != next
                            && (*hovered || chat.minimap.hovered == Some(index))
                        {
                            chat.minimap.hovered = next;
                            gpui::App::notify(cx, notify_target);
                        }
                    }))
                    .on_click(cx.listener(move |chat, _, _, cx| {
                        if newest {
                            chat.jump_to_bottom(cx);
                        } else {
                            chat.minimap_jump(item, cx);
                        }
                    }))
                    .tooltip(move |window, cx| {
                        let (prompt, reply) = (prompt.clone(), reply.clone());
                        let appearance = appearance.clone();
                        gpui_component::tooltip::Tooltip::element(move |_, cx| {
                            minimap_preview_card(first, &prompt, &reply, &appearance, cx)
                        })
                        .build(window, cx)
                    })
                    .child(
                        div()
                            .h(dash_height)
                            .w(px(dash_width * s))
                            .rounded_full()
                            .bg(color),
                    ),
            );
        }
        rail = rail.child(self.minimap_bottom_tick(bottom_index, step, dash_height, p, cx));
        column
            .pt(top_padding)
            .pb(padding)
            .pr(px(SPEC.line_offset * s))
            .gap(px(MINIMAP_ARROW_GAP * p.scale))
            .child(self.minimap_arrow(true, p, cx))
            .child(rail)
            .child(self.minimap_arrow(false, p, cx))
            .child(
                gpui::canvas(move |rect, _, _| bounds.set(rect), |_, _, _, _| {})
                    .absolute()
                    .size_full(),
            )
            .into_any_element()
    }

    /// The transcript, with the rail beside it and a matching gutter opposite, so
    /// the rows stay centered on the composer.
    ///
    /// CDXC:SessionChat 2026-09-26 DECISION:
    /// The user asked to move the rail from the left side of the chat to the right side.
    ///
    /// CDXC:SessionChat 2026-09-18 WHY:
    /// React floated its rail over the transcript, which cost the rows no width. A native overlay
    /// on an interactive region is out (AGENTS.md layout discipline), so the rail is a real column
    /// that may only eat the empty margin beside the centered rows. On a pane too narrow to have
    /// that margin the rail is dropped rather than made to wrap the text earlier than React did.
    pub(super) fn minimap_row(&self, transcript: AnyElement, cx: &Context<Self>) -> AnyElement {
        let p = ChatAppearance::current_with_glass(
            &self.snapshot,
            crate::app::helpers::window_glass_active_for(self.main_window),
        );
        // Rows on their way may reach into the margins, and in Flow over the pane (glide.rs).
        let reach = self.glide.reach().unwrap_or_default();
        let Some(width) = self.minimap_gutter(&p) else {
            if reach == px(0.0) {
                return transcript;
            }
            return div()
                .flex()
                .flex_col()
                .flex_1()
                .min_h_0()
                .mx(-reach)
                .child(transcript)
                .into_any_element();
        };
        div()
            .flex()
            .flex_row()
            .flex_1()
            .min_h_0()
            .w_full()
            .child(div().flex_shrink_0().w(width))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .when(self.glide.running(), |rows| rows.mx(-width - reach))
                    .min_w_0()
                    .min_h_0()
                    .child(transcript),
            )
            .child(self.render_minimap_column(&p, width, cx))
            .into_any_element()
    }
}

/// The turns each dash stands for, top to bottom. Every turn keeps its own dash while they fit
/// `height` at least `min_step` apart; past that, neighbouring turns share a dash in equal runs, so
/// the rail never grows and every dash still maps to the turns at its height.
///
/// CDXC:SessionChat 2026-10-04 DECISION:
/// User: "for very long convo let's please limit the height of the side history thing … it's overlapping with the fork indicator too on the top right". The rail stops at `maxHeight` in minimap.json and starts `topClearance` below the column's top, under the fork button, instead of running the pane's full height.
fn minimap_slots(turns: usize, height: f32, min_step: f32) -> Vec<Range<usize>> {
    let fit = ((height / min_step.max(1.0)).floor() as usize).max(1);
    let slots = turns.min(fit);
    (0..slots)
        .map(|slot| slot * turns / slots..(slot + 1) * turns / slots)
        .collect()
}

/// A dash's hover card: the prompt, then the reply in the muted tone, as Markdown.
///
/// CDXC:SessionChat 2026-09-26 DECISION:
/// The user asked for a card that is not so wide: it has a max width, renders Markdown, and shows
/// only the first 7 lines instead of the whole message. gx-chat-core cuts the source to those lines;
/// the card clips at the same number of rows, so a long line that wraps cannot grow it either. A
/// paragraph gap is one row, which keeps every block on the row grid and the clip between rows.
///
/// CDXC:SessionChat 2026-09-27 WHY:
/// The card is plain block boxes on purpose. As a min-width-0 flex column, taffy 0.13 (the GPUI
/// upgrade) sized it to almost no width inside the tooltip, which is measured at its min-content
/// size, so the text wrapped one glyph per line and the bubble showed as a thin empty strip.
fn minimap_preview_card(
    index: usize,
    prompt: &SharedString,
    reply: &SharedString,
    p: &ChatAppearance,
    cx: &App,
) -> AnyElement {
    let row = SPEC.preview_line_height * p.scale;
    let font_size = px(SPEC.preview_font_size * p.scale);
    let mut style = super::markdown_style::text_style(p);
    style.is_dark = !p.light;
    style.highlight_theme = super::markdown_style::highlight_theme(p.light);
    style.paragraph_gap = rems(row / 16.0);
    style.heading_base_font_size = font_size;
    style = style.heading_font_size(|_, base| base);
    style.heading = StyleRefinement::default()
        .font_weight(FontWeight::SEMIBOLD)
        .pt(px(0.0))
        .pb(style.paragraph_gap);
    style.list = StyleRefinement::default();
    let body = |id: &'static str, text: &SharedString| {
        TextView::markdown((id, index), text.clone())
            .selectable(false)
            .style(style.clone())
            .text_size(font_size)
            .line_height(px(row))
    };
    div()
        .py(px(4.0 * p.scale))
        .child(
            div()
                .max_w(px(SPEC.preview_max_width * p.scale))
                .max_h(px(row * SPEC.preview_lines as f32))
                .overflow_hidden()
                .child(body("chat-minimap-prompt", prompt))
                .when(!reply.is_empty(), |card| {
                    card.child(div().pt(px(row)).child(
                        body("chat-minimap-reply", reply).text_color(cx.theme().muted_foreground),
                    ))
                }),
        )
        .into_any_element()
}
