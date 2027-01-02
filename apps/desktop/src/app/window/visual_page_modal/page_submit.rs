//! A Live page's Send (Send), Archive and "Ask for changes", taken
//! by the window: the page hands its answers or its change request to the app through the page
//! bridge (`page_submit.js`), the app puts them in its pending actions (app/pending_actions.rs),
//! which post them to the page's `/answers` or `/request-changes` and show a row in the sidebar
//! until they land, and the window closes at once.
//!
//! CDXC:PendingActions 2026-12-07 DECISION:
//! User: "PLEASE AGAIN MAKE SURE WHEN I CLICK ON THE SEND BUTTON END OF A LIVE PAGE IT CLOSES THE LIVE PAGE INSTANTLY!!", with an "in progress" row in the sidebar that turns into a failed one when the send fails. The window closes on the click whatever gxserver does; a send that fails shows Retry and Dismiss in the sidebar instead of keeping the window open. This supersedes the CDXC:SessionChat 2026-10-11 and 2026-11-12 decisions in visual_page_modal.rs ("close once the answers are sent", "keep it open with the answers if the send fails"), whose wait for gxserver's reply kept the window open for over 15 seconds while gxserver was busy.
//! CDXC:PendingActions 2026-12-07 WHY:
//! One page bridge per page, because the bridge's queue has one reader: the window installs it with
//! Dictate's script and this one and hands each message to its reader. The window itself closes
//! (rather than the page calling `window.close()` after the hand-off), so the answers are with the
//! app before the page goes away.

use std::rc::Rc;

use gpui::{Context, Entity, Window};
use serde_json::{Value, json};

use super::{GpuiVisualPageModalWindow, page_shown};
use crate::app::element::CefSurface;
use crate::app::page_change_box::{ChangeBoxSlot, ChangeBoxState, ChangePage, PageChangeHost};
use crate::app::page_dictation::{PAGE_DICTATION_BRIDGE_SCRIPT, PageDictation, PageShown};
use crate::app::pending_actions::PageSentFrom;

/// Added to every document the page window loads, with the page bridge's queue.
pub(crate) const PAGE_SUBMIT_SCRIPT: &str = include_str!("page_submit.js");

impl PageChangeHost for GpuiVisualPageModalWindow {
    fn change_box(&mut self) -> &mut ChangeBoxSlot {
        &mut self.change_box
    }

    fn tell_page(&mut self, state: ChangeBoxState, cx: &mut Context<Self>) {
        self.keys_back |= matches!(state, ChangeBoxState::Cancelled);
        if let Some(surface) = &self.surface {
            surface.update(cx, |surface, _| {
                surface.execute_app_owned_script(&state.script())
            });
        }
    }

    fn close_asked_page(&mut self, cx: &mut Context<Self>) {
        let Some(page_id) = self.page_id.clone() else {
            return;
        };
        let machine_id = self.remote.as_ref().map(|remote| remote.machine_id.clone());
        let own_window = self.window_handle;
        cx.spawn(async move |modal, cx| {
            crate::app::pending_actions::wait_for_page_hidden_and_painted(page_id, machine_id, cx)
                .await;
            super::fade_out_and_close(modal, own_window, cx).await;
        })
        .detach();
    }
}

