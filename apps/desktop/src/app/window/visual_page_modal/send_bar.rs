//! A Live page's send bar (its count/status, and its unified top-bar split Send button with Ask
//! for changes & Write notes in its dropdown menu), drawn in the window's top row (`bar_group.rs`).
//! The page is a native view nothing drawn in this window can sit above, so the page hands over a
//! copy of its bar (`__ghostexHostBar`, send_bar.js) and this draws it; a press goes back to the
//! page, which presses its own button.
//!
//! CDXC:LivePages 2026-12-30 DECISION:
//! User, on the page "Live pages: where Ask for changes and Submit go" (Q3852): picked "One button
//! in the top bar", with "ask for changes + write notes go in the menu from the split button
//! dropdown", "2nd one shows like the reply box but whatever i write there goes into 'anything
//! else' that must appear end of every page basically", and "i dont like the look of this split
//! button though please make the split more subtle line not like u have now". So the top bar draws
//! one continuous pill for Send with a subtle inset 1px divider line before the chevron, and the
//! chevron opens a frosted menu over the page with Ask for changes and Write notes. Supersedes the
//! floating buttons over the page of 2026-12-24..2026-12-27.
//! SEE-ALSO: server/src/visual_pages/kit/send_bar.js (`items`, `barPress`, `data-gx-fold`).

use super::super::frosted_host::{FrostedHostKind, hide_frosted_host, show_frosted_host};
use super::super::native_modal_kit::UI_RADIUS_SMALL;
use super::super::page_band_geometry::CONTROL_SIZE;
use super::super::page_controls::{ControlGlass, control_fill};
use super::GpuiVisualPageModalWindow;
use super::more_menu::menu_ink;
use super::more_menu_panel::{MENU_TEXT, frame};
use gpui::{
    AnyElement, Bounds, Context, FontWeight, InteractiveElement as _, IntoElement as _,
    ParentElement as _, Pixels, StatefulInteractiveElement as _, Styled as _, Window, div, point,
    prelude::FluentBuilder as _, px, size, svg,
};
use gpui_component::tooltip::{ManagedTooltipExt as _, ManagedTooltipPlacement};
use serde_json::Value;
use std::rc::Rc;

/// Added to every document this window loads, and to no other host's: a page that finds
/// `__ghostexHostBar` draws no bar of its own.
pub(super) const PAGE_SEND_BAR_SCRIPT: &str = include_str!("send_bar.js");

/// The split button's chevron trigger, as `menu_press` knows it.
pub(super) const SPLIT_MENU_BUTTON: &str = "visual-page-send-menu";

/// Space the row always keeps free, to move the window by.
pub(super) const DRAG_ROOM: f32 = 34.0;
const GAP: f32 = 6.0;
const PILL_PADDING: f32 = 11.0;
const SPLIT_LEFT_PAD: f32 = 12.0;
const SPLIT_MID_PAD: f32 = 9.0;
const SPLIT_CHEVRON_WIDTH: f32 = 26.0;
const SPLIT_MENU_WIDTH: f32 = 286.0;
const SPLIT_MENU_GAP: f32 = 6.0;
const SPLIT_MENU_PADDING: f32 = 6.0;
const SPLIT_MENU_ROW_HEIGHT: f32 = 64.0;
const SPLIT_MENU_ROW_GAP: f32 = 2.0;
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

/// The open split-button dropdown menu (`Ask for changes` + `Write notes`).
#[derive(Clone, Copy)]
pub(super) struct OpenSplitMenu {
    pub(super) frame: Bounds<Pixels>,
    pub(super) parent: gpui::AnyWindowHandle,
    /// The page had the keyboard when the menu opened, so it gets it back after Escape.
    pub(super) page_had_keys: bool,
}

#[derive(Clone)]
struct SplitMenuRow {
    id: &'static str,
    icon: &'static str,
    title: String,
    subtitle: String,
}

