//! The tone card the notices and approvals above the composer are drawn in: a faint wash of the
//! card's tone, a tinted icon tile beside a title and a muted detail line, the body, and a footer
//! with one primary action and neutral filled secondary buttons.
//!
//! The tone comes from the chat core (`tone` on `terminalNotice`, always `approval` for an
//! approval card); its hue, glyph and the shell's measurements are the shared
//! `packages/gx-chat-core/visual/notice-tone.json`, which the phone's `ToneCard.tsx` mirrors.
//! The decision is on `notice_tone` in `packages/gx-chat-core/src/questions/notice_tone.rs`.

use super::disclosure_motion::{FoldFrame, measured, motion_clip};
use super::{
    appearance::{ChatAppearance, ChatButtonFills, ChatFilledButton as _},
    state::NativeChatView,
};
use crate::app::helpers::ThrottledAnimationExt as _;
use crate::app::native_chat::cursor::ChatCursor as _;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Div, FontWeight, Hsla, InteractiveElement as _, IntoElement, ParentElement as _,
    Stateful, StatefulInteractiveElement as _, Styled as _, div, px, rgb,
};
use serde::Deserialize;
use std::{collections::HashMap, sync::LazyLock};

#[derive(Deserialize)]
struct ToneEntry {
    icon: String,
    dark: Option<String>,
    light: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Shell {
    radius: f32,
    pad_x: f32,
    pad_y: f32,
    tile_icon: f32,
    header_gap: f32,
    title_size: f32,
    title_line_height: f32,
    detail_size: f32,
    detail_line_height: f32,
    button_height: f32,
    button_radius: f32,
    button_text_size: f32,
}

#[derive(Deserialize)]
struct Visual {
    tones: HashMap<String, ToneEntry>,
    shell: Shell,
}

static VISUAL: LazyLock<Visual> = LazyLock::new(|| {
    serde_json::from_str(include_str!(
        "../../../../../packages/gx-chat-core/visual/notice-tone.json"
    ))
    .expect("shared notice tone table")
});

/// Shared button `(height, radius)` from `notice-tone.json`, for compact work-row buttons
/// that share the same visual height and rounding as `tone_button`.
pub(super) fn button_metrics() -> (f32, f32) {
    (VISUAL.shell.button_height, VISUAL.shell.button_radius)
}

fn hex(color: &str) -> Option<Hsla> {
    u32::from_str_radix(color.trim_start_matches('#'), 16)
        .ok()
        .map(|value| rgb(value).into())
}

/// A tone's hue (`None` for the neutral terminal tone) and glyph.
#[derive(Clone)]
pub(super) struct ToneLook {
    pub(super) hue: Option<Hsla>,
    pub(super) icon: String,
    /// The icon sits level with the title's line instead of centred on the title and detail
    /// together (the secret request cards).
    pub(super) icon_on_title: bool,
}

pub(super) fn tone_look(tone: &str, p: &ChatAppearance) -> ToneLook {
    let entry = VISUAL
        .tones
        .get(tone)
        .unwrap_or_else(|| &VISUAL.tones["info"]);
    let hue = if p.light {
        entry.light.as_deref()
    } else {
        entry.dark.as_deref()
    }
    .and_then(hex);
    // A warning or error card takes the Warning or Danger theme role when it is set
    // (helpers/theme_roles.rs).
    let role = match tone {
        "warning" | "wait" => Some("warning"),
        "error" => Some("danger"),
        _ => None,
    };
    let hue = role
        .and_then(|role| crate::app::helpers::theme_role_rgba(role, p.light))
        .map(gpui::Hsla::from)
        .or(hue);
    ToneLook {
        hue,
        icon: format!("titlebar/{}.svg", entry.icon),
        icon_on_title: false,
    }
}

/// The lock of a secret request, one colour on its card and on its row in the Inbox.
pub(crate) fn secret_lock_color(light: bool) -> Option<gpui::Hsla> {
    let entry = &VISUAL.tones["approval"];
    let hue = if light { &entry.light } else { &entry.dark };
    hue.as_deref().and_then(hex)
}

/// How much a footer button stands out. There is no ghost or outlined footer button: every
/// labelled one is filled (CDXC:AppModal 2026-10-14 on `neutral_button_fills`).
#[derive(Clone, Copy, PartialEq)]
pub(super) enum ToneButton {
    Primary,
    Secondary,
    /// A destructive action: the neutral fill with its label in the Danger colour
    /// (CDXC:AppModal 2026-12-06 on `destructive_button_fills`).
    Danger,
}

/// The card's parts, laid out by [`NativeChatView::tone_card`].
/// A card's corners (unscaled).
pub(super) fn card_radius() -> f32 {
    VISUAL.shell.radius
}

pub(super) struct ToneCardParts {
    pub(super) look: ToneLook,
    pub(super) title: String,
    pub(super) detail: String,
    /// Drawn at the header's right end (a dismiss button, the fold chevron).
    pub(super) trailing: Vec<AnyElement>,
    pub(super) body: Vec<AnyElement>,
    /// Footer buttons on the left (Copy), then the ones pushed to the right.
    pub(super) footer_start: Vec<AnyElement>,
    /// Muted text after `footer_start` that takes the room the buttons leave, wrapping there, in
    /// place of the gap that pushes `footer_end` right (the held-messages card's way out).
    pub(super) footer_note: Option<String>,
    pub(super) footer_end: Vec<AnyElement>,
}

/// A card whose body says so when it goes on below (More), and what draws it again then.
pub(super) struct ToneReadOn {
    pub(super) on: super::inbox_catch_up::low_room::ReadOn,
    pub(super) redraw: Box<dyn Fn(&mut gpui::App)>,
}

/// How a tone card's body opens and closes (a notice whose choices fold).
pub(super) struct ToneBodyMotion<'a> {
    pub(super) key: &'a str,
    pub(super) frame: Option<FoldFrame>,
    /// The card keeps its collapsed choices while shut, so the motion starts from their height.
    pub(super) shut: bool,
}

