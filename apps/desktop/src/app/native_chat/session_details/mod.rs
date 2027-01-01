//! The Session details panel beside the chat: docked as its own column when the pane is wide
//! enough, else a floating card under the header's context ring that closes when the chat is
//! clicked. The core (`packages/gx-chat-core/src/extras/session_details/`) words every row; this
//! decides where the panel goes and draws it (`cards.rs`).
//!
//! The app (the header's ring button) says whether this chat's panel is wanted
//! (`set_session_details_wanted`); this view tells the core whether it is on screen
//! (`sessionDetailsVisible`), which is what makes the core read and poll.
//!
//! CDXC:SessionDetails 2026-10-25 DECISION:
//! User: "i want this sidebar to be inside the chat view", "when it's not enough space then it floats", and the button "not floating when there's space for it, but it should be floating when there isn't enough space width wise". Picked from the mockups: a docked column with the transcript re-centered in what is left (Q1), and when narrow "a floating card that closes when you click the chat" (Q5). The floating card is a chat menu window (option_menu/pill_menu.rs) like the working row's pill menus, never an overlay inside the pane (AGENTS.md, native layout discipline).
//!
//! CDXC:SessionDetails 2026-11-20 DECISION:
//! User, of the details opening as a dropdown while Work opened pinned beside the chat: make both "behave the same way, using the Work panel's logic: shown on the right of the session, with the same width rules". The panel is the Work panel's width (380, or what its edge was dragged to) and docks by its rule (`side_panel_fits`: the panel gets narrower first), so at any width both dock or both float; opening one while the other is docked swaps them in place without a slide. Supersedes docking from the chat's 1,070px breakpoint at 292 wide. The Overview and Limits areas scroll together (the 2026-11-22 decision at `TABS` in gx-chat-core `session_details/document.rs` replaced the tabs).
//! SEE-ALSO: apps/desktop/src/app/render/workarea_header/session_details_button.rs (the button), apps/gpui-web/src/app/web_host/header.rs (the web header's button).

mod air;
mod cards;
mod choices;
mod ring;

pub(crate) use air::AirHead;
pub(crate) use choices::{DISMISS_SETTLE, SessionDetailsChoices};
#[cfg_attr(ghostex_web, allow(unused_imports))]
pub(crate) use ring::{RING, RING_LABEL, session_details_ring, session_details_ring_label};

use super::{appearance::ChatAppearance, state::NativeChatView};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Bounds, Context, InteractiveElement as _, IntoElement, ParentElement as _, Pixels,
    Render, ScrollHandle, StatefulInteractiveElement as _, Styled as _, WeakEntity, Window, div,
    px,
};
use serde_json::{Value, json};
use std::cell::Cell;
use std::rc::Rc;

/// The floating card's width in unscaled pixels: the Work card's. Docked it has the width of the
/// docked Work panel, dragged or not (`board_width`).
pub(crate) const PANEL_WIDTH: f32 = super::coordinator_board::BOARD_WIDTH;
/// How long a jump to a card keeps the card at the panel's top before it may let go
/// (`scroll_session_details_to_card`).
const JUMP_SETTLE: std::time::Duration = std::time::Duration::from_millis(1200);
/// The longest a jump waits for a read that does not arrive.
const JUMP_LIMIT: std::time::Duration = std::time::Duration::from_secs(8);
/// The menu-toggle key of the floating panel (menu_toggle.rs, chat_pills.rs).
pub(super) const SESSION_DETAILS_TRIGGER: &str = "chat-session-details";
/// The pill-menu id the floating panel is drawn under (chat_pills.rs).
pub(super) const SESSION_DETAILS_MENU: &str = "sessionDetails";

/// Separate view for the docked Session Details column so scrolling it repaints only
/// the details panel and never invalidates `NativeChatView` or re-renders `TranscriptHost`.
pub(crate) struct SessionDetailsDockHost {
    chat: WeakEntity<NativeChatView>,
}

impl SessionDetailsDockHost {
    pub(crate) fn new(chat: WeakEntity<NativeChatView>) -> Self {
        Self { chat }
    }
}

