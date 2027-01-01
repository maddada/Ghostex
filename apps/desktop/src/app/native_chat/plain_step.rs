//! A command that waits for the user, in plain words (gx-chat-core questions/plain_step.rs): what it
//! touches in a box of its own, why it waits, the agent's note, and the command folded under them
//! as code with the lines that made it stop marked. Drawn by every card that quotes a command, in
//! the chat and in the full Inbox.

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, ClickEvent, FontWeight, HighlightStyle, Hsla, InteractiveElement as _,
    IntoElement as _, ParentElement as _, SharedString, StatefulInteractiveElement as _,
    Styled as _, StyledText, Window, div, px,
};
use serde_json::Value;

use super::cursor::ChatCursor as _;
use super::{appearance::ChatAppearance, state::NativeChatView, tone_card::tone_look};
use crate::app::screenshot_mode::{masked_command, masked_string};

const TEXT: f32 = 14.0;
const LINE: f32 = 21.0;
const CODE: f32 = 12.5;
const CODE_LINE: f32 = 19.0;
/// An opened command scrolls inside its card past this, so the answers stay in view.
const CODE_MAX: f32 = 280.0;

fn text<'a>(value: &'a Value, key: &str) -> &'a str {
    value[key].as_str().unwrap_or_default()
}

/// The colours of the surface it is drawn on.
#[derive(Clone, Copy)]
pub(crate) struct StepLook {
    pub scale: f32,
    pub ink: Hsla,
    pub muted: Hsla,
    pub fill: Hsla,
    pub danger: Hsla,
    pub warning: Hsla,
}

impl StepLook {
    fn of_chat(p: &ChatAppearance) -> Self {
        Self {
            scale: p.scale,
            ink: p.foreground,
            muted: p.card_muted,
            fill: p.foreground.opacity(0.05),
            danger: p.error(),
            warning: tone_look("warning", p).hue.unwrap_or(p.foreground),
        }
    }
}

/// Whether the card has words of its own, with the command under them.
pub(crate) fn folds(step: &Value) -> bool {
    step["folds"] == true
}

/// Whether the command shows: one the words can't name starts open. `pressed` when the user
/// pressed the line an odd number of times.
pub(crate) fn shows(step: &Value, pressed: bool) -> bool {
    (step["open"] == true) != pressed
}

/// One line of text with its hidden characters marked. In Broadcast mode the words are masked
/// here: the chat core masked its own, and the full Inbox's come as they are.
fn marked_line(
    spans: impl Iterator<Item = (bool, String)>,
    look: &StepLook,
    code: bool,
) -> AnyElement {
    let mut line = String::new();
    let mut highlights = Vec::new();
    for (marker, piece) in spans {
        let start = line.len();
        line.push_str(&piece);
        if marker {
            highlights.push((
                start..line.len(),
                HighlightStyle {
                    color: Some(look.warning),
                    background_color: Some(look.warning.opacity(0.18)),
                    font_weight: Some(FontWeight::SEMIBOLD),
                    ..Default::default()
                },
            ));
        }
    }
    let masked = if code {
        masked_command(line.clone())
    } else {
        masked_string(line.clone())
    };
    if masked != line || highlights.is_empty() {
        return masked.into_any_element();
    }
    StyledText::new(line)
        .with_highlights(highlights)
        .into_any_element()
}

fn pieces(display: &Value) -> Vec<(bool, String)> {
    (display["full"].as_array().into_iter().flatten())
        .map(|span| (span["kind"] != "text", text(span, "text").to_string()))
        .collect()
}

/// The display's lines, each with its own pieces.
fn lines(display: &Value) -> Vec<Vec<(bool, String)>> {
    let mut lines = vec![Vec::new()];
    for (marker, piece) in pieces(display) {
        for (at, part) in piece.split('\n').enumerate() {
            if at > 0 {
                lines.push(Vec::new());
            }
            if let (false, Some(line)) = (part.is_empty(), lines.last_mut()) {
                line.push((marker, part.to_string()));
            }
        }
    }
    lines
}

