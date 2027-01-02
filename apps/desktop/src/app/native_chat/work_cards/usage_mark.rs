//! The usage warning on the Inbox bar: "72% used" with a warning sign, and the menu a press opens
//! over the chat (gx-chat-core questions/usage_mark.rs has the user's words and every text). The
//! phone: apps/mobile/app/src/chat/native/cards/UsageMark.tsx.

use super::*;
use crate::app::native_chat::chat_pills::ATTENTION_COLOR;
use crate::app::native_chat::option_menu::MenuSide;
use gpui_component::ElementExt as _;

/// The mark's name among the bar's hovered chips and as its menu's trigger.
const USAGE_MARK: &str = "work-dock-usage-mark";
const MENU_WIDTH: f32 = 340.0;
const ICON: f32 = 13.0;
const CHEVRON: f32 = 12.0;

impl NativeChatView {
    /// The mark the bar shows, or null. Only the owner of a shared chat acts on its accounts.
    pub(super) fn usage_mark(&self) -> Value {
        if self.collab_guest() {
            return Value::Null;
        }
        self.snapshot["workDock"]["usageMark"].clone()
    }

    /// The mark as a chip of the bar; `named` is false where the bar is short, for "72%" alone.
    pub(super) fn usage_mark_chip(
        &self,
        mark: &Value,
        named: bool,
        p: &ChatAppearance,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let s = p.scale;
        let amber = gpui::Hsla::from(gpui::rgb(ATTENTION_COLOR));
        let hovered = self.board.dock_count_hovered == Some(USAGE_MARK);
        let lit = hovered || self.chat_menu_is_open(USAGE_MARK);
        let busy = mark["busy"] == true;
        let title = text(mark, "title");
        let bounds = std::rc::Rc::new(std::cell::Cell::new(gpui::Bounds::default()));
        let drawn = bounds.clone();
        div()
            .id(USAGE_MARK)
            .on_prepaint(move |at, _, _| drawn.set(at))
            .role(gpui::Role::Button)
            .aria_label(title.clone())
            .flex()
            .items_center()
            .gap(px(5.0 * s))
            .px(px(HEAD_CHIP_PAD * s))
            .py(px(2.0 * s))
            .rounded(px(6.0 * s))
            .border_1()
            .border_color(if lit {
                p.foreground.opacity(0.10)
            } else {
                gpui::transparent_black()
            })
            .when(lit, |chip| {
                chip.bg(p.foreground.opacity(if p.light { 0.075 } else { 0.105 }))
            })
            .when(busy, |chip| chip.opacity(0.5))
            .flex_shrink_0()
            .chat_cursor_pointer()
            .tooltip(move |window, cx| {
                crate::app::screenshot_mode::tooltip(title.clone()).build(window, cx)
            })
            .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                let was = this.board.dock_count_hovered;
                if *hovered {
                    this.board.dock_count_hovered = Some(USAGE_MARK);
                } else if was == Some(USAGE_MARK) {
                    this.board.dock_count_hovered = None;
                }
                if this.board.dock_count_hovered != was {
                    this.notify_composer(cx);
                }
            }))
            .on_click(
                cx.listener(move |this, event: &gpui::ClickEvent, window, cx| {
                    cx.stop_propagation();
                    if this.chat_menu_toggled_shut(USAGE_MARK, cx) {
                        return;
                    }
                    let mark = this.usage_mark();
                    if mark["busy"] == true {
                        return;
                    }
                    let rows = menu_rows(&mark, &this.snapshot);
                    let in_main = this
                        .open_main_window(cx)
                        .is_none_or(|main| main == window.window_handle());
                    if in_main {
                        // Above the bar, over the chat: nothing moves.
                        this.menu_side = Some(MenuSide::Left);
                        this.show_chat_menu(rows, bounds.get(), MENU_WIDTH, window, cx);
                    } else {
                        this.show_chat_menu_in_window_at(
                            rows,
                            event.position(),
                            MENU_WIDTH,
                            window,
                            cx,
                        );
                    }
                }),
            )
            .child(
                svg()
                    .path("titlebar/alert-triangle.svg")
                    .size(px(ICON * s))
                    .flex_shrink_0()
                    .text_color(amber),
            )
            .child(
                div()
                    .text_color(p.foreground)
                    .font_features(gpui::FontFeatures(vec![("tnum".into(), 1)].into()))
                    .child(words(mark, named)),
            )
            .child(
                svg()
                    .path("titlebar/chevron-down.svg")
                    .size(px(CHEVRON * s))
                    .flex_shrink_0()
                    .text_color(p.card_muted),
            )
            .into_any_element()
    }
}

fn words(mark: &Value, named: bool) -> String {
    text(mark, if named { "label" } else { "short" })
}

/// How wide the chip is on the bar (unscaled).
pub(super) fn chip_width(
    mark: &Value,
    named: bool,
    font: f32,
    p: &ChatAppearance,
    cx: &gpui::App,
) -> f32 {
    HEAD_CHIP_PAD * 2.0
        + 2.0
        + ICON
        + CHEVRON
        + 2.0 * 5.0
        + dock_text_width(&words(mark, named), font, p, cx)
}

/// What happens and when, how every account stands, then the choices.
fn menu_rows(mark: &Value, snapshot: &Value) -> Vec<Value> {
    let mut rows = vec![
        json!({
            "heading": true,
            "strong": true,
            "label": text(mark, "title"),
            "description": text(mark, "line"),
        }),
        json!({ "separator": true }),
        json!({ "heading": true, "label": text(mark, "accountsTitle") }),
    ];
    rows.extend(
        mark["accounts"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|account| {
                json!({
                    "heading": true,
                    "label": text(account, "name"),
                    "detail": text(account, "state"),
                })
            }),
    );
    rows.push(json!({ "separator": true }));
    rows.extend(crate::app::native_chat::notice::notice_action_menu_rows(
        mark, snapshot,
    ));
    rows
}
