//! Send to Claude on a Live page: this computer's gxserver hands the page to a new chat with the user's
//! Claude, which puts it on claude.ai as a private artifact (server/src/visual_pages/claude_copy.rs, with
//! the user's decision). Here the press starts it and opens that chat.

use serde_json::json;

use crate::GhostexGpuiApp;
use crate::app::gx_store::gx_rpc_with_timeout;

/// The page and its videos may come from another computer first, as for Export page.
const TIME_LIMIT: std::time::Duration = std::time::Duration::from_secs(300);

impl GhostexGpuiApp {
    pub(crate) fn send_visual_page_to_claude(&mut self, url: String, cx: &mut gpui::Context<Self>) {
        self.dispatch_gpui_app_modal_toast(
            "info",
            "Sending the page to Claude",
            "A chat with Claude opens in a moment.",
            cx,
        );
        cx.spawn(async move |this, cx| {
            let started = gx_rpc_with_timeout(
                None,
                "/api/sendPageToClaude",
                json!({ "url": url }),
                TIME_LIMIT,
            )
            .await;
            let _ = this.update(cx, |this, cx| {
                let chat = match started {
                    Ok(chat) => chat,
                    Err(error) => {
                        this.dispatch_gpui_app_modal_toast(
                            "warning",
                            "The page was not sent to Claude",
                            &error.message,
                            cx,
                        );
                        return;
                    }
                };
                let text = |key: &str| chat[key].as_str().unwrap_or_default().to_string();
                let interface = this.gx_store_preferred_interface(&text("agentId"));
                // The page stays at hand as its pill while the chat is read.
                this.hide_visual_page_modal(cx);
                this.gx_store_focus_created_session(
                    &text("projectId"),
                    &text("sessionId"),
                    true,
                    Some(&interface),
                    cx,
                );
            });
        })
        .detach();
    }
}
