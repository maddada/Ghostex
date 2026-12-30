//! The Chat Box and Chat Transcript previews: a small chat drawn with the chat's own shapes,
//! showing what the saved settings show. A part a change brings in grows in with a highlight; a
//! part it takes away is outlined with a dashed line, then folds out. The parts of the row the
//! pointer is on are outlined.
//!
//! CDXC:Settings 2026-12-10 WHY:
//! The previews are drawn, not the real chat scaled down, for the reason the Sidebar and
//! Experience previews are (sidebar_look/preview.rs): the chat renderer draws a live session's
//! document from the chat core, which the Settings window does not hold, and GPUI cannot scale an
//! element tree. The highlights are the page's foreground, never a colour, so nothing reads as an
//! accent.
use super::super::super::super::super::native_modal_kit::*;
use super::super::super::super::palette::SettingsPalette;
use super::motion::{ChatLookMotion, Look, Part};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _, Pixels, Rgba,
    Styled as _, div, px, relative, rgb,
};
use gpui_component::{h_flex, v_flex};
use std::collections::HashMap;

/// The preview's scale: the chat's own sizes times this.
const SCALE: f32 = 0.9;

pub(super) fn z(size: f32) -> Pixels {
    px(size * SCALE)
}

pub(super) fn icon(path: &'static str, size: f32, color: Rgba) -> gpui::Svg {
    modal_icon(path, size * SCALE, color)
}

/// The colours the previews draw with, from the Settings palette.
pub(super) struct Ink {
    pub(super) window: Rgba,
    pub(super) card: Rgba,
    pub(super) line: Rgba,
    pub(super) fg: Rgba,
    pub(super) muted: Rgba,
    pub(super) dim: Rgba,
    /// Your messages' bubble and band.
    pub(super) mine: Rgba,
    /// An agent reply's bubble.
    pub(super) reply: Rgba,
    pub(super) selection: Rgba,
    pub(super) added: Rgba,
    pub(super) removed: Rgba,
    pub(super) warn: Rgba,
}

impl Ink {
    pub(super) fn new(p: &SettingsPalette) -> Self {
        let tone = |dark: u32, light: u32| rgb(if p.light { light } else { dark });
        Self {
            window: p.surface,
            card: p.raised,
            line: p.hairline,
            fg: p.foreground,
            muted: p.muted,
            dim: css_mix(p.muted, 0.7, p.surface),
            mine: css_mix(p.foreground, 0.1, p.surface),
            reply: css_mix(p.foreground, 0.05, p.surface),
            selection: tone(0x2f4d7a, 0xb7d0f5),
            added: tone(0x7fbf7f, 0x2f7d32),
            removed: tone(0xc98585, 0xb44444),
            warn: tone(0xd6a740, 0xa87a12),
        }
    }
}

/// What a preview needs from the page: whether each part shows, and how it moves.
pub(super) struct PreviewState<'a> {
    pub(super) shown: &'a HashMap<Part, bool>,
    pub(super) motion: &'a ChatLookMotion,
}

impl PreviewState<'_> {
    pub(super) fn shows(&self, part: Part) -> bool {
        self.shown.get(&part).copied().unwrap_or(false)
    }

    pub(super) fn look(&self, part: Part) -> Look {
        self.motion.look(part, self.shows(part))
    }
}

/// The highlight, the going-away outline or the pointed-at outline around a part, all in the
/// page's foreground.
pub(super) fn marked(look: Look, ink: &Ink, content: impl IntoElement) -> gpui::Div {
    let edge = if look.leaving {
        css_fade(ink.muted, 0.9)
    } else if look.glow > 0.0 {
        css_fade(ink.fg, 0.6 * look.glow)
    } else if look.lit {
        css_fade(ink.fg, 0.45)
    } else {
        css_fade(ink.fg, 0.0)
    };
    div()
        .rounded(z(6.0))
        .border_1()
        .border_color(hsla(edge))
        .when(look.leaving, |this| this.border_dashed().opacity(0.55))
        .when(look.glow > 0.0, |this| {
            this.bg(hsla(css_fade(ink.fg, 0.12 * look.glow)))
        })
        .child(content)
}

