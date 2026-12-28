//! The page window's Refresh: while the window is open it asks the page's gxserver every few
//! seconds whether the HTML file the page was published from changed on disk, shows a refresh
//! button at the top right when it did, and on a click has gxserver publish the file again under
//! the same address and reloads the page, whose script returns to the scroll offset it was at.
//! The same answer says whether a question on the page is still unanswered (`questionsLeft`) and
//! how many of its questions are answered (`questionsAnswered` of `questionsTotal`), for the page's
//! pill in the chat's pills bar while it is hidden (app/visual_page_hidden.rs).
//!
//! CDXC:SessionChat 2026-10-22 DECISION:
//! User: "when the page's file changes on disk while the window is open, show a refresh button at the top right; clicking it reloads the page (and keeps the scroll position where it can). Don't reload on its own." gxserver owns the file and the check (server/src/visual_pages/source.rs), so a remote machine's page is checked on that machine.

use super::{GpuiVisualPageModalWindow, VisualPageModalCommand};
use crate::app::gx_store::gx_rpc;
use ghostex_gx_chat_core::extras::page_menu::PageAnswer;
use gpui::Context;
use serde_json::{Value, json};
use std::time::Duration;

/// How often the open window asks whether the page's file changed while Ghostex is active.
const SOURCE_CHECK_EVERY: Duration = Duration::from_secs(2);
/// How often an open window asks while Ghostex is in the background.
const INACTIVE_SOURCE_CHECK_EVERY: Duration = Duration::from_secs(5);
/// How often a hidden page (a pill in the chat's pills bar) asks, only to learn whether it was
/// answered elsewhere and how many of its questions are; shown again, `set_hidden(false)` restarts
/// the watch so it asks at once.
///
/// CDXC:SessionChat 2026-12-08 WHY:
/// Every hidden page asked every 2 s, so a few pills kept gxserver reading page records, question
/// counts and the database all day for a refresh button nobody could see. The phone's hidden pages
/// ask as often (apps/mobile/app/src/chat/native/cards/hiddenPages.ts `STATUS_AGAIN_MS`).
const HIDDEN_SOURCE_CHECK_EVERY: Duration = Duration::from_secs(10);

/// The page saves its draft synchronously (the page API's `__flush`), then reloads. The page
/// dropped the `gx-floating=1` it was opened with from its address (the page bootstrap in
/// server/src/visual_pages/theme.rs), so it is put back first: without it the reloaded page would
/// not close this window once its answers are sent.
const RELOAD_AFTER_FLUSH: &str = "try{window.ghostex&&ghostex.__flush&&ghostex.__flush();}finally{if(document.documentElement.hasAttribute(\"data-gx-floating\"))try{history.replaceState(history.state,\"\",location.pathname+location.search+\"#gx-floating=1\");}catch(e){}location.reload();}";

/// The project and session that published the page (a gxserver from 2026-11-13 on says), for
/// the ⋯ menu's Snooze (`more_menu.rs`).
fn page_session(status: &serde_json::Value) -> Option<(String, String)> {
    let text = |key: &str| {
        status[key]
            .as_str()
            .filter(|value| !value.is_empty())
            .map(str::to_string)
    };
    Some((text("projectId")?, text("sessionId")?))
}

/// `(answered, total)` of the page's questions, when it has any (a gxserver from 2026-11-11 on
/// says; an older one leaves both out).
fn question_counts(status: &serde_json::Value) -> Option<(u64, u64)> {
    let total = status["questionsTotal"]
        .as_u64()
        .filter(|total| *total > 0)?;
    Some((
        status["questionsAnswered"].as_u64().unwrap_or(0).min(total),
        total,
    ))
}

/// `answerState` of the page's status (server/src/visual_pages/take_back.rs `answer_state`); a
/// gxserver from before 2026-12-26 says none, so its pages have no row for it.
fn answer_state(status: &Value) -> PageAnswer {
    match status["answerState"].as_str() {
        Some("sent") => PageAnswer::Sent,
        Some("takenBack") => PageAnswer::TakenBack,
        _ => PageAnswer::None,
    }
}

