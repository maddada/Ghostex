//! Open and create for the native New GBot dialog (its presets read first), opened from Main Hub's GBots heading
//! (native_sidebar/gbots_rows.rs).
//! SEE-ALSO: apps/desktop/src/app/window/new_gbot_modal.rs (the window), apps/desktop/src/app/gx_store/create/bot.rs (`gx_store_create_gbot`).
use crate::app::window::*;
use crate::*;

impl GhostexGpuiApp {
    /// Opens the New GBot dialog, with the presets it can start from and the agents it can run on
    /// (read first; none when gxserver can't say).
    pub(crate) fn open_gpui_new_gbot_modal(&mut self, cx: &mut gpui::Context<Self>) {
        cx.spawn(async move |this, cx| {
            let presets = crate::app::gx_store::gx_rpc(
                None,
                "/api/gbots",
                serde_json::json!({ "op": "presets" }),
            )
            .await
            .ok()
            .and_then(|answer| answer["presets"].as_array().cloned())
            .unwrap_or_default();
            // The agents it may run on; without them the picker offers Claude Code and Codex.
            let status = crate::app::gx_store::gx_rpc(
                None,
                "/api/chief",
                serde_json::json!({ "op": "status" }),
            )
            .await
            .ok();
            let _ = this.update(cx, |app, cx| {
                app.open_gpui_new_gbot_window(presets, status, cx)
            });
        })
        .detach();
    }

    fn open_gpui_new_gbot_window(
        &mut self,
        presets: Vec<serde_json::Value>,
        status: Option<serde_json::Value>,
        cx: &mut gpui::Context<Self>,
    ) {
        let config = NewGbotModalConfig {
            palette: self.gpui_native_dialog_palette(),
            presets,
            agents: gbot_agent_choices(status.as_ref(), ""),
            default_agent: status
                .as_ref()
                .and_then(|status| status["defaultAgentId"].as_str())
                .map(str::to_string),
        };
        // The dialog stays open while gxserver creates the GBot and closes only when it did, so
        // a refusal shows in the dialog with what was typed still there.
        let host = self.native_app_modal_host(cx, move |app, command, cx| match command {
            NewGbotModalCommand::Create {
                name,
                title,
                instructions,
                agent,
                preset,
                reply,
            } => app.gx_store_create_gbot(name, title, instructions, agent, preset, reply, cx),
            NewGbotModalCommand::Cancel => {
                app.release_native_app_modal_window(GpuiAppModalKind::NewGbot, cx)
            }
        });
        self.open_native_app_modal(
            GpuiAppModalKind::NewGbot,
            NEW_GBOT_MODAL_WIDTH,
            NEW_GBOT_MODAL_INITIAL_HEIGHT,
            move |window, cx| cx.new(|cx| GpuiNewGbotModalWindow::new(config, host, window, cx)),
            cx,
        );
    }
}