/// A part in a row: `width` (with its `gap` before it) times how much of it shows.
pub(super) fn inline_part(
    look: Look,
    width: f32,
    gap: f32,
    ink: &Ink,
    content: impl IntoElement,
) -> AnyElement {
    if look.size <= 0.0 {
        return div().into_any_element();
    }
    div()
        .flex_shrink_0()
        .w(z((width + gap) * look.size))
        .overflow_hidden()
        .opacity(look.size)
        .child(
            h_flex().w(z(width + gap)).pl(z(gap)).child(
                marked(look, ink, content)
                    .w(z(width))
                    .flex()
                    .items_center()
                    .justify_center(),
            ),
        )
        .into_any_element()
}

/// A part on its own line, `height` tall, times how much of it shows.
pub(super) fn block_part(
    look: Look,
    height: f32,
    ink: &Ink,
    content: impl IntoElement,
) -> AnyElement {
    if look.size <= 0.0 {
        return div().into_any_element();
    }
    div()
        .w_full()
        .flex_shrink_0()
        .h(z(height * look.size))
        .overflow_hidden()
        .opacity(look.size)
        .child(marked(look, ink, content).w_full().h(z(height)))
        .into_any_element()
}

pub(super) fn label(text: impl Into<gpui::SharedString>, size: f32, color: Rgba) -> gpui::Div {
    let size = size.max(crate::app::window::native_modal_kit::UI_TEXT_MIN);
    div()
        .text_size(z(size))
        .line_height(z(size * 1.4))
        .text_color(hsla(color))
        .whitespace_nowrap()
        .child(text.into())
}

/// A line of text that may wrap, for message bodies.
fn text(body: &'static str, size: f32, color: Rgba) -> gpui::Div {
    let size = size.max(crate::app::window::native_modal_kit::UI_TEXT_MIN);
    div()
        .text_size(z(size))
        .line_height(z(size * 1.45))
        .text_color(hsla(color))
        .child(crate::app::window::native_modal_kit::tr_text(body))
}

/// The preview's frame: a window-coloured card with a hairline edge, cut off where its room ends.
fn frame(id: &'static str) -> gpui::Stateful<gpui::Div> {
    v_flex()
        .id(id)
        .w_full()
        .min_h_0()
        .rounded(z(14.0))
        .border_1()
        .overflow_hidden()
}

/// The Chat Box page's preview: the end of a chat, the working line, the cards above the chat
/// box, the chat box itself and what sits under it.
pub(super) fn box_preview(
    p: &SettingsPalette,
    state: &PreviewState,
    mod_key: &str,
    min_lines: usize,
) -> AnyElement {
    let ink = Ink::new(p);
    let two_escapes = state.look(Part::TwoEscapes);
    let working = h_flex()
        .h(z(24.0))
        .px(z(4.0))
        .gap(z(6.0))
        .items_center()
        .child(icon("titlebar/loader2.svg", 12.0, ink.muted))
        .child(label("Working · 24s", 12.5, ink.muted))
        .child(div().flex_1())
        .child(
            marked(
                two_escapes,
                &ink,
                label(
                    if state.shows(Part::TwoEscapes) {
                        "Esc Esc to interrupt"
                    } else {
                        "Esc to interrupt"
                    },
                    11.5,
                    ink.dim,
                ),
            )
            .px(z(4.0)),
        );
    let reply = v_flex()
        .px(z(4.0))
        .gap(z(4.0))
        .child(text(
            "I found the flaky test: it reads the clock twice. Fixing it now, then I'll run the suite again.",
            13.0,
            ink.fg,
        ));
    let branch_card = h_flex()
        .size_full()
        .px(z(10.0))
        .gap(z(8.0))
        .items_center()
        .rounded(z(8.0))
        .border_1()
        .border_color(hsla(css_fade(ink.warn, 0.45)))
        .bg(hsla(css_fade(ink.warn, 0.08)))
        .child(icon("titlebar/git-branch.svg", 13.0, ink.warn))
        .child(div().flex_1().min_w_0().overflow_hidden().child(label(
            "Branch changed to main",
            12.5,
            ink.fg,
        )))
        .child(
            div()
                .px(z(8.0))
                .py(z(2.0))
                .rounded(z(6.0))
                .border_1()
                .border_color(hsla(ink.line))
                .child(label("Switch back", 11.5, ink.fg)),
        );
    let queued = h_flex()
        .size_full()
        .px(z(10.0))
        .gap(z(8.0))
        .items_center()
        .rounded(z(8.0))
        .bg(hsla(ink.reply))
        .child(icon("titlebar/clock.svg", 12.0, ink.muted))
        .child(div().flex_1().min_w_0().overflow_hidden().child(label(
            "Then run the whole suite",
            12.5,
            ink.fg,
        )))
        .child(label("Queued · Tab", 11.0, ink.dim));
    v_flex()
        .min_h_0()
        .child(
            frame("chat-box-preview")
                .border_color(hsla(ink.line))
                .bg(hsla(ink.window))
                // In a lower room the end of the chat stays: the chat box is what the rows change.
                .justify_end()
                .child(
                    v_flex()
                        .w_full()
                        .flex_shrink_0()
                        .p(z(12.0))
                        .gap(z(8.0))
                        .child(reply)
                        .child(working)
                        .child(block_part(
                            state.look(Part::BranchCard),
                            36.0,
                            &ink,
                            branch_card,
                        ))
                        .child(block_part(
                            state.look(Part::QueuedMessage),
                            32.0,
                            &ink,
                            queued,
                        ))
                        .child(composer(&ink, state, min_lines))
                        .child(send_hint(&ink, state, mod_key))
                        .child(block_part(
                            state.look(Part::StatusLine),
                            22.0,
                            &ink,
                            h_flex()
                                .size_full()
                                .px(z(6.0))
                                .gap(z(10.0))
                                .items_center()
                                .child(label("Opus", 11.5, ink.muted))
                                .child(label("42% context", 11.5, ink.muted))
                                .child(label("main", 11.5, ink.muted)),
                        )),
                ),
        )
        .into_any_element()
}

