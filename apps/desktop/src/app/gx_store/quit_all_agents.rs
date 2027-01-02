//! Quit All Agents, from the sidebar menu's Ghostex rows, Quick Access and the macOS menu bar: asks
//! this computer's gxserver to stop every agent and says what came of it. The app, the server and
//! the terminals stay, and so do the chats.
//!
//! SEE-ALSO: packages/gx-core/src/app_lifecycle.rs (the row, its tooltip and the user's decision).

use std::{
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};

use ghostex_gx_core::SessionKey;
use ghostex_i18n::{tr, tr_args};
use serde_json::{Value, json};

use super::rpc::gx_rpc_with_timeout;
use crate::GhostexGpuiApp;

/// gxserver waits for each agent to end, which takes long with a hundred of them.
const STOP_ALL_TIMEOUT: Duration = Duration::from_secs(120);

/// One toast: "Stopping…", then what came of it in the same place.
const TOAST_ID: &str = "quit-all-agents";

/// How many of the chats that still run the toast names.
const NAMED_CHATS: usize = 3;

/// A stop is under way, in whichever window it was asked for.
static STOPPING: AtomicBool = AtomicBool::new(false);

impl GhostexGpuiApp {
    /// The macOS menu bar's Quit All Agents. A menu there closes on the click, so its row can't ask
    /// "Are you sure?" in its own place, and the same question comes in a dialog.
    pub(crate) fn ask_to_quit_all_agents(
        &mut self,
        window: &mut gpui::Window,
        cx: &mut gpui::Context<Self>,
    ) {
        // What the row's tooltip says in the sidebar menu.
        let what = ghostex_gx_core::APP_LIFECYCLE_ACTIONS
            .iter()
            .find(|action| action.id == ghostex_gx_core::QUIT_ALL_AGENTS_ACTION)
            .map(|action| tr(action.hint));
        let answer = window.prompt(
            gpui::PromptLevel::Warning,
            tr("Are you sure?"),
            what,
            &[tr("Quit All Agents"), tr("Cancel")],
            cx,
        );
        cx.spawn(async move |this, cx| {
            if answer.await == Ok(0) {
                let _ = this.update(cx, |this, cx| this.quit_all_agents(cx));
            }
        })
        .detach();
    }

    pub(crate) fn quit_all_agents(&mut self, cx: &mut gpui::Context<Self>) {
        if STOPPING.swap(true, Ordering::AcqRel) {
            return;
        }
        self.quit_all_agents_toast("info", tr("Stopping all agents…"), None, true, cx);
        cx.spawn(async move |this, cx| {
            let answer = gx_rpc_with_timeout(
                None,
                "/api/stopAllAgents",
                json!({"confirmedInMenu": true}),
                STOP_ALL_TIMEOUT,
            )
            .await;
            STOPPING.store(false, Ordering::Release);
            let _ = this.update(cx, |this, cx| match answer {
                Ok(result) => this.say_all_agents_stopped(&result, cx),
                Err(error) => this.quit_all_agents_toast(
                    "error",
                    tr("Couldn't stop all agents"),
                    Some(tr(&error.message).to_string()),
                    true,
                    cx,
                ),
            });
        })
        .detach();
    }

    /// `result` is `{stopped: number, stillRunning: ["<projectId>:<sessionId>"]}`.
    fn say_all_agents_stopped(&mut self, result: &Value, cx: &mut gpui::Context<Self>) {
        let stopped = result["stopped"].as_u64().unwrap_or_default().to_string();
        let running: Vec<&str> = result["stillRunning"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .collect();
        if !running.is_empty() {
            let chats = self.chats_still_running(&running);
            let told = tr_args(
                "Stopped: {count}. Still running: {chats}.",
                &[("count", &stopped), ("chats", &chats)],
            );
            self.quit_all_agents_toast(
                "warning",
                tr("Some agents still run"),
                Some(told),
                true,
                cx,
            );
            return;
        }
        let title = match stopped.as_str() {
            "0" => {
                self.quit_all_agents_toast("info", tr("No agents were running"), None, false, cx);
                return;
            }
            "1" => tr("1 agent stopped").to_string(),
            _ => tr_args("{count} agents stopped", &[("count", &stopped)]),
        };
        let next = tr("Resume the chats you want.").to_string();
        self.quit_all_agents_toast("success", &title, Some(next), false, cx);
    }

    /// "Fix the login, Write the docs and 4 more"; only how many when none of them has a name here.
    fn chats_still_running(&self, running: &[&str]) -> String {
        let presentation = self.gx_store.core.presentation();
        let names: Vec<String> = running
            .iter()
            .filter_map(|chat| {
                let (project_id, session_id) = chat.split_once(':')?;
                let chat = presentation.session(&SessionKey::local(project_id, session_id))?;
                [
                    chat.display_title.as_deref(),
                    chat.primary_title.as_deref(),
                    Some(chat.title.as_str()),
                ]
                .into_iter()
                .flatten()
                .map(str::trim)
                .find(|title| !title.is_empty())
                .map(str::to_string)
            })
            .take(NAMED_CHATS)
            .collect();
        let more = (running.len() - names.len()).to_string();
        match (names.is_empty(), more.as_str()) {
            (true, _) => more,
            (false, "0") => names.join(", "),
            (false, _) => tr_args(
                "{names} and {count} more",
                &[("names", &names.join(", ")), ("count", &more)],
            ),
        }
    }

    fn quit_all_agents_toast(
        &mut self,
        level: &str,
        title: &str,
        description: Option<String>,
        stays: bool,
        cx: &mut gpui::Context<Self>,
    ) {
        let mut toast = json!({
            "type": "toast",
            "toastId": TOAST_ID,
            "level": level,
            "title": title,
            "persistent": stays,
        });
        if let Some(description) = description {
            toast["description"] = json!(description);
        }
        self.receive_gpui_sidebar_toast_bridge_message(&toast, cx);
    }
}
