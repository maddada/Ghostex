//! The one-time note that Cursor CLI is now part of Grok Build and no longer starts new chats.
//!
//! CDXC:AgentLauncher 2026-12-03 DECISION:
//! The user, on the Cursor CLI page (Q5984 A, as drawn there): after the update a notice opens
//! once, like the Canvas note, only for someone who started a Cursor chat in Ghostex (gxserver
//! decides, server/src/agents/retired.rs; narrowed on 2026-12-08 so a fresh install with only
//! Cursor's CLI on the computer never sees it): "Cursor CLI is now Grok Build.
//! Cursor's terminal agent is part of Grok Build now, so new chats start with Grok Build. Your open
//! Cursor sessions keep running until you close them." with Close and Set up Grok Build, which
//! opens Settings > Agents with Grok Build turned on. Once shown, gxserver keeps it from coming
//! back.

use std::time::Duration;

use gpui::Context;
use serde_json::{Value, json};

use crate::app::window::toast::{
    GPUI_APP_TOAST_DEFAULT_DURATION_MS, GpuiAppToast, GpuiAppToastAction, GpuiAppToastLevel,
};
use crate::*;

pub(crate) const CURSOR_RETIRED_NOTE_ID: &str = "cursor-cli-retired";
const TITLE: &str = "Cursor CLI is now Grok Build";
const TEXT: &str = "Cursor's terminal agent is part of Grok Build now, so new chats start with Grok Build. Your open Cursor sessions keep running until you close them.";
const ASK_TIMEOUT: Duration = Duration::from_secs(20);

/// Whether gxserver's answer says the note is due.
fn note_due(answer: &Value) -> bool {
    answer
        .get("cursorRetiredNotice")
        .or_else(|| answer.pointer("/result/cursorRetiredNotice"))
        .and_then(Value::as_bool)
        == Some(true)
}

impl GhostexGpuiApp {
    /// Asks gxserver once at start whether the note is due, and shows it.
    pub(crate) fn show_cursor_retired_note_if_due(&mut self, cx: &mut Context<Self>) {
        let background = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            let due = background
                .spawn(async move {
                    gpui_gxserver_rpc_result_waiting_out_restart(
                        "/api/readAgentSettings",
                        &json!({ "cursorRetiredNotice": true }),
                        ASK_TIMEOUT,
                    )
                    .is_ok_and(|answer| note_due(&answer))
                })
                .await;
            if !due {
                return;
            }
            let _ = this.update(cx, |this, cx| this.show_cursor_retired_note(cx));
        })
        .detach();
    }

    fn show_cursor_retired_note(&mut self, cx: &mut Context<Self>) {
        self.upsert_gpui_app_toast(
            GpuiAppToast {
                copy_text: None,
                id: CURSOR_RETIRED_NOTE_ID.to_string(),
                level: GpuiAppToastLevel::from_raw(Some("info")),
                title: TITLE.to_string(),
                description: Some(TEXT.to_string()),
                loading: false,
                persistent: true,
                duration_ms: GPUI_APP_TOAST_DEFAULT_DURATION_MS,
                action: Some(GpuiAppToastAction::SetUpGrokBuild),
                epoch: 0,
            },
            cx,
        );
        // Shown: gxserver keeps it from coming back.
        cx.background_executor()
            .spawn(async move {
                let _ = gpui_gxserver_rpc_result(
                    "/api/updateAgentSettings",
                    &json!({ "cursorRetiredNoticeShown": true }),
                    Duration::from_secs(5),
                );
            })
            .detach();
    }

    /// The note's Set up Grok Build: Grok Build turned on, and Settings > Agents, where its row
    /// offers Install CLI when its CLI is missing.
    pub(crate) fn set_up_grok_build_from_note(&mut self, cx: &mut Context<Self>) {
        cx.background_executor()
            .spawn(async move {
                let _ = crate::app::helpers::gpui_apply_sidebar_agent_metadata_write(
                    crate::app::helpers::GpuiSidebarAgentMetadataWrite::SetEnabled {
                        agent_ids: vec!["grok".to_string()],
                        enabled: true,
                    },
                    None,
                );
            })
            .detach();
        self.open_gpui_settings_tab("agents", None, cx);
    }
}