fn split_menu_size(row_count: usize) -> gpui::Size<Pixels> {
    let height = 2.0 * SPLIT_MENU_PADDING
        + 2.0
        + row_count as f32 * SPLIT_MENU_ROW_HEIGHT
        + row_count.saturating_sub(1) as f32 * SPLIT_MENU_ROW_GAP;
    size(px(SPLIT_MENU_WIDTH), px(height))
}

/// The bar as the page last handed it over.
#[derive(Default)]
pub(crate) struct SendBar {
    items: Vec<SendBarItem>,
    /// The page has a bar, whether or not it has anything to draw here.
    page_has_bar: bool,
    /// The page's Ask for changes box is open (app-hosted or in-page fallback).
    asking: bool,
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
        self.asking = state["asking"] == true;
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

    /// Whether the ⋯ menu has to offer Ask for changes: never while the split Send button holds it
    /// in its own dropdown, only when an older page folded it out without a split Send button.
    pub(super) fn ask_folded(&self) -> bool {
        !self.has_send_split() && self.fold >= 2 && self.can_press("ask")
    }

    fn has_send_split(&self) -> bool {
        self.item("send")
            .is_some_and(|send| !send.away && !send.label.is_empty())
    }

    fn can_press(&self, id: &str) -> bool {
        self.items
            .iter()
            .any(|item| item.id == id && !item.disabled && !item.away)
    }

    /// Non-split items (count / status, plus any legacy items) drawn in the status group.
    fn status_items(&self) -> Vec<SendBarItem> {
        let split = self.has_send_split();
        self.items
            .iter()
            .filter(|item| !split || !matches!(item.id.as_str(), "send" | "ask" | "notes"))
            .cloned()
            .collect()
    }
}

impl SendBarItem {
    /// The item's words at a fold step, or `None` when it is not shown.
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

fn shaped_width(words: &str, size: f32, weight: FontWeight, window: &Window) -> f32 {
    let mut style = window.text_style();
    style.font_family = crate::ui_fonts::UI_FONT.into();
    style.font_weight = weight;
    let words = words.replace('\n', " ");
    window
        .text_system()
        .shape_line(
            words.clone().into(),
            px(size),
            &[style.to_run(words.len())],
            None,
        )
        .width
        .as_f32()
}

fn item_width(item: &SendBarItem, words: &str, window: &Window) -> f32 {
    let weight = if item.kind == ItemKind::Text {
        FontWeight::NORMAL
    } else {
        FontWeight::MEDIUM
    };
    let text = shaped_width(words, text_size(item.kind), weight, window);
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
        self.close_split_menu(cx);
        let Some(surface) = self.surface.clone() else {
            return;
        };
        let id = Value::from(id);
        surface.update(cx, |surface, _| {
            // What a press opens (Ask for changes, Write notes) is in the page, and typing and
            // Escape go there.
            surface.focus();
            surface.execute_app_owned_script(&format!(
                "window.__ghostexKit&&__ghostexKit.barPress&&__ghostexKit.barPress({id});"
            ));
        });
    }

    /// The dropdown rows under the split Send button: Ask for changes and Write notes.
    fn split_menu_rows(&self) -> Vec<SplitMenuRow> {
        let mut rows = Vec::new();
        if let Some(ask) = self
            .send_bar
            .item("ask")
            .filter(|item| !item.disabled && !item.away)
        {
            rows.push(SplitMenuRow {
                id: "ask",
                icon: "titlebar/edit.svg",
                title: if ask.label.is_empty() {
                    "Ask for changes".to_string()
                } else {
                    ask.label.clone()
                },
                subtitle: "The agent changes this page and sends it to you again.".to_string(),
            });
        }
        if let Some(notes) = self
            .send_bar
            .item("notes")
            .filter(|item| !item.disabled && !item.away)
        {
            rows.push(SplitMenuRow {
                id: "notes",
                icon: "titlebar/note.svg",
                title: if notes.label.is_empty() {
                    "Write notes".to_string()
                } else {
                    notes.label.clone()
                },
                subtitle: if notes.tip.is_empty() {
                    "Added to Anything else at the end of the page.".to_string()
                } else {
                    notes.tip.clone()
                },
            });
        }
        rows
    }

