//! The Inbox hold on the desktop and the GPUI web build (gx-chat-core `extras::inbox_hold`, which
//! holds the user's decision): while the pointer is over the Inbox's list, its pings and Statuses
//! rows keep their places, and the rows that arrive meanwhile wait behind a "N new" pill floating
//! over the list's top, which takes no room. A click on the pill shows them (and holds again from
//! there while the pointer stays); the pointer leaving the list shows them too. The GPUI web build
//! compiles this file too.

use super::{appearance::ChatAppearance, state::NativeChatView, work_cards::DockRows};
use crate::app::native_chat::cursor::ChatCursor as _;
use ghostex_gx_chat_core::extras::inbox_hold;
use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, div, px,
};
use std::rc::Rc;

/// The keys held while the pointer is over the Inbox's list: its pings, then its Statuses rows.
pub(super) struct HeldKeys {
    pub(super) rows: Vec<String>,
    pub(super) statuses: Vec<String>,
}

pub(super) struct InboxHold {
    /// What the list draws from (work_cards/dock_lists.rs).
    pub(super) keys: Rc<HeldKeys>,
    /// The least height the list keeps meanwhile, and how tall the chat's queue was then
    /// (`keep_inbox_height`).
    height: Option<(f32, f32)>,
}

impl NativeChatView {
    /// The pings to move through with the Inbox keys, as they are drawn: the live ones, or while held
    /// the held ones in their held order.
    pub(super) fn inbox_rows_shown(&self) -> Rc<DockRows> {
        self.dock_lists().pings.clone()
    }

    /// Holds the list's rows where they are, or lets go of them.
    pub(super) fn hold_inbox(&mut self, hold: bool, cx: &mut Context<Self>) {
        if hold == self.board.inbox_hold.is_some() {
            return;
        }
        // Nothing is held yet, so these are all there are.
        self.board.inbox_hold = hold.then(|| InboxHold {
            keys: Rc::new(self.dock_lists().held_keys(&self.snapshot)),
            height: None,
        });
        self.notify_inbox(cx);
    }

    /// Keeps the list as tall as it is until the pointer leaves it.
    ///
    /// CDXC:Coordinators 2026-12-26 WHY: the list stands on the chat box, so a row that leaves
    /// moved the ones above it down: after Queue it the pointer was on the row before it, or on
    /// the section's header. With the height kept the rows below move up under the pointer. What
    /// was queued makes the queue under the list taller, which the list gives up for the same
    /// reason ([`Self::inbox_queue_growth`]), also when more rows wait to fill it.
    pub(super) fn keep_inbox_height(&mut self) {
        let now = (self.board.inbox_list_height.get(), self.queue_height());
        if let Some(hold) = &mut self.board.inbox_hold {
            hold.height.get_or_insert(now);
        }
    }

    /// The user opened or folded something in the list, which takes the room it needs.
    pub(in crate::app::native_chat) fn free_inbox_height(&mut self) {
        if let Some(hold) = &mut self.board.inbox_hold {
            hold.height = None;
        }
        self.note_dock_opening();
    }

    /// A click opens or folds something in the dock's list, which scrolls to show what opens.
    pub(in crate::app::native_chat) fn note_dock_opening(&self) {
        // Its section's header sticks to the list's top (sticky_section.rs).
        let scale = super::appearance::ChatAppearance::current(&self.snapshot).scale;
        let header = super::work_cards::DOCK_BAR_HEIGHT * scale;
        self.board
            .dock_opened
            .pressed(self.inbox_scroll(), None, header);
    }

    pub(super) fn kept_inbox_height(&self) -> Option<f32> {
        let (height, _) = self.board.inbox_hold.as_ref()?.height?;
        Some((height - self.inbox_queue_growth()).max(0.0))
    }

    /// How much taller the chat box's line with the next queued message is than when the list's height was kept.
    pub(super) fn inbox_queue_growth(&self) -> f32 {
        let hold = self.board.inbox_hold.as_ref();
        let Some((_, before)) = hold.and_then(|hold| hold.height) else {
            return 0.0;
        };
        (self.queue_height() - before).max(0.0)
    }

    /// The pill's click: shows the waiting rows and holds again from there.
    fn show_inbox_waiting(&mut self, cx: &mut Context<Self>) {
        self.board.inbox_hold = None;
        self.hold_inbox(true, cx);
    }

    /// The "N new" pill over the top of the Inbox's list, or nothing while no row waits.
    pub(super) fn inbox_new_pill(
        &self,
        waiting: usize,
        p: &ChatAppearance,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if waiting == 0 {
            return None;
        }
        let s = p.scale;
        let label = inbox_hold::new_label(waiting);
        Some(
            div()
                .absolute()
                .top(px(6.0 * s))
                .left_0()
                .right_0()
                .flex()
                .justify_center()
                .child(
                    div()
                        .id("work-dock-new-pill")
                        .role(gpui::Role::Button)
                        .aria_label(format!("Show {label}"))
                        .flex()
                        .items_center()
                        .h(px(24.0 * s))
                        .px(px(10.0 * s))
                        .rounded_full()
                        .border_1()
                        .border_color(p.composer_border)
                        // Solid, so the rows under it never read through. It floats over the
                        // list, so under glass it takes the lifted fill of the chat's other
                        // floating surfaces (CDXC:Theming 2026-11-20 on `over_content_fill`).
                        .bg(p.over_content_fill(p.composer_background_opaque()))
                        .shadow_md()
                        .text_size(px(12.0 * s))
                        .text_color(p.primary)
                        .chat_cursor_pointer()
                        .hover(|style| style.text_color(p.foreground))
                        .child(label)
                        .on_click(cx.listener(|this, _, _, cx| {
                            cx.stop_propagation();
                            this.show_inbox_waiting(cx);
                        })),
                )
                .into_any_element(),
        )
    }
}