/// The block under a card's title. `toggle` opens and folds the command.
pub(crate) fn draw(
    step: &Value,
    id: &str,
    open: bool,
    look: StepLook,
    toggle: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> gpui::Div {
    let s = look.scale;
    let targets: Vec<&Value> = step["targets"].as_array().into_iter().flatten().collect();
    let targets = (!targets.is_empty()).then(|| {
        div()
            .w_full()
            .min_w_0()
            .flex()
            .flex_col()
            .px(px(10.0 * s))
            .py(px(7.0 * s))
            .rounded(px(7.0 * s))
            .bg(look.fill)
            .font_family(super::fonts::CHAT_MONO)
            .text_size(px(13.0 * s))
            .line_height(px(20.0 * s))
            .text_color(look.ink)
            .children(targets.into_iter().map(|target| {
                div().min_w_0().whitespace_normal().child(marked_line(
                    pieces(target).into_iter(),
                    &look,
                    false,
                ))
            }))
    });
    let words = |child: AnyElement, color: Hsla| {
        div()
            .min_w_0()
            .whitespace_normal()
            .text_size(px(TEXT * s))
            .line_height(px(LINE * s))
            .text_color(color)
            .child(child)
    };
    let why = text(step, "why");
    let column = div()
        .w_full()
        .min_w_0()
        .flex()
        .flex_col()
        .gap(px(9.0 * s))
        .children(targets)
        .when(!why.is_empty(), |column| {
            column.child(words(masked_string(why).into_any_element(), look.ink))
        })
        .when(step["note"].is_object(), |column| {
            let note = pieces(&step["note"]).into_iter();
            column.child(words(marked_line(note, &look, false), look.muted))
        });
    if !folds(step) {
        return column;
    }
    let label =
        SharedString::from(text(step, if open { "hideLabel" } else { "showLabel" }).to_string());
    let real = match text(step, "copyCommand") {
        "" => text(step, "command"),
        real => real,
    }
    .to_string();
    let link = |name: &str, label: SharedString| {
        div()
            .id(SharedString::from(format!("step-{name}:{id}")))
            .role(gpui::Role::Button)
            .aria_label(label.clone())
            .chat_cursor_pointer()
            .text_size(px(13.0 * s))
            .line_height(px(18.0 * s))
            .text_color(look.muted)
            .hover(move |link| link.text_color(look.ink))
            .child(label)
    };
    let head = div()
        .w_full()
        .flex()
        .items_center()
        .justify_between()
        .gap(px(12.0 * s))
        .child(link("toggle", label).on_click(move |event, window, cx| {
            cx.stop_propagation();
            toggle(event, window, cx);
        }))
        .when(open, |head| {
            head.child(link("copy", "Copy".into()).on_click(move |_, _, cx| {
                cx.stop_propagation();
                crate::app::helpers::gpui_copy_to_clipboard(
                    gpui::ClipboardItem::new_string(real.clone()),
                    cx,
                );
            }))
        });
    let column = column.child(head);
    if !open {
        return column;
    }
    let marked: Vec<u64> = (step["marked"].as_array().into_iter().flatten())
        .filter_map(Value::as_u64)
        .collect();
    let code = div()
        .id(SharedString::from(format!("step-code:{id}")))
        .w_full()
        .min_w_0()
        .max_h(px(CODE_MAX * s))
        .overflow_y_scroll()
        .py(px(7.0 * s))
        .rounded(px(7.0 * s))
        .bg(look.fill)
        .font_family(super::fonts::CHAT_MONO)
        .text_size(px(CODE * s))
        .line_height(px(CODE_LINE * s))
        .text_color(look.ink)
        .children(
            (lines(&step["commandDisplay"]).into_iter().enumerate()).map(|(at, line)| {
                let marked = marked.contains(&(at as u64));
                div()
                    .min_w_0()
                    .whitespace_normal()
                    .pl(px(8.0 * s))
                    .pr(px(10.0 * s))
                    .border_l_2()
                    .border_color(if marked {
                        look.danger
                    } else {
                        gpui::transparent_black()
                    })
                    .when(marked, |row| row.bg(look.danger.opacity(0.14)))
                    .child(if line.is_empty() {
                        " ".into_any_element()
                    } else {
                        marked_line(line.into_iter(), &look, true)
                    })
            }),
        );
    let cut = text(step, "commandCut");
    column.child(code).when(!cut.is_empty(), |column| {
        column.child(words(cut.to_string().into_any_element(), look.muted))
    })
}

/// About how tall [`draw`] is at scale 1 in `width`, for a panel that opens at its size.
pub(super) fn estimated_height(step: &Value, width: f32) -> f32 {
    let wrapped = |words: &str, letter: f32| -> f32 {
        words
            .lines()
            .map(|line| {
                (line.chars().count() as f32 * letter / width)
                    .ceil()
                    .max(1.0)
            })
            .sum()
    };
    let targets: Vec<&Value> = step["targets"].as_array().into_iter().flatten().collect();
    let mut height = 0.0;
    if !targets.is_empty() {
        let rows: f32 = (targets.iter())
            .map(|target| wrapped(text(target, "fullText"), 7.8))
            .sum();
        height += rows * 20.0 + 14.0 + 9.0;
    }
    for words in [text(step, "why"), text(&step["note"], "fullText")] {
        if !words.is_empty() {
            height += wrapped(words, 6.9) * LINE + 9.0;
        }
    }
    if folds(step) {
        height += 18.0;
        if shows(step, false) {
            let code = text(&step["commandDisplay"], "fullText");
            height += 9.0 + (wrapped(code, 7.5) * CODE_LINE + 14.0).min(CODE_MAX);
        }
    }
    height
}

impl NativeChatView {
    /// The plain words of a card in the chat, `None` for a card without them.
    pub(super) fn plain_step(
        &self,
        step: &Value,
        key: &str,
        p: &ChatAppearance,
        cx: &gpui::Context<Self>,
    ) -> Option<AnyElement> {
        if !step.is_object() {
            return None;
        }
        let fold = format!("plain-step:{key}");
        let open = shows(step, self.expanded.contains(&fold));
        let toggle = cx.listener(move |this, _: &ClickEvent, _, cx| {
            if !this.expanded.remove(&fold) {
                this.expanded.insert(fold.clone());
            }
            cx.notify();
        });
        Some(draw(step, key, open, StepLook::of_chat(p), toggle).into_any_element())
    }
}