impl NativeChatView {
    /// The tone card. `header` wraps the header row when the card's header is pressable (it gets
    /// the row back and returns it with its id, hover and click attached).
    ///
    /// CDXC:SessionChat 2026-09-23 DECISION:
    /// User: "when i hover over this kind of card, you're making the only middle part change color, I want all of it to change color", and the same for "all very similar components in the chat view". A status card's pressable header reaches out to the card's own edges, so its hover lights the whole card while the card is folded to that header, and the card's full width above its body when it is open, never a band inside the padding.
    pub(super) fn tone_card(
        &self,
        parts: ToneCardParts,
        motion: Option<ToneBodyMotion>,
        header: Option<Box<dyn FnOnce(Div) -> Stateful<Div>>>,
        p: &ChatAppearance,
    ) -> AnyElement {
        self.tone_card_with_displays(parts, None, None, motion, header, None, p)
    }

    /// [`tone_card`] with optional `ApprovalDisplay` objects for its title and detail lines so
    /// hidden/bidi/control characters in an approval's title, tool, or folder path render as
    /// highlighted markers too.
    pub(super) fn tone_card_with_displays(
        &self,
        parts: ToneCardParts,
        title_display: Option<&serde_json::Value>,
        detail_display: Option<&serde_json::Value>,
        motion: Option<ToneBodyMotion>,
        header: Option<Box<dyn FnOnce(Div) -> Stateful<Div>>>,
        read_on: Option<ToneReadOn>,
        p: &ChatAppearance,
    ) -> AnyElement {
        draw_tone_card(
            parts,
            title_display,
            detail_display,
            |column| match motion {
                Some(ToneBodyMotion {
                    key,
                    frame: Some(frame),
                    ..
                }) => self.reveal_extent(
                    key,
                    false,
                    motion_clip(
                        self.disclosure_height(key),
                        frame,
                        self.disclosure_floor(key).get(),
                        0.0,
                        column,
                    ),
                ),
                Some(ToneBodyMotion {
                    key, shut: true, ..
                }) => measured(self.disclosure_floor(key), column),
                _ => column,
            },
            header,
            read_on,
            p,
        )
    }

