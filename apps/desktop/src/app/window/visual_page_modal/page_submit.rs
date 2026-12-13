//! A Live page's Send (Send answers, Send to agent, Skip all) and Archive, taken by the window: the
//! page hands its answers to the app through the page bridge (`page_submit.js`), the app puts them
//! in its pending actions (app/pending_actions.rs), which post them to the page's `/answers` and
//! show a row in the sidebar until they land, and the window closes at once.
//!
//! CDXC:PendingActions 2026-12-07 DECISION:
//! User: "PLEASE AGAIN MAKE SURE WHEN I CLICK ON THE SEND BUTTON END OF A LIVE PAGE IT CLOSES THE LIVE PAGE INSTANTLY!!", with an "in progress" row in the sidebar that turns into a failed one when the send fails. The window closes on the click whatever gxserver does; a send that fails shows Retry and Dismiss in the sidebar instead of keeping the window open. This supersedes the CDXC:SessionChat 2026-10-11 and 2026-11-12 decisions in visual_page_modal.rs ("close once the answers are sent", "keep it open with the answers if the send fails"), whose wait for gxserver's reply kept the window open for over 15 seconds while gxserver was busy.
//! CDXC:PendingActions 2026-12-07 WHY:
//! One page bridge per page, because the bridge's queue has one reader: the window installs it with
//! Dictate's script and this one and hands each message to its reader. The window itself closes
//! (rather than the page calling `window.close()` after the hand-off), so the answers are with the
//! app before the page goes away.

use ghostex_gx_core::pending_actions::{PendingAction, page_action_kind};
use gpui::{Context, Entity, Window};
use serde_json::Value;

use super::GpuiVisualPageModalWindow;
use crate::app::element::CefSurface;
use crate::app::page_dictation::{PAGE_DICTATION_BRIDGE_SCRIPT, PageDictation, PageShown};

/// Added to every document the page window loads, with the page bridge's queue.
const PAGE_SUBMIT_SCRIPT: &str = include_str!("page_submit.js");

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
        let script = format!("{script}\n{video}");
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
                    Some("submit") => this.hand_off_answers(&message, window, cx),
                    Some("htmlReady") => this.html_arrived(message["path"].as_str(), cx),
                    _ => {}
                });
                if alive.is_err() {
                    return;
                }
            }
        }));
    }

    /// The page's Send or Archive: queue its answers for its gxserver and close the window now.
    fn hand_off_answers(&mut self, message: &Value, window: &mut Window, cx: &mut Context<Self>) {
        // A page put aside takes no clicks, so a message from it is not the reader's.
        if self.hidden {
            return;
        }
        let Some(page_id) = self.page_id.clone() else {
            return;
        };
        let from_this_page = message["path"]
            .as_str()
            .and_then(|path| super::page::page_id(path))
            .is_some_and(|id| id == page_id);
        let Some(body) = message["body"].as_str().filter(|_| from_this_page) else {
            return;
        };
        let machine_id = self.remote.as_ref().map(|remote| remote.machine_id.clone());
        let page_title = message["title"].as_str().map(str::trim).unwrap_or_default();
        let subject = if self.title_known || page_title.is_empty() {
            self.title.clone()
        } else {
            page_title.to_string()
        };
        let address = self
            .url
            .split(['?', '#'])
            .next()
            .unwrap_or(&self.url)
            .trim_end_matches('/');
        let action = PendingAction {
            id: format!(
                "page\u{1f}{}\u{1f}{page_id}",
                machine_id.as_deref().unwrap_or("local")
            ),
            kind: page_action_kind(body),
            subject,
            machine_id,
            url: format!("{address}/answers"),
            body: body.to_string(),
            created_at_ms: std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|elapsed| elapsed.as_millis() as i64)
                .unwrap_or_default(),
            attempts: 0,
            failure: None,
        };
        crate::app::pending_actions::enqueue(action, cx);
        // The page answered: its pill and question counts go with the window.
        self.page_answered = Some(true);
        let modal = cx.weak_entity();
        let own_window = gpui::Window::window_handle(window);
        cx.spawn(async move |_, cx| {
            super::fade_out_and_close(modal, own_window, cx).await;
        })
        .detach();
    }
}
