//! Voice panel preview: the panel's frame (header, captions, buttons) drawn around the real talk
//! controls from `app/voice_agent/panel_controls.rs` (the hold button, the Space keycap and the
//! Stop talking strip). States (`GHOSTEX_NATIVE_MODAL_DEMO_STATE`): `idle` (a push-to-talk call,
//! Space free; the default), `holding` (Space held), `speaking` (the agent talks: the Stop talking
//! pill), `tap` (the too-short hint), `muted` (a muted push-to-talk call: Mute wins), `regular`
//! (a Regular call that listens: the hold button rests), `confirm` (a stop the agent is unsure
//! about: the confirm card for one session), `confirm-many` (the card for several), `resized`
//! (the panel resized larger, its size held by the panel's own limits), `voices` (the voice list
//! opened on Ursa, far down Grok's list), `scrolled` (the reader scrolled up: the Scroll to bottom
//! pill), `typed` (a muted call where the user typed a turn: the text box under the transcript,
//! as `panel_input.rs` draws it, holding a draft), `mode-switched` (a push-to-talk call the gear
//! menu just switched to Regular: the strip's notice), `memory` (a muted call before anything was
//! said, with the Last conversation card: the card, "Go ahead, I'm listening." and the text box,
//! as the panel's `empty_body` lays them out), `memory-long` (the same with a long summary) and
//! `memory-small` (the same at the panel's smallest size), `voice-muted` (a Regular call with the
//! agent's voice muted: the speaker toggle on) and `both-muted` (the microphone and the voice
//! muted). Pressing the hold button holds it; clicking a mute toggle flips it.
use super::rows;
use super::voice_confirm_card as confirm_card;
use super::voice_panel_controls::{self as controls, ControlColors, HoldLook, StripContent};
use super::voice_panel_layout as layout;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    App, AppContext as _, Context, Hsla, InteractiveElement as _, IntoElement, ParentElement as _,
    Render, ScrollHandle, StatefulInteractiveElement as _, Styled as _, Window, div, point, px,
    rgba, size, svg,
};
use gpui_component::{h_flex, v_flex};

const ICON_MIC: &str = "titlebar/microphone.svg";
const ICON_HANG_UP: &str = "titlebar/phone-off.svg";
const ICON_TOOL: &str = "titlebar/tool.svg";
const ICON_CHECK: &str = "titlebar/check.svg";
const ICON_HISTORY: &str = "titlebar/history.svg";
const ICON_PLAY: &str = "titlebar/player-play.svg";
const ICON_FRESH: &str = "titlebar/refresh.svg";

/// Grok's voices, in the order gxserver lists them (`XAI_VOICES` in `server/src/voice_agent/provider.rs`).
const GROK_VOICES: &[&str] = &[
    "Eve", "Ara", "Rex", "Sal", "Leo", "Altair", "Atlas", "Aurora", "Carina", "Castor", "Celeste",
    "Cosmo", "Helios", "Helix", "Iris", "Kepler", "Liora", "Lumen", "Luna", "Lux", "Naksh",
    "Orion", "Perseus", "Rigel", "Sirius", "Ursa", "Zagan", "Zenith",
];

/// A caption's words, selectable and copied with Cmd+C as in the panel (`panel_copy.rs`).
fn caption(id: &'static str, text: &'static str) -> gpui_base::SelectableText {
    gpui_base::SelectableText::new(id, text)
}

struct VoicePanelDemo {
    state: String,
    held: bool,
    light: bool,
    /// The voice list's scroll, set as the panel sets it when the list opens.
    voice_scroll: ScrollHandle,
    /// The transcript's scroll, scrolled up in the `scrolled` state.
    scroll: ScrollHandle,
    /// The text box under the transcript, in the `typed` state.
    text_box: Option<gpui::Entity<gpui_component::input::TextareaState>>,
    /// The mute toggles were clicked an odd number of times: the state's mute is flipped.
    mic_flipped: bool,
    voice_flipped: bool,
}

impl VoicePanelDemo {
    fn colors(&self) -> ControlColors {
        let ink: Hsla = if self.light {
            gpui::black()
        } else {
            gpui::white()
        };
        ControlColors {
            ink,
            text: ink.opacity(0.90),
            muted: ink.opacity(0.55),
            border: ink.opacity(if self.light { 0.10 } else { 0.12 }),
            raised: ink.opacity(0.07),
            background: if self.light {
                rgba(0xfafafaf7).into()
            } else {
                rgba(0x1e1e21f7).into()
            },
        }
    }
}

