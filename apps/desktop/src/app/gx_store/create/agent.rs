//! An agent launch from the sidebar's launcher, a project header, a machine tab's launcher, the New
//! Thread picker, a launch with an account and the Hooks Required dialog, performed in Rust
//! (`requestAgentSessionLaunch`, `confirmAgentHookLaunch` and `createAgentSession` in the old
//! runtime).
//!
//! The order is the runtime's: the agent's hooks are checked first (`/api/readAgentHookStatus`),
//! and hooks that are not installed open the Hooks Required dialog instead of launching; a remote
//! project launches on its machine, which resolves the command; this computer creates a draft row
//! with the agent's own command and opens it, and the attach path starts the CLI.
//!
//! CDXC:AgentLauncher 2026-09-14 DECISION:
//! User: starting a new agent from Docs, Code, Browser, or any other non-Agents view must keep that view selected.
//! Both local and remote launches use keepView through native attachment so startup completion preserves the view too.
//!
//! CDXC:PlatformSupport 2026-08-11:
//! Windows agent creation and attachment must stay in the Rust-owned WSL gxserver path. Splitting
//! creation across two transports can address different backend state during WSL bootstrap and
//! leaves the project-header click with no materialized terminal. Only the bounded project and
//! agent ids plus the user's interface preference go to `receive_sidebar_create_project_agent_payload`,
//! which resolves the configured command, starts the provider, obtains its attach plan, and opens
//! the exact tab.
//!
//! SEE-ALSO: packages/gx-core/src/session_create/agents.rs and params.rs,
//! apps/desktop/src/app/gx_store/create/focus_created.rs.

use crate::app::gx_store::unified_new_session::{PendingDraftMove, with_moved_draft_text};
use std::sync::Arc;
use std::time::Duration;

use ghostex_gx_core::{
    ProjectKey, SessionKey, TitleGenerationSettings, agent_session_default_title, created_session,
    created_session_is_native_chat, default_agent_id_for_icon, first_prompt_title_runtime_settings,
    is_agentbox_run_location, local_agent_launch_params, remote_agent_launch_params,
    remote_launch_agent_id, replacing_empty_sessions, resolve_sidebar_agent, start_provider_params,
    with_run_location,
};
use serde_json::{Value, json};

use super::super::gx_rpc;
use super::start::{Landed, Start, StartProblem, StartWhat};
use super::terminal::{FOLDER_IS_GONE, NOT_NAMED, REMOTE_TIMEOUT};
use crate::GhostexGpuiApp;
use crate::app::helpers::gpui_remote_machine_name_from_settings;
use crate::app::remote_conn::sidebar_rpc::{
    GPUI_REMOTE_HOOKS_UPDATE_REQUIRED, GpuiRemoteSidebarRpcMode,
    gpui_remote_sidebar_rpc_failure_reason,
};
use crate::shared_settings;

/// `installAgentHooks` on a remote machine waited this long.
const REMOTE_HOOK_INSTALL_TIMEOUT: Duration = Duration::from_secs(120);
/// `startRemoteAgentSessionAndSendPrompt`'s timeout.
const REMOTE_START_TIMEOUT: Duration = Duration::from_secs(15);

/// What a hook check or an install answered.
enum HookAnswer {
    Status(Value),
    Failed(String),
}

fn hook_failure_message(error: &str, remote_name: Option<&str>) -> String {
    if error == GPUI_REMOTE_HOOKS_UPDATE_REQUIRED {
        return format!(
            "Update Ghostex on {}, then try again.",
            remote_name.unwrap_or("the remote computer")
        );
    }
    let message = error
        .trim()
        .chars()
        .filter(|ch| !ch.is_control())
        .take(180)
        .collect::<String>();
    if message.is_empty() || message == "Remote gxserver request failed." {
        "Could not reach the remote computer. Reconnect it and try again.".to_string()
    } else if message == crate::app::helpers::GPUI_REMOTE_GXSERVER_BUSY {
        format!(
            "{} was busy. Try again in a moment.",
            remote_name.unwrap_or("The remote computer")
        )
    } else {
        message
    }
}

impl GhostexGpuiApp {
    /// Clears cached hook-status verification for `machine_id` (or local when `None`), either for
    /// specific `agent_ids` or for every agent on that computer.
    pub(crate) fn gx_store_clear_verified_hook_agents(
        &mut self,
        machine_id: Option<&str>,
        agent_ids: Option<&[String]>,
    ) {
        let machine_key = machine_id.unwrap_or(ghostex_gx_core::LOCAL_MACHINE_ID);
        self.gx_store.create.verified_hook_agents.retain(|(m, a)| {
            if m != machine_key {
                return true;
            }
            match agent_ids {
                Some(ids) => !ids.iter().any(|id| id == a),
                None => false,
            }
        });
    }

    /// The sidebar HUD the launch reads its agents from, the same document the launcher's menus
    /// are built from (runtime_facts.rs).
    pub(crate) fn gx_store_launch_hud(&self) -> Option<Arc<Value>> {
        self.gx_store.runtime_facts.hud.clone()
    }

    pub(super) fn gx_store_title_generation_settings(&self) -> TitleGenerationSettings {
        let snapshot = shared_settings::shared_sidebar_settings_snapshot();
        TitleGenerationSettings::from_settings(&Value::Object(snapshot.object().clone()))
    }

    /// `resolveEffectivePreferredAgentInterface(settings, agentId)`.
    pub(crate) fn gx_store_preferred_interface(&self, agent_id: &str) -> String {
        self.gx_store_preferred_interface_settings()
            .resolve(Some(agent_id))
            .unwrap_or("terminal")
            .to_string()
    }

    /// A `runSidebarAgent` host message (the New Thread picker, the launcher's run, a launch with an
    /// account). The launched agent becomes the launcher's highlighted one first, as the host
    /// message door did before the handler ran.
    ///
    /// CDXC:AgentLauncher 2026-09-09 WHY:
    /// Remembers `agent_id` as the pick for the project and the Space of `group_id` (the active
    /// project when it names none), and as the last pick anywhere (gx-core's `agent_choice.rs`):
    /// the agent New Agent Session and the sidebar's launchers start next.
    pub(crate) fn gx_store_remember_agent_pick(
        &mut self,
        agent_id: &str,
        group_id: Option<&str>,
        cx: &mut gpui::Context<Self>,
    ) {
        let place = self.gx_store_agent_choice_place(group_id);
        let mut choices = super::super::read_agent_choices();
        choices.remember(agent_id, &place);
        self.gx_store_save_agent_choices(choices, cx);
    }

