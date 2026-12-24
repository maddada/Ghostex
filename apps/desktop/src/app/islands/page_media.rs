//! The question whether a page's site may use the microphone or the camera: a row above the page, as
//! in the Browser, whose answers it shares (`browser_media_permission_decisions`).

use std::rc::Rc;

use gpui::{AnyElement, Context};

use super::page_pane::PagePane;
use super::pages::PageKey;
use crate::GhostexGpuiApp;
use crate::app::media_permission_bar::media_permission_bar;
use crate::app::model::{
    BrowserProfileId, GpuiBrowserMediaPermissionPrompt, gpui_browser_media_permission_origin,
};
use crate::cef;

impl GhostexGpuiApp {
    pub(super) fn island_page_media_access(
        &self,
        page: &PageKey,
        profile: BrowserProfileId,
        cx: &mut Context<Self>,
    ) -> cef::BrowserMediaAccessHandler {
        let app = cx.weak_entity();
        let async_cx = cx.to_async();
        let foreground = cx.foreground_executor().clone();
        let page = page.clone();
        Rc::new(move |request| {
            let (app, page) = (app.clone(), page.clone());
            let mut async_cx = async_cx.clone();
            foreground
                .spawn(async move {
                    let _ = app.update(&mut async_cx, |app, cx| {
                        app.island_page_wants_media(&page, profile, request, cx);
                    });
                })
                .detach();
        })
    }

    fn island_page_wants_media(
        &mut self,
        page: &PageKey,
        profile: BrowserProfileId,
        request: cef::BrowserMediaAccessRequest,
        cx: &mut Context<Self>,
    ) {
        let id = self.islands.contents.id_of_page(page);
        // A request nobody can answer is refused by being dropped.
        let Some(page) = id.and_then(|id| self.islands.pages.get(&id)) else {
            return;
        };
        if let Some(question) = self.browser_media_permission_question(profile, request) {
            page.pane().update(cx, |pane, cx| pane.ask(question, cx));
        }
    }
}

impl PagePane {
    fn ask(&mut self, question: GpuiBrowserMediaPermissionPrompt, cx: &mut Context<Self>) {
        self.questions.push_back(question);
        cx.notify();
    }

    /// Another site's page is there: the one that asked is gone.
    pub(super) fn address_changed(&mut self, url: &str, cx: &mut Context<Self>) {
        let site = gpui_browser_media_permission_origin(url);
        let asked = self.questions.front().map(|question| &question.origin);
        if asked.is_some() && asked != site.as_ref() {
            self.questions.clear();
            cx.notify();
        }
    }

    fn answer(&mut self, allow: bool, cx: &mut Context<Self>) {
        let mut questions = std::mem::take(&mut self.questions);
        let left = self.app.update(cx, |app, _| {
            if let Some(question) = questions.pop_front() {
                app.answer_browser_media_permission_question(question, allow);
            }
            // The page asked for the same again meanwhile.
            app.answer_decided_media_permission_questions(&mut questions);
            questions
        });
        self.questions = left.unwrap_or_default();
        cx.notify();
    }

    pub(super) fn render_question(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let question = self.questions.front()?;
        let id = format!("island-{}", self.content.0);
        Some(media_permission_bar(&id, question, Self::answer, cx))
    }
}