impl GpuiVisualPageModalWindow {
    /// Installs the page's one bridge, for Dictate (where the app dictates) and for Send and
    /// Archive, and reads it while the page lives.
    ///
    /// CDXC:Dictate 2026-12-13 WHY: Toggle and Restore check PageShown, which reads this modal. Dispatch them in bridge order outside the modal update to avoid a second borrow (#1607).
    pub(super) fn install_page_bridge(
        &mut self,
        surface: &Entity<CefSurface>,
        shown: PageShown,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let dictation = PageDictation::without_bridge(surface, shown, cx);
        let script = if dictation.is_some() {
            format!("{PAGE_SUBMIT_SCRIPT}{PAGE_DICTATION_BRIDGE_SCRIPT}")
        } else {
            PAGE_SUBMIT_SCRIPT.to_string()
        };
        let (permit, video) = CefSurface::video_bridge();
        let bar = super::send_bar::PAGE_SEND_BAR_SCRIPT;
        let script = format!("{script}\n{video}\n{bar}");
        let Some(mut bridge) = CefSurface::install_page_bridge(surface, &script, cx) else {
            return;
        };
        let handle_dictation = dictation.as_ref().map(PageDictation::message_handler);
        self.dictation = dictation;
        self._page_bridge = Some(cx.spawn_in(window, async move |this, cx| {
            while let Some(message) = bridge.next().await {
                let Ok(message) = serde_json::from_str::<Value>(&message) else {
                    continue;
                };
                if message["type"] == "dictate" {
                    if let Some(handle) = &handle_dictation
                        && cx.update(|_, cx| handle(&message, cx)).is_err()
                    {
                        return;
                    }
                    continue;
                }
                let alive = this.update_in(cx, |this, window, cx| match message["type"].as_str() {
                    None if message["permit"].as_str() == Some(&permit)
                        && message["payload"]["type"] == "liveVideo" =>
                    {
                        if !this.hidden
                            && let Some(surface) = &this.surface
                        {
                            surface.update(cx, |view, cx| {
                                view.video_message(&this.url, &message["payload"], window, cx)
                            });
                        }
                    }
                    Some("submit" | "change") => this.hand_off(&message, window, cx),
                    Some("askChanges" | "askChangesAnswers") => {
                        this.take_change_box_message(&message, cx)
                    }
                    Some("sendBar") => this.send_bar_changed(&message["state"], cx),
                    // The Tab key's press on one of the window's own buttons (send_bar.js).
                    Some("windowButton") => match message["id"].as_str() {
                        Some("more") => this.toggle_more_menu(window, cx),
                        Some("share") => {
                            this.close_more_menu(cx);
                            let page_window = gpui::Window::window_handle(window);
                            this.open_share(Some(page_window), cx);
                        }
                        Some("pin") => this.toggle_keep_open(cx),
                        Some("hide") => (this.host)(super::VisualPageModalCommand::Hide, cx),
                        Some("fit") => this.toggle_window_fit(window, cx),
                        Some("close") => this.close_past_preview(cx),
                        _ => {}
                    },
                    Some("painted") => this.arrive(cx),
                    Some("htmlReady") => {
                        this.follow_page(cx);
                        this.expect_send_bar(cx);
                        this.html_arrived(message["path"].as_str(), cx);
                    }
                    _ => {}
                });
                if alive.is_err() {
                    return;
                }
            }
        }));
    }

    /// Stays with the page the window shows. A page that a newer version replaced takes the reader
    /// there inside this window ("Open newest", or by itself when the old one is gone), and all the
    /// window does goes by its page: Send, Refresh, the ⋯ menu, the pill, the kept draft.
    fn follow_page(&mut self, cx: &mut Context<Self>) {
        let address = (self.surface.as_ref()).and_then(|surface| surface.read(cx).address());
        let Some((id, url)) = address.and_then(|address| page_shown(&self.url, &address)) else {
            return;
        };
        if self.page_id.as_deref() == Some(id.as_str()) {
            return;
        }
        if let Some(was) = self.page_id.replace(id.clone()) {
            self.page_url = self.page_url.replacen(&was, &id, 1);
        }
        self.url = url;
        // What was known of the page before; the new one's comes with the first ask.
        self.page_answered = None;
        self.page_answer = Default::default();
        self.question_counts = None;
        self.questions_left = false;
        self.can_ask_for_changes = false;
        self.can_withdraw = false;
        self.source_changed = false;
        self.page_starred = None;
        let machine = self
            .remote
            .as_ref()
            .map(|remote| remote.machine_id.as_str());
        self.kept = super::kept_draft::KeptDraft::new(Some(&id), machine);
        self.watch_pending_draft(cx);
        self.watch_page_source(cx);
        self.refresh_more_menu(cx);
        (self.host)(super::VisualPageModalCommand::TabChanged, cx);
        cx.notify();
    }

