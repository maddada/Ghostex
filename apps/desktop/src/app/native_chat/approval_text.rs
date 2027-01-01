//! Renders `gx-chat-core` `ApprovalDisplay` spans (`text`, `marker`, `gap`) across every desktop
//! and GPUI web approval surface: hook approval card, dock approval row, permission notice card,
//! relayed approval card, board Needs you card, and connector approval card.
//!
//! Uses the existing warning tone hue (`tone_look("warning", p)`) for hidden/bidi/control/escape
//! markers and the existing muted chip tint for the `… N characters hidden …` gap, plus the
//! existing muted text expand toggle (`Show full command` / `Show less`).

use super::{appearance::ChatAppearance, tone_card::tone_look};
use crate::app::native_chat::cursor::ChatCursor as _;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, FontWeight, HighlightStyle, InteractiveElement as _, IntoElement,
    ParentElement as _, Stateful, StatefulInteractiveElement as _, Styled as _, StyledText, div,
    px,
};
use serde_json::Value;
use std::ops::Range;

/// Whether `display` has a shortened start + gap + end form that can be expanded to `full`.
pub(super) fn has_short(display: &Value) -> bool {
    display["short"]
        .as_array()
        .is_some_and(|spans| !spans.is_empty())
}

/// Number of original characters omitted in `display["short"]` (0 when not shortened).
pub(super) fn omitted_chars(display: &Value) -> u64 {
    display["omittedChars"].as_u64().unwrap_or(0)
}

/// Whether `display` carries any visible spans (either `short` or `full`).
pub(super) fn has_spans(display: &Value) -> bool {
    display["full"]
        .as_array()
        .is_some_and(|spans| !spans.is_empty())
}

fn marker_highlight(p: &ChatAppearance) -> HighlightStyle {
    let hue = tone_look("warning", p).hue.unwrap_or(p.foreground);
    HighlightStyle {
        color: Some(hue),
        background_color: Some(hue.opacity(if p.light { 0.16 } else { 0.20 })),
        font_weight: Some(FontWeight::SEMIBOLD),
        ..Default::default()
    }
}

fn gap_highlight(p: &ChatAppearance) -> HighlightStyle {
    HighlightStyle {
        color: Some(p.muted),
        background_color: Some(p.foreground.opacity(if p.light { 0.08 } else { 0.10 })),
        ..Default::default()
    }
}

fn spans_array<'a>(display: &'a Value, expanded: bool) -> Option<&'a [Value]> {
    if !expanded {
        if let Some(short) = display["short"].as_array().filter(|s| !s.is_empty()) {
            return Some(short.as_slice());
        }
    }
    display["full"]
        .as_array()
        .filter(|s| !s.is_empty())
        .map(Vec::as_slice)
}

/// Renders multi-line approval text (a command, script, or arguments block) with every marker and
/// gap span highlighted, splitting lines so blank lines keep their height and long lines wrap.
pub(super) fn render_spans(
    display: &Value,
    fallback: &str,
    expanded: bool,
    p: &ChatAppearance,
) -> AnyElement {
    let Some(spans) = spans_array(display, expanded) else {
        return render_plain_lines(&crate::app::screenshot_mode::masked_string(fallback));
    };
    let marker_style = marker_highlight(p);
    let gap_style = gap_highlight(p);
    let mut lines: Vec<(String, Vec<(Range<usize>, HighlightStyle)>)> =
        vec![(String::new(), Vec::new())];
    for span in spans {
        let kind = span["kind"].as_str().unwrap_or("text");
        let text = span["text"].as_str().unwrap_or_default();
        let style = match kind {
            "marker" => Some(marker_style),
            "gap" => Some(gap_style),
            _ => None,
        };
        for (idx, part) in text.split('\n').enumerate() {
            if idx > 0 {
                lines.push((String::new(), Vec::new()));
            }
            if part.is_empty() {
                continue;
            }
            let (line_text, highlights) = lines.last_mut().expect("at least one line");
            let start = line_text.len();
            line_text.push_str(part);
            if let Some(style) = style {
                highlights.push((start..line_text.len(), style));
            }
        }
    }
    div()
        .w_full()
        .min_w_0()
        .flex()
        .flex_col()
        .children(lines.into_iter().map(|(line_text, highlights)| {
            let row = div().min_w_0().whitespace_normal();
            if line_text.is_empty() {
                row.child(" ").into_any_element()
            } else if highlights.is_empty() {
                row.child(line_text).into_any_element()
            } else {
                row.child(StyledText::new(line_text).with_highlights(highlights))
                    .into_any_element()
            }
        }))
        .into_any_element()
}