impl Render for SessionDetailsDockHost {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        match self.chat.upgrade() {
            Some(chat) => chat.update(cx, |chat, cx| {
                chat.render_session_details_dock_body(window, cx)
            }),
            None => div().into_any_element(),
        }
    }
}

/// What the view keeps about its panel between frames.
#[derive(Default)]
pub(crate) struct SessionDetailsView {
    /// This chat's panel is open: its own choice, whichever chat the user is in.
    pub(super) wanted: bool,
    /// The app has said so at least once; what it says first is how the chat was left.
    told: bool,
    /// The header button (or in Flow this pane's own) serves this chat, so its panel may float.
    served: bool,
    /// `wanted` as last drawn: the column slides only when it is `wanted` that changed.
    drawn_wanted: Option<bool>,
    /// Where the header's button was last painted, in the window's content, which the floating
    /// card opens under.
    anchor: Option<Rc<Cell<Bounds<Pixels>>>>,
    /// The whole pane, panel included, as last laid out.
    pane_bounds: Rc<Cell<Bounds<Pixels>>>,
    /// The panel is docked this frame.
    pub(super) docked: bool,
    /// The docked column's slide in and out, on the window panels' own tween.
    pub(super) motion: crate::app::panel_motion::PanelMotion,
    /// The pane was wide enough to dock last frame; a change of it snaps instead of sliding.
    fits: bool,
    /// The floating card is about to open; nothing opens it again until it has.
    opening: bool,
    /// The card is being closed by this view (it docked, or the button turned it off), not by a
    /// click on the chat.
    closing: bool,
    /// What the core was last told.
    reported_visible: bool,
    /// The docked column's scroll.
    pub(super) scroll: ScrollHandle,
    /// The cards were drawn since the panel was last off screen: their fold motions are watching
    /// the states they were drawn in (`DisclosureMotions::forget`).
    pub(super) drew: bool,
    /// The card the next frame scrolls the panel to: Context when a ring opened it, Background
    /// tasks for the Background pill. It waits while the card is not drawn yet.
    pub(super) to_card: Option<&'static str>,
    /// When the panel was first scrolled to `to_card`; it keeps the card at its top from then
    /// while the panel fills in (`scroll_session_details_to_card`).
    pub(super) to_card_since: Option<web_time::Instant>,
    /// Set where `to_card` is painted (`cards.rs`, `keep_card_at_top`) once the jump may end: the
    /// card sat at the top, the read had arrived and the panel's folds had settled.
    pub(super) to_card_done: Rc<Cell<bool>>,
    /// When the Background tasks card's outline started flashing, set where the card first
    /// sits at the top after the Background pill opened the panel (`cards.rs`).
    pub(super) flash: Rc<Cell<Option<web_time::Instant>>>,
    /// The floating card's scroll.
    pub(super) menu_scroll: ScrollHandle,
    /// How wide the docked column was last drawn, sliding included; 0 while it is not docked.
    pub(super) dock_width: f32,
    /// Whose chat this is, while Gx Air shows it: the panel is then Gx Air's (`air.rs`).
    pub(super) air: Option<AirHead>,
}

impl NativeChatView {
    /// The app's say: whether this chat's panel is open, whether the header button serves this chat,
    /// and where that button is.
    ///
    /// CDXC:SessionDetails 2026-12-26 DECISION:
    /// User: "in flow mode when i go back to a session that has this overview open then it's closed always then reopens by itself. it should just stay open not keep closing when i swipe away from it". The panel followed the focused chat, so it shut when the user went to the chat beside it and slid open on the way back. A docked panel is now its chat's own and stands beside it in every pane, in Classic's splits too; the button still acts on the focused chat. Only the floating card, a window over the chat, belongs to the focused chat alone.
    pub(crate) fn set_session_details_wanted(
        &mut self,
        wanted: bool,
        served: bool,
        anchor: Option<Rc<Cell<Bounds<Pixels>>>>,
        cx: &mut Context<Self>,
    ) {
        let told = std::mem::replace(&mut self.session_details.told, true);
        if std::mem::replace(&mut self.session_details.served, served) != served {
            cx.notify();
        }
        if self.session_details.wanted == wanted {
            return;
        }
        self.session_details.wanted = wanted;
        // Both rings open it at the Context card (the decision at `TABS` in gx-chat-core
        // `session_details/document.rs`). A chat made with its panel open was not asked anything.
        if wanted {
            if told {
                self.session_details.to_card.get_or_insert("context");
            }
        } else {
            self.stop_session_details_jump();
            self.session_details.flash.set(None);
        }
        if anchor.is_some() {
            self.session_details.anchor = anchor;
        }
        cx.notify();
    }

