//! Read message on a Being built row: the message the page was asked in, in the Inbox's floating
//! panel (dock_ask_modal.rs: its window, band, size fitting, X and Escape), as the queued message's
//! popup is (queued_prompt_panel.rs). The page's title under the band, the whole message with its
//! pictures in the chat's picture strip, then Mention, Jump to message and ⋯ at the bottom right.
//! Mention opens the Reply box pings use (row_reply.rs); the ⋯ is a History card's menu
//! (sent_history.rs `sent_card_menu_values`). The GPUI web build compiles this file too.
//!
//! CDXC:Coordinators 2026-12-08 SEE-ALSO: the user's decision lives in
//! packages/gx-chat-core/src/extras/being_built_reading.rs, which builds what this draws; the
//! phone draws the same in apps/mobile/app/src/chat/native/cards/BeingBuilt.tsx.

use super::chat_text_look::{PROSE_LINE_HEIGHT, PROSE_SIZE};
use super::dock_ask_modal::{PANEL_PAD_X, TEXT_LEAD};
use super::tone_card::ToneButton;
use super::{appearance::ChatAppearance, state::NativeChatView, transcript::text};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, div, px, svg,
};
use serde_json::{Value, json};
use std::cell::Cell;
use std::rc::Rc;

/// The panel's key for a page's message (`board.dock_modal`), ahead of the page's id.
pub(super) const BEING_BUILT_PANEL_PREFIX: &str = "being-built:";

impl NativeChatView {
    /// The open message as the core has it now (`workDock.beingBuilt.panel.reading`), when it is
    /// page `id`'s; `None` once it closed or the page left the list.
    pub(super) fn being_built_reading(&self, id: &str) -> Option<Value> {
        let reading = &self.snapshot["workDock"]["beingBuilt"]["panel"]["reading"];
        (reading.is_object() && reading["id"].as_str() == Some(id)).then(|| reading.clone())
    }

    /// What the panel's first height is guessed from (dock_ask_modal.rs `estimated_panel_height`):
    /// the page's title, the message's words, its lines of pictures and the foot, so a long message
    /// opens close to its fitted height instead of growing past the window's bottom.
    pub(super) fn being_built_estimate_row(&self, id: &str) -> Option<Value> {
        let reading = self.being_built_reading(id)?;
        let marked = text(&reading["message"], "text");
        let (pictures, words): (Vec<&str>, Vec<&str>) = marked
            .split('\n')
            .partition(|line| line.contains('\u{E000}'));
        Some(json!({
            "title": text(&reading, "title"),
            "body": words.join("\n"),
            "reply": {},
            "pictureLines": pictures.len(),
        }))
    }

    /// Read message: the core opens page `id`'s message, and the panel shows it.
    pub(super) fn open_being_built_panel(
        &mut self,
        command: Value,
        id: &str,
        cx: &mut Context<Self>,
    ) {
        self.invoke(command, cx);
        self.board.being_built_asked = Some((id.to_owned(), web_time::Instant::now()));
        self.open_asked_being_built_panel(cx);
    }

    /// Opens the panel of the page Read message was pressed on once the core has its message open
    /// (`being_built_reading`); a press the core has not answered within a few seconds is let go.
    pub(super) fn open_asked_being_built_panel(&mut self, cx: &mut Context<Self>) {
        let Some((id, at)) = self.board.being_built_asked.clone() else {
            return;
        };
        if self.being_built_reading(&id).is_some() {
            self.board.being_built_asked = None;
            self.open_dock_ask_modal_cx(&format!("{BEING_BUILT_PANEL_PREFIX}{id}"), cx);
        } else if at.elapsed().as_secs() >= 5 {
            self.board.being_built_asked = None;
        }
    }

    /// The panel closing (X, Escape, a click that closes it): the core forgets the open message.
    pub(super) fn close_being_built_reading(&mut self, id: &str, cx: &mut Context<Self>) {
        if self.being_built_reading(id).is_some() {
            self.invoke(json!({ "type": "beingBuilt", "op": "back" }), cx);
        }
    }