    /// Takes changed agent choices at once (the header buttons, New Agent Session) and stores them
    /// in the background.
    pub(crate) fn gx_store_save_agent_choices(
        &mut self,
        choices: ghostex_gx_core::AgentChoices,
        cx: &mut gpui::Context<Self>,
    ) {
        if let Some(last) = choices.last.clone() {
            self.note_primary_agent_launcher(&last, &choices);
        } else {
            #[cfg(not(ghostex_web))]
            self.gx_store_note_agent_choices(&choices);
        }
        #[cfg(not(ghostex_web))]
        self.gx_store_begin_agent_choices_write();
        let background = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            background
                .spawn(async move { super::super::write_agent_choices(&choices) })
                .await;
            // The launcher key is one of the menu host's two values; a launch is the write that
            // command names, so the next install re-reads it.
            let _ = this.update(cx, |this, cx| {
                this.gx_store_note_menu_host_write(
                    &json!({ "type": "projectAction", "action": "agent" }),
                );
                #[cfg(not(ghostex_web))]
                this.gx_store_finish_agent_choices_write(cx);
                #[cfg(ghostex_web)]
                let _ = cx;
            });
        })
        .detach();
    }

    /// A launch forwarded from the New Thread picker must also become the sidebar's highlighted
    /// default agent, which is read from the launcher key in client storage.
    ///
    /// CDXC:AgentLauncher 2026-10-15 WHY:
    /// The app's own field (New Agent Session and the New Thread picker's order) is set here with the key, so every launcher door updates both. Only the picker's own path set it before, so a launch from the project row's agent menu left Cmd+Shift+O starting the previous agent until the app restarted.
    pub(crate) fn gx_store_run_sidebar_agent_message(
        &mut self,
        message: &Value,
        cx: &mut gpui::Context<Self>,
    ) {
        let Some(agent_id) = message.get("agentId").and_then(Value::as_str) else {
            return;
        };
        let agent_id = agent_id.to_string();
        let group_id = message.get("groupId").and_then(Value::as_str);
        if message.get("standsIn").and_then(Value::as_bool) != Some(true) {
            self.gx_store_remember_agent_pick(&agent_id, group_id, cx);
        }
        let account_id = message.get("accountId").and_then(Value::as_str);
        let run_location = message
            .get("runLocation")
            .and_then(Value::as_str)
            .filter(|location| is_agentbox_run_location(Some(location)));
        if let Some(run_location) = run_location {
            // CDXC:AgentBox 2026-10-01 WHY: a box session gets no Ghostex hooks (agentbox keeps the
            // host's hooks out of the box), so the Hooks Required check is skipped, and no account
            // goes with it: the box signs in on its own.
            self.gx_store.create.counters.agent_launches += 1;
            self.gx_store_launch_agent_from_sidebar(
                &agent_id,
                group_id,
                None,
                Some(run_location),
                None,
                cx,
            );
            return;
        }
        self.gx_store_request_agent_launch(&agent_id, group_id, account_id, cx);
    }

    /// `requestAgentSessionLaunch(agentId, groupId, accountId)`: the hook check, then the dialog or
    /// the launch.
    pub(crate) fn gx_store_request_agent_launch(
        &mut self,
        agent_id: &str,
        group_id: Option<&str>,
        account_id: Option<&str>,
        cx: &mut gpui::Context<Self>,
    ) {
        self.gx_store_request_agent_launch_with_draft(agent_id, group_id, account_id, None, cx);
    }

    /// [`Self::gx_store_request_agent_launch`] with text for the new agent's chat box (a sidebar
    /// extension's `newAgent` action). The draft rides this launch alone, through the Hooks
    /// Required dialog too, so a launch that stops early (the dialog closed, the agent missing)
    /// takes it with it instead of leaving it for a later launch.
    pub(crate) fn gx_store_request_agent_launch_with_draft(
        &mut self,
        agent_id: &str,
        group_id: Option<&str>,
        account_id: Option<&str>,
        first_input_draft: Option<&str>,
        cx: &mut gpui::Context<Self>,
    ) {
        self.gx_store_launch_agent_for(
            agent_id,
            group_id,
            account_id,
            None,
            first_input_draft,
            None,
            cx,
        );
    }

    /// `pending` is the row of a chat that did not start and is tried again (failed_start.rs).
    #[allow(clippy::too_many_arguments)]
    pub(super) fn gx_store_launch_agent_for(
        &mut self,
        agent_id: &str,
        group_id: Option<&str>,
        account_id: Option<&str>,
        run_location: Option<&str>,
        first_input_draft: Option<&str>,
        pending: Option<SessionKey>,
        cx: &mut gpui::Context<Self>,
    ) {
        // One with a place to run was asked about its hooks already (`confirmAgentHookLaunch`).
        if run_location.is_some() {
            self.gx_store_create_agent_session_with_pending(
                agent_id,
                group_id,
                account_id,
                run_location,
                first_input_draft,
                pending,
                cx,
            )
            .detach();
            return;
        }
        self.gx_store.create.counters.agent_launches += 1;
        let hud = self.gx_store_launch_hud();
        let normalized = agent_id.trim().to_string();
        // A project on another computer launches that computer's own agent (GitHub #1839).
        let remote_hud = group_id
            .and_then(ProjectKey::parse_sidebar_group_id)
            .and_then(|project| project.machine.remote_id().map(str::to_string))
            .and_then(|machine_id| self.gx_store_remote_sidebar_hud(&machine_id));
        let agent = resolve_sidebar_agent(remote_hud, agent_id)
            .or_else(|| resolve_sidebar_agent(hud.as_deref(), agent_id));
        let hook_agent_id = agent
            .as_ref()
            .and_then(|agent| default_agent_id_for_icon(agent.icon.as_deref()));
        let (Some(agent), Some(hook_agent_id)) = (agent, hook_agent_id) else {
            self.gx_store_create_agent_session_with_pending(
                agent_id,
                group_id,
                account_id,
                None,
                first_input_draft,
                pending,
                cx,
            )
            .detach();
            return;
        };
        if normalized.is_empty() || hook_agent_id == "zcode" {
            self.gx_store_create_agent_session_with_pending(
                agent_id,
                group_id,
                account_id,
                None,
                first_input_draft,
                pending,
                cx,
            )
            .detach();
            return;
        }
        let remote = group_id
            .and_then(ProjectKey::parse_sidebar_group_id)
            .and_then(|project| project.machine.remote_id().map(str::to_string));
        let machine_key = remote
            .clone()
            .unwrap_or_else(|| ghostex_gx_core::LOCAL_MACHINE_ID.to_string());
        // Skip the blocking hook-status RPC when the user already declined hooks for this agent,
        // when this computer runs the agent in Native (non-cli) mode (where hooks are not required
        // and `/api/createAgentSession` still checks CLI presence), or when this app run has
        // already verified hooks as installed/notRequired on this computer.
        let local_native_mode = remote.is_none() && {
            let settings = shared_settings::shared_sidebar_settings_snapshot();
            ghostex_settings_catalog::agents_in_terminal::runs_native(
                settings.object(),
                hook_agent_id,
            ) == Some(true)
        };
        if agent_hooks_declined(hook_agent_id)
            || local_native_mode
            || self
                .gx_store
                .create
                .verified_hook_agents
                .contains(&(machine_key.clone(), hook_agent_id.to_string()))
        {
            self.gx_store_create_agent_session_with_pending(
                agent_id,
                group_id,
                account_id,
                None,
                first_input_draft,
                pending,
                cx,
            )
            .detach();
            return;
        }
        let start = {
            let resolved_group = group_id
                .map(str::to_string)
                .or_else(|| self.gx_store_new_session_default_group_id());
            let target_project = resolved_group
                .as_deref()
                .and_then(ProjectKey::parse_sidebar_group_id)
                .or_else(|| {
                    self.gx_store_active_local_project_id()
                        .map(ProjectKey::local)
                });
            target_project.map(|project| {
                let title_name = if project.machine.is_local() {
                    self.gx_store_bot_name(&project.project_id, &agent.agent_id)
                        .unwrap_or_else(|| agent.name.clone())
                } else {
                    agent.name.clone()
                };
                Start {
                    project,
                    what: StartWhat::Agent {
                        launch_id: agent_id.to_string(),
                        group_id: group_id.map(str::to_string),
                        account_id: account_id.map(str::to_string),
                        run_location: None,
                        first_input_draft: first_input_draft.map(str::to_string),
                        draft_move: None,
                    },
                    title: agent_session_default_title(Some(&title_name)),
                    agent_id: Some(agent.agent_id.clone()),
                    agent_icon: agent.icon.clone(),
                    agent_name: Some(agent.name.clone()),
                    asked: None,
                }
            })
        };
        let pending = pending.or_else(|| self.gx_store_stage_start(start.as_ref()?, true, cx));
        let params = json!({ "agentIds": [hook_agent_id] });
        let status = self.gx_store_hook_call(remote, "/api/readAgentHookStatus", params, None, cx);
        let agent_id = agent_id.to_string();
        let group_id = group_id.map(str::to_string);
        let account_id = account_id.map(str::to_string);
        let first_input_draft = first_input_draft.map(str::to_string);
        cx.spawn(async move |this, cx| {
            let answer = status.await;
            let _ = this.update(cx, |this, cx| {
                let status = match answer {
                    HookAnswer::Status(status) => status,
                    HookAnswer::Failed(error) => {
                        let problem = if error == GPUI_REMOTE_HOOKS_UPDATE_REQUIRED {
                            let name = remote_computer_name_of_group(group_id.as_deref());
                            StartProblem::refused(hook_failure_message(&error, name.as_deref()))
                        } else {
                            StartProblem::unanswered(error)
                        };
                        let Some(mut start) = start else {
                            return;
                        };
                        if let StartWhat::Agent { draft_move, .. } = &mut start.what {
                            *draft_move = this.gx_store.unified_sidebar.pending_draft_move.take();
                        }
                        this.gx_store_start_failed(pending, start, problem, cx);
                        return;
                    }
                };
                let row_status = status
                    .get("agents")
                    .and_then(Value::as_array)
                    .and_then(|rows| {
                        rows.iter().find(|row| {
                            row.get("agentId").and_then(Value::as_str) == Some(hook_agent_id)
                        })
                    })
                    .map(|row| {
                        row.get("status")
                            .and_then(Value::as_str)
                            .unwrap_or_default()
                    });
                if matches!(row_status, Some("installed" | "notRequired")) {
                    this.gx_store
                        .create
                        .verified_hook_agents
                        .insert((machine_key.clone(), hook_agent_id.to_string()));
                }
                // CDXC:Onboarding 2026-12-06 DECISION: (moved here when onboarding v2 removed its
                // Agents step) User, approving `unblock_step1`: "Install in setup; ask here only
                // for agents added later". An agent that needs Ghostex's helper asks once to
                // connect it when it starts, and a Not now there is remembered for that agent.
                let declined = agent_hooks_declined(hook_agent_id);
                // `notRequired`: Ghostex follows the agent without its hook
                // (CDXC:AgentHooks 2026-11-12 in server/src/agent_hooks/hook_free.rs).
                if declined
                    || matches!(
                        row_status,
                        None | Some("installed" | "cliMissing" | "notRequired")
                    )
                {
                    this.gx_store_create_agent_session_with_pending(
                        &agent_id,
                        group_id.as_deref(),
                        account_id.as_deref(),
                        None,
                        first_input_draft.as_deref(),
                        pending,
                        cx,
                    )
                    .detach();
                    return;
                }
                // What is typed stays with its card, which the answer tries again.
                let kept = start.and_then(|mut start| {
                    if let StartWhat::Agent { draft_move, .. } = &mut start.what {
                        draft_move.clone_from(&this.gx_store.unified_sidebar.pending_draft_move);
                    }
                    let problem = StartProblem::refused(HOOKS_NOT_ANSWERED);
                    this.gx_store_start_has_its_notice(pending, start, problem, cx)
                });
                this.gx_store.create.counters.hook_dialogs += 1;
                let mut open = json!({
                    "agentId": normalized,
                    "agentName": agent.name,
                    "hookAgentId": hook_agent_id,
                    "modal": "agentHooksRequired",
                    "type": "open",
                });
                if let Some(group_id) = &group_id {
                    open["groupId"] = json!(group_id);
                }
                if let Some(account_id) = &account_id {
                    open["accountId"] = json!(account_id);
                }
                if let Some(draft) = &first_input_draft {
                    open["firstInputDraft"] = json!(draft);
                }
                if let Some(kept) = &kept {
                    this.gx_store.unified_sidebar.pending_draft_move = None;
                    open["startRow"] = json!(kept.session_id);
                }
                this.open_app_modal_from_bridge(open, cx);
            });
        })
        .detach();
    }

    /// `confirmAgentHookLaunch(message)`: the Hooks Required dialog's answer.
    ///
    /// CDXC:AgentHooks 2026-11-02 DECISION: User: "make the toast say why it failed (timeout, the remote's error text, or which agent didn't install), short and in plain words."
    pub(super) fn gx_store_confirm_agent_hook_launch(
        &mut self,
        message: &Value,
        cx: &mut gpui::Context<Self>,
    ) {
        let text = |key: &str| message.get(key).and_then(Value::as_str).map(str::to_string);
        let (Some(agent_id), Some(hook_agent_id)) = (text("agentId"), text("hookAgentId")) else {
            return;
        };
        let group_id = text("groupId");
        let account_id = text("accountId");
        let first_input_draft = text("firstInputDraft");
        let start_row = text("startRow");
        let hud = self.gx_store_launch_hud();
        let agent_name = resolve_sidebar_agent(hud.as_deref(), &agent_id)
            .map(|agent| agent.name)
            .unwrap_or_else(|| agent_id.clone());
        let install_hooks = message.get("installHooks").and_then(Value::as_bool) == Some(true);
        remember_agent_hooks_answer(&hook_agent_id, install_hooks);
        if !install_hooks {
            self.gx_store_create_toast(
                "warning",
                &format!("Install hooks for {agent_name}"),
                Some(HOOKS_DECLINED_DETAIL),
                cx,
            );
            if let Some(row) = &start_row {
                self.gx_store_try_row_again(row, cx);
                return;
            }
            self.gx_store_launch_agent_from_sidebar(
                &agent_id,
                group_id.as_deref(),
                account_id.as_deref(),
                None,
                first_input_draft.as_deref(),
                cx,
            );
            return;
        }
        let remote = group_id
            .as_deref()
            .and_then(ProjectKey::parse_sidebar_group_id)
            .and_then(|project| project.machine.remote_id().map(str::to_string));
        let remote_name = remote
            .as_deref()
            .and_then(gpui_remote_machine_name_from_settings);
        let install = self.gx_store_hook_call(
            remote,
            "/api/installAgentHooks",
            json!({ "agentIds": [hook_agent_id] }),
            Some(REMOTE_HOOK_INSTALL_TIMEOUT),
            cx,
        );
        cx.spawn(async move |this, cx| {
            let answer = install.await;
            let _ = this.update(cx, |this, cx| {
                let title = format!("Could not install {agent_name} hooks");
                let result = match answer {
                    HookAnswer::Status(result) => result,
                    HookAnswer::Failed(error) => {
                        this.gx_store_create_toast(
                            "error",
                            &title,
                            Some(&hook_failure_message(&error, remote_name.as_deref())),
                            cx,
                        );
                        return;
                    }
                };
                let status = result
                    .get("agents")
                    .and_then(Value::as_array)
                    .and_then(|rows| {
                        rows.iter().find(|row| {
                            row.get("agentId").and_then(Value::as_str)
                                == Some(hook_agent_id.as_str())
                        })
                    })
                    .and_then(|row| row.get("status"))
                    .and_then(Value::as_str);
                if status != Some("installed") {
                    let computer = remote_name
                        .clone()
                        .unwrap_or_else(crate::host_name::local_computer_name);
                    let reason = match status {
                        Some("cliMissing") => {
                            format!("Ghostex could not find the {agent_name} CLI on {computer}.")
                        }
                        Some("updateRequired") => {
                            format!("{agent_name} hooks still need an update on {computer}.")
                        }
                        _ => format!("{agent_name} hooks were not installed on {computer}."),
                    };
                    this.gx_store_create_toast("error", &title, Some(&reason), cx);
                    return;
                }
                if let Some(row) = &start_row {
                    this.gx_store_try_row_again(row, cx);
                    return;
                }
                this.gx_store_launch_agent_from_sidebar(
                    &agent_id,
                    group_id.as_deref(),
                    account_id.as_deref(),
                    None,
                    first_input_draft.as_deref(),
                    cx,
                );
            });
        })
        .detach();
    }

    /// A hook status read or install, on this computer or down the project's machine tunnel.
    fn gx_store_hook_call(
        &mut self,
        remote: Option<String>,
        path: &'static str,
        params: Value,
        remote_timeout: Option<Duration>,
        cx: &mut gpui::Context<Self>,
    ) -> gpui::Task<HookAnswer> {
        match remote {
            Some(machine_id) => {
                let task = self.start_gpui_remote_sidebar_rpc(
                    &machine_id,
                    path,
                    Some(params),
                    remote_timeout.unwrap_or(REMOTE_TIMEOUT),
                    GpuiRemoteSidebarRpcMode::Awaited,
                    cx,
                );
                cx.background_executor().spawn(async move {
                    match task.await {
                        Ok(value) => HookAnswer::Status(value),
                        Err(error) => HookAnswer::Failed(error),
                    }
                })
            }
            None => cx.background_executor().spawn(async move {
                match gx_rpc(None, path, params).await {
                    Ok(value) => HookAnswer::Status(value),
                    Err(error) => HookAnswer::Failed(error.message),
                }
            }),
        }
    }

    /// `createAgentSessionFromSidebarLaunch`: every group launches into its own project.
    /// `run_location` names an agentbox box.
    fn gx_store_launch_agent_from_sidebar(
        &mut self,
        agent_id: &str,
        group_id: Option<&str>,
        account_id: Option<&str>,
        run_location: Option<&str>,
        first_input_draft: Option<&str>,
        cx: &mut gpui::Context<Self>,
    ) {
        self.gx_store_create_agent_session_at(
            agent_id,
            group_id,
            account_id,
            run_location,
            first_input_draft,
            cx,
        )
        .detach();
    }

    /// `createAgentSession(agentId, groupId = this.activeGroupId, accountId)`.
    pub(super) fn gx_store_create_agent_session(
        &mut self,
        agent_id: &str,
        group_id: Option<&str>,
        account_id: Option<&str>,
        cx: &mut gpui::Context<Self>,
    ) -> gpui::Task<Result<(), String>> {
        self.gx_store_create_agent_session_at(agent_id, group_id, account_id, None, None, cx)
    }

    /// `createAgentSession` on this computer or, with `run_location`, in an agentbox box: gxserver
    /// gets the location as `runLocation` and the session opens in the terminal, because a box
    /// keeps no transcript on this computer for Chat View to read.
    fn gx_store_create_agent_session_at(
        &mut self,
        agent_id: &str,
        group_id: Option<&str>,
        account_id: Option<&str>,
        run_location: Option<&str>,
        first_input_draft: Option<&str>,
        cx: &mut gpui::Context<Self>,
    ) -> gpui::Task<Result<(), String>> {
        self.gx_store_create_agent_session_with_pending(
            agent_id,
            group_id,
            account_id,
            run_location,
            first_input_draft,
            None,
            cx,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn gx_store_create_agent_session_with_pending(
        &mut self,
        agent_id: &str,
        group_id: Option<&str>,
        account_id: Option<&str>,
        run_location: Option<&str>,
        first_input_draft: Option<&str>,
        pending: Option<SessionKey>,
        cx: &mut gpui::Context<Self>,
    ) -> gpui::Task<Result<(), String>> {
        let group_id = group_id
            .map(str::to_string)
            .or_else(|| self.gx_store_new_session_default_group_id());
        let remote = group_id
            .as_deref()
            .and_then(ProjectKey::parse_sidebar_group_id)
            .filter(|project| !project.machine.is_local());
        // The draft this launch replaces, when the tray's project chip asked for it.
        let draft_move = self.gx_store.unified_sidebar.pending_draft_move.take();
        if let Some(project) = remote {
            self.gx_store_create_remote_agent_session(
                agent_id,
                project,
                account_id,
                run_location,
                draft_move,
                first_input_draft,
                pending,
                cx,
            );
            return gpui::Task::ready(Ok(()));
        }
        // `parseGxserverPresentationProjectGroupId(groupId)` when a group was given, the active
        // project only when none was: a user-made group's id names no project here, as it did.
        let project_id = match group_id.as_deref() {
            Some(group_id) => ProjectKey::parse_sidebar_group_id(group_id)
                .filter(|project| project.machine.is_local())
                .map(|project| project.project_id),
            None => self.gx_store_active_local_project_id(),
        };
        if let Some(project_id) = project_id.as_deref()
            && !self.gx_store_ensure_local_project_path_available(project_id, cx)
        {
            let mut start =
                self.gx_store_start_of_agent(project_id, agent_id, account_id, None, None);
            start.what = StartWhat::Agent {
                launch_id: agent_id.to_string(),
                group_id,
                account_id: account_id.map(str::to_string),
                run_location: run_location.map(str::to_string),
                first_input_draft: first_input_draft.map(str::to_string),
                draft_move,
            };
            self.gx_store_start_has_its_notice(pending, start, StartProblem::no_folder(), cx);
            return gpui::Task::ready(Err(FOLDER_IS_GONE.to_string()));
        }
        let normalized = agent_id.trim().to_string();
        if self.gx_store_creates_the_windows_way(pending.as_ref()) {
            self.gx_store_cancel_pending_session(pending.as_ref(), cx);
            let Some(project_id) = project_id.filter(|_| !normalized.is_empty()) else {
                self.gx_store_create_toast("warning", "Agent unavailable", None, cx);
                return gpui::Task::ready(Ok(()));
            };
            let mut payload = json!({
                "agentId": normalized,
                "preferredInterface": self.gx_store_preferred_interface(&normalized),
                "projectId": project_id,
                "type": "ghostex.gpui.sidebar.createProjectAgent",
                "version": 1,
            });
            if let Some(account_id) = account_id {
                payload["accountId"] = json!(account_id);
            }
            let carried_draft = first_input_draft
                .filter(|draft| !draft.trim().is_empty())
                .or_else(|| {
                    draft_move
                        .as_ref()
                        .map(|moved| moved.text.as_str())
                        .filter(|draft| !draft.trim().is_empty())
                });
            if let Some(draft) = carried_draft {
                payload["firstInputDraft"] = json!(draft);
            }
            if let Some(model) = draft_move
                .as_ref()
                .and_then(|moved| moved.agent_model.as_deref())
                .filter(|value| !value.trim().is_empty())
            {
                payload["agentModel"] = json!(model);
            }
            if let Some(effort) = draft_move
                .as_ref()
                .and_then(|moved| moved.agent_effort.as_deref())
                .filter(|value| !value.trim().is_empty())
            {
                payload["agentEffort"] = json!(effort);
            }
            self.receive_sidebar_create_project_agent_payload_with_draft_move(
                &payload.to_string(),
                draft_move,
                cx,
            );
            return gpui::Task::ready(Ok(()));
        }
        let hud = self.gx_store_launch_hud();
        let what = StartWhat::Agent {
            launch_id: agent_id.to_string(),
            group_id: group_id.clone(),
            account_id: account_id.map(str::to_string),
            run_location: run_location.map(str::to_string),
            first_input_draft: first_input_draft.map(str::to_string),
            draft_move: draft_move.clone(),
        };
        let Some(project_id) = project_id else {
            self.gx_store_cancel_pending_session(pending.as_ref(), cx);
            return gpui::Task::ready(Err("There is no project to start it in.".to_string()));
        };
        let agent = resolve_sidebar_agent(hud.as_deref(), agent_id);
        let Some(agent) = agent.filter(|agent| agent.launch_command().is_some()) else {
            let start = Start {
                project: ProjectKey::local(&project_id),
                what,
                title: agent_session_default_title(None),
                agent_id: Some(normalized),
                agent_icon: None,
                agent_name: None,
                asked: None,
            };
            let why = "Its command isn't set. Choose it in Settings > Agents.";
            self.gx_store_start_failed(pending, start, StartProblem::refused(why), cx);
            return gpui::Task::ready(Err(why.to_string()));
        };
        let title_settings = first_prompt_title_runtime_settings(
            &self.gx_store_title_generation_settings(),
            hud.as_deref(),
            None,
            None,
        );
        // A Hermes session in a bot is named after the bot: gxserver launches the bot's own profile
        // in place of the HUD agent resolved here, whose name may be another bot's.
        let title_name = self
            .gx_store_bot_name(&project_id, &agent.agent_id)
            .unwrap_or_else(|| agent.name.clone());
        let title = agent_session_default_title(Some(&title_name));
        let start = Start {
            project: ProjectKey::local(&project_id),
            what,
            title: title.clone(),
            agent_id: Some(agent.agent_id.clone()),
            agent_icon: agent.icon.clone(),
            agent_name: Some(agent.name.clone()),
            asked: None,
        };
        let mut asked = self.gx_store_asked_from();
        if draft_move.is_some() {
            asked = asked.in_its_place();
        }
        let pending = pending.or_else(|| self.gx_store_stage_start(&start, true, cx));
        let mut params = with_moved_draft_text(
            replacing_empty_sessions(with_run_location(
                local_agent_launch_params(&agent, &project_id, title_settings, account_id, &title),
                run_location,
            )),
            &draft_move,
        );
        if let Some(draft) = first_input_draft.filter(|draft| !draft.trim().is_empty()) {
            params["runtimeSettings"]["firstUserInputDraft"] = json!(draft);
        }
        let preferred_interface = if is_agentbox_run_location(run_location) {
            "terminal".to_string()
        } else {
            self.gx_store_preferred_interface(&agent.agent_id)
        };
        let track_untouched = preferred_interface == "chat"
            && first_input_draft.is_none_or(|draft| draft.trim().is_empty())
            && draft_move
                .as_ref()
                .is_none_or(|moved| moved.text.trim().is_empty());
        let (install_agent_id, install_group_id) = (agent.agent_id.clone(), group_id);
        let install_account_id = account_id.map(str::to_owned);
        cx.spawn(async move |this, cx| {
            let result = gx_rpc(None, "/api/createAgentSession", params).await;
            let mut failure = result.as_ref().err().map(|error| error.message.clone());
            if matches!(&result, Ok(made) if created_session(made, Some(&project_id)).is_none()) {
                failure = Some(NOT_NAMED.to_string());
            }
            let _ = this.update(cx, |this, cx| match result {
                Ok(response) => {
                    let Some((created_project, session_id)) =
                        created_session(&response, Some(&project_id))
                    else {
                        let problem = StartProblem::says(NOT_NAMED);
                        this.gx_store_start_failed(pending, start, problem, cx);
                        return;
                    };
                    let created_project_id = created_project.as_deref().unwrap_or(&project_id);
                    let real_session = SessionKey::local(created_project_id, session_id.as_str());
                    if this.discard_created_session_if_placeholder_closed_by_user(
                        None,
                        created_project_id,
                        &session_id,
                        pending.as_ref(),
                        cx,
                    ) {
                        this.gx_store_cancel_pending_session(pending.as_ref(), cx);
                        return;
                    }
                    #[cfg(ghostex_web)]
                    if let Some(launch) = response
                        .get("launchPresentation")
                        .filter(|v| v["agent"].is_string())
                    {
                        this.chat_presentations
                            .entry(real_session.clone())
                            .or_insert_with(|| launch.clone());
                    }
                    let asked = this.gx_store_asked_for_row(pending.as_ref(), asked);
                    let landed =
                        this.gx_store_finish_pending_create(pending.as_ref(), &real_session, cx);
                    if landed == Landed::Closed {
                        return;
                    }
                    this.claim_agent_launch_placeholder(&real_session, pending.as_ref(), cx);
                    if track_untouched {
                        this.gx_store_track_untouched_draft(real_session.clone());
                    }
                    if landed == Landed::Behind {
                        this.gx_store_finish_draft_move(draft_move, cx);
                        return;
                    }
                    this.gx_store_open_created_session(
                        &asked,
                        &real_session,
                        true,
                        Some(if created_session_is_native_chat(&response) {
                            "chat"
                        } else {
                            &preferred_interface
                        }),
                        cx,
                    );
                    this.gx_store_finish_draft_move(draft_move, cx);
                }
                Err(error) => {
                    let problem = StartProblem::from(&error);
                    if problem.folder_is_gone() {
                        this.gx_store_start_has_its_notice(pending, start, problem, cx);
                        this.gx_store_answer_project_path_unavailable(&project_id, cx);
                    } else if let Some(name) =
                        agent_not_installed_name(error.code.as_deref(), &error.message)
                    {
                        let name = name.to_string();
                        this.gx_store_start_has_its_notice(pending, start, problem, cx);
                        this.show_agent_not_installed_notice(
                            &name,
                            &error.message,
                            Some((
                                &install_agent_id,
                                install_group_id.as_deref(),
                                install_account_id.as_deref(),
                            )),
                            cx,
                        );
                    } else {
                        this.gx_store_start_failed(pending, start, problem, cx);
                    }
                }
            });
            failure.map_or(Ok(()), Err)
        })
    }

    /// The remote half of `createAgentSession`: the machine resolves the command, a Chat-first agent
    /// opens its chat through the native attach, a terminal agent starts its provider.
    #[allow(clippy::too_many_arguments)]
    fn gx_store_create_remote_agent_session(
        &mut self,
        agent_id: &str,
        project: ProjectKey,
        account_id: Option<&str>,
        run_location: Option<&str>,
        draft_move: Option<PendingDraftMove>,
        first_input_draft: Option<&str>,
        pending: Option<SessionKey>,
        cx: &mut gpui::Context<Self>,
    ) {
        let Some(machine_id) = project.machine.remote_id().map(str::to_string) else {
            self.gx_store_cancel_pending_session(pending.as_ref(), cx);
            return;
        };
        let remote_group_id = project.to_sidebar_group_id();
        let normalized = agent_id.trim().to_string();
        if normalized.is_empty() {
            self.gx_store_cancel_pending_session(pending.as_ref(), cx);
            self.cancel_agent_launch_placeholder_for_group(
                pending.as_ref(),
                Some(&remote_group_id),
                cx,
            );
            self.gx_store_create_toast(
                "warning",
                "Remote agent unavailable",
                Some("Choose a configured agent for this remote project."),
                cx,
            );
            return;
        }
        let hud = self.gx_store_launch_hud();
        // The launcher lists that computer's own agents (`MenuHost::for_group`, GitHub #1839): one
        // of them is sent as it is, and that computer resolves its command.
        let remote_agent =
            resolve_sidebar_agent(self.gx_store_remote_sidebar_hud(&machine_id), &normalized);
        let is_remote_agent = remote_agent.is_some();
        let resolved_agent =
            remote_agent.or_else(|| resolve_sidebar_agent(hud.as_deref(), &normalized));
        let agent_name = resolved_agent
            .as_ref()
            .map(|agent| agent.name.clone())
            .unwrap_or_else(|| normalized.clone());
        let agent_icon = resolved_agent.as_ref().and_then(|agent| agent.icon.clone());
        let launch_agent_id = if is_remote_agent {
            normalized.clone()
        } else {
            remote_launch_agent_id(hud.as_deref(), &normalized)
        };
        let title = agent_session_default_title(Some(&agent_name));
        let start = Start {
            project: project.clone(),
            what: StartWhat::Agent {
                launch_id: agent_id.to_string(),
                group_id: Some(remote_group_id.clone()),
                account_id: account_id.map(str::to_string),
                run_location: run_location.map(str::to_string),
                first_input_draft: first_input_draft.map(str::to_string),
                draft_move: draft_move.clone(),
            },
            title: title.clone(),
            agent_id: Some(launch_agent_id.clone()),
            agent_icon,
            agent_name: Some(agent_name.clone()),
            asked: None,
        };
        // A custom agent of this computer that names no built-in agent (by Works like or by its
        // command) has no command on the other computer: say so instead of sending an id it
        // refuses, since only its id may travel (CDXC:RemoteMachines 2026-06-24-17:19).
        if !is_remote_agent
            && launch_agent_id.starts_with("custom-")
            && resolve_sidebar_agent(hud.as_deref(), &launch_agent_id).is_some()
        {
            let why = format!(
                "{agent_name} is a custom command on this computer, so it can't start on another computer. Set its Works like to the agent it runs in Settings > Agents, or use one of the built-in agents."
            );
            self.gx_store_start_failed(pending, start, StartProblem::refused(why), cx);
            return;
        }
        let mut asked = self.gx_store_asked_from();
        if draft_move.is_some() {
            asked = asked.in_its_place();
        }
        let pending = pending.or_else(|| self.gx_store_stage_start(&start, true, cx));
        let title_settings = first_prompt_title_runtime_settings(
            &self.gx_store_title_generation_settings(),
            hud.as_deref(),
            None,
            None,
        );
        // The remote machine's own gxserver runs agentbox for a box launch there.
        let mut params = with_moved_draft_text(
            replacing_empty_sessions(with_run_location(
                remote_agent_launch_params(
                    &launch_agent_id,
                    &project.project_id,
                    title_settings,
                    account_id,
                    &title,
                ),
                run_location,
            )),
            &draft_move,
        );
        // Text for the chat box a caller hands this launch (the low-room fix agent,
        // app/computer_load_warning.rs), staged the way the local launch does.
        if let Some(draft) = first_input_draft.filter(|draft| !draft.trim().is_empty()) {
            params["runtimeSettings"]["firstUserInputDraft"] = json!(draft);
        }
        let chat = !is_agentbox_run_location(run_location)
            && self.gx_store_preferred_interface(&normalized) == "chat";
        let track_untouched = chat
            && first_input_draft.is_none_or(|draft| draft.trim().is_empty())
            && draft_move
                .as_ref()
                .is_none_or(|moved| moved.text.trim().is_empty());
        let install_agent_id = launch_agent_id.clone();
        let install_account_id = account_id.map(str::to_string);
        let task = self.start_gpui_remote_sidebar_rpc(
            &machine_id,
            "/api/createAgentSession",
            Some(params),
            REMOTE_TIMEOUT,
            GpuiRemoteSidebarRpcMode::Awaited,
            cx,
        );
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                let response = match result {
                    Ok(response) => response,
                    Err(error) => {
                        let problem = StartProblem::from_other_computer(&error);
                        // That computer has no CLI for the agent: offer to install it there.
                        if let Some(name) = agent_not_installed_name(None, &error) {
                            let name = name.to_string();
                            this.gx_store_start_has_its_notice(pending, start, problem, cx);
                            this.show_agent_not_installed_notice(
                                &name,
                                &error,
                                Some((
                                    &install_agent_id,
                                    Some(remote_group_id.as_str()),
                                    install_account_id.as_deref(),
                                )),
                                cx,
                            );
                            return;
                        }
                        this.gx_store_start_failed(pending, start, problem, cx);
                        return;
                    }
                };
                let Some((created_project, session_id)) =
                    created_session(&response, Some(&project.project_id))
                else {
                    this.gx_store_start_failed(pending, start, StartProblem::says(NOT_NAMED), cx);
                    return;
                };
                let created_project = created_project.unwrap_or(project.project_id.clone());
                let session = SessionKey::remote(
                    machine_id.as_str(),
                    created_project.clone(),
                    session_id.clone(),
                );
                if this.discard_created_session_if_placeholder_closed_by_user(
                    Some(machine_id.as_str()),
                    created_project.as_str(),
                    session_id.as_str(),
                    pending.as_ref(),
                    cx,
                ) {
                    this.gx_store_cancel_pending_session(pending.as_ref(), cx);
                    return;
                }
                let asked = this.gx_store_asked_for_row(pending.as_ref(), asked);
                let landed = this.gx_store_finish_pending_create(pending.as_ref(), &session, cx);
                if landed == Landed::Closed {
                    return;
                }
                if chat {
                    this.claim_agent_launch_placeholder(&session, pending.as_ref(), cx);
                }
                // `setRemotePresentationSessionFocus` put the session on screen through the tab
                // reconcile; the native open is that same attach, with the view kept.
                if track_untouched {
                    this.gx_store_track_untouched_draft(session.clone());
                }
                if landed == Landed::InFront {
                    this.gx_store_open_created_session(
                        &asked,
                        &session,
                        true,
                        (chat || created_session_is_native_chat(&response)).then_some("chat"),
                        cx,
                    );
                }
                this.gx_store_finish_draft_move(draft_move, cx);
                if chat {
                    return;
                }
                let start = this.start_gpui_remote_sidebar_rpc(
                    &machine_id,
                    "/api/startSessionProvider",
                    Some(start_provider_params(&created_project, &session_id)),
                    REMOTE_START_TIMEOUT,
                    GpuiRemoteSidebarRpcMode::Awaited,
                    cx,
                );
                cx.spawn(async move |this, cx| {
                    if let Err(error) = start.await {
                        let _ = this.update(cx, |this, cx| {
                            this.gx_store_create_toast(
                                "warning",
                                "Remote agent failed",
                                Some(&gpui_remote_sidebar_rpc_failure_reason(
                                    &error,
                                    "The agent didn't start on that computer. Try again.",
                                )),
                                cx,
                            );
                        });
                    }
                })
                .detach();
            });
        })
        .detach();
    }
}

