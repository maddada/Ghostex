//! A queued message's popup: the to-do panel's floating window (dock_ask_modal.rs), opened by a
//! click on the message's row in the queue above the chat box (queue.rs), showing the whole
//! message and its pictures as the chat box's own tiles, or the suggestions of an entry of them.
//! The decision is on `ghostex_gx_chat_core::composer::queue::queue_row_pictures`.

use super::chat_text_look::{PROSE_LINE_HEIGHT, PROSE_SIZE};
use super::dock_ask_modal::PANEL_PAD_X;
use super::{appearance::ChatAppearance, state::NativeChatView, transcript::text};
use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, div, px, svg,
};
use serde_json::Value;
use std::cell::Cell;
use std::rc::Rc;

/// The panel's key for a queued message (`board.dock_modal`), ahead of its prompt id.
pub(super) const QUEUED_PANEL_PREFIX: &str = "queued:";

/// Side of a picture tile, the chat box's (attachment_previews.rs).
const TILE_PX: f32 = 48.0;

impl NativeChatView {
    /// What an entry of queued suggestions holds (gx-chat-core `extras::suggestion_queue`), each
    /// with its way back into the Inbox while the entry waits.
    fn queued_suggestions(
        &self,
        suggestions: &[Value],
        going: bool,
        p: &ChatAppearance,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        const ICON: f32 = 14.0;
        let s = p.scale;
        let mut list = div()
            .id("queued-suggestions")
            .w_full()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(2.0 * s));
        for suggestion in suggestions {
            let title = text(suggestion, "title");
            let mut line = div()
                .id(gpui::SharedString::from(format!(
                    "queued-suggestion:{}",
                    text(suggestion, "id")
                )))
                .w_full()
                .min_w_0()
                .flex()
                .items_start()
                .gap(px(8.0 * s))
                .py(px(2.0 * s))
                .child(
                    div()
                        .h(px(super::work_cards::dock_trail_button()
                            .max(PROSE_LINE_HEIGHT)
                            * s))
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .child(
                            svg()
                                .path(super::inbox_statuses::suggestion_icon(suggestion))
                                .size(px(ICON * s))
                                .text_color(p.card_muted),
                        ),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .py(px(((super::work_cards::dock_trail_button()
                            - PROSE_LINE_HEIGHT)
                            .max(0.0)
                            / 2.0)
                            * s))
                        .text_color(p.prose)
                        .child(title.clone()),
                );
            if !going {
                let command = suggestion["takeBack"]["command"].clone();
                let label = ghostex_i18n::tr_sent(&text(&suggestion["takeBack"], "label"));
                line = line.child(
                    self.row_icon_button(
                        format!("queued-suggestion-back:{}", text(suggestion, "id")),
                        "titlebar/arrow-back-up.svg",
                        &label,
                        &title,
                        p,
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.invoke(command.clone(), cx);
                    })),
                );
            }
            list = list.child(line);
        }
        list.into_any_element()
    }

    /// The queued row `prompt_id` as the queue has it now, or `None` once it went out or was
    /// deleted.
    pub(super) fn queued_prompt_row(&self, prompt_id: &str) -> Option<Value> {
        self.snapshot["queue"]["prompts"]
            .as_array()?
            .iter()
            .find(|prompt| prompt["id"].as_str() == Some(prompt_id))
            .cloned()
    }

    /// Opens the popup on queued row `prompt_id`, or shows it there when it is already up.
    pub(super) fn open_queued_prompt_panel(&mut self, prompt_id: &str, cx: &mut Context<Self>) {
        self.open_dock_ask_modal_cx(&format!("{QUEUED_PANEL_PREFIX}{prompt_id}"), cx);
    }

    /// The popup's content: the to-do panel's band, the title, then the whole message and its
    /// pictures, scrolling when the panel is shorter than them. `None` closes it.
    pub(super) fn queued_prompt_panel(
        &mut self,
        prompt_id: &str,
        p: &ChatAppearance,
        measured: Rc<Cell<(f32, f32, f32)>>,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let Some(row) = self.queued_prompt_row(prompt_id) else {
            let chat = cx.weak_entity();
            cx.defer(move |cx| {
                let _ = chat.update(cx, |chat, cx| chat.sync_dock_ask_modal(cx));
            });
            return None;
        };
        let s = p.scale;
        let title = match text(&row, "detailTitle") {
            title if title.is_empty() => "Queued message".to_string(),
            title => title,
        };
        let (words, real_words) = match text(&row, "detailText") {
            words if words.is_empty() => (text(&row, "text"), row["realText"].as_str()),
            words => (words, row["realDetailText"].as_str()),
        };
        // The words marked as a sent prompt's bubble is, so a picture written into them draws as
        // its thumbnail (gx-chat-core `queue_row_detail_markdown`); the tiles are the pictures
        // they do not already draw.
        let marked = text(&row, "detailMarkdown");
        let images: Vec<Value> = if marked.is_empty() {
            row["images"].as_array().cloned().unwrap_or_default()
        } else {
            row["detailImages"].as_array().cloned().unwrap_or_default()
        };
        // Where the message stands, where the to-do panel shows its age.
        let status = if row["state"] == "failed" {
            "Not sent".to_string()
        } else {
            text(&row, "waitLabel")
        };
        let band = self.panel_band(
            Some(Self::panel_mark("titlebar/clock.svg", p.muted, "", p)),
            status,
            None,
            p,
            cx,
        );

        let title_line = PROSE_LINE_HEIGHT + 3.0;
        let head = div()
            .flex()
            .flex_shrink_0()
            .px(px(PANEL_PAD_X * s))
            .pb(px(10.0 * s))
            .child(
                div()
                    .id("queued-prompt-title")
                    .role(gpui::Role::Heading)
                    .flex_1()
                    .min_w_0()
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .text_size(px((PROSE_SIZE + 2.0) * s))
                    .line_height(px(title_line * s))
                    .text_color(p.strengthened(p.prose))
                    .child(title.clone()),
            );

        let mut column = div()
            .w_full()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(10.0 * s))
            .text_size(px(PROSE_SIZE * s))
            .line_height(px(PROSE_LINE_HEIGHT * s));
        let suggestions = row["suggestions"].as_array();
        if let Some(suggestions) = suggestions.filter(|list| !list.is_empty()) {
            column = column.child(self.queued_suggestions(suggestions, row["busy"] == true, p, cx));
        } else if !marked.is_empty() {
            // In the panel's quieter colour, as its plain words were.
            let mut toned = p.clone();
            toned.prose = p.card_muted;
            column = column.child(self.prompt_markdown_projected(
                format!("queued-prompt:{prompt_id}"),
                marked,
                row["realDetailMarkdown"].as_str(),
                &row["detailReferences"],
                &toned,
                cx,
            ));
        } else if !words.trim().is_empty() {
            column = column.child(self.ask_markdown(
                &format!("queued-prompt:{prompt_id}"),
                &words,
                real_words,
                p.card_muted,
                PROSE_SIZE,
                PROSE_LINE_HEIGHT,
                p,
                cx,
            ));
        }
        if !images.is_empty() {
            let mut tiles = div()
                .id("queued-prompt-pictures")
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(8.0 * s));
            for (index, image) in images.iter().enumerate() {
                let label = text(image, "label");
                tiles = tiles.child(div().flex_shrink_0().size(px(TILE_PX * s)).child(
                    self.picture_tile(
                        ("queued-prompt-picture", index).into(),
                        "View picture",
                        &images,
                        index,
                        label,
                        p,
                        cx,
                    ),
                ));
            }
            column = column.child(tiles);
        }

        let measure = |part: usize, measured: Rc<Cell<(f32, f32, f32)>>| {
            gpui::canvas(
                move |bounds, _, _| {
                    let mut now = measured.get();
                    let height = f32::from(bounds.size.height);
                    if part == 0 {
                        now.0 = height;
                    } else {
                        now.1 = height;
                    }
                    measured.set(now);
                },
                |_, _, _, _| {},
            )
            .absolute()
            .inset_0()
        };
        // No foot: the row's own buttons edit, send and delete it.
        measured.set((measured.get().0, measured.get().1, 0.0));
        Some(
            div()
                .id("queued-prompt-content")
                .relative()
                .size_full()
                .flex()
                .flex_col()
                .min_h_0()
                .text_color(p.primary)
                .role(gpui::Role::Dialog)
                .aria_label(title)
                .child(
                    div()
                        .relative()
                        .flex_shrink_0()
                        .flex()
                        .flex_col()
                        .child(band)
                        .child(head)
                        .child(measure(0, measured.clone())),
                )
                .child(
                    div()
                        .id("queued-prompt-text")
                        .on_mouse_down(gpui::MouseButton::Right, cx.listener(Self::panel_text_menu))
                        .flex_1()
                        .min_h_0()
                        .overflow_y_scroll()
                        .child(
                            div()
                                .relative()
                                .px(px(PANEL_PAD_X * s))
                                .pb(px(18.0 * s))
                                .child(column)
                                .child(measure(1, measured)),
                        ),
                )
                .into_any_element(),
        )
    }
}