    /// The page's "Ask for changes" (app/page_change_box.rs). A page put aside takes no clicks, so a
    /// message from it is not the reader's.
    fn take_change_box_message(&mut self, message: &Value, cx: &mut Context<Self>) {
        self.follow_page(cx);
        let Some(id) = self.page_id.clone().filter(|_| !self.hidden) else {
            return;
        };
        if message["path"]
            .as_str()
            .and_then(super::page::page_id)
            .is_none_or(|from| from != id)
        {
            return;
        }
        let page = ChangePage {
            id,
            url: self.url.clone(),
            machine_id: self.remote.as_ref().map(|remote| remote.machine_id.clone()),
            remote: self.remote.clone(),
            title: self.title.clone(),
            sent_from: self.sent_from(),
        };
        crate::app::page_change_box::take_page_message(self, page, message, cx);
    }

    /// Undo on what this window sends opens the page as it was opened.
    fn sent_from(&self) -> PageSentFrom {
        let mut message = json!({
            "type": "open",
            "modal": "visualPage",
            "url": self.url,
            "step": self.step,
        });
        if self.title_known {
            message["title"] = json!(self.title);
        }
        if let Some(remote) = &self.remote {
            message["remoteMachineId"] = json!(remote.machine_id);
        }
        if let Some(owner) = &self.owner_chat {
            message["ownerMachineId"] = json!(owner.machine_id);
            message["ownerProjectId"] = json!(owner.project_id);
            message["ownerSessionId"] = json!(owner.session_id);
        }
        PageSentFrom::Page(Rc::new(move |cx| {
            if let Some(app) = crate::app::pending_actions::first_app(cx) {
                app.update(cx, |app, cx| app.open_gpui_visual_page_modal(&message, cx));
            }
        }))
    }

    /// The page's Send or Archive, or its request for a change. The page hears whether the app has
    /// it, and sends it itself when not (`hand_off_answer`).
    fn hand_off(&mut self, message: &Value, window: &mut Window, cx: &mut Context<Self>) {
        let took = self.take_hand_off(message, window, cx).is_some();
        crate::app::pending_actions::answer_hand_off(self.surface.as_ref(), message, took, cx);
    }

    /// Queues what the page hands over for its gxserver and closes the window now; `None` when the
    /// app does not take it.
    fn take_hand_off(
        &mut self,
        message: &Value,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<()> {
        self.follow_page(cx);
        // A page put aside takes no clicks, so a message from it is not the reader's.
        if self.hidden || !crate::app::pending_actions::is_hand_off_in_time(message) {
            return None;
        }
        let page_id = self.page_id.clone()?;
        let from_this_page = message["path"]
            .as_str()
            .and_then(|path| super::page::page_id(path))
            .is_some_and(|id| id == page_id);
        let body = message["body"].as_str().filter(|_| from_this_page)?;
        let machine_id = self.remote.as_ref().map(|remote| remote.machine_id.clone());
        let page_title = message["title"].as_str().map(str::trim).unwrap_or_default();
        let subject = if self.title_known || page_title.is_empty() {
            self.title.clone()
        } else {
            page_title.to_string()
        };
        crate::app::pending_actions::enqueue_live_page_hand_off(
            message,
            &page_id,
            &self.url,
            body,
            subject,
            machine_id.clone(),
            self.sent_from(),
            cx,
        );
        // The page answered: its pill and question counts go with the window. One asked to change
        // still has its questions.
        if message["type"] == "submit" {
            self.page_answered = Some(true);
        }
        let modal = cx.weak_entity();
        let own_window = gpui::Window::window_handle(window);
        cx.spawn(async move |_, cx| {
            crate::app::pending_actions::wait_for_page_hidden_and_painted(page_id, machine_id, cx)
                .await;
            super::fade_out_and_close(modal, own_window, cx).await;
        })
        .detach();
        Some(())
    }
}