fn icon(path: &'static str, size: f32, color: Hsla) -> impl IntoElement {
    svg().size(px(size)).path(path).text_color(color)
}

fn button(
    icon_path: &'static str,
    label: &'static str,
    fill: Hsla,
    text: Hsla,
) -> impl IntoElement {
    h_flex()
        .h(px(28.0))
        .px(px(10.0))
        .gap(px(6.0))
        .items_center()
        .rounded(px(8.0))
        .bg(fill)
        .text_color(text)
        .text_size(px(12.5))
        .child(icon(icon_path, 14.0, text))
        .child(label)
}

impl Render for VoicePanelDemo {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = self.colors();
        let state = self.state.as_str();
        let held = self.held || state == "holding";
        let muted = (matches!(state, "muted" | "typed" | "both-muted")
            || state.starts_with("memory"))
            != self.mic_flipped;
        let voice_muted = matches!(state, "voice-muted" | "both-muted") != self.voice_flipped;
        let regular = matches!(state, "regular" | "mode-switched" | "voice-muted");
        let (dot, label): (Hsla, &str) = if held {
            (rgba(0x38bdf8ff).into(), "Hearing you")
        } else {
            match state {
                "speaking" => (rgba(0xa78bfaff).into(), "Speaking"),
                _ if muted => (colors.muted, "Muted"),
                "regular" | "mode-switched" | "voice-muted" => {
                    (rgba(0x4ade80ff).into(), "Listening")
                }
                _ => (rgba(0x4ade80ff).into(), "Hold to talk"),
            }
        };
        let space_key = if held {
            Some(true)
        } else if muted || regular {
            None
        } else {
            Some(false)
        };
        let look = if held {
            HoldLook::Held
        } else if muted || regular {
            HoldLook::Unavailable
        } else {
            HoldLook::Ready
        };
        // As the panel's `voice_agent_hold_tooltip`, with a Hold to Talk hotkey set (it has none
        // by default).
        let tooltip = controls::HoldTip {
            label: match state {
                "muted" => "Unmute to talk",
                "regular" => "Hold to talk while muted",
                _ => "Hold to talk",
            }
            .into(),
            hotkey: Some(if cfg!(target_os = "macos") {
                "⌃⌥Space".into()
            } else {
                "Ctrl+Alt+Space".into()
            }),
        };
        let strip = match state {
            "speaking" => StripContent::StopTalking,
            "tap" => StripContent::Hint("Hold to talk, then let go to send".into()),
            "muted" => StripContent::Hint("Unmute to talk".into()),
            "mode-switched" => StripContent::Hint("Microphone is open: regular mode".into()),
            _ => StripContent::Empty,
        };
        let mut lines: Vec<gpui::AnyElement> = vec![
            div()
                .text_color(colors.muted)
                .child(caption("you-1", "You: What is the Find port doing?"))
                .into_any_element(),
            h_flex()
                .gap(px(6.0))
                .text_size(px(12.0))
                .text_color(colors.muted)
                .child(icon(ICON_TOOL, 12.0, colors.muted))
                .child("Read \u{201c}Port the Find screen to Rust\u{201d}")
                .into_any_element(),
            div()
                .text_color(colors.text)
                .child(caption("agent-1", "It finished: ranking passes and the phone screens are next. Want me to start them?"))
                .into_any_element(),
        ];
        if held {
            lines.push(
                div()
                    .text_color(colors.text)
                    .child("Yes, start the phone screens and use the same\u{258d}")
                    .into_any_element(),
            );
        }
        if matches!(state, "speaking" | "scrolled" | "resized") {
            lines.push(
                div()
                    .text_color(colors.muted)
                    .child(caption("you-2", "You: Yes, start them."))
                    .into_any_element(),
            );
            lines.push(
                div()
                    .text_color(colors.text)
                    .child(caption("agent-2", "Done. I asked it to build the phone screens on the same matcher, and it is starting with the list view now."))
                    .into_any_element(),
            );
        }
        if state == "typed" {
            lines.push(
                div()
                    .text_color(colors.muted)
                    .child(caption(
                        "you-typed",
                        "You: Which sessions are waiting on me?",
                    ))
                    .into_any_element(),
            );
            lines.push(
                div()
                    .text_color(colors.text)
                    .child(caption("agent-typed", "Two are: the sidebar fix wants you to pick a row height, and the release thread is waiting on your approval."))
                    .into_any_element(),
            );
        }
        if state == "scrolled" {
            for line in [
                "You: And the sidebar fix?",
                "The sidebar triage thread opened a pull request for the row height bug and is waiting on its checks. Nothing needs you there yet.",
                "You: Tell me when the checks pass.",
                "I'll watch it and say so as soon as they finish.",
            ] {
                lines.push(
                    div()
                        .text_color(if line.starts_with("You:") {
                            colors.muted
                        } else {
                            colors.text
                        })
                        .child(line)
                        .into_any_element(),
                );
            }
        }
        if let Some(card) = demo_card(state) {
            lines.push(
                div()
                    .text_color(colors.muted)
                    .child("You: Stop the triage one.")
                    .into_any_element(),
            );
            lines.push(
                h_flex()
                    .gap(px(6.0))
                    .text_size(px(12.0))
                    .text_color(colors.muted)
                    .child(icon(ICON_TOOL, 12.0, colors.muted))
                    .child("Checking which session to stop")
                    .into_any_element(),
            );
            lines.push(confirm_card::confirm_card(
                &card,
                colors,
                |session, _, _| eprintln!("confirm answered: {session:?}"),
            ));
        }
        let panel = cx.entity().downgrade();
        let hold = controls::hold_button(look, tooltip, colors, move |_, cx| {
            let _ = panel.update(cx, |this, cx| {
                this.held = !this.held;
                cx.notify();
            });
        });
        v_flex()
            .size_full()
            .overflow_hidden()
            .rounded(px(12.0))
            .border_1()
            .border_color(colors.border)
            .bg(colors.background)
            .text_size(px(12.5))
            .child(
                h_flex()
                    .h(px(36.0))
                    .flex_shrink_0()
                    .px(px(12.0))
                    .gap(px(8.0))
                    .items_center()
                    .border_b_1()
                    .border_color(colors.border)
                    .child(div().size(px(9.0)).rounded_full().bg(dot))
                    .child(
                        h_flex()
                            .flex_1()
                            .gap(px(6.0))
                            .items_center()
                            .child(
                                div()
                                    .text_size(px(13.0))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(colors.text)
                                    .child(label),
                            )
                            .children(space_key.map(|lit| controls::keycap("Space", lit, colors))),
                    )
                    .child(div().text_color(colors.muted).child(if state == "voices" {
                        "Grok · Ursa"
                    } else {
                        "Grok · Eve"
                    }))
                    .child(div().text_color(colors.muted).child("1×")),
            )
            .child(match state {
                "voices" => self.voice_list(colors),
                "memory" | "memory-long" | "memory-small" => memory_empty_body(state, colors),
                _ => v_flex()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .child(
                        v_flex()
                            .id("voice-panel-demo-rows")
                            .flex_1()
                            .min_h_0()
                            .overflow_y_scroll()
                            .track_scroll(&self.scroll)
                            .px(px(12.0))
                            .py(px(10.0))
                            .gap(px(8.0))
                            .children(lines),
                    )
                    .when(state == "scrolled", |this| {
                        this.child(layout::scroll_to_bottom_pill(colors, |_, _| {
                            eprintln!("scroll to bottom")
                        }))
                    })
                    .into_any_element(),
            })
            .child(controls::status_strip(strip, colors, |_, _| {
                eprintln!("stop talking")
            }))
            .children(self.text_box.as_ref().map(|text_box| {
                div().flex_shrink_0().px(px(12.0)).pb(px(8.0)).child(
                    div()
                        .rounded(px(8.0))
                        .border_1()
                        .border_color(colors.border)
                        .bg(colors.raised)
                        .px(px(8.0))
                        .py(px(4.0))
                        .text_size(px(12.5))
                        .text_color(colors.text)
                        .child(
                            gpui_component::input::Textarea::new(text_box)
                                .appearance(false)
                                .bordered(false)
                                .caret_color(colors.text)
                                .text_size(px(12.5)),
                        ),
                )
            }))
            .child(
                h_flex()
                    .h(px(44.0))
                    .flex_shrink_0()
                    .px(px(10.0))
                    .gap(px(6.0))
                    .items_center()
                    .border_t_1()
                    .border_color(colors.border)
                    .child({
                        let (icon, tooltip) = controls::mic_toggle(muted);
                        let demo = cx.entity().downgrade();
                        controls::toggle_button(
                            "voice-panel-mute",
                            icon,
                            tooltip.into(),
                            muted,
                            colors,
                            move |_, cx| {
                                let _ = demo.update(cx, |this, cx| {
                                    this.mic_flipped = !this.mic_flipped;
                                    cx.notify();
                                });
                            },
                        )
                    })
                    .child({
                        let (icon, tooltip) = controls::voice_toggle(voice_muted);
                        let demo = cx.entity().downgrade();
                        controls::toggle_button(
                            "voice-panel-mute-voice",
                            icon,
                            tooltip.into(),
                            voice_muted,
                            colors,
                            move |_, cx| {
                                let _ = demo.update(cx, |this, cx| {
                                    this.voice_flipped = !this.voice_flipped;
                                    cx.notify();
                                });
                            },
                        )
                    })
                    .child(hold)
                    .child(div().flex_1())
                    .child(button(
                        ICON_HANG_UP,
                        "Hang up",
                        rgba(0xdc2626ff).into(),
                        gpui::white(),
                    )),
            )
            .when(self.light, |this| this.text_color(gpui::black()))
            .children(layout::resize_edges(|edge, _, _, _| {
                eprintln!("resize from {edge:?}")
            }))
    }
}