fn render_plain_lines(text: &str) -> AnyElement {
    div()
        .w_full()
        .min_w_0()
        .flex()
        .flex_col()
        .children(text.split('\n').map(|line| {
            div()
                .min_w_0()
                .whitespace_normal()
                .child(if line.is_empty() {
                    " ".to_string()
                } else {
                    line.to_string()
                })
        }))
        .into_any_element()
}

/// Renders single-line / inline approval text (file path, title, detail, reason) with marker
/// highlights when `display` carries spans, otherwise falls back to `fallback`.
pub(super) fn render_inline(display: &Value, fallback: &str, p: &ChatAppearance) -> AnyElement {
    let Some(spans) = spans_array(display, true) else {
        // Broadcast mode: a fallback may be a value the core keeps real for its action (a
        // command, a path), so it is masked where it is drawn.
        return crate::app::screenshot_mode::masked_string(fallback).into_any_element();
    };
    let marker_style = marker_highlight(p);
    let gap_style = gap_highlight(p);
    let mut text = String::new();
    let mut highlights: Vec<(Range<usize>, HighlightStyle)> = Vec::new();
    for span in spans {
        let kind = span["kind"].as_str().unwrap_or("text");
        let piece = span["text"].as_str().unwrap_or_default();
        if piece.is_empty() {
            continue;
        }
        let start = text.len();
        text.push_str(piece);
        match kind {
            "marker" => highlights.push((start..text.len(), marker_style)),
            "gap" => highlights.push((start..text.len(), gap_style)),
            _ => {}
        }
    }
    if highlights.is_empty() {
        text.into_any_element()
    } else {
        StyledText::new(text)
            .with_highlights(highlights)
            .into_any_element()
    }
}

/// The command box an approval shows, matching [`super::tone_card::command_box`] with highlighted
/// hidden/bidi/control/escape markers and optional shortened start + gap + end preview.
pub(super) fn command_box_display(
    display: &Value,
    fallback: &str,
    shell: bool,
    expanded: bool,
    whole: bool,
    p: &ChatAppearance,
) -> AnyElement {
    let s = p.scale;
    div()
        .min_w_0()
        .px(px(12.0 * s))
        .py(px(10.0 * s))
        .rounded(px(9.0 * s))
        .border_1()
        .border_color(p.control_border.opacity(0.65))
        .bg(if p.window_glass && !p.light {
            super::markdown_style::fenced_code_fill(p)
        } else {
            p.background.opacity(0.7)
        })
        .child(
            div()
                .id("tone-command")
                .when(!whole, |row| row.max_h(px(160.0 * s)).overflow_y_scroll())
                .font_family(super::fonts::CHAT_MONO)
                .text_size(px(12.6 * s))
                .line_height(px(20.0 * s))
                .text_color(p.foreground.opacity(0.9))
                .flex()
                .when(shell, |row| {
                    row.child(div().flex_shrink_0().text_color(p.muted).child("$ "))
                })
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(render_spans(display, fallback, expanded, p)),
                ),
        )
        .into_any_element()
}

/// The muted inline toggle beneath a shortened approval command (`Show full command` / `Show less`),
/// reusing the existing expand pattern from `relayed_approval.rs` and `work_cards/`.
pub(super) fn expand_toggle(
    id: impl Into<gpui::ElementId>,
    expanded: bool,
    omitted: u64,
    more_label: &'static str,
    less_label: &'static str,
    p: &ChatAppearance,
) -> Stateful<gpui::Div> {
    let s = p.scale;
    let aria = if expanded {
        "Show less of the command".to_string()
    } else if omitted > 0 {
        format!(
            "Show full command, {} hidden",
            ghostex_gx_protocol::plural(omitted, "character", "characters")
        )
    } else {
        "Show full command".to_string()
    };
    div()
        .id(id)
        .role(gpui::Role::Button)
        .aria_label(aria)
        .self_start()
        .text_size(px(12.0 * s))
        .text_color(p.muted)
        .chat_cursor_pointer()
        .hover(|style| style.text_color(p.foreground))
        .child(if expanded { less_label } else { more_label })
}
