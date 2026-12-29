//! A Live page's send bar (its count, or what became of a send), drawn in the window's own row
//! beside the sender's name (`bar_group.rs`). The page is a native view nothing drawn in this
//! window can sit above, so the page hands over a copy of its bar (`__ghostexHostBar`,
//! send_bar.js) and this draws it; a press goes back to the page, which presses its own button.
//!
//! The user's choice of place, of the order on each side and of Submit floating over the page are
//! the CDXC:SessionChat 2026-12-23 and 2026-12-24 DECISIONs in
//! server/src/visual_pages/kit/send_bar.js. The page hands the items over in the order to draw. A
//! page from an older gxserver (another computer's) still hands over Submit, which is drawn here,
//! and Skip all and the (i), which are left out.
//! SEE-ALSO: that file's `items` (what the page hands over) and `data-gx-fold` (the same steps by
//! which a tight row gives way).

use super::super::page_band_geometry::CONTROL_SIZE;
use super::super::page_controls::{ControlGlass, control_fill};
use super::GpuiVisualPageModalWindow;
use gpui::{
    AnyElement, Context, FontWeight, InteractiveElement as _, IntoElement as _, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, Window, div, prelude::FluentBuilder as _, px,
};
use gpui_component::tooltip::{ManagedTooltipExt as _, ManagedTooltipPlacement};
use serde_json::Value;

/// Added to every document this window loads, and to no other host's: a page that finds
/// `__ghostexHostBar` draws no bar of its own.
pub(super) const PAGE_SEND_BAR_SCRIPT: &str = include_str!("send_bar.js");

/// Space the row always keeps free, to move the window by.
pub(super) const DRAG_ROOM: f32 = 34.0;
const GAP: f32 = 6.0;
const PILL_PADDING: f32 = 11.0;
/// The last step of the fold: everything short.
const LAST_FOLD: u8 = 5;
/// What a page may hand over: a bar has a handful of short words.
const MAX_ITEMS: usize = 12;
const MAX_LABEL: usize = 400;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum ItemKind {
    Text,
    Button,
    Primary,
}

#[derive(Clone, PartialEq)]
pub(crate) struct SendBarItem {
    pub(crate) id: String,
    pub(crate) kind: ItemKind,
    pub(crate) label: String,
    pub(crate) short: String,
    pub(crate) tone: String,
    pub(crate) disabled: bool,
    pub(crate) tip: String,
    keys: String,
    pub(crate) focused: bool,
    /// The page's own copy of the main button shows at the page's end: this one keeps its place,
    /// empty.
    away: bool,
}

/// The bar as the page last handed it over.
#[derive(Default)]
pub(crate) struct SendBar {
    items: Vec<SendBarItem>,
    /// The page has a bar, whether or not it has anything to draw here.
    page_has_bar: bool,
    /// The page began to load again: this is what it said before.
    last_page: bool,
    /// Which of the window's round buttons the Tab key is on ("more", "pin", "hide", "fit", "close").
    pub(super) focused_button: String,
    /// How far the row last gave way, and what the page was last told of it.
    fold: u8,
    told_fold: Option<u8>,
}

impl SendBar {
    pub(crate) fn read(&mut self, state: &Value) {
        if state.is_null() && self.page_has_bar {
            self.last_page = true;
            return;
        }
        if std::mem::take(&mut self.last_page) {
            // The new document has not heard how far the row gave way.
            self.told_fold = None;
        }
        let text = |item: &Value, key: &str| -> String {
            item[key]
                .as_str()
                .unwrap_or_default()
                .chars()
                .take(MAX_LABEL)
                .collect()
        };
        let handed = state["items"].as_array();
        self.page_has_bar = handed.is_some_and(|items| !items.is_empty());
        self.items = handed
            .into_iter()
            .flatten()
            .take(MAX_ITEMS)
            .filter(|item| item["id"] != "skip")
            .filter_map(|item| {
                Some(SendBarItem {
                    id: item["id"].as_str().filter(|id| !id.is_empty())?.to_string(),
                    kind: match item["kind"].as_str()? {
                        "text" => ItemKind::Text,
                        "button" => ItemKind::Button,
                        "primary" => ItemKind::Primary,
                        _ => return None,
                    },
                    label: text(item, "label"),
                    short: text(item, "short"),
                    tone: text(item, "tone"),
                    disabled: item["disabled"] == true,
                    tip: text(item, "tip"),
                    keys: text(item, "keys"),
                    focused: item["focused"] == true,
                    away: item["away"] == true,
                })
            })
            .collect();
        self.focused_button = text(state, "button");
        if self.items.is_empty() {
            self.told_fold = None;
        }
    }

    /// Empties the bar when it is still what the page said before it loaded again.
    pub(super) fn forget_last_page(&mut self) -> bool {
        let old = self.last_page;
        if old {
            *self = Self::default();
        }
        old
    }

    /// Whether the page has a send bar, which has Ask for changes too.
    pub(crate) fn page_has_bar(&self) -> bool {
        self.page_has_bar
    }

