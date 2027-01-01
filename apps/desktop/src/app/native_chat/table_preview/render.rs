use super::super::{appearance::ChatAppearance, rich_markdown};
use super::window::{TablePreviewWindow, table_preview_frame};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, ClipboardItem, Context, InteractiveElement as _, IntoElement, ParentElement as _,
    Render, StatefulInteractiveElement as _, Styled as _, Window, div, px,
};
use gpui_component::scroll::{Scrollbar, ScrollbarMode};
use gpui_component::text::TextView;
use serde_json::json;

impl Render for TablePreviewWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (snapshot, source, real, area) = {
            let chat = self.chat.read(cx);
            (
                chat.snapshot.clone(),
                chat.table_preview.source.clone().unwrap_or_default(),
                chat.table_preview.real.clone(),
                chat.expanded_area(),
            )
        };
        let glass = crate::app::helpers::window_glass_active();
        let p = ChatAppearance::current(&snapshot).on_window_glass(glass);
        let s = p.scale;
        if glass {
            // The main window's content sits at minus this window's frame in its coordinates.
            let frame = table_preview_frame(area);
            crate::app::helpers::sync_overlay_window_glass(
                window,
                gpui::point(-frame.origin.x, -frame.origin.y),
            );
        }
        let link_chat = self.chat.downgrade();
        let machine = &self.chat.read(cx).config.machine_id;
        let computer = (machine != crate::app::gx_chat::LOCAL_MACHINE_ID).then(|| machine.clone());
        let close_chat = self.chat.downgrade();
        // A selection in the table Broadcast mode masks copies its real text, mapped inside the
        // table's own source (Cmd+C reaches this window, not the chat's).
        let scope = json!({"source": source, "realSource": real});
        let [header, table] = table_preview_content(
            source,
            real,
            &p,
            &self.scroll,
            computer,
            move |href, external, cx| {
                let _ = link_chat.update(cx, |chat, cx| {
                    chat.invoke(
                        json!({"type":"openMarkdownLink","href":href,"external":external}),
                        cx,
                    )
                });
            },
            move |cx| {
                let _ = close_chat.update(cx, |chat, cx| chat.close_table_preview(cx));
            },
        );
        div()
            .track_focus(&self.focus)
            .capture_action(move |_: &gpui_component::input::Copy, window, cx| {
                if crate::app::screenshot_mode::copy_real_selection_in(&scope, window, cx) {
                    cx.stop_propagation();
                }
            })
            .size_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            .rounded(px(12.0 * s))
            .border_1()
            .border_color(p.border)
            // Edit › Copy (Cmd+C on macOS goes through the app menu) copies the table's selection
            // through the same real-text path as Cmd+C.
            .map(|card| {
                #[cfg(not(ghostex_web))]
                let card =
                    card.on_action(|_: &crate::app::actions::GpuiEditMenuCopy, window, cx| {
                        window.dispatch_action(Box::new(gpui_component::input::Copy), cx);
                    });
                card
            })
            .map(|card| {
                if glass {
                    card.bg(crate::app::helpers::sidebar_glass_tint())
                } else {
                    card.bg(p.background)
                }
            })
            .font_family(p.font.clone())
            .text_color(p.foreground)
            .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, window, cx| {
                if event.keystroke.key == "escape" {
                    window.prevent_default();
                    cx.stop_propagation();
                    this.chat
                        .update(cx, |chat, cx| chat.close_table_preview(cx));
                }
            }))
            .child(header)
            .child(table)
    }
}

