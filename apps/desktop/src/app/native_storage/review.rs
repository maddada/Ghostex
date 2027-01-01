//! Review: what will go, before anything does. Drawn inside the page over a dimmed map (the
//! in-window rule for floating pieces), never as a window of its own.
//!
//! CDXC:Storage 2026-12-16 DECISION:
//! User (Storage design page, approved): "Marking does nothing by itself. Review lists what will go, checks each worktree again just before it acts, and leaves out anything that still holds work." User (Q1694, "Delete for real, safe items only"): Delete permanently is the primary button and Move to Trash the secondary; Ghostex-space items always delete permanently, so when only those are selected the dialog shows just Delete permanently and says why in one line. An item gxserver can't remove shows unticked with its reason and can't be ticked.

use ghostex_gx_protocol::storage_component::RemovalMode;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, ClickEvent, Context, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _, div, px,
};
use gpui_component::{h_flex, v_flex};

use super::format;
use super::model::StoragePage;
use super::panel::check;
use crate::app::window::native_modal_kit::{
    ModalButtonTone, ModalPalette, hsla, modal_action_button,
};

const REVIEW_WIDTH: f32 = 620.0;

impl StoragePage {
    pub(super) fn render_review(
        &self,
        p: &ModalPalette,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let review = self.review.as_ref()?;
        let name = self.computer_name(&review.computer);
        let ticked: Vec<_> = review
            .items
            .iter()
            .filter(|item| item.checked && item.pick.removable)
            .collect();
        let bytes: u64 = ticked.iter().map(|item| item.pick.bytes).sum();
        let count = ticked.len();
        let title = match count {
            1 => format!("Remove 1 item from {name}?"),
            n => format!("Remove {n} items from {name}?"),
        };
        // Only folders from the map can go to the Trash; Ghostex-space items always delete.
        let trash_allowed = review
            .items
            .iter()
            .any(|item| item.checked && item.pick.removable && !item.pick.space_item);
        let pages_ticked = ticked.iter().any(|item| item.pick.live_pages);
        let folders_ticked = ticked
            .iter()
            .any(|item| item.pick.space_item && !item.pick.live_pages);
        // Live pages are the one thing here that nothing makes again.
        let pages_note = " Live pages and recordings are gone for good, and their cards in old chats no longer open. Pages that wait for you or are starred stay.";
        let body = if trash_allowed {
            format!(
                "Delete permanently gives {} back on {name} at once. Move to Trash keeps them in its Trash, so the space comes back only once the Trash is emptied.{}{}",
                format::bytes(bytes),
                if folders_ticked {
                    " Ghostex space items delete either way: they come back from git or the next build."
                } else {
                    ""
                },
                if pages_ticked { pages_note } else { "" }
            )
        } else {
            format!(
                "Deleting gives {} back on {name} at once.{}{}",
                format::bytes(bytes),
                match (folders_ticked, pages_ticked) {
                    (true, true) => " The folders come back from git or the next build.",
                    (true, false) => " These come back from git or the next build.",
                    _ => "",
                },
                if pages_ticked { pages_note } else { "" }
            )
        };
        let busy = review.busy.clone();
        let rows = review.items.iter().enumerate().map(|(index, item)| {
            let removable = item.pick.removable;
            let mut title = format!(
                "{} \u{b7} {}",
                item.pick.title,
                format::bytes(item.pick.bytes)
            );
            if !removable {
                title.push_str(" \u{b7} kept");
            }
            let row = h_flex()
                .id(SharedString::from(format!("storage-review-item-{index}")))
                .gap(px(10.0))
                .px(px(12.0))
                .py(px(9.0))
                .items_start()
                .when(index > 0, |this| {
                    this.border_t_1().border_color(hsla(p.hairline))
                })
                .child(check(p, item.checked && removable, !removable))
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .child(
                            div()
                                .text_size(px(13.0))
                                .line_height(px(18.0))
                                .text_color(hsla(if removable { p.foreground } else { p.muted }))
                                .child(title),
                        )
                        .child(
                            div()
                                .text_size(px(12.0))
                                .line_height(px(16.0))
                                .text_color(hsla(p.muted))
                                .child(item.pick.detail.clone()),
                        )
                        .when(!item.pick.live_pages, |this| {
                            this.child(
                                div()
                                    .text_size(px(11.0))
                                    .line_height(px(15.0))
                                    .text_color(hsla(p.muted).opacity(0.8))
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .text_ellipsis()
                                    .child(crate::app::screenshot_mode::masked_string(
                                        item.path.clone(),
                                    )),
                            )
                        }),
                );
            if removable && busy.is_none() {
                row.cursor_pointer()
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        if let Some(item) = this
                            .review
                            .as_mut()
                            .and_then(|review| review.items.get_mut(index))
                        {
                            item.checked = !item.checked;
                            cx.notify();
                        }
                    }))
                    .into_any_element()
            } else {
                row.into_any_element()
            }
        });
        let list = v_flex()
            .id("storage-review-list")
            .max_h(px(320.0))
            .overflow_y_scroll()
            .rounded(px(8.0))
            .border_1()
            .border_color(hsla(p.hairline))
            .bg(hsla(p.panel))
            .children(rows);
        let chats_note = review
            .items
            .iter()
            .any(|item| item.checked && item.pick.worktree)
            .then_some("The chats stay, asleep.");
        let working = busy.is_some();
        let button = |child: AnyElement, width: f32| h_flex().w(px(width)).child(child);
        let actions = h_flex()
            .gap(px(8.0))
            .items_center()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_size(px(12.0))
                    .text_color(hsla(p.muted))
                    .children(chats_note),
            )
            .child(button(
                modal_action_button(
                    p,
                    "storage-review-cancel",
                    "Cancel",
                    None,
                    ModalButtonTone::Neutral,
                    working,
                    |this: &mut Self, _window, cx| {
                        this.review = None;
                        cx.notify();
                    },
                    cx,
                ),
                96.0,
            ))
            .when(trash_allowed, |this| {
                this.child(button(
                    modal_action_button(
                        p,
                        "storage-review-trash",
                        if busy == Some(RemovalMode::Trash) {
                            "Moving\u{2026}"
                        } else {
                            "Move to Trash"
                        },
                        None,
                        ModalButtonTone::Neutral,
                        working || count == 0,
                        |this: &mut Self, _window, cx| this.remove_reviewed(RemovalMode::Trash, cx),
                        cx,
                    ),
                    136.0,
                ))
            })
            .child(button(
                modal_action_button(
                    p,
                    "storage-review-delete",
                    if busy == Some(RemovalMode::Permanent) {
                        "Deleting\u{2026}"
                    } else {
                        "Delete permanently"
                    },
                    None,
                    ModalButtonTone::Primary,
                    working || count == 0,
                    |this: &mut Self, _window, cx| this.remove_reviewed(RemovalMode::Permanent, cx),
                    cx,
                ),
                164.0,
            ));
        let card = v_flex()
            .id("storage-review")
            .w(px(REVIEW_WIDTH))
            .max_w_full()
            .p(px(18.0))
            .gap(px(12.0))
            .rounded(px(12.0))
            .border_1()
            .border_color(hsla(p.hairline))
            .bg(hsla(p.solid_surface))
            .shadow_lg()
            // Clicks inside the card stay in it.
            .on_click(|_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .text_size(px(15.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(hsla(p.foreground))
                    .child(title),
            )
            .child(
                div()
                    .text_size(px(13.0))
                    .line_height(px(19.0))
                    .text_color(hsla(p.muted))
                    .child(body),
            )
            .child(list)
            .children(review.error.clone().map(|error| {
                div()
                    .text_size(px(12.0))
                    .text_color(hsla(p.destructive))
                    .child(crate::app::screenshot_mode::masked_string(error))
            }))
            .child(actions);
        Some(
            div()
                .id("storage-review-scrim")
                .absolute()
                // The map under it must not take the presses meant for the dialog.
                .occlude()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .bg(gpui::black().opacity(0.45))
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    if this
                        .review
                        .as_ref()
                        .is_some_and(|review| review.busy.is_none())
                    {
                        this.review = None;
                        cx.notify();
                    }
                }))
                .child(card)
                .into_any_element(),
        )
    }
}