    /// This chat's panel is open.
    pub(crate) fn session_details_wanted(&self) -> bool {
        self.session_details.wanted
    }

    /// The panel applies to this chat (the extension is on and the chat knows its agent).
    pub(crate) fn session_details_available(&self) -> bool {
        self.snapshot["sessionDetails"]["enabled"] == true
    }

    /// The chat is made and the core has not said anything about it yet.
    pub(super) fn awaits_first_document(&self) -> bool {
        self.snapshot.get("sessionDetails").is_none()
    }

    /// This chat's context use as "250k / 1m" (used tokens and window, from the same
    /// `contextMeter` the ring and the Context card read), the used tokens alone when the agent
    /// reports no window, or nothing before any are reported.
    ///
    /// CDXC:SessionDetails 2026-11-27 DECISION:
    /// User: "we have this twice btw, we have it in the chat box also, which i think we need to remove the circle from the chat box for desktop". The chat box's ring is gone on the computer, so the tokens its hover showed (CDXC:SessionChat 2026-11-27, "when i hover this please let's show the context like 250k/1m") move to the hover of the header's Session Details button, whose ring and percentage stay.
    pub(crate) fn context_tokens_label(&self) -> Option<String> {
        use ghostex_gx_chat_core::menus::context::usage::format_context_tokens;
        let context = &self.snapshot["contextMeter"];
        let number = |key: &str| context[key].as_f64().filter(|value| value.is_finite());
        let used = number("usedTokens")?;
        Some(match number("windowSize").filter(|window| *window > 0.0) {
            Some(window) => format!(
                "{} / {}",
                format_context_tokens(Some(used)),
                format_context_tokens(Some(window))
            ),
            None => format!("{} used", format_context_tokens(Some(used))),
        })
    }

    /// The header ring's percentage and label, from this chat's context use.
    pub(crate) fn session_details_ring(&self) -> (Option<f64>, String) {
        let ring = &self.snapshot["sessionDetails"]["ring"];
        (
            ring["percent"].as_f64(),
            ring["label"].as_str().unwrap_or_default().to_string(),
        )
    }

    /// The panel can go beside this chat: it applies to it, and the chat is drawn in its pane with
    /// its composer (not a maximized composer or a hidden pane).
    fn session_details_placeable(&self) -> bool {
        self.session_details_available() && self.maximized_window.is_none() && !self.pane_hidden
    }

    /// A click on the Tasks pill: where the panel can go, the app shows this chat's panel, whose
    /// Tasks card lists the tasks, and the pill steps aside while it shows (CDXC:SessionDetails
    /// 2026-10-25 in gx-chat-core's extras/chat_pills.rs). False leaves the click to the pill's own
    /// menu.
    pub(super) fn show_session_details_for_tasks(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.session_details_placeable() || self.in_gx_air {
            return false;
        }
        self.host("showSessionDetails", json!({}), cx);
        true
    }

    /// A click on the Background pill: where the panel can go, it shows scrolled to its Background
    /// tasks card, unfolding Overview and the card if they were folded (CDXC:SessionDetails
    /// 2026-11-22 in gx-chat-core's extras/chat_pills.rs). False leaves the click to the pill's
    /// own menu.
    pub(super) fn show_session_details_for_background(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.session_details_placeable() || self.in_gx_air {
            return false;
        }
        let details = &self.snapshot["sessionDetails"];
        let mut unfold = Vec::new();
        if let Some(area) = details["areas"]
            .as_array()
            .and_then(|areas| areas.iter().find(|area| area["id"] == "overview"))
            .filter(|area| area["collapsed"] == true)
        {
            unfold.push(area["toggle"].clone());
        }
        if details["sections"]
            .as_array()
            .and_then(|sections| sections.iter().find(|card| card["id"] == "background"))
            .is_some_and(|card| card["collapsed"] == true)
        {
            unfold.push(json!({"type": "sessionDetailsSection", "section": "background"}));
        }
        for action in unfold {
            self.invoke(action, cx);
        }
        self.stop_session_details_jump();
        self.session_details.flash.set(None);
        self.session_details.to_card = Some("background");
        if !self.session_details.wanted {
            self.host("showSessionDetails", json!({}), cx);
        }
        cx.notify();
        true
    }