/// The chat box: what you are typing, then its row of buttons.
fn composer(ink: &Ink, state: &PreviewState, min_lines: usize) -> AnyElement {
    const LINE: f32 = 19.0;
    let list = state.look(Part::AutoList);
    let caret = div().w(px(1.5)).h(z(15.0)).bg(hsla(ink.fg));
    let typing: AnyElement = if state.shows(Part::AutoList) || list.leaving {
        marked(
            list,
            ink,
            v_flex()
                .px(z(4.0))
                .child(label("1. Fix the flaky clock test", 13.5, ink.fg))
                .child(
                    h_flex()
                        .items_center()
                        .child(label("2. ", 13.5, ink.fg))
                        .child(caret),
                ),
        )
        .into_any_element()
    } else {
        h_flex()
            .px(z(5.0))
            .items_center()
            .child(label("Fix the flaky clock test", 13.5, ink.fg))
            .child(caret)
            .into_any_element()
    };
    // Tab's indent: the line starts further in.
    let indent = state.look(Part::TabIndents);
    let typing = if indent.size > 0.0 {
        h_flex()
            .items_start()
            .child(
                marked(indent, ink, div().h(z(LINE - 2.0)))
                    .flex_shrink_0()
                    .w(z(22.0 * indent.size)),
            )
            .child(typing)
            .into_any_element()
    } else {
        typing
    };
    // The lines the box keeps free under a short text.
    let lines = state.look(Part::MinLines);
    let typing = marked(lines, ink, typing).min_h(z(LINE * min_lines.max(1) as f32));
    let chip = |text: &'static str, path: &'static str| {
        h_flex()
            .gap(z(4.0))
            .px(z(6.0))
            .h(z(22.0))
            .items_center()
            .rounded(z(11.0))
            .border_1()
            .border_color(hsla(ink.line))
            .child(icon(path, 11.0, ink.muted))
            .child(label(text, 11.5, ink.muted))
    };
    let tools = h_flex()
        .items_center()
        .child(chip("main", "titlebar/git-branch.svg"))
        .child(div().flex_1())
        .child(inline_part(
            state.look(Part::TerminalButton),
            22.0,
            4.0,
            ink,
            icon("titlebar/terminal-2.svg", 15.0, ink.muted),
        ))
        .child(
            div()
                .ml(z(8.0))
                .size(z(26.0))
                .flex()
                .items_center()
                .justify_center()
                .rounded_full()
                .bg(hsla(ink.fg))
                .child(icon("titlebar/arrow-up.svg", 14.0, ink.window)),
        );
    marked(
        state.look(Part::Composer),
        ink,
        v_flex()
            .rounded(z(12.0))
            .border_1()
            .border_color(hsla(ink.line))
            .bg(hsla(ink.card))
            .p(z(10.0))
            .gap(z(10.0))
            .child(
                h_flex()
                    .items_start()
                    .child(div().flex_1().min_w_0().child(typing))
                    .child(inline_part(
                        state.look(Part::MaximizeButton),
                        22.0,
                        4.0,
                        ink,
                        icon("titlebar/maximize.svg", 14.0, ink.muted),
                    )),
            )
            .child(tools),
    )
    .rounded(z(14.0))
    .into_any_element()
}

