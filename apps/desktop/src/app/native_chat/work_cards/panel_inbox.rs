//! The Inbox in the Work panel, beside the chat or over it as a card (coordinator_board/over_chat.rs): the same sections, rows, keys and holds as on the chat box,
//! drawn in the panel's list (coordinator_board/dock.rs), and which of the two places has it.
//!
//! CDXC:Coordinators 2026-12-30 DECISION:
//! User, of the Work panel beside the chat: "please let's show eveyrting in the inbox inside this work panel", and that both must never be open at once: while the panel is open the chat's Inbox stays shut and its header shows no count numbers, and a click on that header closes the panel and opens the Inbox there. So the docked panel starts with the whole Inbox (Pings, Review, Suggestions, Finished, In progress, Snoozed, Recent, with Catch up, the ⋯ and fold all in the panel's top row), every ping listed, and the chat box keeps the bare bar. An approval the agent waits on is its own card at the chat box meanwhile (`approval_in_dock`), so it is never scrolled out of view. Supersedes 2026-12-09, which split the Inbox between the two, and the panel's own Pings and Blocked cards.

use super::*;

impl NativeChatView {
    /// The Work panel on screen has the Inbox now. An older gxserver's "Board" never has it.
    pub(in crate::app::native_chat) fn inbox_in_panel(&self) -> bool {
        ((self.board.open && self.board.docked) || self.work_card_open())
            && self.snapshot["coordinatorBoard"]["title"] == "Work"
    }

    /// The list that scrolls the Inbox where it is now.
    pub(in crate::app::native_chat) fn inbox_scroll(&self) -> &gpui::ScrollHandle {
        if self.inbox_in_panel() {
            &self.board.scroll
        } else {
            &self.board.dock_scroll
        }
    }

    /// The list that scrolls the Inbox being drawn: for the length of the panel's slide both are.
    pub(super) fn inbox_scroll_drawn(&self) -> gpui::ScrollHandle {
        if self.board.drawing_panel.get() {
            self.board.scroll.clone()
        } else {
            self.board.dock_scroll.clone()
        }
    }

    /// How many pings show before "Show N more": all of them in the panel.
    pub(in crate::app::native_chat) fn inbox_ping_limit(&self) -> usize {
        if self.inbox_in_panel() {
            usize::MAX
        } else {
            dock_limit(&self.snapshot["workDock"])
        }
    }

    /// Repaints the Inbox where it is, after a change only it shows.
    pub(in crate::app::native_chat) fn notify_inbox(&mut self, cx: &mut Context<Self>) {
        self.notify_composer(cx);
        if self.board_on_screen() {
            gpui::App::notify(cx, self.board_dock_host.entity_id());
        }
    }

    /// Opens the Inbox's list if it is folded to its bar; in the panel it always shows.
    pub(in crate::app::native_chat) fn show_inbox(&mut self, cx: &mut Context<Self>) {
        if self.inbox_in_panel() {
            return;
        }
        if self.effective_dock_hidden() {
            self.set_optimistic_dock_hidden(false, cx);
        }
        if self.board.dock_folded_for_room {
            self.board.dock_peeked = true;
        }
    }

    /// The bar on the chat box was clicked while the panel had the Inbox: the panel closes and the
    /// Inbox opens here.
    pub(in crate::app::native_chat) fn bring_inbox_to_chat(&mut self, cx: &mut Context<Self>) {
        self.close_work_panel_from_x(cx);
        self.show_inbox(cx);
        cx.notify();
    }

    /// Whether the Inbox has nothing at all to show in the panel.
    pub(in crate::app::native_chat) fn panel_inbox_empty(&self) -> bool {
        !self.dock_lists().any() && !self.snapshot["workDock"]["caughtUp"].is_object()
    }

    /// "Inbox" at the left of the panel's top row.
    pub(in crate::app::native_chat) fn panel_inbox_label(&self, p: &ChatAppearance) -> AnyElement {
        use ghostex_gx_chat_core::extras::work_panel::{INBOX_FULL_NAME, INBOX_NAME};
        let s = p.scale;
        div()
            .id("work-panel-inbox-label")
            .flex_shrink_0()
            .flex()
            .items_center()
            .gap(px(5.0 * s))
            .text_size(px(PROSE_SIZE * s))
            .tooltip(|window, cx| {
                crate::app::screenshot_mode::tooltip(INBOX_FULL_NAME)
                    .keys(super::composer::hotkey_chord(Some("focusSessionInbox")))
                    .build(window, cx)
            })
            .child(
                svg()
                    .path("titlebar/inbox.svg")
                    .size(px(14.0 * s))
                    .flex_shrink_0()
                    .text_color(p.foreground.opacity(0.85)),
            )
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(p.foreground)
                    .child(INBOX_NAME),
            )
            .into_any_element()
    }

    /// Catch up, fold all, the switch back to the chat and the ⋯, in the order the Inbox's header has
    /// them on the chat box (header.rs, with the user's decision).
    pub(in crate::app::native_chat) fn panel_inbox_buttons(
        &self,
        p: &ChatAppearance,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let lists = self.dock_lists();
        let catch_up = catch_up_button(&self.snapshot["workDock"]);
        let mut out = Vec::new();
        if catch_up.is_object() {
            // Its count takes the text size of the bar it stands in.
            out.push(
                div()
                    .flex_shrink_0()
                    .text_size(px(PROSE_SIZE * p.scale))
                    .line_height(px(PROSE_LINE_HEIGHT * p.scale))
                    .child(self.work_dock_catch_up_button(&catch_up, HEAD_CHIP_PAD, p, cx))
                    .into_any_element(),
            );
        }
        out.extend(self.work_dock_fold_all_button(&lists, p, cx));
        out.push(
            super::inbox_pings::dock_header_icon_button(
                "work-panel-inbox-to-chat",
                "titlebar/panel-bottom.svg",
                "Show the Inbox in the chat",
                p,
            )
            .on_click(cx.listener(|this, _, _, cx| {
                cx.stop_propagation();
                this.bring_inbox_to_chat(cx);
            }))
            .into_any_element(),
        );
        out.extend(self.work_dock_header_menu(p, cx));
        out
    }

    /// The open Inbox's button that moves it to the Work panel beside the chat. `None` where no
    /// panel can stand beside the chat: over it is only the header button's card.
    pub(super) fn inbox_to_panel_button(
        &self,
        p: &ChatAppearance,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if self.snapshot["coordinatorBoard"]["title"] != "Work" || !self.board_fits(p) {
            return None;
        }
        Some(
            super::inbox_pings::dock_header_icon_button(
                "work-dock-to-panel",
                "titlebar/panel-right.svg",
                "Show the Inbox in the side panel",
                p,
            )
            .on_click(cx.listener(|this, _, _, cx| {
                cx.stop_propagation();
                this.board.open = true;
                this.work_panel_takes_the_spot(cx);
                cx.notify();
            }))
            .into_any_element(),
        )
    }

    /// The Inbox's sections in the panel's list.
    pub(in crate::app::native_chat) fn panel_inbox(
        &mut self,
        p: &ChatAppearance,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let s = p.scale;
        let lists = self.dock_lists();
        self.inbox_sections(&lists, usize::MAX, p, cx)
            .text_size(px(PROSE_SIZE * s))
            .line_height(px(PROSE_LINE_HEIGHT * s))
            .into_any_element()
    }

    /// The "N new" pill over the panel's list (inbox_hold.rs).
    pub(in crate::app::native_chat) fn panel_inbox_new_pill(
        &self,
        p: &ChatAppearance,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        self.inbox_new_pill(self.dock_lists().waiting, p, cx)
    }
}
