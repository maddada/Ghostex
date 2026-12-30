//! Catch up (gx-chat-core `extras::inbox_catch_up`, the dock's `catchUpButton` and `catchUp`): the
//! ▶ button with its count in the Inbox bar, and the run it starts. The run draws as one panel of a fixed size centered over the window, inside it, over a
//! dimmed backdrop: the list of everything it goes through on the left (the current one marked,
//! the ones to come each a jump, the ones done ticked), the current item as a card beside it (look.rs), and a bar fixed at
//! the panel's bottom with every action (Later, Snooze, Dismiss; Seen, an ask's answers, Go to
//! the asks, Back to the chat), and the Live page window's controls in the header's right corner
//! (⋯ with Pop out, the Keep open pin, the size button (size.rs), ×). A Live page (a status or a ping that is a page) shows
//! as itself, grown out of its card, to read, scroll and answer there (catch_up_page.rs, one copy per host); anything else
//! (a to-do style status, an ask, a to-do, a decision, an approval) shows its floating card's content
//! in its card, its answers numbered right above the bar (answers.rs) and that
//! card's other buttons in the bar (dock_row_card.rs). 1 to 4 (the answers), ← (Later), → (Seen), O (Open link), R (Reply), D (For agents) and Z (Undo),
//! each rebindable in Settings > Hotkeys, Enter (Pop out) and Escape (close) work while it shows, and a click on the backdrop closes it unless the pin is
//! on (never the click that brings the window back from another app). Answering any
//! ask moves on by itself. The end card closes itself after `closeAfterMs`. The GPUI web build
//! compiles this file too.
//!
//! CDXC:Coordinators 2026-12-06 SEE-ALSO: the user's decisions live in
//! packages/gx-chat-core/src/extras/inbox_catch_up.rs (2026-12-08: centered, the page inside, the
//! next cards along the top); the phone draws the same run
//! (apps/mobile/app/src/chat/native/cards/InboxCatchUp.tsx).

use super::chat_text_look::{PROSE_LINE_HEIGHT, PROSE_SIZE};
use super::{
    appearance::{ChatAppearance, ChatFilledButton as _},
    state::NativeChatView,
    transcript::text,
};
use crate::app::hotkeys::gpui_configured_hotkey_label;
use crate::app::native_chat::cursor::ChatCursor as _;
use crate::app::window::page_controls::{
    ControlGlass, keep_open_button, scaled_control_button, size_button,
};
use ghostex_gx_chat_core::extras::page_menu::{FIND_HOTKEY, PageAction};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, StyledImage as _, div, img, px, relative, svg,
};
use gpui_component::tooltip::ManagedTooltipExt as _;
use serde_json::{Value, json};

pub(super) mod answers;
mod bar;
mod deck;
mod keys;
mod list;
pub(crate) mod look;
pub(crate) mod low_room;
pub(crate) mod seats;
mod size;

pub(super) use keys::CatchUpKeys;
pub(super) use look::CatchUpLook;
use look::{CardDeck, PageCard};

/// The panel's largest size while it is centered, the same for every step.
const PAGE_PANEL_MAX_WIDTH: f32 = 1180.0;
const PAGE_PANEL_MAX_HEIGHT: f32 = 1040.0;
/// How far the centered panel stays from the window's edges.
const WINDOW_MARGIN: f32 = 28.0;
/// The widest a card's text and answers run.
const COLUMN_WIDTH: f32 = 588.0;
/// The bar's buttons.
const BUTTON_HEIGHT: f32 = 34.0;
const BUTTON_RADIUS: f32 = 9.0;
/// The header's height.
const HEADER_HEIGHT: f32 = 52.0;
/// The narrowest panel that still shows the list.
const LIST_SHOWN_FROM: f32 = 760.0;
const PLAY_ICON: &str = "titlebar/player-play.svg";
/// The header's ⋯ button, as the chat's menu toggle knows it (menu_toggle.rs).
const MORE_TRIGGER: &str = "inbox-catch-up-more";
/// The ⋯ menu's Pop out row: the chat view opens the page itself (state.rs `invoke`).
pub(super) const POP_OUT: &str = "inboxCatchUpPopOut";
/// The same menu's Find in page row, while a page shows.
pub(super) const FIND: &str = "inboxCatchUpFind";

/// The Live page's own background (`--gx-backdrop-top`, window/visual_page_modal/glass.rs), which
/// the whole Catch up card paints.
#[cfg(not(ghostex_web))]
use crate::app::window::visual_page_modal::{PAGE_TOP_DARK, PAGE_TOP_LIGHT};
#[cfg(ghostex_web)]
const PAGE_TOP_DARK: u32 = 0x131313;
#[cfg(ghostex_web)]
const PAGE_TOP_LIGHT: u32 = 0xf0f0f0;

/// CDXC:Coordinators 2026-12-24 DECISION:
/// User: "pls for this hope we can make it have same bg as live pages that we do now (blurred a more fitting of the theme) ... same goes for the live page that are embedded in this catch up window they have default bg instead of the nicer one". The window, its cards and the page inside all show one picture, the one a Live page window has (`LivePageGlass`, look.rs), so they still read as one surface, as the user asked on 2026-12-09 ("the bg for it is different from the live page bg which isn't good pls fix that too"). This flat colour, the page's own top colour, is what all of them take only while the theme has no picture; it supersedes the 2026-12-09 rule that every card paints it.
pub(crate) fn page_background(light: bool) -> gpui::Hsla {
    gpui::rgb(if light { PAGE_TOP_LIGHT } else { PAGE_TOP_DARK }).into()
}

/// The line at the top of a page's card: what it is and when, who sent it, then why it came.
fn page_head(
    meta: String,
    sender: Option<AnyElement>,
    why: Option<AnyElement>,
    p: &ChatAppearance,
) -> AnyElement {
    div()
        .flex_1()
        .min_w_0()
        .flex()
        .items_center()
        .gap(px(12.0 * p.scale))
        .child(
            div()
                .flex_shrink_0()
                .max_w(gpui::relative(0.5))
                .truncate()
                .text_color(p.card_muted)
                .child(meta),
        )
        .children(sender.map(|sender| {
            div()
                .flex_shrink_0()
                .max_w(gpui::relative(0.4))
                .child(sender)
        }))
        .child(div().flex_1().min_w_0().children(why))
        .into_any_element()
}

/// The run open in `snapshot`, or `Null`. A notice on its own card (`solo`) is notice_card.rs's.
fn open_run(snapshot: &Value) -> &Value {
    static NOTHING: Value = Value::Null;
    match &snapshot["workDock"]["catchUp"] {
        value if value["solo"] == true => &NOTHING,
        value => value,
    }
}

impl NativeChatView {
    /// The open run, or `Null`.
    pub(super) fn inbox_catch_up(&self) -> &Value {
        open_run(&self.snapshot)
    }