    /// A footer button. `hint` is the keyboard shortcut drawn beside the label.
    pub(super) fn tone_button(
        &self,
        id: impl Into<gpui::ElementId>,
        label: &str,
        icon: Option<&'static str>,
        kind: ToneButton,
        hint: Option<String>,
        disabled: bool,
        p: &ChatAppearance,
    ) -> Stateful<Div> {
        self.tone_button_in_slot(id, label, icon, kind, hint, disabled, None, p)
    }

    /// The buttons' height (unscaled), which is a square icon button's width too.
    pub(super) fn tone_button_height() -> f32 {
        VISUAL.shell.button_height
    }

    /// A secondary button that is only its icon: a square at the buttons' height, with their fill,
    /// hover and radius, its name for screen readers (and cua-driver) and in its tooltip.
    ///
    /// CDXC:Coordinators 2026-11-19 DECISION:
    /// User, of the dock rows' "Open" and "Reply" buttons: "They should be just icon buttons. Same
    /// for details ... looks like the other buttons, but just with an icon." The dock's Details and
    /// Reply (and a Work panel Needs you card's) are these; answers keep their words.
    pub(super) fn tone_square_icon_button(
        &self,
        id: impl Into<gpui::ElementId>,
        label: &str,
        icon: &'static str,
        disabled: bool,
        p: &ChatAppearance,
    ) -> Stateful<Div> {
        self.tone_square_icon_button_with_key(id, label, icon, disabled, None, p)
    }

    /// The same icon button whose tooltip also shows a Settings > Hotkeys key after its name.
    pub(super) fn tone_square_icon_button_with_key(
        &self,
        id: impl Into<gpui::ElementId>,
        label: &str,
        icon: &'static str,
        disabled: bool,
        hotkey: Option<&'static str>,
        p: &ChatAppearance,
    ) -> Stateful<Div> {
        self.tone_square_icon_button_with_tip(id, label, icon, disabled, p, move |tip| {
            tip.keys(super::composer::hotkey_chord(hotkey))
        })
    }

    /// The same icon button with more in its tooltip than its name: `tip` adds it each time the
    /// tooltip shows. An element takes one tooltip and a second `.tooltip` stops a debug build, so
    /// callers add to this one.
    pub(super) fn tone_square_icon_button_with_tip(
        &self,
        id: impl Into<gpui::ElementId>,
        label: &str,
        icon: &'static str,
        disabled: bool,
        p: &ChatAppearance,
        tip: impl Fn(gpui_component::tooltip::Tooltip) -> gpui_component::tooltip::Tooltip + 'static,
    ) -> Stateful<Div> {
        draw_square_icon_button(id, label, icon, disabled, p, tip)
    }

    /// A footer button whose label changes while the card stays open (a menu's highlighted row).
    /// With `slot_width` it keeps that width at scale 1 whatever the label says, cutting a long one
    /// with an ellipsis, so the buttons beside it stay where they are.
    /// CDXC:SessionChat 2026-11-12 WHY: In the /mcp menu the Confirm button is named after the highlighted server and the footer is right aligned, so every Previous or Next press changed its width and moved the buttons to its left, and quick clicks landed on the wrong one (#576).
    /// SEE-ALSO: apps/mobile/app/src/chat/native/cards/ToneCard.tsx (`ToneButton` `slotWidth`), packages/gx-chat-core/src/questions/terminal_prompts.rs (`highlightedRow`).
    pub(super) fn tone_button_in_slot(
        &self,
        id: impl Into<gpui::ElementId>,
        label: &str,
        icon: Option<&'static str>,
        kind: ToneButton,
        hint: Option<String>,
        disabled: bool,
        slot_width: Option<f32>,
        p: &ChatAppearance,
    ) -> Stateful<Div> {
        draw_tone_button(id, label, icon, kind, hint, disabled, slot_width, p)
    }