/// The preview's two rows: the "Table" header with its MD, CSV and close buttons, over the table
/// itself, scrolling. Shared by the chat's preview window and the app's Markdown table popup
/// (window/markdown_table_modal.rs); each wraps them in its own card and handles Escape. `real` is
/// the table's real twin while Broadcast mode masked it: MD and CSV copy it.
pub(crate) fn table_preview_content(
    source: String,
    real: Option<String>,
    p: &ChatAppearance,
    scroll: &gpui::ScrollHandle,
    computer: Option<String>,
    open_link: impl Fn(&str, bool, &mut gpui::App) + Send + Sync + 'static,
    close: impl Fn(&mut gpui::App) + 'static,
) -> [AnyElement; 2] {
    let s = p.scale;
    let mut style = super::super::markdown_style::text_style(p);
    style.is_dark = !p.light;
    style.highlight_theme = super::super::markdown_style::highlight_theme(p.light);
    // The transcript's adaptive layout with more room: columns share the window's width and wrap,
    // and the table only scrolls sideways when the window is still too narrow for their floors.
    // A link inside a masked table opens and copies its real address (`real_link`).
    let real_href = std::sync::Arc::new({
        let pair = real
            .clone()
            .filter(|_| crate::app::screenshot_mode::screenshot_mode_on())
            .map(|real| (source.clone(), real));
        let real_links = std::sync::OnceLock::new();
        move |href: &str| -> String {
            pair.as_ref()
                .and_then(|(shown, real)| {
                    real_links
                        .get_or_init(|| {
                            ghostex_gx_chat_core::transcript::real_selection::RealLinks::new(
                                shown, real,
                            )
                        })
                        .get(href)
                })
                .unwrap_or_else(|| href.to_owned())
        }
    });
    let menu_href = real_href.clone();
    let menu = crate::app::link_menu::text_view_link_menu(computer);
    let table = TextView::markdown("chat-table-preview", source.clone())
        .min_w_0()
        .max_w(gpui::relative(1.0))
        .on_link_click(move |href, event, _, cx| {
            // Only a primary click opens a link; a right press opens the link menu below.
            if !event.standard_click() {
                return;
            }
            open_link(&real_href(href), event.modifiers().shift, cx);
        })
        .on_link_secondary_click(move |href, modifiers, window, cx| {
            menu(&menu_href(href), modifiers, window, cx)
        })
        .selectable(true)
        .style(style)
        .text_size(px(14.0 * s))
        .line_height(px(22.75 * s))
        .text_color(p.prose);
    let markdown = crate::app::screenshot_mode::real_piece(&source, real.as_deref());
    let csv = markdown.clone();
    let mut body = div()
        .id("chat-table-preview-body")
        .size_full()
        .overflow_y_scroll()
        .track_scroll(scroll)
        .px(px(24.0 * s))
        .pb(px(24.0 * s))
        .child(table);
    // A sideways swipe over the page, off the table, is not a vertical scroll.
    body.style().restrict_scroll_to_axis = Some(true);
    let close = rich_markdown::table_action("close-table-preview", "titlebar/x.svg", p, close);
    // The X leads the header on macOS, before the title, and ends it elsewhere (CDXC:AppModal
    // 2026-11-10 in window/round_close_button.rs).
    let (leading_close, trailing_close) =
        if crate::app::window::round_close_button::close_buttons_on_left() {
            (Some(close), None)
        } else {
            (None, Some(close))
        };
    let header = div()
        .flex()
        .flex_shrink_0()
        .items_center()
        .justify_between()
        .px(px(24.0 * s))
        .pt(px(20.0 * s))
        .pb(px(12.0 * s))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(8.0 * s))
                .children(leading_close)
                .child(
                    div()
                        .text_size(px(18.0 * s))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .child("Table"),
                ),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(2.0 * s))
                .child(rich_markdown::table_copy_action(
                    "copy-table",
                    "MD",
                    p,
                    move |cx| {
                        crate::app::helpers::gpui_copy_to_clipboard(
                            ClipboardItem::new_string(markdown.clone()),
                            cx,
                        );
                    },
                ))
                .child(rich_markdown::table_copy_action(
                    "copy-table-csv",
                    "CSV",
                    p,
                    move |cx| {
                        crate::app::helpers::gpui_copy_to_clipboard(
                            ClipboardItem::new_string(rich_markdown::table_csv(&csv)),
                            cx,
                        );
                    },
                ))
                .children(trailing_close),
        );
    let table = div().relative().flex_1().min_h_0().child(body).child(
        Scrollbar::vertical(scroll)
            .id("chat-table-preview-scrollbar")
            .thickness(px(super::super::scrollbar::THICKNESS * s))
            .mode(ScrollbarMode::Scrolling),
    );
    [header.into_any_element(), table.into_any_element()]
}