    /// The Inbox bar's Catch up button: ▶ and how many things it goes through ("▶ 4"), a quiet
    /// chip before ⋯, there whether the Inbox is open or folded (Q1146 A in gx-chat-core
    /// `inbox_catch_up`). Its hover line names what it goes through.
    pub(super) fn work_dock_catch_up_button(
        &self,
        value: &Value,
        pad: f32,
        p: &ChatAppearance,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let s = p.scale;
        let command = value["command"].clone();
        let hint = text(value, "hint");
        let count = value["count"].as_u64().unwrap_or(0);
        let hover_bg = p.foreground.opacity(if p.light { 0.075 } else { 0.105 });
        let active_bg = p.foreground.opacity(if p.light { 0.13 } else { 0.16 });
        div()
            .id("work-dock-catch-up")
            .role(gpui::Role::Button)
            .aria_label(format!("{}: {hint}", text(value, "label")))
            .flex_shrink_0()
            .flex()
            .items_center()
            .gap(px(4.0 * s))
            .px(px(pad * s))
            .py(px(2.0 * s))
            .rounded(px(6.0 * s))
            .border_1()
            .border_color(gpui::transparent_black())
            .text_color(p.foreground)
            .chat_cursor_pointer()
            .hover(move |style| style.bg(hover_bg))
            .active(move |style| style.bg(active_bg))
            .child(
                svg()
                    .path(PLAY_ICON)
                    .size(px(12.0 * s))
                    .flex_shrink_0()
                    .text_color(p.card_muted),
            )
            .when(count > 0, |button| {
                button.child(
                    div()
                        .font_features(gpui::FontFeatures(vec![("tnum".into(), 1)].into()))
                        .child(count.to_string()),
                )
            })
            .on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                this.invoke(command.clone(), cx);
            }))
            .with_tip(&format!("Catch up: {hint}, one at a time"))
            .into_any_element()
    }

    /// ▶ on the Finished header: the Catch up through what finished alone.
    pub(super) fn finished_catch_up_button(
        &self,
        value: &Value,
        p: &ChatAppearance,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let s = p.scale;
        let command = value["command"].clone();
        let label = text(value, "label");
        div()
            .id("work-dock-catch-up-finished")
            .role(gpui::Role::Button)
            .aria_label(label.clone())
            .flex_shrink_0()
            .size(px(22.0 * s))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(6.0 * s))
            .chat_cursor_pointer()
            .hover(|style| style.bg(p.foreground.opacity(0.08)))
            .child(
                svg()
                    .path(PLAY_ICON)
                    .size(px(12.0 * s))
                    .text_color(p.card_muted),
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                this.invoke(command.clone(), cx);
            }))
            .with_tip(&label)
            .into_any_element()
    }

    /// The Live page the run shows now: the status's page, or the ask's when the ask is a page;
    /// empty for anything else.
    fn catch_up_page_url(value: &Value) -> String {
        match text(value, "phase").as_str() {
            "status" => text(&value["card"]["open"]["page"], "url"),
            "ask" => text(&value["ask"]["open"]["page"], "url"),
            _ => String::new(),
        }
    }

    /// Lets a run that just opened know that this chat says when a page was sent from its card, so
    /// a page that leaves the Inbox without that was answered somewhere else, and stays on screen
    /// (packages/gx-chat-core/src/extras/inbox_catch_up/arrivals.rs). The web page can't tell yet.
    fn tell_catch_up_of_pages(&mut self, open: bool, cx: &mut Context<Self>) {
        let told = std::mem::replace(&mut self.board.catch_up_told, open);
        if open && !told && cfg!(not(ghostex_web)) {
            cx.spawn(async move |this, cx| {
                let _ = this.update(cx, |this, cx| {
                    this.invoke(json!({"type": "inboxCatchUp", "op": "hearsPages"}), cx);
                });
            })
            .detach();
        }
    }

    /// After each new document: take down a page the run no longer shows, open an ask that is not
    /// a page in its panel once, and close the end card once it has shown for its `closeAfterMs`.
    pub(super) fn sync_inbox_catch_up(&mut self, cx: &mut Context<Self>) {
        let value = self.inbox_catch_up().clone();
        let phase = text(&value, "phase");
        if !value.is_object() {
            self.drop_catch_up_page(cx);
        } else if Self::catch_up_page_url(&value).is_empty() {
            self.hide_catch_up_page(cx);
        }
        self.tell_catch_up_of_pages(value.is_object(), cx);
        // The end closes by itself after a while.
        // One that offers what finished stays until the reader picks.
        let by_itself = (phase == "end")
            .then(|| value["end"]["closeAfterMs"].as_u64())
            .flatten()
            .map(|after| (after, value["end"]["back"]["command"].clone()));
        if by_itself.is_none() {
            self.board.catch_up_closing = None;
        }
        if phase != "ask" {
            if !value.is_object() {
                self.board.catch_up_seq = None;
                self.board.catch_up_snooze = None;
            }
        } else {
            let ask = &value["ask"];
            let seq = text(ask, "seq");
            if self.board.catch_up_seq.as_deref() != Some(seq.as_str()) {
                self.board.catch_up_seq = Some(seq);
                let key = text(ask, "key");
                self.board.catch_up_snooze = None;
                // Noted on the next turn of the loop: this runs while a document is taken in. Every
                // ask shows inside the card now (Q1008 B); Pop out opens one in its panel.
                cx.spawn(async move |this, cx| {
                    let _ = this.update(cx, |this, cx| {
                        this.invoke(
                            json!({"type": "inboxCatchUp", "op": "opened", "key": key}),
                            cx,
                        );
                    });
                })
                .detach();
            }
        }
        if let Some((wait, command)) = by_itself
            && self.board.catch_up_closing.is_none()
        {
            let timer = cx
                .background_executor()
                .timer(std::time::Duration::from_millis(wait));
            // An Undo leaves the end, which drops this.
            self.board.catch_up_closing = Some(cx.spawn(async move |this, cx| {
                timer.await;
                let _ = this.update(cx, |this, cx| {
                    if text(this.inbox_catch_up(), "phase") == phase {
                        this.invoke(command, cx);
                    }
                });
            }));
        }
    }

    /// Catch up's keys while its centered card shows, each as Settings > Hotkeys binds it (Catch
    /// up: Later ←, Seen →, Open Link O, Reply R, For agents D, Undo Z; an ask's Snooze is the Inbox's
    /// S), then Enter pops the page out and Escape closes. Answers whether it took the key.
    pub(super) fn inbox_catch_up_key_down(
        &mut self,
        event: &gpui::KeyDownEvent,
        window: &mut gpui::Window,
        cx: &mut Context<Self>,
    ) -> bool {
        use super::keyboard::matches_configured_inbox_hotkey as bound;
        let value = self.inbox_catch_up().clone();
        let phase = text(&value, "phase");
        if !matches!(phase.as_str(), "status" | "pause" | "end" | "ask") {
            return false;
        }
        let keys = &event.keystroke;
        let card = &value["card"];
        let ask = &value["ask"];
        // The row whose link and Reply the bar shows, and whose text for agents the ⋯ menu does.
        let row = match phase.as_str() {
            "status" => Some(&card["row"]),
            "ask" => Some(&ask["row"]),
            _ => None,
        };
        let pressed = [
            "catchUpLater",
            "catchUpRead",
            "catchUpOpenLink",
            "catchUpReply",
            "catchUpDetails",
            "catchUpUndo",
            "inboxSnooze",
            "inboxOpenChat",
            "catchUpAnswer1",
            "catchUpAnswer2",
            "catchUpAnswer3",
            "catchUpAnswer4",
        ]
        .into_iter()
        .find(|id| bound(id, keys));
        let command = match (phase.as_str(), pressed) {
            // The bar's last seat, which goes on and never approves or answers.
            ("status" | "ask" | "pause", Some("catchUpRead")) => {
                value["seats"]["next"]["command"].clone()
            }
            ("status", Some("catchUpLater")) => card["later"].clone(),
            (_, Some("catchUpUndo")) => value["undo"]["command"].clone(),
            ("ask", Some("catchUpLater")) => ask["later"]["command"].clone(),
            ("status", Some("inboxSnooze")) if card["snooze"].is_array() => {
                self.board.catch_up_snooze = Some(text(card, "key"));
                cx.notify();
                return true;
            }
            ("ask", Some("inboxSnooze")) if ask["snooze"].is_array() && ask["gone"].is_null() => {
                self.board.catch_up_snooze = Some(text(ask, "key"));
                cx.notify();
                return true;
            }
            (_, Some(answer)) if answer.starts_with("catchUpAnswer") => {
                let Some(answer) = answers::by_hotkey(&answers::of(&value), answer) else {
                    return true;
                };
                // Held down, the key would answer every ask that slides in.
                if event.is_held || !self.look().settled() {
                    return true;
                }
                if answer["comment"].is_object() {
                    let row = json!({ "reply": answer["comment"] });
                    return self.reply_to_row_from_key(&row, window, cx);
                }
                answer["command"].clone()
            }
            ("status" | "ask", Some("catchUpOpenLink")) => {
                match row.and_then(super::dock_ask_modal::row_link_command) {
                    Some(command) => command,
                    // A page status has no row: its link is its page, as Pop out opens it.
                    None if phase == "status" && card["open"].is_object() => {
                        self.catch_up_pop_out(cx);
                        return true;
                    }
                    None => return true,
                }
            }
            ("status" | "ask", Some("inboxOpenChat")) => {
                // A page status has no row: its card names the sender itself.
                let row = row.cloned().unwrap_or_else(|| card.clone());
                self.open_sender_chat(&row, false, window, cx);
                return true;
            }
            ("status" | "ask", Some("catchUpReply")) => {
                // A Live page under Finished has no row here: its reply is the card's own.
                let row = match phase.as_str() {
                    "status" => json!({ "reply": card["reply"] }),
                    _ => row.cloned().unwrap_or_default(),
                };
                if !Self::row_reply_key_open(&row) {
                    return true;
                }
                if self.snapshot["inboxReplyInChat"] == true && row["reply"]["sendOnly"] != true {
                    self.invoke(value["close"].clone(), cx);
                }
                return self.reply_to_row_from_key(&row, window, cx);
            }
            ("status" | "ask", Some("catchUpDetails")) => {
                let row = row.cloned().unwrap_or_default();
                if text(&row, "detailsBody").is_empty() {
                    return true;
                }
                self.toggle_for_agents(&text(&row, "key"), cx);
                return true;
            }
            _ => Value::Null,
        };
        if !command.is_null() {
            self.invoke(command, cx);
            return true;
        }
        // With nothing to do on this card (Z once everything went out), it is Catch up's all the
        // same: typed into the chat box behind, it would leave Catch up without its keys.
        if pressed.is_some() {
            return true;
        }
        if keys.modifiers.platform || keys.modifiers.control || keys.modifiers.alt {
            return false;
        }
        let command = match (phase.as_str(), keys.key.as_str()) {
            (_, "escape") => {
                self.close_catch_up_past_preview(cx);
                return true;
            }
            ("status" | "ask", "enter") => {
                self.catch_up_pop_out(cx);
                return true;
            }
            ("pause", "enter") => value["pause"]["go"]["command"].clone(),
            ("end", "enter") => match &value["end"]["next"] {
                next if next.is_object() => next["command"].clone(),
                _ => value["end"]["back"]["command"].clone(),
            },
            _ => Value::Null,
        };
        if command.is_null() {
            return false;
        }
        self.invoke(command, cx);
        true
    }

    /// Pop out (Enter, or the ⋯ menu's row): the status's page in its own window, an ask's page
    /// in its own window or any other ask in the Inbox's ask panel.
    pub(super) fn catch_up_pop_out(&mut self, cx: &mut Context<Self>) {
        let value = self.inbox_catch_up().clone();
        match text(&value, "phase").as_str() {
            // A to-do style status pops out as its floating card.
            "status" if value["card"]["note"] == true => {
                self.open_dock_ask_modal_cx(&text(&value["card"]["row"], "key"), cx)
            }
            "status" => self.open_catch_up_page(&value["card"], cx),
            "ask" => self.open_catch_up_ask(&value["ask"], cx),
            _ => {}
        }
    }

    /// CDXC:Coordinators 2026-12-10 DECISION:
    /// User (W281, #1551): "add a pin icon at the top right of Catch up; remove the Pop out button from the bottom; show the Live page window's buttons at the top right of Catch up". The header's right corner wears the Live page window's round controls in its order (⋯, the Keep open pin, since 2026-12-28 the size button (size.rs), ×; window/visual_page_modal.rs `top_band`). Pop out moved from the bar into the ⋯ menu (Enter still pops out). The pin keeps the card open when the dimmed window around it is clicked. The page window's Hide has no place here: closing keeps everything in the Inbox, and ▶ starts again.
    fn catch_up_controls(
        &mut self,
        close: Value,
        p: &ChatAppearance,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let s = p.scale;
        let glass = ControlGlass::for_theme(p.light);
        let more_bounds = self.board.catch_up_more.clone();
        let measured = more_bounds.clone();
        let more = scaled_control_button(
            "inbox-catch-up-more",
            "titlebar/dots.svg",
            "More",
            glass,
            s,
        )
        .relative()
        .when(self.chat_menu_is_open(MORE_TRIGGER), |button| {
            button.bg(glass.fills.pressed)
        })
        .on_click(cx.listener(move |this, _, window, cx| {
            cx.stop_propagation();
            if this.chat_menu_toggled_shut(MORE_TRIGGER, cx) {
                return;
            }
            let mut rows = vec![json!({
                "label": "Pop out",
                "iconPath": "titlebar/external-link.svg",
                "description": "In its own window (\u{21b5})",
                "command": { "type": POP_OUT },
            })];
            if this.catch_up_page_on_screen(cx) {
                rows.push(json!({
                    "label": PageAction::Find.label(),
                    "iconPath": PageAction::Find.icon(),
                    "detail": gpui_configured_hotkey_label(FIND_HOTKEY),
                    "hotkeyAction": FIND_HOTKEY,
                    "command": { "type": FIND },
                }));
            }
            // A finished item's links and numbers, which its card leaves out.
            let row = &this.inbox_catch_up()["card"]["row"];
            if !text(row, "detailsBody").is_empty() {
                let key = text(row, "key");
                rows.push(json!({
                    "label": "For agents",
                    "iconPath": "titlebar/robot.svg",
                    "description": match bound_key("catchUpDetails").as_str() {
                        "" => "Links and numbers".to_string(),
                        bound => format!("Links and numbers ({})", crate::hotkey_label::key_cap_label(bound)),
                    },
                    "checked": this.board.catch_up_for_agents.as_deref() == Some(key.as_str()),
                    "command": { "type": super::work_cards::FOR_AGENTS, "key": key },
                }));
            }
            this.menu_side = Some(super::option_menu::MenuSide::Right);
            this.show_chat_menu(rows, more_bounds.get(), 240.0, window, cx);
        }))
        .child(
            gpui::canvas(move |bounds, _, _| measured.set(bounds), |_, _, _, _| {})
                .absolute()
                .inset(px(0.0)),
        );
        let pin = keep_open_button(
            "inbox-catch-up-keep-open",
            self.board.catch_up_keep_open,
            "Kept open: clicks around it don't close it",
            glass,
            s,
        )
        .on_click(cx.listener(|this, _, _, cx| {
            cx.stop_propagation();
            this.board.catch_up_keep_open = !this.board.catch_up_keep_open;
            cx.notify();
        }));
        let size = self.catch_up_size_button(glass, s, cx);
        let close = scaled_control_button(
            "inbox-catch-up-close",
            "titlebar/x.svg",
            "Close; the rest stays in your Inbox",
            glass,
            s,
        )
        .on_click(cx.listener(|this, _, _, cx| this.close_catch_up_past_preview(cx)));
        div()
            .flex_shrink_0()
            .flex()
            .items_center()
            .gap(px(6.0 * s))
            .child(more)
            .child(pin)
            .child(size)
            .child(close)
            .into_any_element()
    }

    /// Pop out: the page in its own window (the desktop's floating page window, a browser tab on
    /// the web), the way a page card opens it. `card` is the status card or the ask.
    fn open_catch_up_page(&mut self, card: &Value, cx: &mut Context<Self>) {
        let page = &card["open"]["page"];
        if let Some(url) = page["url"].as_str().filter(|url| !url.is_empty()) {
            self.open_page_card(
                url.to_string(),
                text(page, "title"),
                None,
                page["pageId"].as_str().map(str::to_string),
                cx,
            );
        } else if card["open"].is_object() {
            self.invoke(card["open"].clone(), cx);
        }
    }

    /// The run (Q1008 B): one card of a fixed size centered over the window or filling it (size.rs),
    /// the same for every step. The list of everything it goes through on the left (hidden when the window is
    /// narrow), the card itself on the right with its bar fixed at the bottom.
    pub(super) fn inbox_catch_up_overlay(
        &mut self,
        window_height: f32,
        p: &ChatAppearance,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let snapshot = self.snapshot.clone();
        let value = open_run(&snapshot);
        if !value.is_object() {
            self.drop_catch_up_page(cx);
            return None;
        }
        let s = p.scale;
        let phase = text(value, "phase");
        let page_url = Self::catch_up_page_url(value);
        if page_url.is_empty() {
            self.hide_catch_up_page(cx);
        }
        let window = self.drawn_window_size;
        let (window_width, window_height) = if window.width > px(0.0) {
            (f32::from(window.width), f32::from(window.height))
        } else {
            (f32::from(self.bounds.get().size.width), window_height)
        };
        let low = low_room::is_low(window_width / s, window_height / s);
        self.look_mut().low = low;
        let margin = if low {
            low_room::LOW_MARGIN
        } else {
            WINDOW_MARGIN
        } * s;
        let centered = gpui::size(
            px((window_width - 2.0 * margin)
                .min(PAGE_PANEL_MAX_WIDTH * s)
                .max(0.0)),
            px((window_height - 2.0 * margin)
                .min(PAGE_PANEL_MAX_HEIGHT * s)
                .max(0.0)),
        );
        let window = gpui::size(px(window_width), px(window_height));
        let panel_at = self.look_mut().size.place(window, centered);
        let (panel_width, panel_height) = (
            f32::from(panel_at.size.width),
            f32::from(panel_at.size.height),
        );
        let size = &self.look().size;
        // A list the panel has room for once it stands still is there from the start of its way.
        let show_list = f32::from(size.goes_to().size.width) >= LIST_SHOWN_FROM * s;
        let margin = margin * (1.0 - size.filled());
        let header_left = size.header_left(20.0 * s);
        // A page's own window lies over everything this one draws and would show a still picture
        // under a notice, so without a list the header has a page's.
        let notice_in_header = low || (!show_list && !page_url.is_empty());
        let radius = size.corners(14.0 * s);
        let close = value["close"].clone();
        let header = div()
            .relative()
            .w_full()
            .h(px(HEADER_HEIGHT * s))
            .flex_shrink_0()
            .child(crate::app::element::page_cover())
            .flex()
            .items_center()
            .gap(px(8.0 * s))
            .pr(px(12.0 * s))
            .child(Self::catch_up_size_band(
                div()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .flex()
                    .items_center()
                    .gap(px(8.0 * s))
                    .pl(px(header_left))
                    .child(
                        div()
                            .flex_shrink_0()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(p.foreground)
                            .child(text(value, "title")),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_color(p.card_muted)
                            .child(text(value, "counts")),
                    ),
                cx,
            ))
            .children(
                notice_in_header
                    .then(|| self.catch_up_low_notice(&value["done"], p, cx))
                    .into_iter()
                    .flatten(),
            )
            .child(self.catch_up_controls(close.clone(), p, cx));
        // A card that is not a page (a to-do style status, any ping that is not a page) draws its
        // floating card's parts: the content here, the foot's buttons in the bar.
        let row_card = match phase.as_str() {
            "status" if value["card"]["note"] == true => {
                let card = &value["card"];
                let from = joined([text(card, "from"), text(card, "place")]);
                Some((card["row"].clone(), from, text(card, "sent"), false, card))
            }
            "ask" if page_url.is_empty() => {
                let ask = &value["ask"];
                let row = ask["row"].clone();
                let age = text(&row, "age");
                // The numbered list above the bar is where its answers are, so not the bar too.
                Some((row, text(ask, "from"), age, !ask["answers"].is_array(), ask))
            }
            _ => None,
        };
        let shown = match phase.as_str() {
            "status" => format!("status:{}", text(&value["card"], "key")),
            "ask" => format!("ask:{}", text(&value["ask"], "key")),
            other => other.to_string(),
        };
        // Snooze's lengths left open are not there when the item comes back.
        if !self.look().shows(&shown) {
            self.board.catch_up_snooze = None;
        }
        self.note_catch_up_card(shown, !page_url.is_empty(), true, cx);
        let mut beside = Vec::new();
        let secret = row_card
            .as_ref()
            .filter(|(row, ..)| row["kind"] == "secret")
            .and_then(|(row, from, age, ..)| {
                let card = self.secret_request_row(row, p, cx)?;
                Some(catch_up_row_card(
                    row,
                    from,
                    age,
                    div().children(self.sender_line(row, p, cx)),
                    None,
                    vec![card],
                    p,
                ))
            });
        let body = if let Some(content) = secret {
            self.catch_up_deck_card(content, p, cx)
        } else if let Some((row, from, age, answers, item)) = row_card {
            let parts = self.dock_row_card_parts(
                &row,
                super::dock_row_card::RowCardLook {
                    in_catch_up: true,
                    answers,
                    reply: false,
                },
                p,
                cx,
            );
            let approval = self.catch_up_approval(&item["approval"], p, cx);
            let why = self.catch_up_why(&item["why"], false, p, cx);
            let notice = self.catch_up_gone_notice(&item["gone"], p, cx);
            let head = answers::approval_head(
                &item["approval"],
                super::dock_row_card::CATCH_UP_TITLE_SIZE,
                super::dock_row_card::CATCH_UP_TITLE_LINE,
                p,
            )
            .unwrap_or(parts.head);
            let content = catch_up_row_card(
                &row,
                &from,
                &age,
                (div().w_full().flex().flex_col().gap(px(8.0 * s)))
                    .children(notice.map(|notice| div().pb(px(4.0 * s)).child(notice)))
                    .child(head)
                    .children(self.sender_line(&row, p, cx)),
                parts.has_body.then_some(parts.column),
                approval.into_iter().chain(why).collect(),
                p,
            );
            // What no seat of the bar is for: its threads, and the answers no numbered list shows
            // (a pick of several, Open for a thread that waits).
            beside = parts.lead;
            beside.extend(parts.buttons);
            if beside.is_empty() && item["gone"].is_null() && answers && row["needs"] == true {
                beside.push(quiet_text(
                    "Press \u{21b5} to answer it in its own window",
                    p,
                ));
            }
            self.catch_up_deck_card(content, p, cx)
        } else {
            match phase.as_str() {
                "status" => self.catch_up_status_card(value, &page_url, show_list, p, cx),
                "ask" => self.catch_up_page_ask(value, &page_url, show_list, p, cx),
                "pause" => {
                    let pause = self.catch_up_pause(&value["pause"], p);
                    self.catch_up_deck_card(pause, p, cx)
                }
                _ => {
                    let end = self.catch_up_end(&value["end"], p);
                    self.catch_up_deck_card(end, p, cx)
                }
            }
        };
        let frosted = crate::app::helpers::window_art_active()
            && crate::app::helpers::window_glass_active_for(self.main_window);
        let list_share = self.look().list_share();
        let notice_at = match show_list {
            _ if notice_in_header => None,
            true if list_share > 0.0 => Some(NoticePlace::List),
            true => Some(NoticePlace::BesideBar),
            false => Some(NoticePlace::Card),
        };
        let notice = notice_at.and_then(|at| done_toast(&value["done"], at, p, frosted, cx));
        let (in_list, under_card) = match notice_at {
            Some(NoticePlace::List) => (notice, None),
            _ => (None, notice),
        };
        let list_width = if show_list { list::LIST_WIDTH * s } else { 0.0 };
        let room = panel_width - list_width;
        let height = panel_height - (HEADER_HEIGHT + bar::BAR_HEIGHT) * s;
        // Many answers scroll in their own room, so the text above keeps most of the card.
        let most = px(300.0 * s).min(px(height) * low_room::ANSWERS_SHARE);
        let around = gpui::size(px(room), px(height));
        let answers = self.catch_up_answers(&answers::of(value), around, most, p, cx);
        let bar = self.catch_up_bar(value, room, beside, p, cx);
        let card = div()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .flex()
            .flex_col()
            .child(body)
            // Under a page that has the list's room too, everything to press stays where it is on
            // the other cards.
            .child(
                div()
                    .relative()
                    .w_full()
                    .flex_shrink_0()
                    .flex()
                    .flex_col()
                    .pl(px(list_width * (1.0 - list_share)))
                    .children(answers)
                    .child(bar)
                    .children(under_card),
            );
        // A page that has the whole window slides the list away; every other card shows it.
        let list = (show_list && list_share > 0.0).then(|| {
            let slid = px(-list::LIST_WIDTH * s * (1.0 - list_share));
            div()
                .flex_shrink_0()
                .h_full()
                .ml(slid)
                .child(self.catch_up_list(value, in_list, !low, p, cx))
        });
        let panel = self
            .catch_up_backed(
                div()
                    .absolute()
                    .left(panel_at.origin.x)
                    .top(panel_at.origin.y)
                    .w(panel_at.size.width)
                    .h(panel_at.size.height),
                radius,
                p,
                1.0,
            )
            .id("inbox-catch-up")
            .border_1()
            .border_color(p.composer_border)
            .overflow_hidden()
            .shadow_lg()
            .text_size(px(PROSE_SIZE * s))
            .line_height(px(PROSE_LINE_HEIGHT * s))
            .occlude()
            .track_focus(&self.catch_up_focus(cx))
            .on_mouse_down(gpui::MouseButton::Left, cx.listener(Self::catch_up_pressed))
            .child(
                div()
                    .relative()
                    .size_full()
                    .flex()
                    .flex_col()
                    .child(header)
                    .child(div().flex_1().min_h_0().flex().children(list).child(card)),
            )
            .children(self.catch_up_pulse(false));
        // CDXC:Coordinators 2026-12-09 WHY:
        // Issue #1518: a web page beside the chat (the Issues column's Ongoing work list) is a
        // native view stacked above everything GPUI draws, so it hid the right side of the card and
        // its answer buttons. The card marks itself as covering pages (`page_cover`), which hides
        // them behind their picture while it shows. With no page of its own the whole backdrop
        // marks; with one, only the window margins, the header and the bar do, so the card's own
        // page (never overlapping those) is not hidden by its own card.
        let own_page = !page_url.is_empty();
        let margin_cover = |id: &'static str, strip: gpui::Div| {
            strip
                .id(id)
                .absolute()
                .child(crate::app::element::page_cover())
        };
        Some(
            gpui::deferred(
                gpui::anchored()
                    .position_mode(gpui::AnchoredPositionMode::Window)
                    .position(gpui::point(px(0.0), px(0.0)))
                    .child(
                        div()
                            .id("inbox-catch-up-backdrop")
                            .relative()
                            .w(px(window_width))
                            .h(px(window_height))
                            .map(|backdrop| {
                                if own_page {
                                    backdrop.children([
                                        margin_cover(
                                            "inbox-catch-up-cover-top",
                                            div().top_0().left_0().w_full().h(px(margin)),
                                        ),
                                        margin_cover(
                                            "inbox-catch-up-cover-bottom",
                                            div().bottom_0().left_0().w_full().h(px(margin)),
                                        ),
                                        margin_cover(
                                            "inbox-catch-up-cover-left",
                                            div().top_0().left_0().h_full().w(px(margin)),
                                        ),
                                        margin_cover(
                                            "inbox-catch-up-cover-right",
                                            div().top_0().right_0().h_full().w(px(margin)),
                                        ),
                                    ])
                                } else {
                                    backdrop.child(crate::app::element::page_cover())
                                }
                            })
                            .bg(gpui::black().opacity(if p.light { 0.22 } else { 0.45 }))
                            .occlude()
                            // CDXC:Coordinators 2026-12-10 WHY:
                            // Issue #1551: Catch up closed when the user came back from another
                            // app. The click that brings the window back (`first_mouse`) landed on
                            // this dimmed backdrop and closed the run. That click only activates
                            // the window now, and with the Keep open pin on no backdrop click
                            // closes it; the ×, Escape and finishing the run still do.
                            .on_mouse_down(
                                gpui::MouseButton::Left,
                                cx.listener(move |this, event: &gpui::MouseDownEvent, _, cx| {
                                    if event.first_mouse || this.board.catch_up_keep_open {
                                        return;
                                    }
                                    this.invoke(close.clone(), cx)
                                }),
                            )
                            .child(panel),
                    ),
            )
            .with_priority(2)
            .into_any_element(),
        )
    }

    /// Pop out for an ask: a page in its own window, any other ask in the Inbox's ask panel.
    fn open_catch_up_ask(&mut self, ask: &Value, cx: &mut Context<Self>) {
        let panel = text(ask, "panel");
        if panel.is_empty() {
            self.open_catch_up_page(ask, cx);
        } else {
            self.open_dock_ask_panel(&panel, cx);
        }
    }

    /// A status that is a page: who sent it, where it sits among that thread's and when, over the
    /// page itself.
    fn catch_up_status_card(
        &mut self,
        value: &Value,
        url: &str,
        has_list: bool,
        p: &ChatAppearance,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let card = value["card"].clone();
        let notice = self.catch_up_gone_notice(&card["gone"], p, cx);
        let why = self.catch_up_why(&card["why"], true, p, cx);
        let page = PageCard {
            url,
            page_id: text(&card, "pageId"),
            title: text(&card, "title"),
            head: Some(page_head(
                status_meta(&card),
                self.sender_line(&card, p, cx),
                why,
                p,
            )),
            notice,
            open: card,
        };
        let live =
            |chat: &mut Self, cx: &mut Context<Self>| chat.catch_up_page_element(url, p.light, cx);
        self.catch_up_page_card(page, live, has_list, p, cx)
    }

    /// The line over an item that is not open any more: its agent retired or replaced it while the
    /// run was on it (gx-chat-core `inbox_catch_up::gone_notice`), with Open newest when the newer
    /// copy is known, or it is a done one opened again (`looking`). It stays until the reader moves
    /// on.
    fn catch_up_gone_notice(
        &self,
        gone: &Value,
        p: &ChatAppearance,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !gone.is_object() {
            return None;
        }
        let s = p.scale;
        let newest = gone["newest"]["command"].clone();
        let line = crate::app::screenshot_mode::masked_string(text(gone, "line"));
        Some(
            div()
                .id("inbox-catch-up-gone")
                .with_tip(&line)
                .w_full()
                .flex()
                .items_center()
                .gap(px(10.0 * s))
                .px(px(10.0 * s))
                .py(px(6.0 * s))
                .rounded(px(8.0 * s))
                .border_1()
                .border_color(p.composer_border)
                .child(
                    div()
                        .flex_shrink_0()
                        .px(px(6.0 * s))
                        .rounded(px(4.0 * s))
                        .border_1()
                        .border_color(p.composer_border)
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(p.foreground)
                        .child(text(gone, "label")),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_color(p.card_muted)
                        .child(line),
                )
                .when(newest.is_object(), |row| {
                    row.child(
                        plain_button(
                            "inbox-catch-up-open-newest",
                            &text(&gone["newest"], "label"),
                            p.neutral_button_fills(),
                            p,
                        )
                        .with_tip("Open the newer version")
                        .on_click(
                            cx.listener(move |this, _, _, cx| this.invoke(newest.clone(), cx)),
                        ),
                    )
                })
                .into_any_element(),
        )
    }

    /// An ask that is a page: the page itself. Answering it there moves the run on by itself.
    fn catch_up_page_ask(
        &mut self,
        value: &Value,
        url: &str,
        has_list: bool,
        p: &ChatAppearance,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let ask = value["ask"].clone();
        let notice = self.catch_up_gone_notice(&ask["gone"], p, cx);
        let why = self.catch_up_why(&ask["why"], true, p, cx);
        let page = PageCard {
            url,
            page_id: text(&ask["open"]["page"], "pageId"),
            title: text(&ask, "title"),
            head: Some(page_head(
                joined([text(&ask, "from"), text(&ask["row"], "age")]),
                self.sender_line(&ask["row"], p, cx),
                why,
                p,
            )),
            notice,
            open: ask,
        };
        let live =
            |chat: &mut Self, cx: &mut Context<Self>| chat.catch_up_page_element(url, p.light, cx);
        self.catch_up_page_card(page, live, has_list, p, cx)
    }

    /// The end of the list with things still waiting above: what was done and what waits. Start from
    /// the top and Stop here are in the bar.
    fn catch_up_pause(&self, pause: &Value, p: &ChatAppearance) -> AnyElement {
        centered(
            done_column(&text(pause, "title"), &pause["chips"], p)
                .child(div().text_color(p.prose).child(text(pause, "line"))),
        )
    }

    /// The end: what was read, answered and kept, the kept ones listed; Back to the chat is in
    /// the bar.
    fn catch_up_end(&self, end: &Value, p: &ChatAppearance) -> AnyElement {
        let s = p.scale;
        let kept: Vec<Value> = end["kept"].as_array().cloned().unwrap_or_default();
        let note = text(end, "note");
        centered(
            done_column(&text(end, "title"), &end["chips"], p)
                .when(!kept.is_empty(), |column| {
                    column.child(
                        div()
                            .w_full()
                            .flex()
                            .flex_col()
                            .rounded(px(8.0 * s))
                            .border_1()
                            .border_color(p.composer_border)
                            .children(kept.iter().enumerate().map(|(index, row)| {
                                let asks = json!({ "kind": row["askKind"] });
                                let (icon, color) = if row["kind"] == "status" {
                                    ("titlebar/file.svg", p.card_muted)
                                } else if super::work_cards::asks_permission(&asks) {
                                    super::work_cards::row_mark(&asks, p)
                                } else {
                                    (
                                        "titlebar/help-circle.svg",
                                        gpui::rgb(
                                            crate::app::native_sidebar::status::QUESTION_COLOR,
                                        )
                                        .into(),
                                    )
                                };
                                div()
                                    .w_full()
                                    .flex()
                                    .items_center()
                                    .gap(px(10.0 * s))
                                    .px(px(12.0 * s))
                                    .py(px(8.0 * s))
                                    .when(index > 0, |row| {
                                        row.border_t_1().border_color(p.composer_border)
                                    })
                                    .child(
                                        svg()
                                            .path(icon)
                                            .flex_shrink_0()
                                            .size(px(13.0 * s))
                                            .text_color(color),
                                    )
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .truncate()
                                            .text_color(p.foreground)
                                            .child(text(row, "title")),
                                    )
                                    .child(
                                        div()
                                            .flex_shrink_0()
                                            .text_color(p.card_muted)
                                            .child(text(row, "age")),
                                    )
                            })),
                    )
                })
                .when(!note.is_empty(), |column| {
                    column.child(div().text_color(p.prose).child(note))
                })
                .when(end["next"].is_object(), |column| {
                    let line = text(&end["next"], "line");
                    column.child(div().text_color(p.foreground).child(line))
                }),
        )
    }
}

