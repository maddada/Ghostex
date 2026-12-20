//! An opened web or file search's results as rows, in the shape of an opened "Edited N files"
//! fold's file rows (`file_change_card.rs`, `file_fold_entry_row`). What is listed comes from
//! gx-chat-core `transcript/search_results.rs` (its CDXC:SessionChat 2026-11-28 DECISION); the
//! phone draws the same rows in `apps/mobile/app/src/chat/native/transcript/SearchResults.tsx`.

use super::chat_text_look::PROSE_SIZE;
use super::file_change_card::folder_label;
use super::markdown_links::transcript_link_color;
use super::tool_run::{DESCRIBED_LABEL_OPACITY, ROW_PAD_X, TILE, show_all_button};
use super::{appearance::ChatAppearance, state::NativeChatView, transcript::text};
use crate::app::native_chat::cursor::ChatCursor as _;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, div, px, svg,
};
use serde_json::{Value, json};

/// The space between the rows, as in the files fold.
const ROW_GAP: f32 = 2.0;

impl NativeChatView {
    /// The rows of an open search row's `searchResults`, then "Show all" while some are hidden.
    pub(super) fn search_results_rows(
        &mut self,
        key: &str,
        results: &Value,
        p: &ChatAppearance,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let s = p.scale;
        let items = results["items"].as_array().map_or(&[][..], Vec::as_slice);
        let show_all_key = format!("show-all-results:{key}");
        let shown = results["shown"].as_u64().unwrap_or(u64::MAX) as usize;
        let capped = items.len() > shown && !self.expanded.contains(&show_all_key);
        let web = results["kind"] == "web";
        let rows: Vec<AnyElement> = items
            .iter()
            .take(if capped { shown } else { items.len() })
            .enumerate()
            .map(|(index, item)| {
                if web {
                    self.web_result_row(&format!("web-result:{key}:{index}"), item, p, cx)
                } else {
                    self.file_result_row(&format!("file-result:{key}:{index}"), item, p, cx)
                }
            })
            .collect();
        let mut parts = vec![
            div()
                .flex()
                .flex_col()
                .min_w_0()
                .gap(px(ROW_GAP * s))
                .children(rows)
                .into_any_element(),
        ];
        if capped {
            parts.push(show_all_button(
                show_all_key,
                text(results, "showAllLabel"),
                p,
                cx,
            ));
        }
        parts
    }