/// On the card, until the question about the hooks is answered.
const HOOKS_NOT_ANSWERED: &str =
    "Its hooks aren't set up yet. Try again to choose whether to install them.";
#[cfg(not(ghostex_web))]
const HOOKS_DECLINED_DETAIL: &str = "Ghostex won't ask again when it starts. Install them in Settings > Agents for Chat View, resuming and the working and done indicators.";
#[cfg(ghostex_web)]
const HOOKS_DECLINED_DETAIL: &str = "Install and approve the hooks in order for Chat View to work correctly. Resuming and working/done indicators also require hooks.";

/// Whether the Connect dialog for this agent was answered Not now on this computer. The web build
/// (apps/gpui-web compiles this file) keeps no such memory and always asks.
#[cfg(not(ghostex_web))]
fn agent_hooks_declined(hook_agent_id: &str) -> bool {
    crate::app::helpers::load_gpui_first_run_onboarding_state()
        .agent_hooks_declined
        .iter()
        .any(|id| id == hook_agent_id)
}

#[cfg(ghostex_web)]
fn agent_hooks_declined(_hook_agent_id: &str) -> bool {
    false
}

/// Not now in the Connect dialog is remembered for that agent, and installing forgets it.
#[cfg(not(ghostex_web))]
fn remember_agent_hooks_answer(hook_agent_id: &str, install_hooks: bool) {
    crate::app::helpers::update_gpui_first_run_onboarding_state(|state| {
        let declined = &mut state.agent_hooks_declined;
        if install_hooks {
            declined.retain(|id| id != hook_agent_id);
        } else if !declined.iter().any(|id| id == hook_agent_id) {
            declined.push(hook_agent_id.to_string());
        }
    });
}