/// The check mark, the title and the count chips of the pause and the end.
fn done_column(title: &str, chips: &Value, p: &ChatAppearance) -> gpui::Div {
    let s = p.scale;
    div()
        .w_full()
        .flex()
        .flex_col()
        .items_center()
        .gap(px(12.0 * s))
        .px(px(18.0 * s))
        .py(px(22.0 * s))
        .child(
            div()
                .size(px(44.0 * s))
                .rounded_full()
                .flex()
                .items_center()
                .justify_center()
                .bg(p.foreground.opacity(0.06))
                .child(
                    svg()
                        .path("titlebar/circle-check.svg")
                        .size(px(20.0 * s))
                        .text_color(p.foreground),
                ),
        )
        .child(
            div()
                .text_size(px(18.0 * s))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(p.foreground)
                .child(title.to_string()),
        )
        .child(
            div()
                .flex()
                .flex_wrap()
                .justify_center()
                .gap(px(6.0 * s))
                .children(chips.as_array().into_iter().flatten().map(|chip| {
                    div()
                        .px(px(8.0 * s))
                        .py(px(3.0 * s))
                        .rounded(px(6.0 * s))
                        .bg(p.foreground.opacity(0.06))
                        .flex()
                        .gap(px(4.0 * s))
                        .child(
                            div()
                                .text_color(p.foreground)
                                .child(chip["count"].to_string()),
                        )
                        .child(div().text_color(p.card_muted).child(text(chip, "label")))
                })),
        )
}

