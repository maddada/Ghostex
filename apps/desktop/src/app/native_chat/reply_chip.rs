//! The small chip at the top of a user's bubble that says what the message answers: the Live page a
//! change was asked for, or the card, question or thread a Reply, Do it, Approve or pick went to
//! (`pageChange`, gx-chat-core `transcript/page_change.rs` and `transcript/card_reply.rs`, which
//! has the user's decision). A click opens it.

use super::{
    appearance::ChatAppearance, cursor::ChatCursor as _, state::NativeChatView, transcript::text,
};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, div, px,
};
use serde_json::{Value, json};

/// What a click on a chip does.
enum ChipOpens {
    Page {
        id: String,
        page: Value,
    },
    Card(Value),
    /// Several approved together: the chip folds their own chips out.
    Items(String),
    Nothing,
}

impl NativeChatView {
    pub(super) fn page_change_chip(
        &self,
        id: &str,
        message: &Value,
        p: &ChatAppearance,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        let change = message.get("pageChange").filter(|v| v.is_object())?;
        let items = change["items"].as_array().filter(|items| !items.is_empty());
        let Some(items) = items else {
            return self.reply_chip(&format!("page-change-chip:{id}"), change, None, p, cx);
        };
        let key = format!("reply-items:{id}");
        let expanded = self.expanded.contains(&key);
        let head = self.reply_chip(
            &format!("page-change-chip:{id}"),
            change,
            Some((&key, expanded)),
            p,
            cx,
        )?;
        let chips: Vec<AnyElement> = items
            .iter()
            .enumerate()
            .filter(|_| expanded)
            .filter_map(|(index, item)| {
                self.reply_chip(&format!("reply-item:{id}:{index}"), item, None, p, cx)
            })
            .collect();
        Some(
            div()
                .flex()
                .flex_col()
                .items_start()
                .max_w_full()
                .min_w_0()
                .gap(px(4.0 * p.scale))
                .child(head)
                .children(chips)
                .into_any_element(),
        )
    }

    /// One chip: an icon and the title of what was answered, on one line. `None` when neither the
    /// message nor the chat knows its title.
    fn reply_chip(
        &self,
        id: &str,
        change: &Value,
        fold: Option<(&str, bool)>,
        p: &ChatAppearance,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        let card = &self.snapshot["replyCards"][text(change, "ref").as_str()];
        let label = [&change["label"], &change["title"], &card["title"]]
            .into_iter()
            .filter_map(Value::as_str)
            .find(|label| !label.trim().is_empty())?
            .to_string();
        let page_id = text(change, "pageId");
        let page = change["page"].clone();
        let opens = if let Some((key, _)) = fold {
            ChipOpens::Items(key.to_string())
        } else if !page_id.is_empty() || !text(&page, "url").is_empty() {
            ChipOpens::Page { id: page_id, page }
        } else if card.is_object() {
            ChipOpens::Card(card.clone())
        } else {
            ChipOpens::Nothing
        };
        let icon = match change["icon"].as_str() {
            Some("status") => "titlebar/circle-check.svg",
            Some("suggestion") => "titlebar/bulb.svg",
            Some("question") => "titlebar/help-circle.svg",
            Some("todo") => "titlebar/checkbox.svg",
            Some("thread") => "titlebar/message-circle.svg",
            Some("several") => "titlebar/checks.svg",
            _ => "titlebar/file-text.svg",
        };
        let s = p.scale;
        let fill = p.foreground.opacity(if p.light { 0.05 } else { 0.08 });
        let hover_fill = p.foreground.opacity(if p.light { 0.09 } else { 0.14 });
        let foreground = p.foreground;
        let glyph = |path: &'static str| {
            gpui::svg()
                .path(path)
                .flex_shrink_0()
                .size(px(12.0 * s))
                .text_color(p.muted)
        };
        let aria = match fold {
            Some((_, true)) => format!("Hide {label}"),
            Some((_, false)) => format!("Show {label}"),
            None => format!("Open: {label}"),
        };
        let chip = div()
            .id(gpui::SharedString::from(id.to_string()))
            .flex()
            .items_center()
            .gap(px(5.0 * s))
            .max_w_full()
            .min_w_0()
            .self_start()
            .rounded(px(6.0 * s))
            .px(px(7.0 * s))
            .py(px(2.5 * s))
            .bg(fill)
            .text_size(px(12.0 * s))
            .line_height(px(16.0 * s))
            .text_color(p.muted)
            .when(!matches!(opens, ChipOpens::Nothing), |el| {
                el.role(gpui::Role::Button)
                    .aria_label(aria)
                    .chat_cursor_pointer()
                    .hover(move |style| style.bg(hover_fill).text_color(foreground))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        cx.stop_propagation();
                        this.open_reply_chip(&opens, window, cx);
                    }))
            })
            .child(glyph(icon))
            .child(div().min_w_0().truncate().child(label))
            .children(fold.map(|(_, expanded)| {
                glyph(if expanded {
                    "titlebar/chevron-down.svg"
                } else {
                    "titlebar/chevron-right.svg"
                })
            }));
        Some(chip.into_any_element())
    }

    fn open_reply_chip(
        &mut self,
        opens: &ChipOpens,
        window: &mut gpui::Window,
        cx: &mut Context<Self>,
    ) {
        match opens {
            ChipOpens::Page { id, page } => {
                let url = text(page, "url");
                if url.is_empty() {
                    self.invoke(json!({ "type": "openResource", "id": id }), cx);
                } else if super::visual_popup::FLOATING_PAGES {
                    cx.emit(super::state::NativeChatEvent::Host(json!({
                        "type": "open",
                        "modal": "visualPage",
                        "url": url,
                        "title": text(page, "title"),
                        "file": page["file"],
                    })));
                } else {
                    self.invoke(
                        json!({ "type": "openMarkdownLink", "href": url, "external": false }),
                        cx,
                    );
                }
            }
            ChipOpens::Card(card) if card["open"].is_object() => {
                self.open_work_target(card["open"].clone(), window, cx);
            }
            ChipOpens::Card(card) => {
                self.board.recent_back = false;
                self.open_dock_ask_modal(&text(card, "key"), window, cx);
            }
            ChipOpens::Items(key) => {
                if !self.expanded.remove(key) {
                    self.expanded.insert(key.clone());
                }
                cx.notify();
            }
            ChipOpens::Nothing => {}
        }
    }

    /// The words of a button the user pressed ("Do it", "Approved") with a check before them, so
    /// they do not read as typed; any other message's `words` as they are.
    pub(super) fn pressed_words(
        &self,
        message: &Value,
        words: AnyElement,
        p: &ChatAppearance,
    ) -> AnyElement {
        if message["pageChange"]["pressed"] != true {
            return words;
        }
        div()
            .flex()
            .items_center()
            .gap(px(6.0 * p.scale))
            .child(
                gpui::svg()
                    .path("titlebar/check.svg")
                    .flex_shrink_0()
                    .size(px(14.0 * p.scale))
                    .text_color(p.muted),
            )
            .child(div().min_w_0().child(words))
            .into_any_element()
    }
}