    /// One web result: the globe tile, the title and the site. A click opens it onto its snippet
    /// and link; the link opens the page (Shift for the system browser, as any chat link).
    ///
    /// CDXC:SessionChat 2026-11-29 DECISION: Claude Code's web search gives each result only a title and a link, no description; the user picked "Expand to show the link" (Q143): such a row still opens, onto its link alone. The phone matches (`WebResultRow` in `SearchResults.tsx`).
    fn web_result_row(
        &mut self,
        key: &str,
        item: &Value,
        p: &ChatAppearance,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let s = p.scale;
        let open = self.expanded.contains(key);
        let title = text(item, "title");
        let site = text(item, "site");
        let url = text(item, "url");
        let snippet = text(item, "snippet");
        let toggle = key.to_string();
        let disclosure_row = self.current_disclosure_row();
        let header = row_shell(format!("row:{key}"), p)
            .aria_label(format!("{title}, {site}"))
            .aria_expanded(open)
            .on_click(cx.listener(move |view, _, _, cx| {
                view.toggle_disclosure(&toggle, disclosure_row, cx);
            }))
            .child(tile("titlebar/world.svg", p))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .font_weight(FontWeight::NORMAL)
                    .text_size(px(PROSE_SIZE * s))
                    .text_color(p.prose.opacity(DESCRIBED_LABEL_OPACITY))
                    .child(title),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .whitespace_nowrap()
                    .text_size(px(12.5 * s))
                    .text_color(p.muted)
                    .child(site),
            );
        let mut row = div().flex().flex_col().w_full().min_w_0().child(header);
        if open {
            let link_color = transcript_link_color(p).unwrap_or(p.primary);
            let href = url.clone();
            row = row.child(
                div()
                    .flex()
                    .flex_col()
                    .min_w_0()
                    .gap(px(2.0 * s))
                    .pl(px((ROW_PAD_X + TILE + 8.0) * s))
                    .pr(px(ROW_PAD_X * s))
                    .pb(px(5.0 * s))
                    .when(!snippet.is_empty(), |this| {
                        this.child(
                            div()
                                .min_w_0()
                                .text_size(px(12.5 * s))
                                .line_height(px(18.0 * s))
                                .text_color(p.muted)
                                .child(snippet),
                        )
                    })
                    .child(
                        div()
                            .id(SharedString::from(format!("link:{key}")))
                            .role(gpui::Role::Link)
                            .aria_label(format!(
                                "Open {}",
                                crate::app::screenshot_mode::mask_for_screen(&url)
                            ))
                            .min_w_0()
                            .truncate()
                            .text_size(px(12.5 * s))
                            .line_height(px(18.0 * s))
                            .text_color(link_color)
                            .chat_cursor_pointer()
                            .hover(|style| style.underline())
                            // The address opens as it is; Broadcast mode masks what is drawn.
                            .child(crate::app::screenshot_mode::masked_string(url.clone()))
                            .on_click(cx.listener(move |view, event: &gpui::ClickEvent, _, cx| {
                                view.invoke(
                                    json!({
                                        "type": "openMarkdownLink",
                                        "href": href,
                                        "external": event.modifiers().shift,
                                    }),
                                    cx,
                                );
                            })),
                    ),
            );
        }
        row.into_any_element()
    }

    /// One file a search found: the file tile, its name and folder, how many lines matched. A
    /// click opens it at the first match; a right click opens the file menu every file row has.
    fn file_result_row(
        &mut self,
        key: &str,
        item: &Value,
        p: &ChatAppearance,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let s = p.scale;
        let filename = text(item, "filename");
        let parent = text(item, "parent");
        let meta = text(item, "meta");
        let href = text(item, "href");
        let menu_path = text(item, "path");
        row_shell(format!("row:{key}"), p)
            .aria_label(format!("Open {parent}{filename}"))
            .on_click(cx.listener(move |view, _, _, cx| {
                view.invoke(json!({"type": "openMarkdownLink", "href": href}), cx);
            }))
            .on_mouse_down(
                gpui::MouseButton::Right,
                cx.listener(move |view, event: &gpui::MouseDownEvent, window, cx| {
                    view.file_secondary_press(menu_path.clone(), event, window, cx);
                }),
            )
            .child(tile("titlebar/file.svg", p))
            .child(
                div()
                    .flex_shrink_0()
                    .whitespace_nowrap()
                    .font_weight(FontWeight::NORMAL)
                    .text_size(px(PROSE_SIZE * s))
                    .text_color(p.prose.opacity(DESCRIBED_LABEL_OPACITY))
                    .child(filename),
            )
            .when(!parent.is_empty(), |this| {
                this.child(folder_label(parent, p.muted, 12.5 * s))
            })
            .child(div().flex_1())
            .when(!meta.is_empty(), |this| {
                this.child(
                    div()
                        .flex_shrink_0()
                        .whitespace_nowrap()
                        .text_size(px(12.0 * s))
                        .text_color(p.muted)
                        .child(meta),
                )
            })
            .into_any_element()
    }
}

/// The row both kinds share: the files fold's inset, padding, corner and hover.
fn row_shell(id: String, p: &ChatAppearance) -> gpui::Stateful<gpui::Div> {
    let s = p.scale;
    div()
        .id(SharedString::from(id))
        .role(gpui::Role::Button)
        .flex()
        .items_center()
        .gap(px(8.0 * s))
        .px(px(ROW_PAD_X * s))
        .py(px(5.0 * s))
        .min_w_0()
        .w_full()
        .rounded(px(8.0 * s))
        .text_size(px(PROSE_SIZE * s))
        .chat_cursor_pointer()
        .hover(|style| style.bg(p.foreground.opacity(0.03)))
}

/// The 22px neutral tile a files fold row leads with.
fn tile(icon: &'static str, p: &ChatAppearance) -> AnyElement {
    let s = p.scale;
    div()
        .size(px(TILE * s))
        .rounded(px(6.0 * s))
        .bg(p.foreground.opacity(0.05))
        .flex()
        .items_center()
        .justify_center()
        .flex_shrink_0()
        .child(
            svg()
                .path(icon)
                .size(px(13.0 * s))
                .flex_shrink_0()
                .text_color(p.muted),
        )
        .into_any_element()
}