    /// Whether the split Send button is shown right now (hidden while Ask for changes is open).
    fn shows_send_split(&self) -> bool {
        !self.send_bar.asking && self.change_box.shown().is_none() && self.send_bar.has_send_split()
    }

    /// Width the split Send button takes in the top row, for folding the count beside it.
    pub(super) fn split_button_width(&self, window: &Window) -> f32 {
        if !self.shows_send_split() {
            return 0.0;
        }
        let Some(send) = self.send_bar.item("send") else {
            return 0.0;
        };
        let label = crate::app::screenshot_mode::masked_string(send.label.clone());
        let text = shaped_width(
            &label,
            text_size(ItemKind::Primary),
            FontWeight::MEDIUM,
            window,
        );
        let has_menu = !send.disabled && !self.split_menu_rows().is_empty();
        let pill = if has_menu {
            SPLIT_LEFT_PAD + text + SPLIT_MID_PAD + 1.0 + SPLIT_CHEVRON_WIDTH
        } else {
            2.0 * SPLIT_LEFT_PAD + text
        };
        pill + 16.0
    }

    /// The unified subtle split Send button (`[ Send | ⌄ ]`) for the top bar, or `None` when
    /// hidden (already sent, or while Ask for changes is open).
    pub(super) fn send_split_button(
        &mut self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let _ = window;
        if !self.shows_send_split() {
            return None;
        }
        let send = self.send_bar.item("send")?.clone();
        let light = self.glass.light;
        // Subtle inner divider and segment hover tint inside one continuous pill.
        let (muted, control, control_ink, seg_hover, seg_pressed, divider) = if light {
            (
                0x71717bff, 0x18181bff, 0xf0f0f0ff, 0xffffff1a, 0xffffff28, 0xf0f0f02e,
            )
        } else {
            (
                0x8b919aff, 0xe5e5e5ff, 0x131313ff, 0x00000014, 0x00000022, 0x13131326,
            )
        };
        let words = crate::app::screenshot_mode::masked_string(send.label.clone());
        let has_menu = !send.disabled && !self.split_menu_rows().is_empty();
        let menu_open = self.split_menu.is_some();
        let keys = page_keys(&send.keys);
        let send_tip = (!send.tip.is_empty()).then_some(send.tip.clone());

        let left = div()
            .id("visual-page-send-bar:send")
            .role(gpui::Role::Button)
            .aria_label(words.clone())
            .h_full()
            .flex()
            .items_center()
            .justify_center()
            .when(has_menu, |el| el.rounded_l_full())
            .when(!has_menu, |el| el.rounded_full())
            .pl(px(SPLIT_LEFT_PAD))
            .pr(px(if has_menu {
                SPLIT_MID_PAD
            } else {
                SPLIT_LEFT_PAD
            }))
            .text_size(px(text_size(ItemKind::Primary)))
            .font_weight(FontWeight::MEDIUM)
            .text_color(gpui::rgba(control_ink))
            .whitespace_nowrap()
            .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .when(!send.disabled, |button| {
                button
                    .cursor_pointer()
                    .hover(move |style| style.bg(gpui::rgba(seg_hover)))
                    .active(move |style| style.bg(gpui::rgba(seg_pressed)))
                    .on_click(cx.listener(|this, _, _, cx| this.press_send_bar("send", cx)))
            })
            .when_some(send_tip, |button, tip| {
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
            })
            .child(words);

        let chevron = has_menu.then(|| {
            let icon_color = gpui::Hsla::from(gpui::rgba(control_ink)).opacity(0.85);
            div()
                .id(SPLIT_MENU_BUTTON)
                .role(gpui::Role::Button)
                .aria_label("More send options")
                .h_full()
                .w(px(SPLIT_CHEVRON_WIDTH))
                .rounded_r_full()
                .flex()
                .items_center()
                .justify_center()
                .pr(px(2.0))
                .cursor_pointer()
                .when(menu_open, |button| button.bg(gpui::rgba(seg_hover)))
                .hover(move |style| style.bg(gpui::rgba(seg_hover)))
                .active(move |style| style.bg(gpui::rgba(seg_pressed)))
                .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .when(!menu_open, |button| {
                    button.managed_tooltip_with_placement(
                        ManagedTooltipPlacement::Below,
                        |window, cx| {
                            crate::app::screenshot_mode::tooltip("Ask for changes or write notes")
                                .build(window, cx)
                        },
                    )
                })
                .on_click(cx.listener(|this, _, window, cx| this.toggle_split_menu(window, cx)))
                .child(
                    svg()
                        .path("titlebar/chevron-down.svg")
                        .size(px(12.0))
                        .flex_shrink_0()
                        .text_color(icon_color),
                )
        });

        let split_bounds = self.split_button.clone();
        let pill = div()
            .id("visual-page-send-split")
            .relative()
            .flex_none()
            .h(px(CONTROL_SIZE))
            .flex()
            .items_center()
            .rounded_full()
            .overflow_hidden()
            .bg(gpui::rgba(control))
            .occlude()
            .when(send.disabled, |pill| pill.opacity(0.5))
            .child(left)
            .when(has_menu, |pill| {
                pill.child(
                    div()
                        .w(px(1.0))
                        .h(px(13.0))
                        .flex_none()
                        .rounded_full()
                        .bg(gpui::rgba(divider)),
                )
            })
            .children(chevron)
            .child(
                gpui::canvas(
                    move |bounds, _, _| split_bounds.set(Some(bounds)),
                    |_, _, _, _| {},
                )
                .absolute()
                .size_full(),
            );

        Some(
            div()
                .relative()
                .flex_none()
                .font_family(crate::ui_fonts::UI_FONT)
                .child(pill)
                .when(send.focused, |wrap| {
                    wrap.child(focus_ring(gpui::rgba(muted)))
                })
                .into_any_element(),
        )
    }

