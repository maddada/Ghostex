use super::{appearance::ChatAppearance, state::NativeChatView, transcript::text};
use crate::app::native_chat::cursor::ChatCursor as _;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, FontStyle, FontWeight, HighlightStyle, Hsla, InteractiveElement as _,
    IntoElement, ParentElement as _, StatefulInteractiveElement as _, Styled as _, StyledText,
    UnderlineStyle, canvas, div, point, px, rgb,
};
use serde_json::{Value, json};
use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
};

/// CDXC:SessionChat 2026-09-23 DECISION:
/// User: a loading agent chat must keep its composer and status line visible, using the existing skeleton treatment for unknown values. The pre-view shell uses this same geometry.
pub(crate) fn status_line_skeleton(p: &ChatAppearance) -> AnyElement {
    let scale = status_line_scale(p);
    static GEOMETRY: std::sync::LazyLock<Value> = std::sync::LazyLock::new(|| {
        serde_json::from_str(include_str!(
            "../../../../../packages/gx-chat-core/visual/status-line-skeleton.json"
        ))
        .expect("status line skeleton geometry")
    });
    div()
        .flex()
        .items_center()
        .justify_center()
        .h(px(STATUS_LINE_ROW_HEIGHT * scale))
        .gap(px(GEOMETRY["gap"].as_f64().unwrap() as f32 * scale))
        .children(GEOMETRY["widths"].as_array().unwrap().iter().map(|width| {
            div()
                .w(px(width.as_f64().unwrap() as f32 * scale))
                .h(px(GEOMETRY["height"].as_f64().unwrap() as f32 * scale))
                .rounded_full()
                .bg(p.muted.opacity(0.24))
        }))
        .into_any_element()
}

/// One status-line row: the value of `STATUS_LINE_ROW_HEIGHT_PX` in
/// `packages/gx-chat-core/src/menus/context/meter.rs`, which React applied as the
/// `min-height` of `.ghostex-chat-status-line.is-reserved`. At the default text size; the whole
/// row scales with Status line text size ([`status_line_scale`]).
pub(super) const STATUS_LINE_ROW_HEIGHT: f32 = 16.0;

/// Chat zoom times Status line text size (`chatStatusLineFontSize`) over its 11px default: every
/// size in the row (text, height, separators, pen, skeleton) follows it, so the row keeps its
/// proportions at any size.
fn status_line_scale(p: &ChatAppearance) -> f32 {
    p.scale * p.status_line_font_size
        / ghostex_settings_catalog::DEFAULT_CHAT_STATUS_LINE_FONT_SIZE_PX as f32
}

/// The 16 named ANSI colours a status command's styles use, readable on a dark and on a light
/// chat; 256-colour and RGB styles arrive as `#rrggbb` and draw as given.
const STATUS_ANSI_DARK: [u32; 16] = [
    0x52525b, 0xf87171, 0x4ade80, 0xfacc15, 0x60a5fa, 0xc084fc, 0x22d3ee, 0xd4d4d8, 0x71717a,
    0xfca5a5, 0x86efac, 0xfde047, 0x93c5fd, 0xd8b4fe, 0x67e8f9, 0xfafafa,
];
const STATUS_ANSI_LIGHT: [u32; 16] = [
    0x18181b, 0xdc2626, 0x16a34a, 0xca8a04, 0x2563eb, 0x9333ea, 0x0891b2, 0xa1a1aa, 0x52525b,
    0xb91c1c, 0x15803d, 0xa16207, 0x1d4ed8, 0x7e22ce, 0x0e7490, 0xd4d4d8,
];

fn status_span_color(value: &Value, light: bool) -> Option<Hsla> {
    let packed = match value {
        Value::Number(index) => *(if light {
            &STATUS_ANSI_LIGHT
        } else {
            &STATUS_ANSI_DARK
        })
        .get(usize::try_from(index.as_u64()?).ok()?)?,
        Value::String(hex) => {
            u32::from_str_radix(hex.strip_prefix('#').filter(|hex| hex.len() == 6)?, 16).ok()?
        }
        _ => return None,
    };
    Some(rgb(packed).into())
}