impl GpuiVisualPageModalWindow {
    /// Starts asking; stops for a page published without its file's path (an older `ghostex show`)
    /// or one gxserver no longer has, unless the answer also says whether questions are left
    /// (a gxserver from 2026-11-11 on), which is asked for as long as the window lives.
    pub(super) fn watch_page_source(&mut self, cx: &mut Context<Self>) {
        let Some(page_id) = self.page_id.clone() else {
            return;
        };
        let remote = self.remote.clone();
        self._source_watch = Some(cx.spawn(async move |this, cx| {
            let mut first = true;
            loop {
                // The first ask goes out at once, so the ⋯ menu knows the page's session (Snooze)
                // as soon as the window is open, and unhiding refreshes immediately.
                if !std::mem::replace(&mut first, false) {
                    let Ok(wait) = this.read_with(cx, |this, cx| {
                        if this.hidden {
                            HIDDEN_SOURCE_CHECK_EVERY
                        } else if cx.active_window().is_none() {
                            INACTIVE_SOURCE_CHECK_EVERY
                        } else {
                            SOURCE_CHECK_EVERY
                        }
                    }) else {
                        return;
                    };
                    cx.background_executor().timer(wait).await;
                }
                if this.read_with(cx, |_, _| ()).is_err() {
                    return;
                }
                let status = gx_rpc(
                    remote.clone(),
                    "/api/readVisualPageSource",
                    json!({ "pageId": page_id }),
                )
                .await;
                let Ok(status) = status else {
                    // gxserver restarting or the tunnel down: ask again on the next turn.
                    continue;
                };
                let questions_left = status["questionsLeft"].as_bool();
                let answered = status["answered"].as_bool();
                let answer = answer_state(&status);
                let can_ask_for_changes = status["canAskForChanges"].as_bool();
                let can_withdraw = status["canWithdraw"].as_bool();
                let counts = question_counts(&status);
                let session = page_session(&status);
                let starred = status["starred"].as_bool();
                let sender = super::sender::PageSender::of(&status);
                if status["refreshable"] != true && questions_left.is_none() {
                    let _ = this.update(cx, |this, cx| this.sender_settled(cx));
                    return;
                }
                let changed = status["refreshable"] == true && status["changed"] == true;
                let updated = this.update(cx, |this, cx| {
                    let mut menu_changed = false;
                    if session.is_some() && this.page_session != session {
                        this.page_session = session;
                        menu_changed = true;
                    }
                    if sender.is_some() && this.sender != sender {
                        this.sender = sender;
                        cx.notify();
                    }
                    this.sender_settled(cx);
                    if starred.is_some() && this.page_starred != starred {
                        this.page_starred = starred;
                        menu_changed = true;
                    }
                    if let Some(ask) = can_ask_for_changes
                        && this.can_ask_for_changes != ask
                    {
                        this.can_ask_for_changes = ask;
                        menu_changed = true;
                    }
                    if let Some(withdraw) = can_withdraw
                        && this.can_withdraw != withdraw
                    {
                        this.can_withdraw = withdraw;
                        menu_changed = true;
                    }
                    if menu_changed {
                        this.refresh_more_menu(cx);
                    }
                    if this.source_changed != changed && !this.refreshing {
                        this.source_changed = changed;
                        cx.notify();
                    }
                    if let Some(left) = questions_left {
                        this.note_questions_left(left, counts, cx);
                    }
                    this.note_answered(answered, cx);
                    this.note_answer_state(answer, cx);
                });
                if updated.is_err() {
                    return;
                }
            }
        }));
    }

    fn note_questions_left(
        &mut self,
        left: bool,
        counts: Option<(u64, u64)>,
        cx: &mut Context<Self>,
    ) {
        if self.questions_left != left || self.question_counts != counts {
            let snooze_changed = self.questions_left != left;
            self.questions_left = left;
            self.question_counts = counts;
            if snooze_changed {
                // The menu offers Snooze only while a question waits.
                self.refresh_more_menu(cx);
            }
            (self.host)(VisualPageModalCommand::TabChanged, cx);
        }
    }

    /// A hidden page that became answered meanwhile (on another device, or by its own Send) closes
    /// for good, which takes its pill away (app/visual_page_modal_lifecycle.rs closes a hidden
    /// page on `Close`). A page already answered when it was opened stays until the reader closes
    /// it, since its pill then only brings back what they chose to read.
    ///
    /// CDXC:SessionStatus 2026-11-26 DECISION:
    /// User: "I wanted it to be gone as soon as I answer", on the phone and the computer. A hidden
    /// page's pill goes away once the page is answered anywhere, not only by its own Send.
    fn note_answered(&mut self, answered: Option<bool>, cx: &mut Context<Self>) {
        let Some(answered) = answered else {
            return;
        };
        let was = self.page_answered.replace(answered);
        if answered && was == Some(false) && self.hidden {
            (self.host)(VisualPageModalCommand::Close, cx);
        }
    }