    /// Ends a jump to a card: the reader scrolled or clicked in the panel, closed it, or it
    /// settled.
    pub(super) fn stop_session_details_jump(&mut self) {
        self.session_details.to_card = None;
        self.session_details.to_card_since = None;
        self.session_details.to_card_done.set(false);
    }

    /// Whether the card a jump keeps at the top may let go once it sits there: the jump is
    /// `JUMP_SETTLE` old, the panel's read has arrived and none of the panel's folds is moving.
    pub(super) fn session_details_jump_may_settle(&self) -> bool {
        self.session_details
            .to_card_since
            .is_some_and(|since| since.elapsed() >= JUMP_SETTLE)
            && self.snapshot["sessionDetails"]["loading"] != true
            && !self
                .disclosure_motion
                .borrow()
                .running_under(cards::CARD_KEY_PREFIX)
    }

    /// Scrolls the panel to the card a ring or a pill asked for, once it is drawn; the card keeps
    /// itself at the top while the panel fills in (`cards.rs`, `keep_card_at_top`).
    ///
    /// CDXC:SessionDetails 2026-12-05 WHY:
    /// The user clicked the Background pill and the panel opened "without highlighting the part that i care about". The one scroll from the estimated card heights was made on the panel's first frame, before its read arrived, and rows and cards above Background tasks (the Environment card's RAM row, Changes, Related, Connectors, Skills, Memory) appear after it, so the card was pushed down out of view. The first frame still scrolls by the estimate; then the card, where it is painted, moves the scroll to put itself at the top and asks for one more frame only while it is not there yet, until the read has arrived and the panel's folds have settled (`JUMP_SETTLE`, at most `JUMP_LIMIT`). Scrolling or clicking in the panel, or closing it, ends it.
    fn scroll_session_details_to_card(&mut self, scale: f32, cx: &mut Context<Self>) {
        let Some(card) = self.session_details.to_card else {
            return;
        };
        let Some(since) = self.session_details.to_card_since else {
            let offset = {
                let mut motions = self.disclosure_motion.borrow_mut();
                cards::card_offset(&self.snapshot["sessionDetails"], card, &mut |key, open| {
                    motions.open_factor(key, open)
                })
            };
            let Some(offset) = offset else {
                return;
            };
            let point = gpui::point(px(0.0), px(-offset * scale));
            self.session_details.scroll.set_offset(point);
            self.session_details.menu_scroll.set_offset(point);
            let since = web_time::Instant::now();
            self.session_details.to_card_since = Some(since);
            self.session_details.to_card_done.set(false);
            // The jump may end at these two moments even when nothing else draws the panel.
            cx.spawn(async move |this, cx| {
                for wait in [JUMP_SETTLE, JUMP_LIMIT - JUMP_SETTLE] {
                    cx.background_executor().timer(wait).await;
                    let active = this
                        .update(cx, |this, cx| {
                            let active = this.session_details.to_card_since == Some(since);
                            if active {
                                cx.notify();
                            }
                            active
                        })
                        .unwrap_or(false);
                    if !active {
                        break;
                    }
                }
            })
            .detach();
            return;
        };
        if self.session_details.to_card_done.get() || since.elapsed() >= JUMP_LIMIT {
            self.stop_session_details_jump();
        }
    }

    fn session_details_menu_open(&self, cx: &Context<Self>) -> bool {
        self.option_menu
            .as_ref()
            .is_some_and(|menu| menu.read(cx).pill() == Some(SESSION_DETAILS_TRIGGER))
    }