impl NativeChatView {
    /// What the last step did and its Undo, on the header's line: a low window has no room for the
    /// notice over the bar. Where the line gets narrow, only the words give way.
    fn catch_up_low_notice(
        &self,
        done: &Value,
        p: &ChatAppearance,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        if !done.is_object() {
            return Vec::new();
        }
        let s = p.scale;
        let undo = done["undo"].is_object().then(|| {
            let command = done["undo"].clone();
            let key = Some(bound_key("catchUpUndo")).filter(|key| !key.is_empty());
            let ring = undo_clock(done).map(|clock| clock.ring(p.border, p.muted));
            plain_button_after("inbox-catch-up-undo", ring, "Undo", quiet_fills(p), p)
                .flex_shrink_0()
                .children(key.map(|key| key_cap(&key, p)))
                .on_click(cx.listener(move |this, _, _, cx| this.invoke(command.clone(), cx)))
                .into_any_element()
        });
        let what = ghostex_i18n::tr_sent(&text(done, "what")).to_string();
        let what = crate::app::screenshot_mode::masked_string(what);
        let what = div()
            .min_w_0()
            .max_w(px(190.0 * s))
            .truncate()
            .text_color(p.card_muted)
            .child(what)
            .into_any_element();
        std::iter::once(what).chain(undo).collect()
    }
}