    /// What the page handed over under `id`, for a place that draws the bar's parts apart
    /// (native_inbox/run/page_bar.rs).
    pub(crate) fn item(&self, id: &str) -> Option<&SendBarItem> {
        self.items.iter().find(|item| item.id == id)
    }

    /// Whether the ⋯ menu has to offer Ask for changes, which the row has no room for.
    pub(super) fn ask_folded(&self) -> bool {
        self.fold >= 2 && self.can_press("ask")
    }

    fn can_press(&self, id: &str) -> bool {
        self.items
            .iter()
            .any(|item| item.id == id && !item.disabled)
    }
}

impl SendBarItem {
    /// The item's words at a fold step, or `None` when it is not shown. Ask for changes goes first
    /// (it is in the ⋯ menu), then the long words. Step 1 was the (i)'s and step 3 Skip all's; the
    /// page's kit counts the same steps, so they stay, unused.
    fn shown(&self, fold: u8) -> Option<&str> {
        match (self.kind, self.id.as_str()) {
            (_, "ask") if fold >= 2 => None,
            (ItemKind::Text, _) if fold >= 4 => Some(self.short.as_str()),
            (ItemKind::Primary, _) if fold >= 5 => Some(self.short.as_str()),
            _ => Some(self.label.as_str()),
        }
        .filter(|words| !words.is_empty())
    }
}

/// The first fold step whose items fit `room`, or the last one.
fn fold_for(
    items: &[SendBarItem],
    room: f32,
    mut width: impl FnMut(&SendBarItem, &str) -> f32,
) -> u8 {
    (0..LAST_FOLD)
        .find(|fold| {
            let widths: Vec<f32> = items
                .iter()
                .filter_map(|item| item.shown(*fold).map(|words| width(item, words)))
                .collect();
            widths.iter().sum::<f32>() + GAP * widths.len().saturating_sub(1) as f32 <= room
        })
        .unwrap_or(LAST_FOLD)
}

fn text_size(kind: ItemKind) -> f32 {
    if kind == ItemKind::Text { 12.5 } else { 12.0 }
}

fn item_width(item: &SendBarItem, words: &str, window: &Window) -> f32 {
    let mut style = window.text_style();
    style.font_family = crate::ui_fonts::UI_FONT.into();
    style.font_weight = if item.kind == ItemKind::Text {
        FontWeight::NORMAL
    } else {
        FontWeight::MEDIUM
    };
    let words = words.replace('\n', " ");
    let text = window
        .text_system()
        .shape_line(
            words.clone().into(),
            px(text_size(item.kind)),
            &[style.to_run(words.len())],
            None,
        )
        .width
        .as_f32();
    // One extra pixel absorbs rounding between this shaping and the painted line.
    let sides = if item.kind == ItemKind::Text {
        6.0
    } else {
        2.0 * PILL_PADDING
    };
    text + sides + 1.0
}

impl GpuiVisualPageModalWindow {
    /// Presses the page's own button.
    pub(super) fn press_send_bar(&mut self, id: &str, cx: &mut Context<Self>) {
        self.close_more_menu(cx);
        let Some(surface) = self.surface.clone() else {
            return;
        };
        let id = Value::from(id);
        surface.update(cx, |surface, _| {
            // What a press opens (Ask for changes) is in the page, and typing and Escape go there.
            surface.focus();
            surface.execute_app_owned_script(&format!(
                "window.__ghostexKit&&__ghostexKit.barPress&&__ghostexKit.barPress({id});"
            ));
        });
    }