impl VoicePanelDemo {
    /// The panel's voice list, opened on Ursa as the panel opens it (`layout::voice_list_scroll_top`).
    fn voice_list(&self, colors: ControlColors) -> gpui::AnyElement {
        let selected_fill = colors.ink.opacity(0.10);
        v_flex()
            .id("voice-panel-demo-voices")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&self.voice_scroll)
            .p(px(layout::VOICE_LIST_PADDING))
            .gap(px(layout::VOICE_ROW_GAP))
            .children(GROK_VOICES.iter().map(|voice| {
                let selected = *voice == "Ursa";
                h_flex()
                    .h(px(layout::VOICE_ROW_HEIGHT))
                    .flex_shrink_0()
                    .px(px(10.0))
                    .gap(px(8.0))
                    .items_center()
                    .rounded(px(6.0))
                    .text_size(px(12.5))
                    .text_color(colors.text)
                    .when(selected, |this| this.bg(selected_fill))
                    .child(div().flex_1().child(*voice))
                    .when(selected, |this| {
                        this.child(icon(ICON_CHECK, 12.0, colors.text))
                    })
            }))
            .into_any_element()
    }
}

pub(super) fn open(demo: &super::DemoEnv, cx: &mut App) {
    let state = if demo.state.is_empty() {
        "idle".to_string()
    } else {
        demo.state.clone()
    };
    let light = super::env("GHOSTEX_NATIVE_MODAL_DEMO_THEME") == "light";
    // `resized`: a resize the panel holds to its limits, in a roomy main window.
    let panel = if state == "memory-small" {
        layout::MIN_SIZE
    } else if state == "resized" {
        layout::clamp_panel_size(size(px(560.0), px(600.0)), size(px(1400.0), px(900.0)))
    } else {
        layout::DEFAULT_SIZE
    };
    let voice_scroll = ScrollHandle::new();
    let index = GROK_VOICES.iter().position(|voice| *voice == "Ursa");
    voice_scroll.set_offset(point(px(0.0), -layout::voice_list_scroll_top(index)));
    let scroll = ScrollHandle::new();
    if state == "scrolled" {
        scroll.set_offset(point(px(0.0), px(-20.0)));
    }
    // A typed turn just arrived: the transcript follows its end, as the panel's does.
    if state == "typed" {
        scroll.scroll_to_bottom();
    }
    let _ = super::open_modal_window(
        panel.width.as_f32(),
        panel.height.as_f32(),
        move |window, cx| {
            let text_box = (state == "typed" || state.starts_with("memory")).then(|| {
                cx.new(|cx| {
                    let mut input = gpui_component::input::TextareaState::new(window, cx)
                        .auto_grow(1, 5)
                        .placeholder("Type to the voice agent…");
                    if state == "typed" {
                        input.set_value("And start the release notes", window, cx);
                    }
                    input
                })
            });
            cx.new(|_| VoicePanelDemo {
                state,
                held: false,
                light,
                voice_scroll,
                scroll,
                text_box,
                mic_flipped: false,
                voice_flipped: false,
            })
        },
        cx,
    );
}

