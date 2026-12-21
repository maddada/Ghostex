//! The plan Claude proposed, kept in the conversation as a one-line card that opens to the whole
//! plan (gx-chat-core `transcript/plan_card.rs`, where the user's decision is). The phone draws the
//! same card (apps/mobile/app/src/chat/native/transcript/PlanCard.tsx).

use super::{appearance::ChatAppearance, state::NativeChatView, transcript::text};
use crate::app::native_chat::cursor::ChatCursor as _;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, div, px,
};
use serde_json::{Value, json};

impl NativeChatView {
    /// The card of every plan in `plans`, stacked.
    pub(super) fn plan_cards(
        &self,
        plans: &[Value],
        p: &ChatAppearance,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        let cards: Vec<AnyElement> = plans
            .iter()
            .filter(|plan| plan.is_object())
            .map(|plan| self.plan_card(plan, p, cx))
            .collect();
        (!cards.is_empty()).then(|| {
            div()
                .flex()
                .flex_col()
                .w_full()
                .min_w_0()
                .gap(px(8.0 * p.scale))
                .children(cards)
                .into_any_element()
        })
    }

    /// One plan: the shared one-line card (`SINGLE_LINE_CARD`) with the plan icon in its tile,
    /// "Plan: <title>", Copy and Save to Markdown at its right end and a chevron. The line opens
    /// the whole plan under the card's hairline.
    fn plan_card(&self, plan: &Value, p: &ChatAppearance, cx: &Context<Self>) -> AnyElement {
        let s = p.scale;
        let shape = &*super::cards::SINGLE_LINE_CARD;
        let id = text(plan, "id");
        let key = format!("plan-card:{id}");
        let expanded = self.expanded.contains(&key);
        let motion = self.disclosure_frame(&key, expanded, cx);
        let label = text(plan, "label");
        let plan_text = text(plan, "text");
        let toggle_key = key.clone();
        let hover = super::cards::card_hover_fill(p);
        // Copy, Save to Markdown and the menu take the plan's real text (Broadcast mode masks only
        // what is drawn).
        let real_text = plan["realText"].as_str().map(str::to_string);
        let copy_text = crate::app::screenshot_mode::real_piece(&plan_text, real_text.as_deref());
        let save_text = copy_text.clone();
        let menu_text = plan_text.clone();
        let chat = cx.weak_entity();
        let header = div()
            .id(SharedString::from(format!("plan-card-row:{id}")))
            .role(gpui::Role::Button)
            .aria_label(label.clone())
            .aria_expanded(expanded)
            .h(px(shape.header_height(s)))
            .px(px(shape.padding_x * s))
            .flex()
            .items_center()
            .gap(px(super::cards::TITLE_ROW_GAP * s))
            .min_w_0()
            .chat_cursor_pointer()
            .map(|header| super::cards::header_corners(header, p))
            .hover(move |style| style.bg(hover))
            .child(shape.tile("titlebar/list-check.svg", p))
            .child(
                shape
                    .title(div().flex_1().min_w_0().truncate(), p)
                    .text_color(p.foreground)
                    .child(label),
            )
            .child(super::code_block::action(
                SharedString::from(format!("plan-card-copy:{id}")),
                "titlebar/copy.svg",
                "Copy",
                p,
                move |cx| {
                    crate::app::helpers::gpui_copy_to_clipboard(
                        gpui::ClipboardItem::new_string(copy_text.clone()),
                        cx,
                    );
                },
            ))
            .child(super::code_block::action(
                SharedString::from(format!("plan-card-save:{id}")),
                "titlebar/device-floppy.svg",
                "Save to Markdown",
                p,
                move |cx| {
                    let _ = chat.update(cx, |this, cx| {
                        this.invoke(json!({"type":"markdownSaveOpen","markdown":save_text}), cx);
                    });
                },
            ))
            .child(
                super::disclosure_motion::turned_chevron(self.fold_turn(&key, expanded, cx), true)
                    .size(px(12.0 * s))
                    .flex_shrink_0()
                    .text_color(p.muted),
            )
            .on_click({
                let row = self.current_disclosure_row();
                cx.listener(move |this, _, _, cx| {
                    this.toggle_marker_disclosure(toggle_key.clone(), expanded, row, cx)
                })
            })
            .when(!menu_text.is_empty(), |row| {
                row.on_mouse_down(
                    gpui::MouseButton::Right,
                    cx.listener(move |this, event: &gpui::MouseDownEvent, window, cx| {
                        if this.show_text_menu(
                            menu_text.clone(),
                            real_text.clone(),
                            event.position,
                            window,
                            cx,
                        ) {
                            cx.stop_propagation();
                        }
                    }),
                )
            });
        let opened = (expanded || motion.is_some()).then(|| {
            let body = div()
                .flex()
                .flex_col()
                .min_w_0()
                .px(px(12.0 * s))
                .pt(px(8.0 * s))
                .pb(px(10.0 * s))
                .text_color(p.card_muted)
                .child(self.rich_markdown_real(
                    format!("plan-card-body:{id}"),
                    text(plan, "markdown"),
                    plan["realMarkdown"].as_str(),
                    &plan["references"],
                    p,
                    cx,
                ))
                .into_any_element();
            let body = self.card_fold_body(&key, body, p, cx);
            self.disclosure_body_motion(&key, motion, 0.0, body)
        });
        shape
            .shell(div(), p)
            .w_full()
            .min_w_0()
            .flex()
            .flex_col()
            .overflow_hidden()
            .child(header)
            .children(opened)
            .into_any_element()
    }
}