    /// Decides this frame's placement: docked, floating, or none, and keeps the core told.
    pub(super) fn sync_session_details(
        &mut self,
        p: &ChatAppearance,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // A docked column does not ask whether the pane is hidden: the frame that brings a chat back
        // can be drawn before the chat is told so, and it has to have the column already. Before
        // the core's first document its room is kept, so the transcript arrives at its width.
        let applies = self.session_details_available() || self.awaits_first_document();
        let wanted = self.session_details.wanted && applies;
        let pane = self.whole_pane_width();
        let way = self.glide.card_move();
        let fits = match self.session_details.air {
            Some(_) => pane >= (air::WIDTH + air::CHAT_MIN_WIDTH) * p.scale,
            None => super::coordinator_board::side_panel_fits(pane, p.scale),
        };
        // Docked, it stays while the chat box is maximized, as the board does (coordinator_board/dock.rs);
        // the floating card goes (`session_details_placeable`).
        let docked = wanted && fits;
        if self.session_details.docked != docked {
            self.session_details.docked = docked;
            // A jump's card settles again in the other scroll.
            self.session_details.to_card_done.set(false);
            // The transcript re-wraps at its new width.
            self.list.remeasure();
            // It comes or goes, and not because the user opened or closed it: no slide.
            if self.session_details.drawn_wanted == Some(self.session_details.wanted)
                && way.is_none()
            {
                self.session_details.motion.reset();
            }
        }
        self.session_details.drawn_wanted = Some(self.session_details.wanted);
        // CDXC:SessionDetails 2026-10-25 DECISION:
        // User: "please when showing the session details and hiding them let them slide in and out like we do for the sidepanel itself (this is only when the session details panel isn't floating)", and of the side panel: "doesn't resize chat until it settles". The docked column slides on the window panels' tween (panel_motion/tween.rs): its cards keep their width inside a clipping frame, fade in over the end of an opening and out over the start of a closing, and the transcript holds its text width until the slide settles (`hold_text_width_while_sliding`). A dock that comes or goes because the pane got wider or narrower, or a chat coming on screen, snaps, except in a card of Flow that moves to another width, where it goes along (`CardMove` in glide.rs, 2027-01-01); the floating card is unchanged.
        let refits = std::mem::replace(&mut self.session_details.fits, fits) != fits;
        if self.pane_hidden || refits && way.is_none() {
            self.session_details.motion.reset();
        }
        let width = self.session_details_width() * p.scale;
        let motion = &mut self.session_details.motion;
        let frame = match way {
            Some(way) => motion.carry(way.nth, way.done, docked, width),
            None => motion.sample(
                docked,
                width,
                0.0,
                cx.reduce_motion(),
                web_time::Instant::now(),
            ),
        };
        if frame.animating {
            window.request_animation_frame();
        }
        let floating = wanted
            && !docked
            // It opens once the card it hangs on is there.
            && way.is_none()
            && pane > 0.0
            && self.session_details.served
            && self.session_details_placeable();
        let menu_open = self.session_details_menu_open(cx);
        if floating && !menu_open && !self.session_details.opening {
            self.session_details.opening = true;
            cx.defer_in(window, |this, window, cx| {
                this.session_details.opening = false;
                this.open_session_details_menu(window, cx);
            });
        } else if !floating && menu_open {
            self.session_details.closing = true;
            self.close_pill_menu(cx);
        }
        let visible = docked || (floating && (menu_open || self.session_details.opening));
        // Gx Air's panel has none of the core's cards.
        let visible = visible && self.session_details.air.is_none();
        // CDXC:SessionDetails 2026-10-29 DECISION:
        // User: "please make expand/collapse here animate nicely like we did for other expand/collapse". Each card and the inner folds (Messages, all skills, finished tasks) ease like the chat's disclosures (`disclosure_motion.rs`), docked or floating. The panel opens still in the state it opens in, so the states the folds were last drawn in are forgotten once the panel is off screen and its slide has finished.
        if !visible && !frame.animating && std::mem::take(&mut self.session_details.drew) {
            self.disclosure_motion
                .borrow_mut()
                .forget("session-details:");
        }
        if visible != self.session_details.reported_visible {
            self.session_details.reported_visible = visible;
            self.invoke(
                json!({"type": "sessionDetailsVisible", "visible": visible}),
                cx,
            );
        }
    }