    /// The dismiss button at a tone card header's right end, the circled X every chat card uses,
    /// filled like the Secondary footer buttons (the 2026-09-07 decision in approval.rs).
    pub(super) fn tone_icon_button(
        &self,
        id: impl Into<gpui::ElementId>,
        icon: &'static str,
        label: &'static str,
        p: &ChatAppearance,
    ) -> Stateful<Div> {
        let s = p.scale;
        div()
            .id(id)
            .role(gpui::Role::Button)
            .aria_label(label)
            .size(px(24.0 * s))
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_center()
            .rounded_full()
            .chat_filled(p.neutral_button_fills(), true)
            .chat_cursor_pointer()
            .child(
                gpui::svg()
                    .path(icon)
                    .size(px(14.0 * s))
                    .text_color(p.muted),
            )
    }
}

/// The tinted square the tone's glyph sits in.
/// The card's mark: the tone's icon alone, in its colour.
///
/// CDXC:SessionChat 2026-11-13 DECISION: on the chat errors page the user chose Q2944, "the icon's colour only": every notice is the Dictate card's calm shape, so the tinted tile, the wash fading down the card and the footer's shaded band are gone and the level shows only in this icon (and in which button is filled).
fn tone_tile(look: &ToneLook, p: &ChatAppearance) -> AnyElement {
    let s = p.scale;
    let v = &VISUAL.shell;
    gpui::svg()
        .path(look.icon.clone())
        .flex_shrink_0()
        .size(px(v.tile_icon * s))
        .text_color(look.hue.unwrap_or(p.muted))
        .into_any_element()
}

/// Whether an approval's tool runs shell commands, so its command box leads with `$ `.
pub(super) fn is_shell_tool(tool: &str) -> bool {
    let tool = tool.to_ascii_lowercase();
    ["bash", "shell", "command", "exec", "terminal", "powershell"]
        .iter()
        .any(|needle| tool.contains(needle))
}

/// The command box an approval shows, with a muted `$ ` prompt sign before a shell command.
pub(super) fn command_box(command: String, shell: bool, p: &ChatAppearance) -> AnyElement {
    let s = p.scale;
    div()
        .min_w_0()
        .px(px(12.0 * s))
        .py(px(10.0 * s))
        .rounded(px(crate::app::window::native_modal_kit::UI_RADIUS_SMALL * s))
        .border_1()
        .border_color(p.control_border.opacity(0.65))
        // CDXC:Theming 2026-11-20 (helpers/chrome_palette.rs): under window glass the dark box is
        // the fenced code blocks' fill (`fenced_code_fill`), not near-black at 70%.
        .bg(if p.window_glass && !p.light {
            super::markdown_style::fenced_code_fill(p)
        } else {
            p.background.opacity(0.7)
        })
        .child(
            div()
                .id("tone-command")
                .max_h(px(160.0 * s))
                .overflow_y_scroll()
                .font_family(super::fonts::CHAT_MONO)
                .text_size(px(12.6 * s))
                .line_height(px(20.0 * s))
                .text_color(p.foreground.opacity(0.9))
                .flex()
                .when(shell, |row| {
                    row.child(div().flex_shrink_0().text_color(p.muted).child("$ "))
                })
                .child(div().flex_1().min_w_0().child(command)),
        )
        .into_any_element()
}