/// The line under the chat box naming the keys that send and add a line.
fn send_hint(ink: &Ink, state: &PreviewState, mod_key: &str) -> AnyElement {
    let words = if state.shows(Part::ModEnterSends) {
        ghostex_i18n::tr_args("{key} sends · Enter adds a line", &[("key", mod_key)])
    } else {
        ghostex_i18n::tr("Enter sends · Shift+Enter adds a line").to_string()
    };
    let words = crate::hotkey_label::text_with_key_icons(&words);
    let tab = if state.shows(Part::QueuedMessage) {
        format!(" · {}", ghostex_i18n::tr("Tab queues"))
    } else if state.shows(Part::TabIndents) {
        format!(" · {}", ghostex_i18n::tr("Tab indents"))
    } else {
        String::new()
    };
    h_flex()
        .px(z(4.0))
        .child(
            marked(
                state.look(Part::ModEnterSends),
                ink,
                label(format!("{words}{tab}"), 11.5, ink.dim),
            )
            .px(z(4.0)),
        )
        .into_any_element()
}

/// The Chat Transcript page's preview: a short chat (your message, the work between it and the
/// reply, the reply with a file edit) and the turn that is running, laid out as the saved settings
/// lay it out.
pub(super) fn transcript_preview(
    p: &SettingsPalette,
    state: &PreviewState,
    width_percent: f64,
) -> AnyElement {
    let ink = Ink::new(p);
    let compact = state.shows(Part::Compact);
    let gap = if compact { 6.0 } else { 14.0 };
    // Auto matches the chat box, about four fifths of this window; a width of your own is a share
    // of the whole window.
    let share = if state.shows(Part::CustomWidth) {
        (width_percent / 100.0).clamp(0.3, 1.0) as f32
    } else {
        0.82
    };
    let column = marked(
        state.look(Part::CustomWidth),
        &ink,
        v_flex()
            .w_full()
            .gap(z(gap))
            .p(z(6.0))
            .child(block_part(
                state.look(Part::Summary),
                22.0,
                &ink,
                older_reply(&ink),
            ))
            .child(your_message(&ink, state))
            .child(work(&ink, state))
            .child(agent_reply(&ink, state))
            .child(running_turn(&ink, state)),
    )
    .flex_shrink_0()
    .w(relative(share));
    frame("chat-transcript-preview")
        .border_color(hsla(ink.line))
        .bg(hsla(ink.window))
        .py(z(12.0))
        .items_center()
        .child(column)
        .into_any_element()
}

/// Summary's line for an older reply, shut (native_chat/reply_folds.rs).
fn older_reply(ink: &Ink) -> AnyElement {
    h_flex()
        .size_full()
        .px(z(4.0))
        .gap(z(6.0))
        .items_center()
        .child(icon("titlebar/chevron-right.svg", 11.0, ink.dim))
        .child(label("Agent reply", 12.0, ink.muted))
        .into_any_element()
}

/// The buttons under a message in Compact spacing, which show on hover.
fn action_row(ink: &Ink, state: &PreviewState, right: bool) -> AnyElement {
    let look = state.look(Part::Compact);
    if look.size <= 0.0 {
        return div().into_any_element();
    }
    h_flex()
        .w_full()
        .h(z(16.0 * look.size))
        .overflow_hidden()
        .opacity(look.size)
        .when(right, |this| this.justify_end())
        .gap(z(6.0))
        .child(icon("titlebar/copy.svg", 10.0, ink.dim))
        .child(icon("titlebar/edit.svg", 10.0, ink.dim))
        .into_any_element()
}