    /// Toggles the split Send button's dropdown menu (`Ask for changes` + `Write notes`).
    pub(super) fn toggle_split_menu(&mut self, window: &Window, cx: &mut Context<Self>) {
        if self.split_menu.is_some() {
            self.dismiss_split_menu(cx);
            return;
        }
        if crate::app::window::menu_press::closed_by_this_press(SPLIT_MENU_BUTTON) {
            return;
        }
        let rows = self.split_menu_rows();
        if rows.is_empty() {
            return;
        }
        let Some(button) = self.split_button.get() else {
            return;
        };
        self.close_more_menu(cx);
        let page_had_keys = self
            .surface
            .as_ref()
            .is_some_and(|surface| surface.read(cx).has_keyboard());
        if let Ok(root) = crate::app::helpers::cef_parent_native_view(window) {
            crate::cef::focus_gpui_root_view(root);
        }
        let menu_size = split_menu_size(rows.len());
        let left = (button.right() - menu_size.width).max(px(8.0));
        let frame = Bounds::new(point(left, button.bottom() + px(SPLIT_MENU_GAP)), menu_size);
        self.split_menu = Some(OpenSplitMenu {
            frame,
            parent: window.window_handle(),
            page_had_keys,
        });
        self.show_split_menu(cx);
        cx.notify();
    }