/// CDXC:SessionChat 2026-11-02 WHY: The footer's actions are one group that fills what the footer leaves and wraps inside itself,
/// right aligned on every line. A spacer between them and the wrapping footer pushed the first line of a four-button notice right
/// in a narrow chat and started the wrapped line at the left.
/// SEE-ALSO: apps/mobile/app/src/chat/native/cards/ToneCard.tsx
/// [`NativeChatView::tone_card_with_displays`]; `in_motion` clips a body that folds.
pub(super) fn draw_tone_card(
    parts: ToneCardParts,
    title_display: Option<&serde_json::Value>,
    detail_display: Option<&serde_json::Value>,
    in_motion: impl FnOnce(AnyElement) -> AnyElement,
    header: Option<Box<dyn FnOnce(Div) -> Stateful<Div>>>,
    read_on: Option<ToneReadOn>,
    p: &ChatAppearance,
) -> AnyElement {
    let s = p.scale;
    let v = &VISUAL.shell;
    let radius = v.radius * s;
    let inner_radius = px((radius - 1.0).max(0.0));
    let has_body = !parts.body.is_empty();
    let has_footer = !parts.footer_start.is_empty()
        || parts.footer_note.is_some()
        || !parts.footer_end.is_empty();
    let title_child = match title_display.filter(|d| super::approval_text::has_spans(d)) {
        Some(display) => super::approval_text::render_inline(display, &parts.title, p),
        None => parts.title.into_any_element(),
    };
    let detail_child = match detail_display.filter(|d| super::approval_text::has_spans(d)) {
        Some(display) => super::approval_text::render_inline(display, &parts.detail, p),
        None => parts.detail.clone().into_any_element(),
    };
    let title_column = div()
        .flex()
        .flex_col()
        .flex_1()
        .min_w_0()
        // A notice's title can be a whole sentence, so it wraps rather than losing its end.
        .child(
            div()
                .text_size(px(v.title_size * s))
                .line_height(px(v.title_line_height * s))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(p.foreground)
                .child(title_child),
        )
        .when(!parts.detail.is_empty(), |column| {
            column.child(
                div()
                    .truncate()
                    .text_size(px(v.detail_size * s))
                    .line_height(px(v.detail_line_height * s))
                    .text_color(p.muted)
                    .child(detail_child),
            )
        });
    let row = div()
        .flex()
        .items_center()
        .gap(px(v.header_gap * s))
        .px(px(v.pad_x * s))
        .py(px(v.pad_y * s))
        .child(if parts.look.icon_on_title {
            div()
                .self_start()
                .flex_shrink_0()
                .h(px(v.title_line_height * s))
                .flex()
                .items_center()
                .child(tone_tile(&parts.look, p))
                .into_any_element()
        } else {
            tone_tile(&parts.look, p)
        })
        .child(title_column)
        .children(parts.trailing);
    let header = match header {
        Some(press) => press(row)
            .hover(|style| style.bg(super::cards::card_hover_fill(p)))
            .map(|this| {
                if has_body || has_footer {
                    this.rounded_t(inner_radius)
                } else {
                    this.rounded(inner_radius)
                }
            })
            .into_any_element(),
        None => row.into_any_element(),
    };
    let body = has_body.then(|| {
        let column = div()
            .flex()
            .flex_col()
            .gap(px(12.0 * s))
            .px(px(v.pad_x * s))
            .pb(px(v.pad_x * s))
            .text_size(px(14.0 * s))
            .line_height(px(21.0 * s))
            .children(parts.body)
            .into_any_element();
        in_motion(column)
    });
    // CDXC:SessionChat 2026-11-16 WHY: The header and the action row never shrink; only the
    // body does, scrolling inside itself, so a card squeezed by its container (the Approvals
    // menu) keeps its Yes / No in sight instead of cutting them off. A card with the room it
    // needs (the transcript, the chat box's dock) lays out exactly as before: the body is a
    // block box as tall as its content, and the scroll has nothing to move.
    // SEE-ALSO: apps/mobile/app/src/chat/native/cards/RelayedApprovalCard.tsx (`RelayedApprovalsMenu`).
    let body = body.map(|body| match read_on {
        Some(ToneReadOn { on, redraw }) => on
            .in_menu("tone-card-body", div().child(body), v.pad_x, p, redraw)
            .into_any_element(),
        None => div()
            .id("tone-card-body")
            .min_h_0()
            .overflow_y_scroll()
            .child(body)
            .into_any_element(),
    });
    div()
        .relative()
        .w_full()
        .min_w_0()
        .flex()
        .flex_col()
        .border_1()
        .border_color(p.input_border)
        .rounded(px(radius))
        .bg(p.card_panel)
        .overflow_hidden()
        .text_color(p.card_muted)
        .child(div().flex_shrink_0().child(header))
        .when_some(body, |card, body| card.child(body))
        .when(has_footer, |card| {
            card.child(
                div()
                    .flex_shrink_0()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(8.0 * s))
                    .px(px(v.pad_x * s))
                    .pb(px(12.0 * s))
                    .when(!has_body, |footer| footer.pt(px(0.0)))
                    .children(parts.footer_start)
                    .when_some(parts.footer_note, |footer, note| {
                        footer.child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_size(px(v.detail_size * s))
                                .line_height(px(v.detail_line_height * s))
                                .text_color(p.muted)
                                .child(note),
                        )
                    })
                    .when(!parts.footer_end.is_empty(), |footer| {
                        footer.child(tone_card_actions(parts.footer_end, s))
                    }),
            )
        })
        .into_any_element()
}