/// The time the last step's Undo has, when it runs out.
fn undo_clock(done: &Value) -> Option<crate::app::window::toast::UndoClock> {
    let left = done["undoUntilMs"].as_i64()? - crate::app::gx_chat::now_millis() as i64;
    let millis = |ms: i64| std::time::Duration::from_millis(ms.max(0) as u64);
    Some(crate::app::window::toast::UndoClock::running(
        millis(done["undoWaitMs"].as_i64()?),
        millis(left),
    ))
}

/// Where the last step and its Undo stand, when the header does not have them
/// (`catch_up_low_notice`).
#[derive(Clone, Copy, PartialEq, Eq)]
enum NoticePlace {
    /// At the bottom of the list, over its rows.
    List,
    /// Where the list would be, on the bar's line: a page has the list's room.
    BesideBar,
    /// Over the bottom left of the card, without a list and only while it can be taken back.
    Card,
}

/// What the last step did, as the app's toasts look, with Undo (Z) while it can be taken back: the
/// last child of the list, or of what is under the card.
fn done_toast(
    done: &Value,
    place: NoticePlace,
    p: &ChatAppearance,
    frosted: bool,
    cx: &mut Context<NativeChatView>,
) -> Option<AnyElement> {
    use crate::app::window::toast::{StandingUndo, standing_toast, standing_toast_corner};
    let s = p.scale;
    if !done.is_object() || (place == NoticePlace::Card && !done["undo"].is_object()) {
        return None;
    }
    let undo = done["undo"].is_object().then(|| {
        let command = done["undo"].clone();
        let key = Some(bound_key("catchUpUndo")).filter(|key| !key.is_empty());
        let press = cx.listener(move |this, _: &(), _, cx| this.invoke(command.clone(), cx));
        StandingUndo {
            key: key.map(|key| key_cap(&key, p)),
            clock: undo_clock(done),
            press: Box::new(move |window, cx| press(&(), window, cx)),
        }
    });
    let title = match place {
        // As low as the bar's line.
        NoticePlace::BesideBar => String::new(),
        _ => text(done, "title"),
    };
    let what = text(done, "what");
    let toast = standing_toast("inbox-catch-up-undo", &what, &title, undo, frosted);
    let (left, right) = (list::ROWS_LEFT * s, list::ROWS_RIGHT * s);
    Some(match place {
        NoticePlace::BesideBar => div()
            .absolute()
            .left_0()
            .bottom(px(bar::BAR_FOOT * s))
            .w(px(list::LIST_WIDTH * s))
            .h(px(BUTTON_HEIGHT * s))
            .flex()
            .items_center()
            .pl(px(left))
            .pr(px(right))
            .child(toast)
            .into_any_element(),
        NoticePlace::Card => div()
            .absolute()
            .left_0()
            .bottom(relative(1.0))
            .w_full()
            .child(middle_column(s).pb(px(8.0 * s)).child(toast))
            .into_any_element(),
        NoticePlace::List => standing_toast_corner(left, right, list::NOTICE_FOOT * s, toast),
    })
}