    /// Draws the split Send button's dropdown menu in the shared page-window menu host.
    pub(super) fn show_split_menu(&mut self, cx: &mut Context<Self>) {
        let Some(menu) = self.split_menu else {
            return;
        };
        let rows = self.split_menu_rows();
        if rows.is_empty() {
            self.close_split_menu(cx);
            return;
        }
        let light = self.glass.light;
        let view = cx.entity();
        show_frosted_host(
            FrostedHostKind::PageWindowMenu,
            menu.parent,
            menu.frame,
            None,
            Rc::new(move |_, _| {
                let ink = menu_ink(light);
                let hover = ink.hover;
                let view = view.clone();
                frame("visual-page-split-menu", ink)
                    .role(gpui::Role::Menu)
                    .aria_label("More send options")
                    .gap(px(SPLIT_MENU_ROW_GAP))
                    .children(rows.iter().enumerate().map(|(index, row)| {
                        let id = row.id;
                        let view = view.clone();
                        div()
                            .id(gpui::SharedString::from(format!(
                                "visual-page-split-menu:{index}"
                            )))
                            .role(gpui::Role::MenuItem)
                            .aria_label(row.title.clone())
                            .w_full()
                            .h(px(SPLIT_MENU_ROW_HEIGHT))
                            .flex_shrink_0()
                            .flex()
                            .items_start()
                            .px(px(10.0))
                            .py(px(8.0))
                            .gap(px(9.0))
                            .rounded(px(UI_RADIUS_SMALL))
                            .cursor_pointer()
                            .hover(move |style| style.bg(hover))
                            .child(
                                svg()
                                    .path(row.icon)
                                    .size(px(15.0))
                                    .mt(px(1.0))
                                    .flex_shrink_0()
                                    .text_color(ink.icon),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .flex_col()
                                    .gap(px(2.0))
                                    .child(
                                        div()
                                            .text_size(px(MENU_TEXT))
                                            .line_height(px(16.0))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(ink.foreground)
                                            .truncate()
                                            .child(row.title.clone()),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(11.5))
                                            .line_height(px(15.0))
                                            .text_color(ink.muted)
                                            .child(row.subtitle.clone()),
                                    ),
                            )
                            .on_click(move |_, _, cx| {
                                cx.stop_propagation();
                                view.update(cx, |this, cx| this.press_send_bar(id, cx));
                            })
                    }))
                    .into_any_element()
            }),
            None,
            cx,
        );
    }

    /// Takes the split button's dropdown menu down, if it is up.
    pub(super) fn close_split_menu(&mut self, cx: &mut Context<Self>) {
        if self.split_menu.take().is_some() {
            crate::app::window::menu_press::note_menu_closed(SPLIT_MENU_BUTTON);
            hide_frosted_host(FrostedHostKind::PageWindowMenu, cx);
            cx.notify();
        }
    }

    /// [`Self::close_split_menu`] when the reader stays on the page: a text box they were typing
    /// in gets the keyboard back.
    pub(super) fn dismiss_split_menu(&mut self, cx: &mut Context<Self>) {
        let page_had_keys = self.split_menu.is_some_and(|menu| menu.page_had_keys);
        self.close_split_menu(cx);
        if page_had_keys && let Some(surface) = &self.surface {
            surface.update(cx, |surface, _| surface.focus());
        }
    }

    /// Keeps the split menu in sync when the page updates its bar.
    pub(super) fn refresh_split_menu(&mut self, cx: &mut Context<Self>) {
        if self.split_menu.is_some() {
            let rows = self.split_menu_rows();
            if !self.shows_send_split() || rows.is_empty() {
                self.close_split_menu(cx);
            } else {
                let menu_size = split_menu_size(rows.len());
                if let Some(menu) = self.split_menu.as_mut() {
                    menu.frame = Bounds::new(
                        point(
                            (menu.frame.right() - menu_size.width).max(px(8.0)),
                            menu.frame.top(),
                        ),
                        menu_size,
                    );
                }
                self.show_split_menu(cx);
                cx.notify();
            }
        }
    }

    /// The count/status part of the bar in at most `room` points, or `None` when the page has
    /// nothing to say there.
    pub(super) fn send_bar(
        &mut self,
        room: f32,
        glass: ControlGlass,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let status_items = self.send_bar.status_items();
        if status_items.is_empty() {
            return None;
        }
        let fold = fold_for(&status_items, room, |item, words| {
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
        let items: Vec<_> = (status_items.iter())
            .filter_map(|item| Some((item.clone(), item.shown(fold)?.to_string())))
            .collect();
        if items.is_empty() {
            return None;
        }
        let light = self.glass.light;
        let most = room.max(CONTROL_SIZE);
        Some(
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
        )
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