fn your_message(ink: &Ink, state: &PreviewState) -> AnyElement {
    let band = state.shows(Part::Band);
    let left = state.shows(Part::LeftAligned);
    let body = text(
        "The clock test fails about once a day. Can you find out why?",
        13.0,
        ink.fg,
    );
    let message: AnyElement = if band {
        marked(
            state.look(Part::Band),
            ink,
            div()
                .w_full()
                .px(z(10.0))
                .py(z(8.0))
                .bg(hsla(ink.mine))
                .child(body),
        )
        .w_full()
        .into_any_element()
    } else {
        marked(
            state.look(Part::LeftAligned),
            ink,
            div()
                .px(z(11.0))
                .py(z(7.0))
                .rounded(z(14.0))
                .bg(hsla(ink.mine))
                .child(body),
        )
        .max_w(relative(0.82))
        .into_any_element()
    };
    v_flex()
        .w_full()
        .when(!left, |this| this.items_end())
        .child(block_part(
            state.look(Part::SenderNames),
            18.0,
            ink,
            h_flex()
                .when(!left, |this| this.justify_end())
                .child(label("You", 11.5, ink.muted)),
        ))
        .child(message)
        .child(action_row(ink, state, !left))
        .into_any_element()
}

/// The work between your message and the reply: tool lines, or Quiet View's one line.
fn work(ink: &Ink, state: &PreviewState) -> AnyElement {
    let tool = |path: &'static str, words: &'static str| {
        h_flex()
            .gap(z(6.0))
            .items_center()
            .child(icon(path, 11.0, ink.dim))
            .child(label(words, 12.0, ink.muted))
    };
    let tools = v_flex()
        .gap(z(3.0))
        .child(tool("titlebar/search.svg", "Searched for \"Instant::now\""))
        .child(tool("titlebar/file-text.svg", "Read clock_test.rs"))
        .child(tool("titlebar/terminal-2.svg", "Ran cargo test clock"));
    let folded = h_flex()
        .size_full()
        .px(z(4.0))
        .gap(z(6.0))
        .items_center()
        .child(icon("titlebar/chevron-right.svg", 11.0, ink.dim))
        .child(label("Worked for 1m 12s · 3 steps", 12.0, ink.muted));
    let quiet = state.look(Part::QuietLine);
    let detailed = state.look(Part::Detailed);
    let open = div()
        .w_full()
        .overflow_hidden()
        .when(state.shows(Part::QuietLine), |this| this.h(z(0.0)))
        .child(marked(detailed, ink, tools.p(z(3.0))));
    v_flex()
        .w_full()
        .child(block_part(quiet, 22.0, ink, folded))
        .child(open)
        .into_any_element()
}