/// A status line item's value: the Status command's styled runs (`spans`, gx-chat-core
/// preferences.rs) when its line has styles, else the plain value.
fn status_item_value(item: &Value, p: &ChatAppearance) -> AnyElement {
    let Some(spans) = item["spans"].as_array() else {
        return text(item, "value").into_any_element();
    };
    let mut line = String::new();
    let mut highlights = Vec::new();
    for span in spans {
        let Some(part) = span["text"].as_str().filter(|part| !part.is_empty()) else {
            continue;
        };
        let start = line.len();
        line.push_str(part);
        let fg = status_span_color(&span["fg"], p.light);
        let bg = status_span_color(&span["bg"], p.light);
        let on = |key: &str| span[key] == true;
        highlights.push((
            start..line.len(),
            HighlightStyle {
                // A background without a colour of its own gets black or white text, whichever reads.
                color: fg.or_else(|| {
                    bg.map(|bg| rgb(if bg.l > 0.55 { 0x000000 } else { 0xffffff }).into())
                }),
                background_color: bg,
                font_weight: on("bold").then_some(FontWeight::BOLD),
                font_style: on("italic").then_some(FontStyle::Italic),
                underline: on("underline").then(|| UnderlineStyle {
                    thickness: px(1.0),
                    ..UnderlineStyle::default()
                }),
                fade_out: on("dim").then_some(0.4),
                ..HighlightStyle::default()
            },
        ));
    }
    StyledText::new(line)
        .with_highlights(highlights)
        .into_any_element()
}

/// The hover group of the status line, which reveals its edit pen.
const CONTEXT_STATUS_GROUP: &str = "context-status";

thread_local! {
    /// CDXC:SessionChat 2026-09-19 WHY:
    /// React knew from its first render whether a session shows a status line, because it read the
    /// starred context details straight out of client storage. The native chat learns it from the
    /// chat core, whose answer arrives from the chat host after the first paint, so the box used to
    /// paint without the line's row and then jump when the answer landed. The last answer for this
    /// session, or failing that the last answer any session gave (kept on disk, so a fresh process
    /// has one too), stands until the controller speaks.
    static REMEMBERED_STATUS_LINES: RefCell<HashMap<String, bool>> = RefCell::new(HashMap::new());
    static LAST_STATUS_LINE_RESERVATION: Cell<Option<bool>> = const { Cell::new(None) };
}

fn status_line_state_path() -> std::path::PathBuf {
    crate::app::helpers::ghostex_state_root().join("gpui-session-chat-status-line.json")
}

/// The last answer any session gave, read from disk once per process.
fn last_status_line_reservation() -> bool {
    LAST_STATUS_LINE_RESERVATION.with(|cached| {
        if let Some(reserved) = cached.get() {
            return reserved;
        }
        let reserved = std::fs::read_to_string(status_line_state_path())
            .ok()
            .and_then(|text| serde_json::from_str::<Value>(&text).ok())
            .and_then(|state| state["reserved"].as_bool())
            .unwrap_or(false);
        cached.set(Some(reserved));
        reserved
    })
}

fn remember_last_status_line_reservation(reserved: bool) {
    if last_status_line_reservation() == reserved {
        return;
    }
    LAST_STATUS_LINE_RESERVATION.with(|cached| cached.set(Some(reserved)));
    let path = status_line_state_path();
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let _ = std::fs::write(path, json!({ "reserved": reserved }).to_string());
}

/// Whether a chat's first paint holds the status line's row: the last answer any session gave.
/// The pre-view shell (`session_chat_skeleton.rs`) asks it too.
pub(crate) fn status_line_expected() -> bool {
    last_status_line_reservation()
}

pub(super) fn remembered_status_line_reservation(session: &str) -> bool {
    REMEMBERED_STATUS_LINES
        .with_borrow(|sessions| sessions.get(session).copied())
        .unwrap_or_else(last_status_line_reservation)
}