/// A status card's line: who finished it, its place among that thread's, when sent.
fn status_meta(card: &Value) -> String {
    joined([text(card, "from"), text(card, "place"), text(card, "sent")])
}

fn joined<const N: usize>(parts: [String; N]) -> String {
    parts
        .into_iter()
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" \u{b7} ")
}

/// The text of a card that is not a page: its mark, how it stands and who sent it on one line with
/// when at its end, its title and text (dock_row_card.rs), what an approval asks, and what the user
/// had asked for.
///
/// CDXC:Coordinators 2026-12-23 DECISION:
/// User, on the Catch up page, picked "List and card": the text in the middle and the answers right
/// above the bar, instead of the text along the top left edge and the answers in the bar's corner.
fn catch_up_row_card(
    row: &Value,
    from: &str,
    age: &str,
    head: gpui::Div,
    column: Option<gpui::Div>,
    under: Vec<AnyElement>,
    p: &ChatAppearance,
) -> AnyElement {
    let s = p.scale;
    let (icon, color) = super::work_cards::dock_row_mark(row, p);
    let availability = text(row, "availability");
    div()
        .w_full()
        .px(px(26.0 * s))
        .pt(px(20.0 * s))
        .pb(px(24.0 * s))
        .flex()
        .flex_col()
        .gap(px(8.0 * s))
        .text_color(p.primary)
        .child(
            div()
                .w_full()
                .flex()
                .items_center()
                .gap(px(10.0 * s))
                .pb(px(4.0 * s))
                .text_color(p.card_muted)
                .child(
                    svg()
                        .path(icon)
                        .flex_shrink_0()
                        .size(px(14.0 * s))
                        .text_color(color),
                )
                .children(super::row_rest::rating_mark(
                    "catch-up-rating",
                    row,
                    px(PROSE_SIZE * s),
                    p.foreground,
                    p.card_muted,
                    p.light,
                ))
                .when(!availability.is_empty(), |line| {
                    line.child(NativeChatView::status_availability_badge(&availability, p))
                })
                .child(
                    (div().flex_1().min_w_0().truncate())
                        .child(super::row_rest::without_rating(row, from).to_string()),
                )
                .when(!age.is_empty(), |line| {
                    line.child(div().flex_shrink_0().child(age.to_string()))
                }),
        )
        .child(head)
        .children(column)
        .children(under)
        .into_any_element()
}

