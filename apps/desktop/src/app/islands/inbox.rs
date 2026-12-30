//! The Inbox (app/native_inbox/) in the strip's place, as it takes the work area in Classic: the
//! sidebar with the lanes stays, and the strip is behind it as it was left. It goes when something is
//! opened in the strip, on Escape and on its row in the sidebar. Classic's own (claude_web/takeover.rs
//! `TakeoverPage::Inbox`) knows nothing of it, so each window shows the one opened there.

use ghostex_islands_core::metrics::{HEADER_H, RADIUS};
use gpui::{
    AnyElement, AppContext as _, Context, Entity, FocusHandle, InteractiveElement as _,
    IntoElement as _, ParentElement as _, Styled as _, Window, div, prelude::FluentBuilder as _,
    px,
};

use super::chats::shell_id;
use crate::GhostexGpuiApp;
use crate::app::element::{
    GroundCards, StepCorner, WorkAreaCardNotch, island_step_fill, island_step_overlay,
    work_area_ground_card,
};
use crate::app::helpers::{
    WORK_AREA_FRAME_BORDER, WORK_AREA_FRAME_MARGIN, pane_ground, work_area_frame_border_color,
    workspace_column_background,
};
use crate::app::model::TerminalSessionId;
use crate::app::native_chat::zoom::chat_scale;
use crate::app::native_inbox::{InFlow, InboxPage};

impl GhostexGpuiApp {
    /// The Inbox of this window's strip, while it is up and the window shows the strip.
    pub(crate) fn islands_inbox(&self) -> Option<&Entity<InboxPage>> {
        self.islands.inbox.as_ref().filter(|_| self.islands_on())
    }

    pub(crate) fn islands_show_inbox(&mut self, cx: &mut Context<Self>) {
        if self.islands_inbox().is_none() {
            self.come_back_to_inbox_run();
            let app = cx.weak_entity();
            let folds = self.gx_store.inbox.folds.clone();
            self.islands.inbox = Some(cx.new(|cx| InboxPage::new(app, folds, cx)));
            self.islands_reconcile(cx);
        }
        self.islands_hand_over_keyboard();
        cx.notify();
    }

    /// Back to the strip. Returns whether the Inbox was up.
    pub(crate) fn islands_leave_inbox(&mut self, cx: &mut Context<Self>) -> bool {
        let up = self.islands_inbox().is_some();
        if up {
            self.islands.inbox = None;
            self.islands_reconcile(cx);
            // Also when no island has the focus.
            self.islands_hand_over_keyboard();
        }
        up
    }

    /// What has the keyboard while the Inbox is up.
    pub(crate) fn islands_inbox_focus(&self, cx: &gpui::App) -> Option<FocusHandle> {
        self.islands_inbox().map(|page| page.read(cx).focus.clone())
    }

    /// `left` is where the strip rests from the sidebar's edge. Like an island, the Inbox steps around
    /// the window's lights (`notch`) with nothing beside the rail under them, or around the window's
    /// own buttons (`caption`), which its top row ends before.
    pub(super) fn render_islands_inbox(
        &mut self,
        left: f32,
        notch: Option<WorkAreaCardNotch>,
        caption: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let full = self.render_islands_full_page(window, cx);
        // Its line lies on the step's, which is on the inside of the card's border.
        let in_flow = Some(InFlow {
            height: HEADER_H - 2.0 * WORK_AREA_FRAME_BORDER,
            past_lights: notch.map_or(0.0, |notch| notch.width),
            caption,
        });
        if full.is_none() {
            self.islands_inbox()?.clone().update(cx, |page, cx| {
                if page.in_flow != in_flow {
                    page.in_flow = in_flow;
                    cx.notify();
                }
            });
        }
        let ground = self.islands.inbox_ground.clone();
        ground.borrow_mut().clear();
        let page = match full {
            // Below the lights or window buttons, with a drag strip across that top band.
            Some(page) => {
                let top_band = notch.map_or(0.0, |notch| notch.height)
                    + if caption > 0.0 {
                        HEADER_H * chat_scale()
                    } else {
                        0.0
                    };
                div()
                    .size_full()
                    .flex()
                    .flex_col()
                    .when(top_band > 0.0, |page| {
                        page.child(crate::app::render::window_drag_region::window_drag_region(
                            div()
                                .id("islands-full-page-top-drag")
                                .w_full()
                                .h(px(top_band))
                                .flex_shrink_0(),
                        ))
                    })
                    .child(div().flex().flex_1().min_h_0().w_full().child(page))
                    .into_any_element()
            }
            None => self.render_inbox_page(window, cx),
        };
        let buttons = (caption > 0.0).then(|| WorkAreaCardNotch {
            width: caption,
            height: HEADER_H * chat_scale(),
        });
        let step = notch
            .map(|notch| (StepCorner::Left, notch))
            .or(buttons.map(|buttons| (StepCorner::Right, buttons)));
        let place = || {
            div()
                .absolute()
                .top_0()
                .left(px(left))
                .right(px(WORK_AREA_FRAME_MARGIN))
                .bottom(px(WORK_AREA_FRAME_MARGIN))
        };
        let card = place()
            .id("islands-inbox")
            .rounded(px(RADIUS))
            .overflow_hidden()
            .border_1()
            .map(|card| match step {
                Some(_) => card.border_color(gpui::transparent_black()),
                None => card
                    .bg(workspace_column_background())
                    .border_color(work_area_frame_border_color()),
            })
            .child(
                div()
                    .size_full()
                    .bg(pane_ground(gpui::transparent_black()))
                    .child(page),
            );
        let both = div()
            .absolute()
            .size_full()
            .child(place().child(work_area_ground_card(ground, px(RADIUS))))
            .children(step.map(|step| place().child(island_step_fill(step, RADIUS))))
            .child(card)
            .children(step.map(|step| {
                let line = work_area_frame_border_color();
                place().child(island_step_overlay(step, RADIUS, line))
            }));
        Some(both.into_any_element())
    }

    /// What lies on the ground in Flow, for its tint to leave out: the Inbox or the islands.
    pub(crate) fn islands_ground_cards(&self, cx: &gpui::App) -> GroundCards {
        match (self.islands_covered(), &self.islands.stage) {
            (false, Some(stage)) => stage.read(cx).ground_cards.clone(),
            _ => self.islands.inbox_ground.clone(),
        }
    }

    /// The chats on screen in the strip, by the ids their views carry.
    pub(crate) fn island_chats_on_screen(&self) -> impl Iterator<Item = TerminalSessionId> + '_ {
        let chats = self.islands.chats.iter().filter(|_| self.islands_on());
        chats
            .filter(|(_, chat)| chat.shown())
            .map(|(id, _)| shell_id(*id))
    }

    /// Brings the island of a session out of its terminal into its chat. Returns whether it did.
    pub(crate) fn island_to_chat(&mut self, sidebar_id: &str, cx: &mut Context<Self>) -> bool {
        let island = self.islands.contents.ids().into_iter().find(|id| {
            let session = self.islands.contents.key(*id);
            session.is_some_and(|session| session.to_sidebar_session_id() == sidebar_id)
        });
        let Some(shell) = island.map(shell_id) else {
            return false;
        };
        if self.island_shows_chat(shell, cx) || self.island_chat_agent(shell).is_none() {
            return false;
        }
        self.islands_switch_view(shell, cx);
        true
    }
}
