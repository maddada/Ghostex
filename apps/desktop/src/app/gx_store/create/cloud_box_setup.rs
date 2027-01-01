//! "Set up cloud box" on Settings › Projects › Cloud box (Q1003, guided agent): a new chat in the
//! project with the setup prompt staged in its message box and the tray's Cloud Box segment on.
//! Nothing starts or bills until the user sends it. The agent works on this computer and sets the
//! project up on the box with `ghostex cloud run`, whose `--save` keeps it for new boxes.
//!
//! CDXC:CloudBoxes 2026-11-02 WHY:
//! The prompt is staged, not sent, so the user sees what the agent will do on a machine that bills
//! them and can add to it (which branch, which services) before the box exists.

use ghostex_gx_core::{
    AgentRecordOptions, agent_record_params, created_session, first_prompt_title_runtime_settings,
    resolve_sidebar_agent,
};
use serde_json::{Value, json};

use super::super::gx_rpc;
use crate::GhostexGpuiApp;

const DEFAULT_PROMPT_AGENT_ID: &str = "claude";
/// The agents a box runs (Claude and Codex logins go to boxes, D5 and D6).
const BOX_AGENTS: [&str; 2] = ["claude", "codex"];

const SETUP_PROMPT: &str = "Get this project ready on my cloud box, so its heavy work starts there quickly:\n\
1. Read `ghostex cloud guide`.\n\
2. On the box, install the project's toolchain and dependencies, then run its tests (or its build \
when it has no tests). Fix anything the box is missing.\n\
3. Write the steps that worked to .ghostex/cloud-setup.sh so they can run again.\n\
4. When everything works, run that script on the box with `--save`, so new boxes start from there.\n\
Ask me before anything that costs extra money or changes the repository's remote.";

impl GhostexGpuiApp {
    pub(crate) fn gx_store_create_cloud_box_setup_chat(
        &mut self,
        project_id: String,
        cx: &mut gpui::Context<Self>,
    ) {
        let hud = self.gx_store_launch_hud();
        let preferred = hud
            .as_deref()
            .and_then(|hud| hud.get("settings"))
            .and_then(|settings| settings.get("defaultPromptAgentId"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|id| BOX_AGENTS.contains(id))
            .unwrap_or(DEFAULT_PROMPT_AGENT_ID)
            .to_string();
        let Some(agent) = resolve_sidebar_agent(hud.as_deref(), &preferred)
            .or_else(|| {
                BOX_AGENTS
                    .iter()
                    .find_map(|id| resolve_sidebar_agent(hud.as_deref(), id))
            })
            .filter(|agent| agent.launch_command().is_some())
        else {
            self.gx_store_create_toast(
                "warning",
                "Couldn't set up a cloud box",
                Some("Turn on Claude or Codex in Settings > Agents first."),
                cx,
            );
            return;
        };
        let runtime_settings = first_prompt_title_runtime_settings(
            &self.gx_store_title_generation_settings(),
            hud.as_deref(),
            None,
            Some(SETUP_PROMPT),
        );
        let params = agent_record_params(
            &agent,
            &project_id,
            "",
            runtime_settings,
            &AgentRecordOptions {
                draft: true,
                title: Some("Set up cloud box".to_string()),
                ..AgentRecordOptions::default()
            },
            &ghostex_gx_core::agent_session_default_title(Some(&agent.name)),
        );
        let asked = self.gx_store_asked_from();
        cx.spawn(async move |this, cx| {
            let created = gx_rpc(None, "/api/createAgentSession", params).await;
            let created = match created {
                Ok(response) => created_session(&response, Some(&project_id)),
                Err(error) => {
                    let _ = this.update(cx, |this, cx| {
                        this.gx_store_create_toast(
                            "error",
                            "Couldn't set up a cloud box",
                            Some(&error.message),
                            cx,
                        )
                    });
                    return;
                }
            };
            let Some((_, session_id)) = created else {
                return;
            };
            // The tray opens on Cloud Box.
            let _ = gx_rpc(
                None,
                "/api/draftWorktree",
                json!({
                    "projectId": project_id,
                    "sessionId": session_id,
                    "remember": { "mode": "cloudBox" },
                }),
            )
            .await;
            let _ = this.update(cx, |this, cx| {
                let chat = ghostex_gx_core::SessionKey::local(&project_id, &session_id);
                if !this.gx_store_open_created_session(&asked, &chat, false, Some("chat"), cx) {
                    return;
                }
                this.gx_store_create_toast(
                    "info",
                    "Check the setup prompt, then press Enter to start the cloud box.",
                    None,
                    cx,
                );
            });
        })
        .detach();
    }
}