/// The column the answers stand in, as wide as the card above them.
fn middle_column(s: f32) -> gpui::Div {
    div()
        .w_full()
        .max_w(px((COLUMN_WIDTH + 100.0) * s))
        .mx_auto()
        .px(px(24.0 * s))
}

impl NativeChatView {
    /// "You asked for this" and the words: a quiet box under a card's text, one cut line over a page
    /// (`one_line`), whole in its tooltip. A picture among the words is a pill (request_words.rs).
    fn catch_up_why(
        &self,
        why: &Value,
        one_line: bool,
        p: &ChatAppearance,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let s = p.scale;
        let words = crate::app::screenshot_mode::masked_string(text(why, "text"));
        if words.is_empty() {
            return None;
        }
        let label = text(why, "label");
        let pieces = &why["pieces"];
        let icon = svg()
            .path("titlebar/message.svg")
            .flex_shrink_0()
            .size(px(13.0 * s))
            .text_color(p.card_muted);
        Some(if one_line {
            div()
                .id("inbox-catch-up-why")
                .w_full()
                .flex()
                .items_center()
                .gap(px(8.0 * s))
                .child(icon)
                .child(div().flex_shrink_0().text_color(p.card_muted).child(label))
                .map(|row| {
                    if pieces.is_array() {
                        row.child(div().flex_1().min_w_0().flex().text_color(p.prose).child(
                            self.request_line(
                                "inbox-catch-up-why",
                                pieces,
                                &words,
                                PROSE_SIZE,
                                p,
                                cx,
                            ),
                        ))
                    } else {
                        row.with_tip(&words).child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_color(p.prose)
                                .child(words),
                        )
                    }
                })
                .into_any_element()
        } else {
            div()
                .id("inbox-catch-up-why")
                .w_full()
                .mt(px(8.0 * s))
                .flex()
                .items_start()
                .gap(px(10.0 * s))
                .px(px(12.0 * s))
                .py(px(10.0 * s))
                .rounded(px(8.0 * s))
                .bg(p.foreground.opacity(0.04))
                .child(div().pt(px(3.0 * s)).child(icon))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(
                            div()
                                .text_size(px(11.5 * s))
                                .line_height(px(17.0 * s))
                                .text_color(p.card_muted)
                                .child(label),
                        )
                        .child(if pieces.is_array() {
                            // Pills can't be cut with an ellipsis, so these words show whole.
                            div().text_color(p.prose).child(self.request_words(
                                "inbox-catch-up-why",
                                pieces,
                                PROSE_SIZE,
                                false,
                                p,
                                cx,
                            ))
                        } else {
                            div().text_color(p.prose).line_clamp(4).child(words)
                        }),
                )
                .into_any_element()
        })
    }
}