fn agent_reply(ink: &Ink, state: &PreviewState) -> AnyElement {
    let copy = state.look(Part::CopyOnSelect);
    let reply_hint = state.look(Part::TypeToReply);
    // The selected words sit on a line of their own so the highlight never splits a wrap.
    let selected = v_flex()
        .child(
            h_flex()
                .child(text("The test reads ", 13.0, ink.fg))
                .child(div().bg(hsla(css_fade(ink.selection, 0.9))).child(text(
                    "the clock twice",
                    13.0,
                    ink.fg,
                )))
                .child(text(".", 13.0, ink.fg)),
        )
        .child(text("A tick between the two reads fails it.", 13.0, ink.fg));
    let selection_tags = h_flex()
        .gap(z(6.0))
        .child(inline_part(
            copy,
            54.0,
            0.0,
            ink,
            label("Copied", 10.5, ink.muted),
        ))
        .child(inline_part(
            reply_hint,
            104.0,
            0.0,
            ink,
            h_flex()
                .gap(z(4.0))
                .items_center()
                .child(icon("titlebar/corner-down-right.svg", 10.0, ink.muted))
                .child(label("Type to reply", 10.5, ink.muted)),
        ));
    let file_code = state.look(Part::FileEditCode);
    let code_line = |sign: &'static str, line: &'static str, color: Rgba| {
        h_flex()
            .gap(z(6.0))
            .child(label(sign, 11.0, color))
            .child(label(line, 11.0, ink.muted))
    };
    let edit = v_flex()
        .w_full()
        .rounded(z(8.0))
        .border_1()
        .border_color(hsla(ink.line))
        .overflow_hidden()
        .child(
            h_flex()
                .px(z(8.0))
                .h(z(24.0))
                .gap(z(6.0))
                .items_center()
                .child(icon("titlebar/file-code.svg", 11.0, ink.muted))
                .child(label("clock_test.rs", 11.5, ink.fg))
                .child(div().flex_1())
                .child(label("+2", 11.0, ink.added))
                .child(label("−1", 11.0, ink.removed)),
        )
        .child(block_part(
            file_code,
            50.0,
            ink,
            v_flex()
                .size_full()
                .px(z(8.0))
                .py(z(3.0))
                .border_t_1()
                .border_color(hsla(ink.line))
                .child(code_line("−", "let a = Instant::now();", ink.removed))
                .child(code_line("+", "let now = Instant::now();", ink.added))
                .child(code_line("+", "let a = now;", ink.added)),
        ));
    let bubble = state.look(Part::AgentBubble);
    let in_bubble = state.shows(Part::AgentBubble) || bubble.leaving;
    let body = v_flex()
        .w_full()
        .gap(z(6.0))
        .child(selected)
        .child(selection_tags)
        .child(edit)
        .when(in_bubble, |this| {
            this.px(z(10.0))
                .py(z(8.0))
                .rounded(z(14.0))
                .bg(hsla(ink.reply))
        });
    let sender = block_part(
        state.look(Part::SenderNames),
        20.0,
        ink,
        h_flex()
            .gap(z(5.0))
            .items_center()
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(label("Claude", 11.5, ink.fg)),
            )
            .child(label("· Opus 5.6", 11.5, ink.muted)),
    );
    v_flex()
        .w_full()
        .child(sender)
        .child(marked(bubble, ink, body).w_full())
        .child(action_row(ink, state, false))
        .into_any_element()
}

/// The turn that is running: the working word, or Quiet View's one line.
fn running_turn(ink: &Ink, state: &PreviewState) -> AnyElement {
    let word = if state.shows(Part::VariedWord) {
        "Pondering"
    } else {
        "Thinking"
    };
    let calm = state.shows(Part::Calm);
    let folded = (state.shows(Part::QuietLine) && !state.shows(Part::ExpandLast)) || calm;
    let line: AnyElement = if folded {
        h_flex()
            .gap(z(6.0))
            .items_center()
            .child(icon("titlebar/loader2.svg", 11.0, ink.muted))
            .child(label(
                if calm {
                    "Working · 1m 12s"
                } else {
                    "Working · Now the tests"
                },
                12.0,
                ink.muted,
            ))
            // The calls so far, at the right end (native_chat/quiet_view.rs).
            .when(!calm, |line| {
                line.child(div().ml_auto().child(label("8 calls", 10.0, ink.dim)))
            })
            .into_any_element()
    } else {
        v_flex()
            .gap(z(3.0))
            .child(
                h_flex()
                    .gap(z(6.0))
                    .items_center()
                    .child(icon("titlebar/terminal-2.svg", 11.0, ink.dim))
                    .child(label("Ran cargo test", 12.0, ink.muted)),
            )
            .child(
                h_flex()
                    .gap(z(6.0))
                    .items_center()
                    .child(icon("titlebar/loader2.svg", 11.0, ink.muted))
                    .child(div().font_weight(FontWeight::MEDIUM).child(label(
                        format!("{word}…"),
                        12.0,
                        ink.fg,
                    ))),
            )
            .into_any_element()
    };
    // Whichever row is pointed at outlines this turn (Expand, Calm or the working word).
    let look = [Part::ExpandLast, Part::Calm, Part::VariedWord]
        .into_iter()
        .map(|part| state.look(part))
        .find(|look| look.lit || look.glow > 0.0 || look.leaving)
        .unwrap_or_else(|| state.look(Part::VariedWord));
    marked(look, ink, div().p(z(3.0)).child(line)).into_any_element()
}