#[cfg(ghostex_web)]
fn remember_agent_hooks_answer(_hook_agent_id: &str, _install_hooks: bool) {}

/// The saved name of the other computer a group's project is on, `None` for this computer's.
fn remote_computer_name_of_group(group_id: Option<&str>) -> Option<String> {
    let machine_id = group_id
        .and_then(ProjectKey::parse_sidebar_group_id)?
        .machine
        .remote_id()?
        .to_string();
    Some(gpui_remote_machine_name_from_settings(&machine_id).unwrap_or(machine_id))
}

/// The sentence gxserver refuses a launch with when the agent's CLI isn't installed
/// (`agent_not_installed_error` in server/src/agents/cli_missing.rs): `<Name> isn't installed on
/// this computer. …`.
const AGENT_NOT_INSTALLED_SENTENCE: &str = " isn't installed on this computer.";

/// The agent a launch refusal names when it was refused for a missing CLI: by its error code
/// where the caller still has it, else by the refusal's sentence (the Windows create path keeps
/// only the message).
pub(crate) fn agent_not_installed_name<'a>(
    code: Option<&str>,
    message: &'a str,
) -> Option<&'a str> {
    let (name, _) = message.split_once(AGENT_NOT_INSTALLED_SENTENCE)?;
    let name = name.trim();
    (code.is_none_or(|code| code == "agentNotInstalled") && !name.is_empty()).then_some(name)
}