    /// The panel's content: the band, the page's title, the message, and the foot with Mention,
    /// Jump to message and ⋯ at its right. `None` closes it.
    pub(super) fn being_built_panel(
        &mut self,
        id: &str,
        p: &ChatAppearance,
        measured: Rc<Cell<(f32, f32, f32)>>,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let Some(reading) = self.being_built_reading(id) else {
            let chat = cx.weak_entity();
            cx.defer(move |cx| {
                let _ = chat.update(cx, |chat, cx| chat.sync_dock_ask_modal(cx));
            });
            return None;
        };
        let s = p.scale;
        let title = text(&reading, "title");
        let message = &reading["message"];
        let band = self.panel_band(text(&reading, "age"), None, p, cx);

        let title_line = PROSE_LINE_HEIGHT + 3.0;
        let head = div()
            .flex()
            .flex_shrink_0()
            .items_start()
            .gap(px(10.0 * s))
            .px(px(PANEL_PAD_X * s))
            .pb(px(10.0 * s))
            .child(
                div()
                    .h(px(title_line * s))
                    .flex()
                    .items_center()
                    .flex_shrink_0()
                    .child(
                        svg()
                            .path("titlebar/file.svg")
                            .size(px(14.0 * s))
                            .text_color(p.muted),
                    ),
            )
            .child(
                div()
                    .id("being-built-panel-title")
                    .role(gpui::Role::Heading)
                    .flex_1()
                    .min_w_0()
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .text_size(px((PROSE_SIZE + 2.0) * s))
                    .line_height(px(title_line * s))
                    .text_color(p.strengthened(p.prose))
                    .child(title.clone()),
            );

        // The message as the chat writes an agent's text, so its pictures (each on a line of its
        // own, gx-chat-core `pictures_on_their_own_lines`) draw in the picture strip.
        let mut look = p.clone();
        look.prose = p.strengthened(p.prose);
        let page_change = self.page_change_chip(&format!("being-built:{id}"), message, p, cx);
        let markdown = self.rich_markdown_projected(
            format!("being-built-message:{id}"),
            text(message, "text"),
            message["realText"].as_str(),
            &message["markdownReferences"],
            &look,
            cx,
        );
        let body: AnyElement = match page_change {
            Some(chip) => div()
                .flex()
                .flex_col()
                .gap(px(6.0 * s))
                .min_w_0()
                .child(chip)
                .child(markdown)
                .into_any_element(),
            None => markdown,
        };

        // The foot, at the bottom right: Mention, Jump to message, ⋯.
        let mut buttons: Vec<AnyElement> = Vec::new();
        let mention = reading["mention"]["reply"].clone();
        if mention.is_object() {
            buttons.push(
                self.dock_tone_button(
                    "being-built-mention",
                    &text(&reading["mention"], "label"),
                    Some("titlebar/message-plus.svg"),
                    ToneButton::Secondary,
                    None,
                    false,
                    p,
                )
                .on_click(
                    cx.listener(move |this, event: &gpui::ClickEvent, window, cx| {
                        cx.stop_propagation();
                        let at = event.position();
                        let command = json!({
                            "question": mention.clone(),
                            "at": [f32::from(at.x), f32::from(at.y)],
                        });
                        this.open_row_reply(&command, window, cx);
                    }),
                )
                .into_any_element(),
            );
        }
        let jump = reading["jump"]["command"].clone();
        if jump.is_object() {
            buttons.push(
                self.dock_tone_button(
                    "being-built-jump",
                    &text(&reading["jump"], "label"),
                    Some("titlebar/arrow-up-right.svg"),
                    ToneButton::Secondary,
                    None,
                    false,
                    p,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.invoke(jump.clone(), cx);
                    this.close_dock_ask_modal(cx);
                }))
                .into_any_element(),
            );
        }
        let item = reading["item"].clone();
        if item.is_object() {
            buttons.push(
                self.tone_square_icon_button(
                    "being-built-more",
                    "More actions",
                    "titlebar/dots.svg",
                    false,
                    p,
                )
                .on_click(
                    cx.listener(move |this, event: &gpui::ClickEvent, window, cx| {
                        cx.stop_propagation();
                        let rows = super::dock_ask_modal::wrap_menu_rows(
                            this.sent_card_menu_values(&item),
                        );
                        this.show_dock_row_menu(rows, event.position(), window, cx);
                    }),
                )
                .into_any_element(),
            );
        }
        let has_foot = !buttons.is_empty();
        let foot = has_foot.then(|| {
            div()
                .flex()
                .flex_shrink_0()
                .flex_wrap()
                .justify_end()
                .items_center()
                .gap(px(6.0 * s))
                .px(px(PANEL_PAD_X * s))
                .py(px(12.0 * s))
                .border_t_1()
                .border_color(p.foreground.opacity(0.08))
                .text_size(px(PROSE_SIZE * s))
                .line_height(px(PROSE_LINE_HEIGHT * s))
                .children(buttons)
        });

        let measure = |part: usize, measured: Rc<Cell<(f32, f32, f32)>>| {
            gpui::canvas(
                move |bounds, _, _| {
                    let mut now = measured.get();
                    let height = f32::from(bounds.size.height);
                    match part {
                        0 => now.0 = height,
                        1 => now.1 = height,
                        _ => now.2 = height,
                    }
                    measured.set(now);
                },
                |_, _, _, _| {},
            )
            .absolute()
            .inset_0()
        };
        if !has_foot {
            measured.set((measured.get().0, measured.get().1, 0.0));
        }
        Some(
            div()
                .id("being-built-panel")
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
                        .id("being-built-panel-text")
                        .on_mouse_down(gpui::MouseButton::Right, cx.listener(Self::panel_text_menu))
                        .flex_1()
                        .min_h_0()
                        .overflow_y_scroll()
                        .child(
                            div()
                                .relative()
                                .pl(px((PANEL_PAD_X + TEXT_LEAD) * s))
                                .pr(px(PANEL_PAD_X * s))
                                .pb(px(16.0 * s))
                                .text_size(px(PROSE_SIZE * s))
                                .line_height(px(PROSE_LINE_HEIGHT * s))
                                .child(body)
                                .child(measure(1, measured.clone())),
                        ),
                )
                .when_some(foot, |panel, foot| {
                    panel.child(div().relative().child(foot).child(measure(2, measured)))
                })
                .into_any_element(),
        )
    }
}