impl NativeChatView {
    /// Whether the status line shows under the chat box this frame. Its row is held by the core's
    /// rule (`status_line_reserved` in `menus/context/meter.rs`, none while the Chat Status Line
    /// extension is off); until the core answers, the last answer for this session stands.
    ///
    /// CDXC:SessionChat 2026-11-09 DECISION:
    /// User: nothing is pinned to the status line by default for a new user. The row is held only
    /// while the last answer for this session (or, before any, for any session) said items are
    /// pinned: waiting for the chat to load used to hold it for everyone, which drew an empty
    /// skeleton bar and a gap under the chat box for a user who pinned nothing. A held row shows
    /// while it has pinned values, or while the chat is still loading them (the skeleton stands
    /// in for them).
    ///
    /// CDXC:SessionChat 2026-11-22 WHY:
    /// The row used to draw its grey skeleton pills whenever it was held and had no values, not
    /// only while loading. Someone whose record pins rows this agent never fills (an existing
    /// user's recommended Claude pins in an Antigravity or Gemini chat: held by `hasConfiguredItems`,
    /// nothing resolved into `starred`) saw three empty placeholder pills under the chat box for
    /// good. Once the chat has loaded, a line with no values takes no row.
    pub(super) fn status_line_shown(&self) -> bool {
        self.status_line_reserved
            && (self.status_line_loading()
                || self.snapshot["contextMeter"]["starred"]
                    .as_array()
                    .is_some_and(|items| !items.is_empty()))
    }

    fn status_line_loading(&self) -> bool {
        !self.composer_ready
            || matches!(
                self.snapshot["status"].as_str(),
                Some("loading" | "starting")
            )
    }

    pub(super) fn adopt_status_line_reservation(&mut self) {
        let context = &self.snapshot["contextMeter"];
        if !context.is_object() {
            return;
        }
        // The Chat Status Line extension off (`statusLineOff`) holds no row, whatever is pinned.
        let reserved = context["statusLineOff"] != true
            && (context["statusLineReserved"] == true
                || context["hasConfiguredItems"] == true
                || context["starred"]
                    .as_array()
                    .is_some_and(|items| !items.is_empty()));
        self.status_line_reserved = reserved;
        let session = self.config.session_id.clone();
        REMEMBERED_STATUS_LINES.with_borrow_mut(|sessions| sessions.insert(session, reserved));
        // Only an agent that has a status line speaks for the next chat's first paint; an agent
        // without one (no context details) would otherwise tell a person who pins items that the
        // row is not needed.
        if context["details"].is_array() {
            remember_last_status_line_reservation(reserved);
        }
    }

    pub(super) fn context_menu_rows(&self) -> Vec<Value> {
        vec![json!({"context":self.snapshot["contextMeter"]})]
    }