    fn session_details_width(&self) -> f32 {
        match self.session_details.air {
            Some(_) => air::WIDTH,
            None if self.session_details.docked || self.session_details.dock_width > 0.0 => {
                self.board_width()
            }
            None => PANEL_WIDTH,
        }
    }

    /// The header's button, which the floating card opens under.
    fn session_details_anchor(&self) -> Bounds<Pixels> {
        let pane = self.bounds.get();
        self.session_details
            .anchor
            .as_ref()
            .map(|anchor| anchor.get())
            .filter(|anchor| anchor.size.width > px(0.0))
            // No header (a chat drawn alone): the pane's own top-right corner.
            .unwrap_or_else(|| {
                Bounds::new(
                    gpui::point(pane.origin.x + pane.size.width - px(8.0), pane.origin.y),
                    gpui::size(px(0.0), px(0.0)),
                )
            })
    }

    /// The floating card, under the header's button and as wide as the docked column.
    fn open_session_details_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.session_details.wanted || self.session_details.docked {
            return;
        }
        let Some(height) = self.session_details_menu_height() else {
            return;
        };
        let anchor = self.session_details_anchor();
        self.menu_side = Some(super::option_menu::MenuSide::Right);
        self.show_chat_menu(
            vec![json!({"pillMenu": {"id": SESSION_DETAILS_MENU, "height": height}})],
            anchor,
            self.session_details_width(),
            window,
            cx,
        );
        if let Some(menu) = &self.option_menu {
            menu.update(cx, |menu, _| menu.set_pill(SESSION_DETAILS_TRIGGER));
        }
    }

    /// The × on the panel's Overview header: the panel goes, docked or floating, and stays off
    /// until the header's button opens it again (the app's `closeSessionDetails`).
    pub(super) fn close_session_details_from_x(&mut self, cx: &mut Context<Self>) {
        self.set_session_details_wanted(false, self.session_details.served, None, cx);
        self.host("closeSessionDetails", json!({}), cx);
    }

    /// The floating card went away. Closed by a click on the chat (or Escape), the panel is off
    /// until the button is pressed again (the app waits to see the chat is still shown,
    /// `SessionDetailsChoices::settle`); closed by this view, or because the chat left the
    /// screen, nothing changes.
    pub(super) fn session_details_menu_closed(&mut self, cx: &mut Context<Self>) {
        // Closed by this view because the panel docked: a jump carries on in the dock.
        if std::mem::take(&mut self.session_details.closing) {
            return;
        }
        // Otherwise the next open starts fresh: a ring asks for Context, the pill for Background.
        self.stop_session_details_jump();
        self.session_details.flash.set(None);
        if self.pane_hidden {
            return;
        }
        if self.session_details.wanted && !self.session_details.docked {
            self.session_details.wanted = false;
            self.host("sessionDetailsDismissed", json!({}), cx);
            cx.notify();
        }
    }

    /// The floating card's content height, capped at most of the pane; its body scrolls.
    pub(super) fn session_details_menu_height(&self) -> Option<f32> {
        if !self.session_details_available() {
            return None;
        }
        let scale = ChatAppearance::current(&self.snapshot).scale;
        let pane = f32::from(self.bounds.get().size.height) / scale;
        let content = match &self.session_details.air {
            Some(head) => self.air_details_height(head),
            None => {
                let mut motions = self.disclosure_motion.borrow_mut();
                let details = &self.snapshot["sessionDetails"];
                cards::panel_height(details, &mut |key, open| motions.open_factor(key, open))
            }
        };
        Some(content.min((pane - 56.0).max(200.0)))
    }

    /// The floating card's body, drawn with this view's listeners.
    pub(super) fn session_details_menu_body(
        &mut self,
        p: &ChatAppearance,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !self.session_details_available() {
            return None;
        }
        // The cards sit on the popup's menu tone, not on the chat: they take the light washes they
        // take over window glass, since the chat's own solid fill draws them as black slabs.
        let p = p.clone().on_window_glass(true);
        let body = self.session_details_body(&p, window, cx);
        Some(
            div()
                .id("chat-session-details-menu")
                .role(gpui::Role::Group)
                .aria_label("Session Details")
                .size_full()
                .min_h_0()
                .flex()
                .flex_col()
                .child(
                    div()
                        .id("chat-session-details-menu-cards")
                        .flex_1()
                        .min_h_0()
                        .overflow_y_scroll()
                        .track_scroll(&self.session_details.menu_scroll)
                        .on_scroll(cx.listener(|this, _, _, _| {
                            this.stop_session_details_jump();
                        }))
                        .on_any_mouse_down(cx.listener(|this, _, _, _| {
                            this.stop_session_details_jump();
                        }))
                        .child(body),
                )
                .into_any_element(),
        )
    }

    fn session_details_body(
        &mut self,
        p: &ChatAppearance,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if let Some(head) = self.session_details.air.clone() {
            return self.render_air_details(&head, p, cx);
        }
        self.scroll_session_details_to_card(p.scale, cx);
        self.session_details_cards(p, window, cx)
    }

    /// The docked column, or `None` while the panel is not docked.
    pub(super) fn render_session_details_dock(
        &mut self,
        p: &ChatAppearance,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        // A closing slide keeps drawing the column until its frame has shut.
        let frame = self.session_details.motion.frame();
        if !self.session_details.docked && frame.extent <= 0.0 {
            self.session_details.dock_width = 0.0;
            return None;
        }
        let s = p.scale;
        self.session_details.dock_width = if frame.animating {
            frame.extent.max(0.0)
        } else {
            self.session_details_width() * s
        };
        let column = div()
            .flex_shrink_0()
            .w(px(self.session_details_width() * s))
            .h_full()
            .min_h_0()
            .child(gpui::AnyView::from(self.session_details_dock_host.clone()))
            .into_any_element();
        Some(if frame.animating {
            let stands = self.glide.card_move().is_none();
            crate::app::panel_motion::clip_panel_horizontally(frame, stands, column)
                .into_any_element()
        } else {
            column
        })
    }

    fn render_session_details_dock_body(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let frame = self.session_details.motion.frame();
        if !self.session_details.docked && frame.extent <= 0.0 {
            return div().into_any_element();
        }
        let p = ChatAppearance::current(&self.snapshot).on_window_glass(
            crate::app::helpers::window_glass_active_for(self.main_window),
        );
        let s = p.scale;
        let body = self.session_details_body(&p, window, cx);
        div()
            .id("chat-session-details-dock")
            .role(gpui::Role::Group)
            .aria_label("Session Details")
            .size_full()
            .min_h_0()
            .flex()
            .flex_col()
            .border_l_1()
            .border_color(p.border)
            .when_some(crate::app::helpers::art_reading_wash(), |column, wash| {
                column.bg(wash)
            })
            .when(self.under_workarea_header, |column| {
                // The header floats over the pane's top: the column starts below it.
                column.pt(px(self.header_over_chat()))
            })
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .opacity(frame.opening_content_opacity() * frame.closing_content_opacity())
                    .child(
                        div()
                            .id("chat-session-details-dock-cards")
                            .flex_1()
                            .min_h_0()
                            .overflow_y_scroll()
                            .track_scroll(&self.session_details.scroll)
                            .on_scroll(cx.listener(|this, _, _, _| {
                                this.stop_session_details_jump();
                            }))
                            .on_any_mouse_down(cx.listener(|this, _, _, _| {
                                this.stop_session_details_jump();
                            }))
                            .child(div().p(px(10.0 * s)).child(body)),
                    ),
            )
            .into_any_element()
    }

    /// The pane measure the dock decision reads: the chat and the panel together.
    pub(super) fn session_details_pane_bounds(&self) -> Rc<Cell<Bounds<Pixels>>> {
        self.session_details.pane_bounds.clone()
    }

    /// Sends one of the panel's actions to the core.
    pub(super) fn session_details_action(&mut self, action: &Value, cx: &mut Context<Self>) {
        if action.is_object() {
            self.invoke(action.clone(), cx);
        }
    }
}