/// [`NativeChatView::tone_square_icon_button_with_tip`], for a card that is in no chat.
pub(super) fn draw_square_icon_button(
    id: impl Into<gpui::ElementId>,
    label: &str,
    icon: &'static str,
    disabled: bool,
    p: &ChatAppearance,
    tip: impl Fn(gpui_component::tooltip::Tooltip) -> gpui_component::tooltip::Tooltip + 'static,
) -> Stateful<Div> {
    let s = p.scale;
    let v = &VISUAL.shell;
    let name = label.to_owned();
    let (size, radius) = if p.on_card {
        use super::floating_card::{CARD_BUTTON_HEIGHT, CARD_CONTROL_RADIUS};
        (CARD_BUTTON_HEIGHT, CARD_CONTROL_RADIUS)
    } else {
        (v.button_height, v.button_radius)
    };
    div()
        .id(id)
        .role(gpui::Role::Button)
        .aria_label(label.to_owned())
        .size(px(size * s))
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(radius * s))
        .border_1()
        .chat_filled(p.neutral_button_fills(), !disabled)
        .text_color(p.foreground)
        .when(disabled, |button| button.opacity(0.5))
        .when(!disabled, |button| button.chat_cursor_pointer())
        .tooltip(move |window, cx| {
            tip(crate::app::screenshot_mode::tooltip(name.clone())).build(window, cx)
        })
        .child(
            gpui::svg()
                .path(icon)
                .size(px(15.0 * s))
                .text_color(p.foreground)
                .flex_shrink_0(),
        )
}

/// [`NativeChatView::tone_button_in_slot`], for a card that is in no chat (start_failure_card.rs).
#[allow(clippy::too_many_arguments)]
pub(super) fn draw_tone_button(
    id: impl Into<gpui::ElementId>,
    label: &str,
    icon: Option<&'static str>,
    kind: ToneButton,
    hint: Option<String>,
    disabled: bool,
    slot_width: Option<f32>,
    p: &ChatAppearance,
) -> Stateful<Div> {
    let s = p.scale;
    let v = &VISUAL.shell;
    let (fills, text) = match kind {
        ToneButton::Primary => (
            ChatButtonFills {
                rest: p.control_primary,
                hover: p.control_primary.opacity(0.88),
                pressed: p.control_primary.opacity(0.8),
            },
            p.background,
        ),
        ToneButton::Secondary => (p.neutral_button_fills(), p.foreground),
        ToneButton::Danger => (p.neutral_button_fills(), p.error()),
    };
    div()
        .id(id)
        .role(gpui::Role::Button)
        .aria_label(label.to_owned())
        .h(px(v.button_height * s))
        .px(px(11.0 * s))
        .flex_shrink_0()
        .flex()
        .items_center()
        .gap(px(6.0 * s))
        .text_color(text)
        .map(|button| {
            if p.on_card && kind != ToneButton::Primary {
                return super::floating_card::card_button_look(button, !disabled, p);
            }
            button
                .rounded(px(v.button_radius * s))
                .border_1()
                .chat_filled(fills, !disabled)
                .text_size(px(v.button_text_size * s))
                .font_weight(FontWeight::MEDIUM)
        })
        .when(disabled, |button| button.opacity(0.5))
        .when(!disabled, |button| button.chat_cursor_pointer())
        .when_some(icon, |button, icon| {
            button.child(
                gpui::svg()
                    .path(icon)
                    .size(px(14.0 * s))
                    .text_color(text)
                    .flex_shrink_0(),
            )
        })
        .when_some(slot_width, |button, width| {
            button
                .w(px(width * s))
                .flex_shrink(1.0)
                .min_w_0()
                .justify_center()
                .child(
                    div()
                        .min_w_0()
                        .overflow_hidden()
                        .text_ellipsis()
                        .whitespace_nowrap()
                        .child(label.to_owned()),
                )
        })
        .when(slot_width.is_none(), |button| {
            button.child(label.to_owned())
        })
        .when_some(hint, |button, hint| {
            let primary = kind == ToneButton::Primary;
            button.child(
                div()
                    .px(px(5.0 * s))
                    .rounded(px(5.0 * s))
                    .border_1()
                    .border_color(if primary {
                        p.background.opacity(0.18)
                    } else {
                        p.foreground.opacity(0.12)
                    })
                    .font_family(super::fonts::CHAT_MONO)
                    .text_size(px(11.0 * s))
                    .line_height(px(16.0 * s))
                    .text_color(if primary {
                        p.background.opacity(0.7)
                    } else {
                        p.muted
                    })
                    .child(hint),
            )
        })
}