    /// The bar in at most `room` points and how wide it is, or `None` when the page has nothing to say
    /// there.
    pub(super) fn send_bar(
        &mut self,
        room: f32,
        glass: ControlGlass,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<(AnyElement, f32)> {
        if self.send_bar.items.is_empty() {
            return None;
        }
        let fold = fold_for(&self.send_bar.items, room, |item, words| {
            item_width(item, words, window)
        });
        self.send_bar.fold = fold;
        if self.send_bar.told_fold != Some(fold) {
            self.send_bar.told_fold = Some(fold);
            // An open menu's rows depend on the fold too.
            if self.more_menu.is_some() {
                let view = cx.entity();
                cx.defer(move |cx| view.update(cx, |this, cx| this.refresh_more_menu(cx)));
            }
            if let Some(surface) = self.surface.clone() {
                cx.defer(move |cx| {
                    surface.update(cx, |surface, _| {
                        surface.execute_app_owned_script(&format!(
                            "window.__ghostexKit&&__ghostexKit.barFold&&__ghostexKit.barFold({fold});"
                        ))
                    });
                });
            }
        }
        let items: Vec<_> = (self.send_bar.items.iter())
            .filter_map(|item| Some((item.clone(), item.shown(fold)?.to_string())))
            .collect();
        if items.is_empty() {
            return None;
        }
        let light = self.glass.light;
        let most = room.max(CONTROL_SIZE);
        let width = items
            .iter()
            .map(|(item, words)| item_width(item, words, window))
            .sum::<f32>()
            + GAP * (items.len() - 1) as f32;
        Some((
            div()
                .id("visual-page-send-bar")
                .role(gpui::Role::Group)
                .aria_label("Send your answers")
                .font_family(crate::ui_fonts::UI_FONT)
                .flex()
                .flex_none()
                .items_center()
                .gap(px(GAP))
                .max_w(px(most))
                .children(
                    items
                        .into_iter()
                        .map(|(item, words)| self.send_bar_item(item, words, glass, light, cx)),
                )
                .into_any_element(),
            width.min(most),
        ))
    }

    fn send_bar_item(
        &self,
        item: SendBarItem,
        words: String,
        glass: ControlGlass,
        light: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        // The page's `--gx-muted`, `--success`, `--destructive`, `--gx-control` and `--gx-bg`
        // (server/src/visual_pages/theme.rs).
        let (muted, good, bad, control, control_ink) = if light {
            (0x71717bff, 0x047857ff, 0xb91c1cff, 0x18181bff, 0xf0f0f0ff)
        } else {
            (0x8b919aff, 0x34d399ff, 0xfb7185ff, 0xe5e5e5ff, 0x131313ff)
        };
        let words = crate::app::screenshot_mode::masked_string(words);
        if item.kind == ItemKind::Text {
            let ink = match item.tone.as_str() {
                "good" => good,
                "error" => bad,
                _ => muted,
            };
            let tip = item.tip;
            return div()
                .id(gpui::SharedString::from(format!(
                    "visual-page-send-bar:{}",
                    item.id
                )))
                .when(!tip.is_empty(), |text| {
                    text.managed_tooltip_with_placement(
                        ManagedTooltipPlacement::Below,
                        move |window, cx| {
                            crate::app::screenshot_mode::tooltip(tip.clone()).build(window, cx)
                        },
                    )
                })
                .min_w_0()
                .pl(px(4.0))
                .pr(px(2.0))
                .truncate()
                .text_size(px(text_size(item.kind)))
                .text_color(gpui::rgba(ink))
                .child(words)
                .into_any_element();
        }
        let id = gpui::SharedString::from(format!("visual-page-send-bar:{}", item.id));
        let press = item.id.clone();
        let button = div()
            .id(id)
            .role(gpui::Role::Button)
            .aria_label(words.clone())
            .flex_none()
            .h(px(CONTROL_SIZE))
            .flex()
            .items_center()
            .justify_center()
            // The bar behind it moves the window.
            .occlude()
            .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .when(!item.disabled && !item.away, |button| {
                button
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| this.press_send_bar(&press, cx)))
            });
        // Ask for changes says what it does; a tooltip repeating the words is noise.
        let tip = Some(item.tip.clone()).filter(|tip| {
            !tip.is_empty() && !item.away && (item.kind != ItemKind::Button || *tip != item.label)
        });
        let keys = page_keys(&item.keys);
        let button = button.when_some(tip, |button, tip| {
            button.managed_tooltip_with_placement(
                ManagedTooltipPlacement::Below,
                move |window, cx| {
                    let tooltip = crate::app::screenshot_mode::tooltip(tip.clone());
                    let tooltip = if keys.is_empty() {
                        tooltip
                    } else {
                        tooltip.keys(keys.clone())
                    };
                    tooltip.build(window, cx)
                },
            )
        });
        let ring = gpui::rgba(muted);
        let ringed = |button: gpui::Stateful<gpui::Div>| {
            button.when(item.focused, |button| button.child(focus_ring(ring)))
        };
        let button = button
            .px(px(PILL_PADDING))
            .rounded_full()
            .text_size(px(text_size(item.kind)))
            .font_weight(FontWeight::MEDIUM)
            .whitespace_nowrap();
        let button = if item.kind == ItemKind::Primary {
            button
                .min_w_0()
                .bg(gpui::rgba(control))
                .text_color(gpui::rgba(control_ink))
                .when(!item.disabled, |button| {
                    button.hover(|style| style.opacity(0.9))
                })
        } else if item.disabled {
            button.bg(glass.fills.rest).text_color(glass.icon)
        } else {
            control_fill(button, glass).text_color(glass.icon)
        };
        ringed(button)
            .when(item.disabled, |button| button.opacity(0.5))
            .when(item.away, |button| button.invisible())
            .child(div().truncate().child(words))
            .into_any_element()
    }
}

/// The ring the Tab key draws round a control in the window's row. An outline of its own, since a
/// shadow would show through the controls' see-through fills.
pub(super) fn focus_ring(ink: gpui::Rgba) -> gpui::Div {
    div()
        .absolute()
        .inset(px(-2.0))
        .rounded_full()
        .border_2()
        .border_color(ink)
}

/// The page's key caps ("⌘ Enter", "Ctrl Enter") as the app's tooltip writes them.
fn page_keys(keys: &str) -> String {
    let joiner = if keys.contains(['⌘', '⌃', '⌥', '⇧']) {
        ""
    } else {
        "+"
    };
    keys.split_whitespace().collect::<Vec<_>>().join(joiner)
}
