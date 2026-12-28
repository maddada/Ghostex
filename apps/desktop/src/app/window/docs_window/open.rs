//! Opening the Docs window (the rail's Docs button, `ghostex docs open`), and its Ask: the
//! question goes to Ghostex AI, whose chat pops out in front of it, to its right.

use super::view::{DocsWindowCommand, DocsWindowConfig, GpuiDocsWindow};
use crate::GhostexGpuiApp;
use crate::app::model::GpuiAppModalKind;
use crate::app::window::settings_modal::{SETTINGS_MODAL_HEIGHT, SETTINGS_MODAL_WIDTH};
use ghostex_gx_core::SessionKey;
use gpui::AppContext as _;
use serde_json::json;
use std::time::Duration;

/// How long the main window gets to open Ghostex AI's chat before it moves into its popup.
const POPUP_DELAY: Duration = Duration::from_millis(800);
/// The popped-out chat's size beside the Docs window.
const CHAT_WIDTH: f32 = 560.0;
const CHAT_HEIGHT: f32 = 760.0;

impl GhostexGpuiApp {
    /// Opens the Docs window at `route` (the start page when `None`) and `section`, or moves the
    /// open one there and brings it forward.
    pub(crate) fn open_docs_window(
        &mut self,
        route: Option<String>,
        section: Option<String>,
        cx: &mut gpui::Context<Self>,
    ) {
        let opened = self.update_native_app_modal(
            GpuiAppModalKind::Docs,
            cx,
            |docs: &mut GpuiDocsWindow, window, cx| {
                if route.is_some() || section.is_some() {
                    let route = route.clone().unwrap_or_else(|| docs.route.clone());
                    docs.go_to(route, section.clone(), window, cx);
                }
                window.activate_window();
            },
        );
        if opened.is_some() {
            return;
        }
        let config = DocsWindowConfig {
            palette: self.gpui_native_panel_palette(),
            route: route.unwrap_or_default(),
            section,
        };
        let host = self.native_app_modal_host(cx, |app, command, cx| match command {
            DocsWindowCommand::Close => {
                app.release_native_app_modal_window(GpuiAppModalKind::Docs, cx)
            }
            DocsWindowCommand::Ask(question) => app.ask_ghostex_ai_from_docs(question, cx),
            DocsWindowCommand::OpenExternal(url) => {
                crate::app::helpers::gpui_open_external_url(&url, cx)
            }
        });
        self.open_native_app_modal(
            GpuiAppModalKind::Docs,
            SETTINGS_MODAL_WIDTH,
            SETTINGS_MODAL_HEIGHT,
            move |window, cx| cx.new(|cx| GpuiDocsWindow::new(config, host, window, cx)),
            cx,
        );
    }

    /// The Docs window's Ask: Ghostex AI (started first when it never was) gets the question with
    /// the note that says to answer from the docs (gx-chat-core `extras::docs_question`), and its
    /// chat opens in a popup window, the Docs window staying where it is.
    pub(crate) fn ask_ghostex_ai_from_docs(
        &mut self,
        question: String,
        cx: &mut gpui::Context<Self>,
    ) {
        let asked = self.gx_store_asked_from();
        cx.spawn(async move |this, cx| {
            let opened =
                crate::app::gx_store::gx_rpc(None, "/api/chief", json!({ "op": "open" })).await;
            let chief = opened.as_ref().ok().and_then(|answer| {
                Some((
                    answer["chief"]["projectId"].as_str()?.to_string(),
                    answer["chief"]["sessionId"].as_str()?.to_string(),
                ))
            });
            let created = opened.as_ref().is_ok_and(|answer| {
                matches!(answer["status"].as_str(), Some("created" | "replaced"))
            });
            let Some((project_id, session_id)) = chief else {
                let reason = opened
                    .err()
                    .map(|error| error.message)
                    .unwrap_or_else(|| "Ghostex AI didn't start.".to_string());
                let _ = this.update(cx, |app, cx| {
                    app.dispatch_gpui_app_modal_toast(
                        "warning",
                        "Ghostex AI isn't available",
                        &reason,
                        cx,
                    )
                });
                return;
            };
            // In Classic the popup shows a chat the main window has open, so Ghostex AI is opened
            // there first, the way its rail button does, and popped out once that has settled. In
            // Flow nothing moves in the main window.
            let _ = this.update(cx, |app, cx| {
                if app.islands_on() {
                } else if created {
                    app.gx_store_open_created_session(
                        &asked,
                        &ghostex_gx_core::SessionKey::local(&project_id, &session_id),
                        false,
                        Some("chat"),
                        cx,
                    );
                } else {
                    let row_id = Self::native_sidebar_chief_row_id(
                        ghostex_gx_core::LOCAL_MACHINE_ID,
                        &project_id,
                        &session_id,
                    );
                    app.focus_native_sidebar_chief(&row_id, cx);
                }
            });
            let text =
                ghostex_gx_chat_core::extras::docs_question::docs_question_message(&question);
            let sent = crate::app::gx_store::gx_rpc(
                None,
                "/api/sendSessionChatMessage",
                json!({
                    "projectId": project_id,
                    "sessionId": session_id,
                    "text": text,
                    "sendRequestId": uuid::Uuid::new_v4().to_string(),
                }),
            )
            .await;
            cx.background_executor().timer(POPUP_DELAY).await;
            let _ = this.update(cx, |app, cx| {
                if let Err(error) = sent {
                    app.dispatch_gpui_app_modal_toast(
                        "warning",
                        "Question not sent",
                        &error.message,
                        cx,
                    );
                }
                let key = SessionKey {
                    machine: ghostex_gx_core::MachineId::Local,
                    project_id,
                    session_id,
                };
                match app.docs_ask_chat_frame(cx) {
                    Some(frame) => app.open_session_popup_floating(key.clone(), frame, cx),
                    None => app.open_session_popup(key.clone(), cx),
                }
                if app.islands_on() {
                    app.focus_session_in_popup(key, cx);
                }
            });
        })
        .detach();
    }

    /// Where Ghostex AI's chat pops out from the Docs window: beside it on the right, its top
    /// lined up with the window's, slid back onto the screen where there is no room, so it sits
    /// in front of the Docs window and the Docs window stays where it is.
    ///
    /// CDXC:GhostexDocs 2026-12-18 DECISION: User: "i wanted to pop out the ghostex ai agent chat not the docs. i think docs should stay in it's place". The first version popped the chat out as an ordinary window, which a tiling window manager put behind the floating Docs window, so it looked as if Docs had popped out over the chat.
    fn docs_ask_chat_frame(
        &mut self,
        cx: &mut gpui::Context<Self>,
    ) -> Option<gpui::Bounds<gpui::Pixels>> {
        let docs = self.update_native_app_modal(
            GpuiAppModalKind::Docs,
            cx,
            |_: &mut GpuiDocsWindow, window, cx| {
                crate::app::session_popup::window_global_bounds(window, cx)
            },
        )?;
        let size = gpui::size(
            gpui::px(CHAT_WIDTH),
            docs.size.height.min(gpui::px(CHAT_HEIGHT)),
        );
        let origin = gpui::point(docs.right() + gpui::px(12.0), docs.top());
        Some(self.gpui_native_modal_frame_on_screen(gpui::Bounds::new(origin, size), cx))
    }
}
