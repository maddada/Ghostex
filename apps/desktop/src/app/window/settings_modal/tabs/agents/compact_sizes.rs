//! What the i beside Offer to compact before sending opens: the choices, and the size Automatic
//! asks at for each agent.
//!
//! CDXC:SessionChat 2026-12-22 DECISION:
//! User (Q2299, after asking where Claude's 367K comes from and keeping it): "please write this in
//! the text next to the setting", and "i want a button like i next to this setting dropdown when
//! clicked opens a modal inside the settings explainning the different optinos and how auto works
//! for claude/codex etc other agents". The i always shows, unlike the row's own hover i.
//! SEE-ALSO: the phone's sheet with the same words,
//! apps/mobile/app/src/screens/settings/CompactSizesSheet.tsx.
use super::super::super::super::native_modal_kit::*;
use super::super::super::fields::settings_dialog_sheet;
use super::super::super::palette::SettingsPalette;
use super::AgentsTab;
use ghostex_gx_chat_core::composer::compact_prompt::{
    agent_compacts_at, automatic_above, format_tokens,
};
use gpui::{
    AnyElement, Context, FontWeight, IntoElement, ParentElement as _, SharedString, Styled as _,
    Window, div, px, relative,
};
use gpui_component::{h_flex, v_flex};

const WIDTH: f32 = 520.0;

/// The agents whose size is worth a row: name, id, the size of chat its owner knows, and the window
/// it reports for it (Codex keeps 5% of its 272K for itself).
const EXAMPLES: [(&str, &str, &str, u64); 4] = [
    ("Claude", "claude", "1M", 1_000_000),
    ("Claude", "claude", "200K", 200_000),
    ("Codex", "codex", "272K", 258_400),
    ("Grok Build", "grok", "256K", 256_000),
];

impl AgentsTab {
    pub(super) fn open_compact_sizes(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.compact_sizes_open = true;
        self.confirm_focus.focus(window, cx);
        cx.notify();
    }

    /// The dialog, while it is open.
    pub(super) fn render_compact_sizes(
        &mut self,
        p: &SettingsPalette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !self.compact_sizes_open {
            return None;
        }
        let p = &p.nested_dialog();
        let options = part(
            p,
            "What you can pick",
            v_flex()
                .w_full()
                .gap(px(10.0))
                .child(option(
                    p,
                    "Automatic",
                    "Asks at a size that fits each agent, shown below.",
                ))
                .child(option(
                    p,
                    "200K to 500K",
                    "Asks once a chat reaches that size, for every agent. An agent that compacts by itself earlier seldom gets there.",
                ))
                .child(option(p, "Never", "Never asks. Your message is just sent.")),
        );
        let automatic = part(
            p,
            "How Automatic works",
            v_flex()
                .w_full()
                .gap(px(10.0))
                .child(text(
                    p,
                    "Every agent compacts a chat by itself when it gets too full. Automatic asks at that size for Claude, and at 80% of it for the others.",
                ))
                .child(sizes_table(p))
                .child(text(
                    p,
                    "Hermes, Pi, Oh My Pi, Cursor and Copilot also use 80%. Automatic never asks under 100K or over 500K.",
                )),
        );
        let claude = part(
            p,
            "Why 367K for Claude",
            v_flex()
                .w_full()
                .gap(px(10.0))
                .child(text(
                    p,
                    "It is Claude Code's own number, not one Ghostex picked. Claude's automatic size is 400K in a 1M chat, and it keeps 33K of that free. Claude has usually compacted by then, so you will seldom be asked.",
                ))
                .child(text(
                    p,
                    "If you changed Claude's size with /autocompact, Automatic doesn't know about it. Pick a size here instead.",
                )),
        );
        let max_height = f32::from(window.viewport_size().height) - 48.0;
        Some(settings_dialog_sheet(
            p,
            "compact-sizes-dialog",
            &self.confirm_focus.clone(),
            tr_text("When Ghostex offers to compact"),
            Some(
                div()
                    .child(tr_text(
                        "After a long break (an hour for Claude, 30 minutes for the other agents) the agent reads the whole chat again. In a big chat, Ghostex first asks if you want to compact it.",
                    ))
                    .into_any_element(),
            ),
            WIDTH,
            Some(max_height),
            20.0,
            18.0,
            true,
            vec![options, automatic, claude],
            None,
            |page: &mut Self, _window, cx| {
                page.compact_sizes_open = false;
                cx.notify();
            },
            window,
            cx,
        ))
    }
}

/// A titled part of the dialog.
fn part(p: &SettingsPalette, title: &'static str, body: impl IntoElement) -> AnyElement {
    v_flex()
        .w_full()
        .flex_shrink_0()
        .gap(px(8.0))
        .child(
            div()
                .text_size(px(UI_TEXT_BODY))
                .line_height(px(20.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(hsla(p.foreground))
                .child(tr_text(title)),
        )
        .child(body)
        .into_any_element()
}

fn text(p: &SettingsPalette, words: &'static str) -> impl IntoElement {
    div()
        .w_full()
        .text_size(px(UI_TEXT_BODY))
        .line_height(px(20.0))
        .text_color(hsla(p.muted))
        .child(tr_text(words))
}

/// A choice and what it does.
fn option(p: &SettingsPalette, name: &'static str, words: &'static str) -> impl IntoElement {
    h_flex()
        .w_full()
        .items_start()
        .gap(px(12.0))
        .text_size(px(UI_TEXT_BODY))
        .line_height(px(20.0))
        .child(
            div()
                .w(px(112.0))
                .flex_shrink_0()
                .text_color(hsla(p.foreground))
                .child(tr_text(name)),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_color(hsla(p.muted))
                .child(tr_text(words)),
        )
}

/// Each example agent: the size it compacts at by itself and the size Automatic asks at, from the
/// rule the chat itself follows.
fn sizes_table(p: &SettingsPalette) -> impl IntoElement {
    let cell = |words: SharedString, color: gpui::Rgba| {
        div()
            .w(relative(0.3))
            .flex_shrink_0()
            .text_color(hsla(color))
            .child(words)
    };
    let line = || {
        h_flex()
            .w_full()
            .items_center()
            .px(px(12.0))
            .py(px(7.0))
            .text_size(px(UI_TEXT_BODY))
            .line_height(px(20.0))
    };
    let header = line()
        .text_size(px(12.0))
        .line_height(px(16.0))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_color(hsla(p.muted))
                .child(tr_text("Agent")),
        )
        .child(cell(tr_text("Compacts by itself"), p.muted))
        .child(cell(tr_text("Automatic asks"), p.muted));
    let rows = EXAMPLES.iter().map(|(name, agent, size, window)| {
        line()
            .border_t_1()
            .border_color(hsla(p.hairline))
            .child(
                h_flex()
                    .flex_1()
                    .min_w_0()
                    .flex_wrap()
                    .gap_x(px(8.0))
                    .child(
                        div()
                            .text_color(hsla(p.foreground))
                            .child(SharedString::from(*name)),
                    )
                    .child(
                        div()
                            .text_color(hsla(p.muted))
                            .child(ghostex_i18n::tr_args("{size} chat", &[("size", size)])),
                    ),
            )
            .child(cell(
                format_tokens(agent_compacts_at(agent, *window)).into(),
                p.muted,
            ))
            .child(cell(
                format_tokens(automatic_above(agent, Some(*window))).into(),
                p.foreground,
            ))
    });
    v_flex()
        .w_full()
        .rounded(px(8.0))
        .border_1()
        .border_color(hsla(p.hairline))
        .child(header)
        .children(rows)
}