impl GhostexGpuiApp {
    /// CDXC:AgentLauncher 2026-12-09 DECISION:
    /// User (onboarding v2 brief, after a Discord report of "Codex isn't installed … Install it in Settings > Agents, or pick another agent"): the card "should install the agent or let you pick one directly". A launch gxserver refused because the agent's CLI isn't installed shows a notice naming the agent with two buttons: Install <Agent>, which installs it right there and then starts the chat that was refused (app/agent_install_notice.rs), and Pick another agent (Settings > Agents). A launch whose agent this side can't name (the Windows path) keeps the one Pick another agent button. Supersedes 2026-11-21 (Q4370 "check first"), whose one button only opened Settings > Agents; the check before the chat stays.
    pub(crate) fn show_agent_not_installed_notice(
        &mut self,
        agent_name: &str,
        message: &str,
        install: Option<(&str, Option<&str>, Option<&str>)>,
        cx: &mut gpui::Context<Self>,
    ) {
        use crate::app::window::{
            GPUI_APP_TOAST_DEFAULT_DURATION_MS, GpuiAppToast, GpuiAppToastAction, GpuiAppToastLevel,
        };
        // A page can't install agents (web_host/toasts.rs): it keeps the Settings > Agents button.
        let install = install.filter(|_| !cfg!(ghostex_web));
        // A chat refused on another computer names it: the install runs there (GitHub #1839).
        let computer = install.and_then(|(_, group_id, _)| remote_computer_name_of_group(group_id));
        let title = match &computer {
            Some(computer) => format!("{agent_name} isn't installed on {computer}"),
            None => format!("{agent_name} isn't installed"),
        };
        let (description, action) = match install {
            Some((agent_id, group_id, account_id)) => (
                if computer.is_some() {
                    "Install it there now, or pick another agent.".to_string()
                } else {
                    "Install it now, or pick another agent.".to_string()
                },
                GpuiAppToastAction::InstallAgent {
                    agent_id: agent_id.to_string(),
                    name: agent_name.to_string(),
                    group_id: group_id.map(str::to_string),
                    account_id: account_id.map(str::to_string),
                },
            ),
            None => (message.to_string(), GpuiAppToastAction::OpenAgentSettings),
        };
        self.upsert_gpui_app_toast(
            GpuiAppToast {
                id: format!("gpui-app-toast-agent-not-installed-{agent_name}"),
                level: GpuiAppToastLevel::Warning,
                title,
                description: Some(description),
                copy_text: None,
                action: Some(action),
                loading: false,
                persistent: false,
                duration_ms: GPUI_APP_TOAST_DEFAULT_DURATION_MS * 2,
                epoch: 0,
            },
            cx,
        );
    }

    /// A launch that failed: the not-installed notice when that is why, else the warning toast
    /// launches have always shown.
    #[cfg_attr(not(target_os = "windows"), allow(dead_code))]
    pub(crate) fn show_agent_launch_failure(
        &mut self,
        start: &Start,
        message: &str,
        cx: &mut gpui::Context<Self>,
    ) {
        match agent_not_installed_name(None, message) {
            Some(name) => {
                let name = name.to_string();
                self.show_agent_not_installed_notice(&name, message, None, cx);
            }
            None => {
                let words = self.start_words(start, &StartProblem::says(message));
                self.gx_store_create_toast("warning", &words.title, Some(&words.sentence), cx);
            }
        }
    }
}