/// The pause and the end, in the middle of their card.
fn centered(column: gpui::Div) -> AnyElement {
    div()
        .w_full()
        .flex()
        .justify_center()
        .py(px(12.0))
        .child(column)
        .into_any_element()
}

/// A bar button with no key: Snooze, Dismiss, an answer, a Snooze length.
fn plain_button(
    id: impl Into<gpui::ElementId>,
    label: &str,
    fills: super::appearance::ChatButtonFills,
    p: &ChatAppearance,
) -> gpui::Stateful<gpui::Div> {
    plain_button_after(id, None, label, fills, p)
}

/// The same with `lead` before its label.
fn plain_button_after(
    id: impl Into<gpui::ElementId>,
    lead: Option<AnyElement>,
    label: &str,
    fills: super::appearance::ChatButtonFills,
    p: &ChatAppearance,
) -> gpui::Stateful<gpui::Div> {
    let s = p.scale;
    div()
        .id(id)
        .role(gpui::Role::Button)
        .h(px(BUTTON_HEIGHT * s))
        .px(px(13.0 * s))
        .flex()
        .items_center()
        .gap(px(6.0 * s))
        .rounded(px(BUTTON_RADIUS * s))
        .border_1()
        .text_color(p.foreground)
        .chat_filled(fills, true)
        .chat_cursor_pointer()
        .children(lead)
        .child(label.to_string())
}

/// A quiet bar button: Stop here, Cancel.
fn quiet_button(id: &'static str, label: &str, p: &ChatAppearance) -> gpui::Stateful<gpui::Div> {
    let s = p.scale;
    div()
        .id(id)
        .role(gpui::Role::Button)
        .h(px(BUTTON_HEIGHT * s))
        .px(px(11.0 * s))
        .flex()
        .items_center()
        .rounded(px(BUTTON_RADIUS * s))
        .text_color(p.muted)
        .chat_cursor_pointer()
        .hover(|style| style.text_color(p.foreground))
        .child(label.to_string())
}

/// The fills of a quiet bar button (Snooze, Dismiss): none until it is pointed at.
fn quiet_fills(p: &ChatAppearance) -> super::appearance::ChatButtonFills {
    super::appearance::ChatButtonFills {
        rest: gpui::transparent_black(),
        ..p.neutral_button_fills()
    }
}

/// The bar's next step (Seen): the neutral fill one step stronger, so it stands out.
fn next_fills(p: &ChatAppearance) -> super::appearance::ChatButtonFills {
    let fills = p.neutral_button_fills();
    let lift = |fill: gpui::Hsla| fill.alpha((fill.a + 0.09).min(1.0));
    super::appearance::ChatButtonFills {
        rest: lift(fills.rest),
        hover: lift(fills.hover),
        pressed: lift(fills.pressed),
    }
}

fn quiet_text(words: &str, p: &ChatAppearance) -> AnyElement {
    div()
        .text_color(p.card_muted)
        .child(words.to_string())
        .into_any_element()
}

fn key_cap(key: &str, p: &ChatAppearance) -> AnyElement {
    let s = p.scale;
    let label = crate::hotkey_label::key_cap_label(key);
    // A letter or number keeps its cap; a hotkey made of key icons stands alone.
    if label.contains(ghostex_settings_catalog::key_icons::is_key_icon) {
        return div()
            .whitespace_nowrap()
            .text_size(px(12.5 * s))
            .text_color(p.card_muted)
            .child(label)
            .into_any_element();
    }
    div()
        .min_w(px(18.0 * s))
        .h(px(18.0 * s))
        .px(px(4.0 * s))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(4.0 * s))
        .border_1()
        .border_color(p.foreground.opacity(0.18))
        .text_size(px(11.0 * s))
        .text_color(p.card_muted)
        .child(label)
        .into_any_element()
}

/// CDXC:Coordinators 2026-12-09 DECISION: User (W136): "please have tooltips for all the buttons
/// like dismiss, snooze, make them short but clear so ppl know what each does". Every Catch up
/// button says on hover what it does, in one short line; the phone has no hover, so none there.
trait CatchUpTip {
    fn with_tip(self, tip: &str) -> Self;
    /// The line above the button, for one with a page's own buttons right under it.
    fn with_tip_above(self, tip: &str) -> Self;
    /// The line, then the key Settings > Hotkeys gives `hotkey` (CDXC:Hotkeys 2026-12-18 in the
    /// hotkey catalog: the bar shows no new key caps, only the tooltips).
    fn with_tip_key(self, tip: &str, hotkey: &'static str) -> Self;
}

impl CatchUpTip for gpui::Stateful<gpui::Div> {
    fn with_tip(self, tip: &str) -> Self {
        let tip = tip.to_string();
        self.managed_tooltip_at(gpui_component::Placement::Bottom, move |window, cx| {
            crate::app::screenshot_mode::tooltip(tip.clone()).build(window, cx)
        })
    }

    fn with_tip_above(self, tip: &str) -> Self {
        let tip = tip.to_string();
        self.managed_tooltip_at(gpui_component::Placement::Top, move |window, cx| {
            crate::app::screenshot_mode::tooltip(tip.clone()).build(window, cx)
        })
    }

    fn with_tip_key(self, tip: &str, hotkey: &'static str) -> Self {
        let tip = tip.to_string();
        self.managed_tooltip_at(gpui_component::Placement::Bottom, move |window, cx| {
            crate::app::screenshot_mode::tooltip(tip.clone())
                .keys(super::composer::hotkey_chord(Some(hotkey)))
                .build(window, cx)
        })
    }
}

/// The key cap Later and Seen wear: their key as Settings > Hotkeys sets it, none when unassigned.
fn bound_key(hotkey: &str) -> String {
    super::composer::hotkey_chord(Some(hotkey))
}