    /// Where the reader's answer is now, which the menu's first row goes by. An answer taken back or
    /// put back, here or on another device, shows on the page at once.
    pub(super) fn note_answer_state(&mut self, answer: PageAnswer, cx: &mut Context<Self>) {
        let was = std::mem::replace(&mut self.page_answer, answer);
        if was == answer {
            return;
        }
        self.refresh_more_menu(cx);
        match (was, answer) {
            (PageAnswer::Sent, PageAnswer::TakenBack) => self.reload_page_showing(true, cx),
            (PageAnswer::TakenBack, PageAnswer::Sent) => self.reload_page_showing(false, cx),
            _ => {}
        }
    }

    /// Asks once, a moment after the page was told to save its draft (`set_hidden`), so the
    /// answer counts the reader's last pick.
    pub(super) fn check_questions_left_soon(&mut self, cx: &mut Context<Self>) {
        let Some(page_id) = self.page_id.clone() else {
            return;
        };
        let remote = self.remote.clone();
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(400))
                .await;
            let Ok(status) = gx_rpc(
                remote,
                "/api/readVisualPageSource",
                json!({ "pageId": page_id }),
            )
            .await
            else {
                return;
            };
            let answered = status["answered"].as_bool();
            let answer = answer_state(&status);
            let left = status["questionsLeft"].as_bool();
            let counts = question_counts(&status);
            let _ = this.update(cx, |this, cx| {
                if let Some(left) = left {
                    this.note_questions_left(left, counts, cx);
                }
                this.note_answered(answered, cx);
                this.note_answer_state(answer, cx);
            });
        })
        .detach();
    }

    /// Reloads the page while it still shows itself `answered` or not. One that has followed by
    /// itself (server/src/visual_pages/theme.rs) stays: sent again from here it says what came of
    /// it ("Nothing changed"), which a reload would lose.
    fn reload_page_showing(&mut self, answered: bool, cx: &mut Context<Self>) {
        if let Some(surface) = &self.surface {
            surface.update(cx, |surface, _| {
                surface.execute_app_owned_script(&format!(
                    "if(!!(window.ghostex&&ghostex.answered)==={answered}){{{RELOAD_AFTER_FLUSH}}}"
                ))
            });
        }
    }

    /// Reloads the page where the reader was, after it saved its draft (an import answered it,
    /// `more_menu.rs`).
    pub(super) fn reload_page(&mut self, cx: &mut Context<Self>) {
        if let Some(surface) = &self.surface {
            surface.update(cx, |surface, _| {
                surface.execute_app_owned_script(RELOAD_AFTER_FLUSH)
            });
        }
    }

    /// The refresh button: publish the file again, then reload where the reader was.
    pub(super) fn refresh_page(&mut self, cx: &mut Context<Self>) {
        let Some(page_id) = self.page_id.clone() else {
            return;
        };
        if self.refreshing {
            return;
        }
        self.refreshing = true;
        cx.notify();
        let remote = self.remote.clone();
        cx.spawn(async move |this, cx| {
            let refreshed = gx_rpc(
                remote,
                "/api/refreshVisualPage",
                json!({ "pageId": page_id }),
            )
            .await;
            let _ = this.update(cx, |this, cx| {
                this.refreshing = false;
                match refreshed {
                    Ok(_) => {
                        this.source_changed = false;
                        // The page's script saves its scroll as it goes and puts it back once the
                        // page has loaded again (page.rs). The page reloads itself after saving its
                        // draft, so the reloaded page is served what the reader typed last.
                        if let Some(surface) = &this.surface {
                            surface.update(cx, |surface, _| {
                                surface.execute_app_owned_script(RELOAD_AFTER_FLUSH)
                            });
                        }
                    }
                    Err(error) => (this.host)(
                        VisualPageModalCommand::RefreshFailed {
                            message: error.message,
                        },
                        cx,
                    ),
                }
                cx.notify();
            });
        })
        .detach();
    }
}
