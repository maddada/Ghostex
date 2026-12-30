//! "Set Up…" and "Sign In…" of a plan. Pictures are made with the CLI's own login, so Codex's
//! sign-in runs here (`/api/agentSignIn`, server/src/agent_sign_in.rs): its page opens in the
//! browser and ends by itself. Antigravity's ends on a code, which Settings > Accounts has the box
//! for, and a missing CLI is installed on Settings > Agents.
use super::super::super::fields::{ButtonVariant, settings_button};
use super::super::super::model::SettingsTabId;
use super::super::super::palette::SettingsPalette;
use super::super::super::store::store_gxserver_rpc;
use super::MediaGenTab;
use gpui::{AnyElement, Context, Task};
use serde_json::{Value, json};
use std::time::Duration;

const POLL: Duration = Duration::from_secs(2);
const TIMEOUT: Duration = Duration::from_secs(20);
/// The Agents page's list, where a CLI is installed.
const AGENT_LIST: &str = "agentList";

/// A sign-in that runs in the browser.
pub(super) struct PlanSignIn {
    pub(super) agent: &'static str,
    _poll: Option<Task<()>>,
}

impl MediaGenTab {
    pub(super) fn set_up_plan(
        &mut self,
        agent: &'static str,
        installed: bool,
        elsewhere: Option<&str>,
        cx: &mut Context<Self>,
    ) {
        let there = elsewhere.is_some();
        if installed && agent == "codex" && !there {
            self.sign_in = Some(PlanSignIn { agent, _poll: None });
            self.ask_sign_in("start", cx);
            cx.notify();
            return;
        }
        // The page opens on the computer whose plan is used.
        #[cfg(not(ghostex_web))]
        let machine = elsewhere.and_then(
            crate::app::remote_conn::connected_computers::gpui_remote_machine_for_server_id,
        );
        #[cfg(ghostex_web)]
        let machine = None;
        self.store.update(cx, |store, cx| {
            store.set_picked_machine(machine, cx);
            if !installed {
                store.scroll_to_section(SettingsTabId::Agents, AGENT_LIST, cx);
                return;
            }
            if agent == "antigravity" && !there {
                store.request_mut().accounts_sign_in = Some(agent.to_string());
            }
            store.set_active_tab(SettingsTabId::Accounts, cx);
        });
    }

    pub(super) fn stop_sign_in_button(
        &mut self,
        p: &SettingsPalette,
        agent: &'static str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        settings_button(
            p,
            format!("media-gen-stop-sign-in-{agent}"),
            "Cancel",
            None,
            ButtonVariant::Outline,
            false,
            None,
            |page: &mut Self, _window, cx| {
                page.ask_sign_in("cancel", cx);
                page.sign_in = None;
                cx.notify();
            },
            cx,
        )
    }

    fn ask_sign_in(&mut self, operation: &'static str, cx: &mut Context<Self>) {
        let Some(agent) = self.sign_in.as_ref().map(|step| step.agent) else {
            return;
        };
        let this = cx.weak_entity();
        store_gxserver_rpc(
            &self.store.clone(),
            "/api/agentSignIn",
            json!({ "agentId": agent, "operation": operation }),
            TIMEOUT,
            move |result, cx| {
                let _ = this.update(cx, |page, cx| page.sign_in_answered(agent, result, cx));
            },
            cx,
        );
    }

    fn sign_in_answered(
        &mut self,
        agent: &'static str,
        result: Result<Value, String>,
        cx: &mut Context<Self>,
    ) {
        if self.sign_in.as_ref().is_none_or(|step| step.agent != agent) {
            return;
        }
        let ended = match &result {
            Ok(answer) => answer["signedIn"] == true || answer["signingIn"] != true,
            Err(_) => true,
        };
        if !ended {
            let poll = cx.spawn(async move |this, cx| {
                cx.background_executor().timer(POLL).await;
                let _ = this.update(cx, |page, cx| page.ask_sign_in("status", cx));
            });
            self.sign_in = Some(PlanSignIn {
                agent,
                _poll: Some(poll),
            });
            return;
        }
        self.sign_in = None;
        match result {
            Ok(answer) if answer["signedIn"] == true => self.acted = true,
            Ok(_) => self.toast_error(
                "The sign-in didn't finish",
                "Press Sign In to try again.",
                cx,
            ),
            Err(error) => self.toast_error("The sign-in didn't start", &error, cx),
        }
        self.reload(cx);
        cx.notify();
    }
}