/// The `confirm` frame gxserver sends for the demo's states, read the way the panel reads it.
fn demo_card(state: &str) -> Option<rows::ConfirmCard> {
    let choice = |session: &str, title: &str| serde_json::json!({"session": session, "title": title, "detail": "Ghostex · working"});
    let frame = match state {
        "confirm" => {
            serde_json::json!({"type": "confirm", "id": "c1", "title": "Stop Discord triage?",
            "choices": [choice("P1:S1", "Discord triage")], "confirmLabel": "Stop", "cancelLabel": "Cancel"})
        }
        "confirm-many" => {
            serde_json::json!({"type": "confirm", "id": "c1", "title": "Stop which session?",
            "choices": [choice("P1:S1", "Discord triage"), choice("P1:S2", "Sidebar triage fix")],
            "confirmLabel": "Stop", "cancelLabel": "Cancel"})
        }
        _ => return None,
    };
    rows::confirm_card(&frame)
}

/// The panel's `empty_body` with the Last conversation card, drawn the same way (`panel.rs`).
fn memory_empty_body(state: &str, colors: ControlColors) -> gpui::AnyElement {
    let gist = if state == "memory-long" {
        "User shared that a friend's company lost its codebase through a leaked token and then had an AWS ransom attack; we went through rotating every key, which sessions touch AWS, and what the release thread still needs before it can ship tonight."
    } else {
        "User shared friend's company lost codebase via token leak and had AWS ransom attack"
    };
    let card_button = |glyph: &'static str, label: &'static str| {
        h_flex()
            .h(px(28.0))
            .px(px(9.0))
            .gap(px(6.0))
            .items_center()
            .rounded(px(7.0))
            .border_1()
            .border_color(colors.border)
            .bg(colors.raised)
            .text_size(px(12.0))
            .text_color(colors.text)
            .child(icon(glyph, 13.0, colors.text))
            .child(label)
    };
    div()
        .id("voice-panel-demo-empty-body")
        .flex_1()
        .min_h_0()
        .overflow_y_scroll()
        .child(
            v_flex()
                .min_h_full()
                .child(
                    v_flex()
                        .flex_shrink_0()
                        .mx(px(12.0))
                        .mt(px(10.0))
                        .p(px(10.0))
                        .gap(px(7.0))
                        .rounded(px(10.0))
                        .bg(colors.ink.opacity(0.05))
                        .border_1()
                        .border_color(colors.border)
                        .child(
                            h_flex()
                                .gap(px(6.0))
                                .items_center()
                                .text_size(px(11.5))
                                .text_color(colors.muted)
                                .child(icon(ICON_HISTORY, 12.0, gpui::rgba(0xa78bfaff).into()))
                                .child(
                                    div()
                                        .text_size(px(12.0))
                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                        .text_color(colors.text)
                                        .child("Last conversation"),
                                )
                                .child(div().flex_1().min_w_0().truncate().child("· 6 h ago")),
                        )
                        .child(
                            div()
                                .text_size(px(12.0))
                                .line_height(px(16.5))
                                .text_color(colors.text.opacity(0.85))
                                .child(gist),
                        )
                        .child(
                            h_flex()
                                .gap(px(6.0))
                                .child(card_button(ICON_PLAY, "Continue"))
                                .child(card_button(ICON_FRESH, "Start fresh")),
                        ),
                )
                .child(
                    v_flex()
                        .flex_1()
                        .items_center()
                        .justify_center()
                        .gap(px(6.0))
                        .px(px(24.0))
                        .py(px(10.0))
                        .text_center()
                        .child(icon(ICON_MIC, 24.0, colors.ink.opacity(0.35)))
                        .child(
                            div()
                                .mt(px(4.0))
                                .text_size(px(13.0))
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .text_color(colors.ink.opacity(0.86))
                                .child("Go ahead, I'm listening."),
                        ),
                ),
        )
        .into_any_element()
}