fn tone_card_actions(actions: Vec<AnyElement>, s: f32) -> Div {
    div()
        .flex_auto()
        .min_w_0()
        .flex()
        .flex_wrap()
        .justify_end()
        .items_center()
        .gap(px(8.0 * s))
        .children(actions)
}

impl NativeChatView {
    /// The card's Details toggle: a quiet "Details" text button that opens the terminal's own words
    /// (a notice's `details` and `errorLines`, an API error's line) in a mono box on the card's row
    /// surface. `None` when there is nothing to show.
    /// CDXC:SessionChat 2026-11-03 DECISION: User (Q1136): raw terminal output sits behind a Details toggle on the card, never in its sentences; the same toggle is on the phone.
    /// SEE-ALSO: apps/mobile/app/src/chat/native/cards/DetailsToggle.tsx, server/src/session_chat_notice/types.rs (`details`).
    pub(super) fn details_toggle(
        &self,
        key: &str,
        lines: Vec<String>,
        p: &ChatAppearance,
        cx: &mut gpui::Context<Self>,
    ) -> Option<AnyElement> {
        let lines: Vec<String> = lines
            .into_iter()
            .map(|line| line.trim().to_string())
            .filter(|line| !line.is_empty())
            .collect();
        if lines.is_empty() {
            return None;
        }
        let s = p.scale;
        let key = format!("{key}:details");
        let open = self.expanded.contains(&key);
        let motion = self.disclosure_frame(&key, open, cx);
        let body_key = key.clone();
        let mut toggle = div().flex().flex_col().gap(px(8.0 * s)).child(
            div()
                .id(gpui::ElementId::Name(
                    format!("details-toggle:{key}").into(),
                ))
                .tab_index(0)
                .role(gpui::Role::Button)
                .aria_label(if open { "Hide details" } else { "Show details" })
                .flex()
                .items_center()
                .self_start()
                .gap(px(4.0 * s))
                .chat_cursor_pointer()
                .h(px(22.0 * s))
                .text_size(px(13.0 * s))
                .text_color(p.muted)
                .hover(|style| style.text_color(p.foreground))
                .child("Details")
                .child(
                    super::disclosure_motion::turned_chevron(self.fold_turn(&key, open, cx), true)
                        .size(px(12.0 * s))
                        .text_color(p.muted),
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    if !this.expanded.remove(&key) {
                        this.expanded.insert(key.clone());
                    }
                    cx.notify();
                })),
        );
        if open || motion.is_some() {
            toggle = toggle.child(self.disclosure_body_motion(
                &body_key,
                motion,
                8.0 * s,
                details_box(&body_key, &lines, p),
            ));
        }
        Some(toggle.into_any_element())
    }
}