    /// The pen at the status line's right end, outside the values it scrolls, which opens Context
    /// details: the same `contextEdit` the pen in the context meter popover sends.
    fn context_status_edit(appearance: &ChatAppearance, cx: &Context<Self>) -> AnyElement {
        let scale = status_line_scale(appearance);
        div()
            .id("context-status-edit")
            .role(gpui::Role::Button)
            .aria_label("Edit status line")
            .flex_shrink_0()
            .ml(px(2.0 * scale))
            .size(px(STATUS_LINE_ROW_HEIGHT * scale))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(4.0 * scale))
            // CDXC:SessionChat 2026-09-23 DECISION: User: the pen appears only while the status
            // line is hovered.
            .opacity(0.0)
            .group_hover(CONTEXT_STATUS_GROUP, |style| style.opacity(0.55))
            .hover(|style| style.opacity(1.0))
            .chat_cursor_pointer()
            .tooltip(|window, cx| {
                gpui_component::tooltip::Tooltip::new("Edit status line").build(window, cx)
            })
            .child(
                gpui::svg()
                    .path("titlebar/pencil.svg")
                    .size(px(11.0 * scale))
                    .text_color(appearance.muted),
            )
            .on_click(cx.listener(|chat, _, window, cx| {
                chat.handle_action(
                    &super::actions::NativeChatAction {
                        command: json!({"type": "contextEdit"}),
                    },
                    window,
                    cx,
                );
            }))
            .into_any_element()
    }

    /// CDXC:SessionChat 2026-10-17 DECISION:
    /// User: "make the status line on phones and narrow screen not wrap anymore but it should scroll sideways (on pc scrolling vertically should scroll out horizontally". The line is always one row; when it is wider than the chat it scrolls sideways under the wheel, a vertical wheel included, and the pen stays at its right end instead of scrolling away. This supersedes the 2026-09-14 balanced, centered rows. `apps/mobile/app/src/chat/native/composer/StatusLine.tsx` draws the same line on the phone.
    pub(super) fn render_context_status(
        &self,
        appearance: &ChatAppearance,
        cx: &Context<Self>,
    ) -> AnyElement {
        let scale = status_line_scale(appearance);
        // Drawn only while `status_line_shown`: no values yet means the chat is still loading.
        if self.snapshot["contextMeter"]["starred"]
            .as_array()
            .is_none_or(Vec::is_empty)
        {
            return status_line_skeleton(appearance);
        }
        let mut values = div()
            .id("context-status-values")
            .track_scroll(&self.context_status_scroll)
            .overflow_x_scroll()
            .flex()
            .items_center()
            .min_w_0()
            .whitespace_nowrap();
        for (index, item) in self.snapshot["contextMeter"]["starred"]
            .as_array()
            .into_iter()
            .flatten()
            .enumerate()
        {
            if index > 0 {
                values = values.child(
                    div()
                        .w(px(18.0 * scale))
                        .flex_shrink_0()
                        .text_center()
                        // text-floor: ornament (the ◆ between starred items is a mark, not text)
                        .text_size(px(7.0 * scale))
                        .text_color(appearance.muted.opacity(0.4))
                        .child("◆"),
                );
            }
            let copy = item["copy"]["text"].as_str().map(str::to_owned);
            let label = format!(
                "{}{}",
                text(item, "label"),
                if copy.is_some() {
                    " · Click to copy id"
                } else {
                    ""
                }
            );
            values = values.child(
                div()
                    .id(format!("context-status-{index}"))
                    .flex_shrink_0()
                    .child(status_item_value(item, appearance))
                    .tooltip(move |window, cx| {
                        gpui_component::tooltip::Tooltip::new(label.clone()).build(window, cx)
                    })
                    .when_some(copy, |item, copy| {
                        item.chat_cursor_pointer()
                            .on_click(cx.listener(move |_, _, _, cx| {
                                crate::app::helpers::gpui_copy_to_clipboard(
                                    gpui::ClipboardItem::new_string(copy.clone()),
                                    cx,
                                );
                            }))
                    }),
            );
        }
        let wheel = self.context_status_scroll.clone();
        div()
            .group(CONTEXT_STATUS_GROUP)
            .relative()
            .flex()
            .items_center()
            .justify_center()
            .w_full()
            .min_w_0()
            .h(px(STATUS_LINE_ROW_HEIGHT * scale))
            .px(px(4.0 * scale))
            .text_size(px(11.0 * scale))
            .line_height(px(STATUS_LINE_ROW_HEIGHT * scale))
            .text_color(appearance.muted.opacity(0.8))
            .child(
                div()
                    .relative()
                    .flex()
                    .min_w_0()
                    .child(values)
                    // CDXC:SessionChat 2026-10-17 WHY: the composer is drawn over the transcript, whose list also hears a wheel over the line. The line takes the wheel on the capture pass and stops it only while it actually moves, so a line that fits, or one already at its end, leaves the scroll to the transcript (nested_scroll.rs does the same for boxes inside rows).
                    .child(
                        canvas(
                            |bounds, window, _| {
                                window.insert_hitbox(bounds, gpui::HitboxBehavior::Normal)
                            },
                            move |_, hitbox, window, _| {
                                let handle = wheel.clone();
                                window.on_mouse_event(
                                    move |event: &gpui::ScrollEvent, phase, window, cx| {
                                        if phase != gpui::DispatchPhase::Capture
                                            || !hitbox.should_handle_scroll(window)
                                        {
                                            return;
                                        }
                                        let delta = event.delta.pixel_delta(window.line_height());
                                        let delta = if delta.x.abs() > delta.y.abs() {
                                            delta.x
                                        } else {
                                            delta.y
                                        };
                                        let offset = handle.offset();
                                        let next = (offset.x + delta)
                                            .clamp(-handle.max_offset().x, px(0.0));
                                        if next == offset.x {
                                            return;
                                        }
                                        handle.set_offset(point(next, offset.y));
                                        cx.stop_propagation();
                                        window.refresh();
                                    },
                                );
                            },
                        )
                        .absolute()
                        .top_0()
                        .left_0()
                        .size_full(),
                    ),
            )
            .child(Self::context_status_edit(appearance, cx))
            .into_any_element()
    }
}