/// The agent's own words behind a Details toggle, or under a line that opens onto them
/// (api_error_card.rs): a mono box that scrolls past its cap.
pub(super) fn details_box(key: &str, lines: &[String], p: &ChatAppearance) -> AnyElement {
    let s = p.scale;
    div()
        .id(gpui::ElementId::Name(format!("details-text:{key}").into()))
        .max_h(px(240.0 * s))
        .overflow_y_scroll()
        .rounded(px(crate::app::window::native_modal_kit::UI_RADIUS_SMALL * s))
        .border_1()
        .border_color(p.control_border)
        .bg(p.card_row)
        .p(px(10.0 * s))
        .font_family(crate::app::native_chat::fonts::CHAT_MONO)
        .text_size(px(12.0 * s))
        .line_height(px(17.0 * s))
        .text_color(p.card_muted)
        .child(lines.join("\n"))
        .into_any_element()
}

/// CDXC:SessionChat 2026-11-08 DECISION: an answered approval card stays drawn, dimmed, with its
/// buttons held and a spinner beside "Sending…", until its prompt is gone
/// (packages/gx-chat-core/src/questions/pending_approval.rs). The same spinner as "Loading
/// transcript…", still when the system asks for reduced motion.
pub(super) fn pending_answer_note(id: &'static str, words: &str, p: &ChatAppearance) -> AnyElement {
    let s = p.scale;
    let glyph = gpui::svg()
        .path("titlebar/loader2.svg")
        .size(px(14.0 * s))
        .flex_shrink_0()
        .text_color(p.muted);
    let glyph = if crate::app::helpers::gpui_macos_reduce_motion_enabled() {
        glyph.into_any_element()
    } else {
        glyph
            .with_throttled_animation(id, std::time::Duration::from_millis(900), |svg, delta| {
                svg.with_transformation(gpui::Transformation::rotate(gpui::radians(
                    delta * std::f32::consts::TAU,
                )))
            })
            .into_any_element()
    };
    div()
        .id(id)
        .role(gpui::Role::Status)
        .aria_label(words.to_string())
        .flex()
        .items_center()
        .gap(px(6.0 * s))
        .text_size(px(13.0 * s))
        .text_color(p.muted)
        .child(glyph)
        .child(words.to_string())
        .into_any_element()
}

/// The card's body, dimmed while its answer is on its way.
pub(super) fn dim_pending(body: Vec<AnyElement>, pending: bool) -> Vec<AnyElement> {
    if !pending {
        return body;
    }
    body.into_iter()
        .map(|part| {
            div()
                .w_full()
                .min_w_0()
                .opacity(0.5)
                .child(part)
                .into_any_element()
        })
        .collect()
}

/// When Claude Code blocks an unattended prompt by itself (`autoBlockAt`, read off its countdown by
/// gxserver: CDXC:SessionChat 2026-11-08 in server/src/session_chat_claude_permission.rs), as one
/// still line with the clock time: the card never re-renders for a ticking timer.
pub(super) fn auto_block_line(at: &str, p: &ChatAppearance) -> Option<AnyElement> {
    let time = crate::app::helpers::clock::moment(
        &chrono::DateTime::parse_from_rfc3339(at)
            .ok()?
            .with_timezone(&chrono::Local),
        "{time}",
    );
    let s = p.scale;
    Some(
        div()
            .id("approval-auto-block")
            .flex()
            .items_center()
            .gap(px(6.0 * s))
            .text_size(px(12.5 * s))
            .text_color(p.muted)
            .child(
                gpui::svg()
                    .path("titlebar/clock.svg")
                    .size(px(13.0 * s))
                    .flex_shrink_0()
                    .text_color(p.muted),
            )
            .child(format!(
                "Claude Code blocks this at {time} if nobody answers"
            ))
            .into_any_element(),
    )
}
