use super::runtime_worker::{ChatRuntimeOutput, ChatRuntimeWorker};
use crate::app::gx_chat::DrainedFrame;
use crate::app::model::*;
use futures::StreamExt as _;
use ghostex_gx_chat_core::TranscriptItem;
use gpui::{AppContext as _, Context, Entity, EventEmitter, Focusable as _, Subscription, Window};
use gpui_component::input::{InputEvent, InputState, TextareaState};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
    time::Duration,
};

/// A destination chosen in a new chat's "No project" pill or setup bar before the first message is
/// sent: changing it keeps the open chat, window, Space, Workspace, and side panels completely
/// still, and only commits on Send (CDXC:NewSession 2026-11-25 in `draft_project_picker.rs`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct PendingDraftTarget {
    pub(crate) repo_key: String,
    pub(crate) machine_id: String,
    pub(crate) project_id: String,
    pub(crate) label: String,
    pub(crate) is_main_hub: bool,
}

/// Prewarmed `/api/draftWorktree` options for a pending target project on the same computer, plus
/// any worktree/branch choice the user made for it before Send.
#[derive(Clone, Debug)]
pub(super) struct PendingTargetTray {
    pub(super) project_id: String,
    pub(super) answer: Value,
    pub(super) mode: Option<String>,
    pub(super) base_branch: Option<String>,
    pub(super) worktree_key: Option<String>,
}

/// What a draft's pending send carries across the single-frame follow into its target project.
#[derive(Clone, Debug)]
pub(crate) struct PendingDraftSend {
    pub(crate) from_machine_id: String,
    pub(crate) from_project_id: String,
    pub(crate) from_session_id: String,
    pub(crate) from_shell_session_id: crate::TerminalSessionId,
    pub(crate) target: PendingDraftTarget,
    pub(crate) agent_id: String,
    pub(crate) agent_model: Option<String>,
    pub(crate) agent_effort: Option<String>,
    pub(crate) starting_coordinator: bool,
    pub(crate) skill_only_start: bool,
    pub(crate) coordinator_control: Option<Value>,
    pub(crate) send_request_id: String,
    pub(crate) submission: Value,
    pub(crate) original_draft: String,
    /// Worktree/branch pick chosen for `target` before Send, applied on the target chat right
    /// before dispatching `submission`.
    pub(crate) pending_worktree_action: Option<Value>,
}

/// A keystroke captured while a switched-to chat view was still mounting, replayed in order
/// once the composer input exists.
#[cfg_attr(ghostex_web, allow(dead_code))]
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum PendingChatTypedKey {
    Text(String),
    Backspace,
}

/// The keys of the folds the reader opened (`expanded`) or closed (`collapsed`). Reads go to the
/// set; every change bumps `revision`, so the fold report to the core (search.rs,
/// `sync_search_folds`) is rebuilt only when a fold moved, not on every frame.
#[derive(Clone, Debug, Default)]
pub(crate) struct FoldKeys {
    keys: HashSet<String>,
    revision: u64,
}

impl std::ops::Deref for FoldKeys {
    type Target = HashSet<String>;

    fn deref(&self) -> &HashSet<String> {
        &self.keys
    }
}

impl FoldKeys {
    pub(crate) fn revision(&self) -> u64 {
        self.revision
    }

    pub(crate) fn insert(&mut self, key: String) -> bool {
        let changed = self.keys.insert(key);
        self.revision += u64::from(changed);
        changed
    }

    pub(crate) fn remove(&mut self, key: &str) -> bool {
        let changed = self.keys.remove(key);
        self.revision += u64::from(changed);
        changed
    }

    pub(crate) fn retain(&mut self, keep: impl FnMut(&String) -> bool) {
        let before = self.keys.len();
        self.keys.retain(keep);
        self.revision += u64::from(self.keys.len() != before);
    }
}

/// Whether a chat action mutates a draft's setup or content so leaving the draft keeps it instead
/// of removing it as untouched.
fn action_marks_draft_changed(action_type: &str) -> bool {
    matches!(
        action_type,
        "selectOption"
            | "restartInMode"
            | "setClaudeChrome"
            | "modelMenuPick"
            | "modelMenuTrait"
            | "accounts"
            | "switchDraftAgent"
            | "switchDraftRunLocation"
            | "setDraftWorktree"
            | "setDraftCloudBox"
            | "attachmentsStarted"
            | "attachPaths"
            | "insertAttachments"
            | "insertSkill"
            | "appendToDraft"
            | "insertDictation"
            | "useIncomingDraft"
            | "send"
            | "queue"
            | "compact"
            | "stash"
            | "saveNote"
            | "editNote"
            | "toggleBoost"
            | "toggleAutopilot"
    )
}

#[derive(Clone)]
pub(crate) struct NativeChatConfig {
    /// `"local"` for a chat on this computer, the saved machine's settings id otherwise. The Rust
    /// chat host keys the machine's chat socket by it and builds its `remote-<machineId>:` storage
    /// prefix from the same test, so a remote chat reads back the drafts, notices and option pills
    /// the TypeScript brain wrote rather than a local session's.
    pub(crate) machine_id: String,
    pub(crate) project_id: String,
    pub(crate) session_id: String,
    pub(crate) sidebar_session_id: String,
    pub(crate) shell_session_id: TerminalSessionId,
    pub(crate) client_id: String,
    pub(crate) remote: Option<GpuiRemoteGxserverRequestTarget>,
    pub(crate) app: Option<gpui::WeakEntity<crate::GhostexGpuiApp>>,
    pub(crate) parent_native_view: *mut std::ffi::c_void,
    pub(crate) initial_snapshot: Option<Value>,
    pub(crate) initial_presentation: Option<Value>,
}

#[derive(Clone)]
pub(crate) enum NativeChatEvent {
    Broker(Value),
    Host(Value),
    DraftState(bool),
    /// The composer input took GPUI focus by any route (click, handoff, draft insert).
    ComposerFocused,
    /// The header's Session details ring changed: the panel came or went for this chat, or its
    /// context percentage moved. The app draws the header and does not redraw for the chat's own
    /// changes, so without this the ring showed whatever the last unrelated redraw caught.
    SessionDetailsRing,
    /// What the header's Work button shows for this chat changed: whether it has a Work panel,
    /// whether the panel is shown, how many wait on the user (native_chat/work_topic.rs). The app
    /// and a popup window draw that button and don't redraw for the chat's own changes.
    WorkButton,
    /// The where pill started or stopped showing the project (`where_pill_shows_project`). The app
    /// draws the header, which leaves the project out of its breadcrumb meanwhile.
    WherePillProject,
}

/// One HUD agent entry kept by [`StagedLaunchState`] so switching agent tabs while
/// `/api/createAgentSession` is still in flight updates the welcome title, icon, Native mode and
/// default model immediately.
#[cfg_attr(ghostex_web, allow(dead_code))]
#[derive(Clone, Debug)]
pub(crate) struct StagedLaunchAgentRow {
    pub(crate) agent_id: String,
    pub(crate) name: String,
    pub(crate) icon: Option<String>,
    pub(crate) non_cli_mode: bool,
    pub(crate) default_model: Option<String>,
    pub(crate) default_model_label: Option<String>,
    pub(crate) default_effort: Option<String>,
    pub(crate) default_effort_label: Option<String>,
}

/// Canonical chat agent name for a HUD launcher icon/id (matches `stage_native_chat_launch`).
#[cfg_attr(ghostex_web, allow(dead_code))]
pub(crate) fn canonical_staged_agent(icon: Option<&str>, agent_id: &str) -> String {
    match icon {
        Some("cursor-cli") => "cursor",
        Some("antigravity-cli") => "antigravity",
        Some("hermes-agent") => "hermes",
        Some("grok-build") => "grok",
        Some(icon) => icon,
        None => agent_id,
    }
    .to_string()
}

/// Local in-memory `ChatCore` backing a brand-new staged chat tab BEFORE `/api/createAgentSession`
/// returns and `bind_launched_session` attaches the live runtime worker.
///
/// Running `gx-chat-core` directly here keeps 100% of model-picker rules (tabs, search, stars,
/// legacy fold, side lists, 1M/200K variants, Reasoning/Fast/Plan traits, cross-agent draft switch)
/// in the single chat brain while making the model pill visible and interactive at T=0ms.
#[cfg_attr(ghostex_web, allow(dead_code))]
pub(crate) struct StagedLaunchState {
    core: ghostex_gx_chat_core::ChatCore,
    original_agent: String,
    original_agent_id: String,
    original_non_cli_mode: bool,
    available_agents: Value,
    enabled_agent_icons: Vec<String>,
    agent_rows: Vec<StagedLaunchAgentRow>,
    model_catalog: Value,
    chat_settings: Value,
    /// `(agentId, model, effort)` when the user switched to another agent tab while staged.
    switched_agent: Option<(String, Option<String>, Option<String>)>,
    last_pick_secondary: bool,
    welcome_agent_name: String,
    welcome_icon: Option<String>,
    random_seq: u64,
}

#[cfg_attr(ghostex_web, allow(dead_code))]
impl StagedLaunchState {
    fn context_at(&mut self) -> ghostex_gx_chat_core::ChatContext {
        self.random_seq = self.random_seq.wrapping_add(1);
        let now_ms = crate::app::gx_chat::now_millis() as f64;
        ghostex_gx_chat_core::ChatContext {
            now_ms,
            random_ids: [self.random_seq as u128, 0],
            ..Default::default()
        }
    }

    fn build_selected_options(
        model: Option<&str>,
        model_label: Option<&str>,
        effort: Option<&str>,
        effort_label: Option<&str>,
    ) -> Option<Value> {
        let mut selection = serde_json::Map::new();
        if let Some(model) = model.map(str::trim).filter(|s| !s.is_empty()) {
            let label = model_label
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .or_else(|| ghostex_gx_chat_core::menus::catalog::humanize_raw_model_slug(model))
                .unwrap_or_else(|| model.to_string());
            selection.insert(
                "model".to_string(),
                json!({ "value": model, "label": label, "source": "launch" }),
            );
        }
        if let Some(effort) = effort.map(str::trim).filter(|s| !s.is_empty()) {
            let label = effort_label
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or(effort);
            selection.insert(
                "effort".to_string(),
                json!({ "value": effort, "label": label, "source": "launch" }),
            );
        }
        (!selection.is_empty()).then_some(Value::Object(selection))
    }

    #[allow(clippy::too_many_arguments)]
    fn boot_core(
        agent: &str,
        agent_id: &str,
        non_cli_mode: bool,
        selected_options: Option<Value>,
        available_agents: &Value,
        enabled_agent_icons: &[String],
        model_catalog: &Value,
        chat_settings: &Value,
        favorites: &[String],
        ctx: ghostex_gx_chat_core::ChatContext,
    ) -> ghostex_gx_chat_core::ChatCore {
        let mut presentation = json!({
            "agent": agent,
            "sessionAgentId": agent_id,
            "nonCliMode": non_cli_mode,
        });
        if available_agents
            .as_array()
            .is_some_and(|rows| !rows.is_empty())
        {
            presentation["availableAgents"] = available_agents.clone();
        }
        if !enabled_agent_icons.is_empty() {
            presentation["enabledAgentIcons"] = json!(enabled_agent_icons);
        }
        if let Some(selected) = selected_options {
            presentation["selectedOptions"] = selected;
        }
        let mut core = ghostex_gx_chat_core::ChatCore::new();
        let _ = core.handle(
            ghostex_gx_chat_core::Event::Start(Box::new(ghostex_gx_chat_core::StartConfig {
                client_id: "staged".to_string(),
                project_id: "staged".to_string(),
                session_id: "staged".to_string(),
                initial_presentation: Some(presentation),
                ..Default::default()
            })),
            ctx.clone(),
        );
        let _ = core.handle(
            ghostex_gx_chat_core::Event::ComposerBootRead(Box::new(
                ghostex_gx_chat_core::ComposerBootRead {
                    session_key: "staged".to_string(),
                    client_id: "staged".to_string(),
                    model_catalog: model_catalog.clone(),
                    chat_settings: chat_settings.clone(),
                    ..Default::default()
                },
            )),
            ctx.clone(),
        );
        let serialized_favs =
            ghostex_gx_chat_core::menus::picker::favorites::serialize_model_favorites(favorites);
        let _ = core.handle(
            ghostex_gx_chat_core::Event::StorageLoaded {
                key: ghostex_gx_chat_core::menus::picker::favorites::model_favorites_key(),
                value: Some(serialized_favs),
            },
            ctx,
        );
        core
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn new(
        agent: String,
        agent_id: String,
        agent_name: String,
        icon: Option<String>,
        non_cli_mode: bool,
        selected_options: Option<Value>,
        available_agents: Value,
        enabled_agent_icons: Vec<String>,
        agent_rows: Vec<StagedLaunchAgentRow>,
        model_catalog: Value,
        chat_settings: Value,
        favorites: Vec<String>,
    ) -> Self {
        let mut ctx = ghostex_gx_chat_core::ChatContext {
            now_ms: crate::app::gx_chat::now_millis() as f64,
            random_ids: [1, 0],
            ..Default::default()
        };
        let core = Self::boot_core(
            &agent,
            &agent_id,
            non_cli_mode,
            selected_options,
            &available_agents,
            &enabled_agent_icons,
            &model_catalog,
            &chat_settings,
            &favorites,
            std::mem::take(&mut ctx),
        );
        Self {
            core,
            original_agent: agent,
            original_agent_id: agent_id,
            original_non_cli_mode: non_cli_mode,
            available_agents,
            enabled_agent_icons,
            agent_rows,
            model_catalog,
            chat_settings,
            switched_agent: None,
            last_pick_secondary: false,
            welcome_agent_name: agent_name,
            welcome_icon: icon,
            random_seq: 1,
        }
    }

    pub(crate) fn snapshot(&self, status_line_reserved: bool) -> Arc<Value> {
        let mut snap = serde_json::to_value(self.core.document()).unwrap_or_else(|_| json!({}));
        snap["status"] = json!("starting");
        snap["loadingStage"] = Value::Null;
        snap["agent"] = json!(self.core.state().session.agent);
        snap["sessionAgentId"] = json!(self.core.state().session.session_agent_id);
        snap["composerPlaceholder"] =
            json!(ghostex_gx_chat_core::composer::policy::DESKTOP_COMPOSER_PLACEHOLDER);
        snap["composerActions"] = json!({"summary": true, "note": false, "stash": true, "attach": true, "terminal": true});
        if snap["optionLabels"].is_object() {
            snap["optionLabels"]["showModel"] = json!(true);
            if snap["optionLabels"]["agentIcon"].is_null() {
                snap["optionLabels"]["agentIcon"] = json!(self.welcome_icon);
            }
            if self.welcome_icon.as_deref() == Some("zcode")
                && snap["optionLabels"]["model"].is_null()
            {
                snap["optionLabels"]["model"] = json!(self.welcome_agent_name);
                snap["optionLabels"]["modelDisplay"] = json!(self.welcome_agent_name);
            }
        }
        if snap["contextMeter"].is_null()
            && matches!(self.welcome_icon.as_deref(), Some("codex" | "claude"))
        {
            snap["contextMeter"] = json!({
                "tooltip": "Context usage not yet reported",
                "statusLineReserved": status_line_reserved,
                "starred": []
            });
        }
        snap["newSessionWelcome"] = json!({
            "agentName": self.welcome_agent_name,
            "icon": self.welcome_icon,
            "showTitle": true,
            "title": format!("What should we build with {}?", self.welcome_agent_name)
        });
        Arc::new(snap)
    }

    fn resolve_label_for_model(&self, agent: &str, model: &str) -> String {
        if let Some(catalog) =
            ghostex_gx_chat_core::menus::catalog::parse_agent_model_catalog(&self.model_catalog)
                .or_else(ghostex_gx_chat_core::menus::catalog::bundled_agent_model_catalog)
        {
            let family = ghostex_gx_chat_core::menus::catalog::canonical_model_family(agent);
            if let Some(found) = catalog.agents.get(family).and_then(|a| {
                a.models
                    .iter()
                    .find(|m| m.value == model)
                    .map(|m| m.label.clone())
            }) {
                return found;
            }
        }
        ghostex_gx_chat_core::menus::catalog::humanize_raw_model_slug(model)
            .unwrap_or_else(|| model.to_string())
    }

    fn apply_staged_agent_switch(
        &mut self,
        target_agent_id: String,
        agent_model: Option<String>,
        agent_effort: Option<String>,
    ) {
        let row = self
            .agent_rows
            .iter()
            .find(|row| row.agent_id == target_agent_id)
            .cloned();
        let target_icon = row.as_ref().and_then(|r| r.icon.clone());
        let target_agent = canonical_staged_agent(target_icon.as_deref(), &target_agent_id);
        let target_name = row
            .as_ref()
            .map(|r| r.name.clone())
            .unwrap_or_else(|| target_agent_id.clone());
        let target_non_cli = row.as_ref().is_some_and(|r| r.non_cli_mode);
        let effective_model = agent_model
            .clone()
            .or_else(|| row.as_ref().and_then(|r| r.default_model.clone()));
        let effective_model_label = agent_model
            .as_deref()
            .map(|m| self.resolve_label_for_model(&target_agent, m))
            .or_else(|| row.as_ref().and_then(|r| r.default_model_label.clone()));
        let effective_effort = agent_effort
            .clone()
            .or_else(|| row.as_ref().and_then(|r| r.default_effort.clone()));
        let effective_effort_label = if agent_effort.is_some() {
            None
        } else {
            row.as_ref().and_then(|r| r.default_effort_label.clone())
        };
        let selected_options = Self::build_selected_options(
            effective_model.as_deref(),
            effective_model_label.as_deref(),
            effective_effort.as_deref(),
            effective_effort_label.as_deref(),
        );
        let favorites = crate::app::gx_chat::model_favorites();
        let ctx = self.context_at();
        self.core = Self::boot_core(
            &target_agent,
            &target_agent_id,
            target_non_cli,
            selected_options,
            &self.available_agents,
            &self.enabled_agent_icons,
            &self.model_catalog,
            &self.chat_settings,
            &favorites,
            ctx,
        );
        self.welcome_agent_name = target_name;
        self.welcome_icon = target_icon;
        if target_agent_id == self.original_agent_id {
            self.switched_agent = None;
            // Re-record any explicit model/effort pick on the original agent inside `self.core`'s
            // outbox so `into_bind_handoff` replays it onto the live runtime.
            if let Some(model) = agent_model.filter(|m| !m.is_empty()) {
                let model_id = ghostex_gx_chat_core::menus::option_catalog::session_option_catalog(
                    &self.core.state().menus.model_catalog,
                    Some(&target_agent),
                )
                .map(|c| c.model.id)
                .unwrap_or_else(|| "model".to_string());
                let _ = self.drive_action(json!({
                    "type": "selectOption",
                    "descriptorId": model_id,
                    "value": model,
                    "secondary": self.last_pick_secondary,
                    "force": true,
                }));
                if let Some(effort) = agent_effort.filter(|e| !e.is_empty()) {
                    let _ = self.drive_action(json!({
                        "type": "selectOption",
                        "descriptorId": "effort",
                        "value": effort,
                        "secondary": self.last_pick_secondary,
                        "force": true,
                    }));
                }
            }
        } else {
            self.switched_agent = Some((target_agent_id, agent_model, agent_effort));
        }
    }

    fn drive_action(&mut self, action: Value) -> Option<Value> {
        let Ok(user_action) = serde_json::from_value::<ghostex_gx_chat_core::UserAction>(action)
        else {
            return None;
        };
        let favorites_key = ghostex_gx_chat_core::menus::picker::favorites::model_favorites_key();
        let mut queue: std::collections::VecDeque<ghostex_gx_chat_core::Event> =
            std::collections::VecDeque::from([ghostex_gx_chat_core::Event::Action(Box::new(
                user_action,
            ))]);
        let mut host_event: Option<Value> = None;
        let mut rounds = 0;
        while let Some(event) = queue.pop_front() {
            rounds += 1;
            if rounds > 8 {
                break;
            }
            let ctx = self.context_at();
            let effects = self.core.handle(event, ctx);
            for effect in effects {
                match effect {
                    ghostex_gx_chat_core::Effect::HostAction { action, params } => {
                        if action == "selectOption" {
                            if let Ok(replayed) =
                                serde_json::from_value::<ghostex_gx_chat_core::UserAction>(*params)
                            {
                                queue.push_back(ghostex_gx_chat_core::Event::Action(Box::new(
                                    replayed,
                                )));
                            }
                        } else if action == "openSettingsPage" {
                            host_event = Some(json!({
                                "action": action,
                                "params": *params,
                            }));
                        }
                    }
                    ghostex_gx_chat_core::Effect::ReadStorage { key } if key == favorites_key => {
                        let current =
                            ghostex_gx_chat_core::menus::picker::favorites::serialize_model_favorites(
                                &crate::app::gx_chat::model_favorites(),
                            );
                        queue.push_back(ghostex_gx_chat_core::Event::StorageLoaded {
                            key,
                            value: Some(current),
                        });
                    }
                    ghostex_gx_chat_core::Effect::WriteStorage { key, value, .. }
                        if key == favorites_key =>
                    {
                        crate::app::gx_chat::write_model_favorites(value.as_deref());
                    }
                    ghostex_gx_chat_core::Effect::FlushStorage { store } => {
                        queue.push_back(ghostex_gx_chat_core::Event::StorageWritten {
                            key: ghostex_gx_chat_core::StorageKey {
                                store,
                                suffix: String::new(),
                            },
                            error: None,
                        });
                    }
                    ghostex_gx_chat_core::Effect::SendRpc {
                        method: ghostex_gx_chat_core::ChatRpcMethod::SwitchDraftAgent,
                        params,
                        ..
                    } => {
                        if let Some(target_id) = params
                            .get("agentId")
                            .and_then(Value::as_str)
                            .filter(|s| !s.is_empty())
                            .map(str::to_string)
                        {
                            let model = params
                                .get("agentModel")
                                .and_then(Value::as_str)
                                .filter(|s| !s.is_empty())
                                .map(str::to_string);
                            let effort = params
                                .get("agentEffort")
                                .and_then(Value::as_str)
                                .filter(|s| !s.is_empty())
                                .map(str::to_string);
                            self.apply_staged_agent_switch(target_id, model, effort);
                            return host_event;
                        }
                    }
                    _ => {}
                }
            }
        }
        host_event
    }

    pub(crate) fn handle_action(
        &mut self,
        action: Value,
        status_line_reserved: bool,
    ) -> (Option<Arc<Value>>, Option<Value>) {
        let Some(kind) = action.get("type").and_then(Value::as_str) else {
            return (None, None);
        };
        if !matches!(
            kind,
            "modelMenuView"
                | "modelMenuFavorite"
                | "modelMenuPick"
                | "modelMenuTrait"
                | "selectOption"
                | "switchDraftAgent"
                | "openAgentSettings"
        ) {
            return (None, None);
        }
        if matches!(kind, "modelMenuPick" | "modelMenuTrait" | "selectOption") {
            self.last_pick_secondary = action
                .get("secondary")
                .and_then(Value::as_bool)
                .unwrap_or(false);
        }
        let host_event = self.drive_action(action);
        (Some(self.snapshot(status_line_reserved)), host_event)
    }

    fn selected_options_from_core(&self) -> Option<Value> {
        let state = self.core.state();
        let values = state.menus.options.state();
        let catalog = ghostex_gx_chat_core::menus::option_catalog::session_option_catalog(
            &state.menus.model_catalog,
            state.session.agent.as_deref(),
        );
        let model_id = catalog
            .as_ref()
            .map(|c| c.model.id.as_str())
            .unwrap_or("model");
        let mut selected = serde_json::Map::new();
        if let Some(entry) = values.get(model_id) {
            let label = entry
                .label
                .clone()
                .or_else(|| {
                    catalog.as_ref().and_then(|c| {
                        ghostex_gx_chat_core::menus::option_values::option_value_label(
                            &state.menus.model_catalog,
                            &c.model,
                            values,
                        )
                    })
                })
                .unwrap_or_else(|| entry.value.clone());
            selected.insert(
                "model".to_string(),
                json!({ "value": entry.value, "label": label, "source": "launch" }),
            );
        }
        if let Some(entry) = values.get("effort") {
            let label = entry
                .label
                .clone()
                .unwrap_or_else(|| state.menus.model_catalog.effort_label(&entry.value));
            selected.insert(
                "effort".to_string(),
                json!({ "value": entry.value, "label": label, "source": "launch" }),
            );
        }
        if let Some(entry) = values.get("mode") {
            selected.insert(
                "mode".to_string(),
                json!({
                    "value": entry.value,
                    "label": entry.label.as_deref().unwrap_or(entry.value.as_str()),
                    "source": "launch",
                }),
            );
        }
        if let Some(entry) = values.get("fastMode") {
            selected.insert("fast".to_string(), json!(entry.value == "on"));
        }
        if let Some(entry) =
            values.get(ghostex_gx_chat_core::menus::option_menu::NATIVE_PLAN_MODE_ID)
        {
            selected.insert("plan".to_string(), json!(entry.value == "plan"));
        }
        if selected.is_empty() {
            state.session.selected_options.clone()
        } else {
            Some(Value::Object(selected))
        }
    }

    /// Transfers staged launch metadata into `presentation` (so the live `ChatCore` starts on the
    /// exact same model/tabs/mode with zero flicker) and returns any user picks made while staged
    /// to replay as soon as `composerInit` lands.
    pub(crate) fn into_bind_handoff(self, presentation: &mut Value) -> Vec<Value> {
        presentation["agent"] = json!(self.original_agent);
        presentation["sessionAgentId"] = json!(self.original_agent_id);
        if self
            .available_agents
            .as_array()
            .is_some_and(|rows| !rows.is_empty())
        {
            presentation["availableAgents"] = self.available_agents.clone();
        }
        if !self.enabled_agent_icons.is_empty() {
            presentation["enabledAgentIcons"] = json!(self.enabled_agent_icons);
        }
        presentation["nonCliMode"] = json!(self.original_non_cli_mode);

        if let Some((target_agent_id, target_model, target_effort)) = self.switched_agent {
            let mut switch = json!({
                "type": "switchDraftAgent",
                "agentId": target_agent_id,
            });
            if let Some(model) = target_model.filter(|m| !m.is_empty()) {
                switch["model"] = json!(model);
            }
            if let Some(effort) = target_effort.filter(|e| !e.is_empty()) {
                switch["effort"] = json!(effort);
            }
            return vec![switch];
        }

        if let Some(selected) = self.selected_options_from_core() {
            presentation["selectedOptions"] = selected;
        }

        let Some(intent) = self.core.state().pickers.model_selection.outbox.clone() else {
            return Vec::new();
        };
        let mut actions = Vec::new();
        let model_id = ghostex_gx_chat_core::menus::option_catalog::session_option_catalog(
            &self.core.state().menus.model_catalog,
            Some(&self.original_agent),
        )
        .map(|c| c.model.id)
        .unwrap_or_else(|| "model".to_string());
        if !intent.model.is_empty() {
            actions.push(json!({
                "type": "selectOption",
                "descriptorId": model_id,
                "value": intent.model,
                "secondary": self.last_pick_secondary,
                "force": true,
            }));
        }
        if !intent.effort.is_empty() {
            actions.push(json!({
                "type": "selectOption",
                "descriptorId": "effort",
                "value": intent.effort,
                "secondary": self.last_pick_secondary,
                "force": true,
            }));
        }
        let native_codex = self.original_non_cli_mode && self.original_agent == "codex";
        for (key, value) in intent.options {
            let Some(val) = value.as_str() else {
                continue;
            };
            let descriptor_id =
                if native_codex && key == "mode" && matches!(val, "plan" | "default") {
                    ghostex_gx_chat_core::menus::option_menu::NATIVE_PLAN_MODE_ID
                } else {
                    key.as_str()
                };
            actions.push(json!({
                "type": "selectOption",
                "descriptorId": descriptor_id,
                "value": val,
                "force": true,
            }));
        }
        actions
    }
}

pub(crate) struct NativeChatView {
    pub(crate) config: NativeChatConfig,
    pub(crate) runtime: Option<ChatRuntimeWorker>,
    pub(crate) snapshot: Arc<Value>,
    /// In-memory `ChatCore` backing a staged New Session tab until `bind_launched_session` runs.
    pub(crate) staged_launch: Option<StagedLaunchState>,
    /// User model/agent/option picks made while staged, replayed onto the live runtime on
    /// `composerInit`.
    pub(crate) staged_pending_actions: Vec<Value>,
    /// The transcript's rows, whose models the chat host's core holds too.
    pub(crate) items: Arc<Vec<TranscriptItem>>,
    /// The open subagent transcript's items, projected and spliced on their own channel.
    pub(crate) subagent_items: Arc<Vec<TranscriptItem>>,
    pub(crate) error: Option<String>,
    pub(crate) input: Option<Entity<TextareaState>>,
    input_enter_sends: bool,
    input_subscription: Option<Subscription>,
    input_observer: Option<Subscription>,
    pub(super) suggestions: super::suggestions::SuggestionWindowState,
    pub(super) frosted_overlays: super::frosted_overlay_window::FrostedOverlayWindows,
    pub(super) composer_bounds: std::rc::Rc<std::cell::Cell<gpui::Bounds<gpui::Pixels>>>,
    /// A sidebar session row is held over the chat box, which rings it (composer_drop.rs).
    pub(super) composer_drop_hover: bool,
    pub(super) suggestion_selection: Option<(String, usize)>,
    /// A pick from a composer list (`*`, `/`, `@`, `$`, `+`, `#`) is in flight to the worker, so
    /// an immediate Enter sends the completed draft once `SetComposerText` lands instead of being
    /// swallowed by the stale open popup.
    pub(super) pending_suggestion_pick: bool,
    pub(super) send_after_suggestion_pick: Option<&'static str>,
    pub(super) input_window: Option<gpui::WindowId>,
    /// The composer's focus and blur listeners, bound to `input_window`.
    input_focus_listeners: Vec<Subscription>,
    pub(super) option_menu: Option<Entity<super::option_menu::ChatOptionMenu>>,
    /// Which trigger owns the open menu, so pressing it again shuts it (`menu_toggle.rs`).
    pub(super) menu_toggle: super::menu_toggle::ChatMenuToggle,
    /// The working card's pills, measured where their menus open (`chat_pills.rs`).
    pub(super) pill_bounds: super::chat_pills::ChatPillBounds,
    /// The room right of each "Worked for" title, by row, as last painted (unscaled), which its
    /// count pills fit on one line (completed_work_row.rs `stat_pills`).
    pub(super) stat_room: std::rc::Rc<std::cell::RefCell<std::collections::HashMap<String, f32>>>,
    /// Each one-line card's title width as last painted, the time stepped aside (unscaled), by
    /// card, which its name and time fit in (cards.rs `title_fit`).
    pub(super) title_room: std::rc::Rc<std::cell::RefCell<std::collections::HashMap<String, f32>>>,
    /// What the working card measured at its last paint (`working_card.rs`).
    pub(super) working_card: super::working_card::WorkingCardCells,
    /// The running tool calls' shimmer and spinner, drawn over the rows (row_motion.rs).
    pub(super) row_motion: super::row_motion::RowMotion,
    /// The repeating indicators the pane draws over the chat (indicator_overlay.rs).
    pub(super) indicator_overlay: std::rc::Rc<super::indicator_overlay::IndicatorOverlay>,
    /// Dedicated leaf view for `indicator_overlay` so 30 FPS indicator ticks never notify `GhostexGpuiApp`.
    pub(super) _indicator_overlay_host: Entity<super::indicator_overlay::IndicatorOverlayHost>,
    /// The Send button's tip dot placement when lifted to `IndicatorOverlay` (send_tip.rs).
    pub(super) send_tip_ring: super::indicator_overlay::LiftedPlace,
    /// The snapshot's `finalIds` as a set, with the snapshot it was built from (message_actions.rs).
    pub(super) final_ids:
        std::cell::RefCell<Option<(std::sync::Weak<Value>, std::collections::HashSet<String>)>>,
    /// The snapshot's `workCards` indexed by `anchorId` (work_cards.rs).
    pub(super) work_cards_by_anchor: std::cell::RefCell<
        Option<(
            std::sync::Weak<Value>,
            std::collections::HashMap<String, Vec<usize>>,
        )>,
    >,
    /// Bounded LRU of `TextViewState` entities kept warm across scroll/overdraw (rich_markdown.rs).
    pub(super) text_view_cache:
        std::rc::Rc<std::cell::RefCell<super::rich_markdown::TextViewCache>>,
    /// Per-frame `TextViewStyle` cache cleared at the start of each transcript render (rich_markdown.rs).
    pub(super) text_style_cache: std::cell::RefCell<super::rich_markdown::TextStyleCache>,
    /// Cached inline link presentation maps per message references slice (markdown_links.rs).
    pub(super) link_presentations_cache:
        std::cell::RefCell<super::markdown_links::PresentationsCache>,
    /// Appearance resolved once at the start of `render_transcript_body` and reused across rows.
    pub(super) transcript_appearance: Option<super::appearance::ChatAppearance>,
    /// How many rows the transcript list holds after the transcript's own for messages just
    /// sent that the core has not drawn yet (send_watch.rs).
    pub(super) sent_rows_listed: usize,
    /// The chat box's pill strip (pills_strip.rs).
    pub(super) pills_strip: super::pills_strip::PillsStripCells,
    pub(super) save_markdown_window: super::save_markdown::SaveMarkdownWindowState,
    /// The transcript menu's Reply popover (reply_popover.rs).
    pub(super) reply_popover: super::reply_popover::ReplyPopoverState,
    /// The bar by a transcript selection (selection_bar.rs).
    pub(super) selection_bar: super::selection_bar::SelectionBarState,
    pub(super) rewind_window: super::rewind::RewindWindowState,
    pub(super) image_viewer: super::image_viewer::ImageViewerState,
    /// The larger preview of one transcript table (table_preview/).
    pub(super) table_preview: super::table_preview::TablePreviewState,
    /// Bytes for the transcript's pictures, read once and shared by the thumbnails and the viewer.
    pub(super) images: super::images::ChatImageCache,
    /// The transcript's Mermaid diagrams, drawn once per source and theme.
    pub(super) mermaid: super::mermaid::ChatMermaidCache,
    pub(super) visual: super::visual::ChatVisualCache,
    /// True while a completed turn's work rows render, which is where answered question cards are suppressed.
    pub(super) in_work_fold: bool,
    /// True while any row of a completed turn renders: its writes belong to that turn's "N files changed" fold.
    pub(super) hide_file_changes: bool,
    /// True while an opened quiet line's steps render (Agent work Reduced or Quiet,
    /// quiet_work.rs): each call draws as a quiet step instead of a tool row.
    pub(super) quiet_steps: bool,
    /// True while an opened Quiet View line's rows render (quiet_view.rs): a row's tool calls,
    /// a tool card or plain rows, sit in the "Message to" card's shell (`SINGLE_LINE_CARD.shell`).
    pub(super) quiet_boxed: bool,
    /// True while an opened Quiet View Working line's rows render (`line.running`): running
    /// thoughts sit in `SINGLE_LINE_CARD.shell` like plain tool-call groups (`thinking_card.rs`).
    pub(super) quiet_working: bool,
    /// How the finished turn row an opened Quiet View line is drawing right now looks there
    /// (gx-chat-core `QuietTurnLook`); the turn's row takes it, so nothing nested in it sees it.
    pub(super) quiet_turn: Option<ghostex_gx_chat_core::transcript::quiet_view::QuietTurnLook>,
    /// Set while the plain tool rows drawn in such a card asked for a header that fills it
    /// (tool_run.rs `tool_rows`); `quiet_card_flush` says one was drawn.
    pub(super) quiet_card_header: bool,
    pub(super) quiet_card_flush: bool,
    /// Set while the one call of such a card draws as its header (tool_run.rs `tool_row`).
    pub(super) quiet_flush_row: bool,
    /// Quiet View's lines of the current snapshot, read once per snapshot (quiet_view.rs).
    /// Held weakly, so a later snapshot can never take the address of the one the lines are of.
    pub(super) quiet_lines_cache: std::cell::RefCell<
        Option<(
            std::sync::Weak<Value>,
            std::rc::Rc<super::quiet_view::QuietLines>,
        )>,
    >,
    /// The message under the pointer while Message spacing is Compact, whose footer row shows its
    /// buttons (message_spacing.rs).
    pub(super) hovered_message: Option<String>,
    /// Shared hover and press state for multi-row quiet fold rails (disclosure_body.rs).
    pub(super) closing_rail: super::disclosure_body::ClosingRailState,
    /// The message whose ⋯ menu was opened last: its ⋯ stays shown while that menu is up
    /// (message_actions.rs).
    pub(super) message_menu: Option<String>,
    /// The table whose ⋯ copy menu was opened last: its toolbar stays shown while that menu is up
    /// (rich_markdown.rs).
    pub(super) table_menu: Option<String>,
    /// Agent work Quiet: the work button and opened steps of the reply row being drawn, which
    /// that reply's hover row takes (hidden_work.rs).
    pub(super) hidden_work: Option<super::hidden_work::HiddenWork>,
    /// Every disclosure that is opening, closing or folding, and the state each was last drawn in.
    /// A cell because rows drawn through `&self` report their state too.
    pub(super) disclosure_motion: std::cell::RefCell<super::disclosure_motion::DisclosureMotions>,
    /// True while a row of the subagent viewer's transcript renders, where a rewind would act on the wrong conversation.
    pub(super) in_subagent: bool,
    /// True while a summary-mode turn's rows render: its work item cards are drawn under the whole
    /// turn (work_cards.rs), not under the reply inside its fold.
    pub(super) in_summary_turn: bool,
    pub(super) context_editor_window: super::context_editor::ContextEditorWindowState,
    pub(crate) maximized_window: Option<gpui::WindowHandle<gpui_component::Root>>,
    /// Whether this session's composer is maximized, which outlives the window while the pane is off screen.
    pub(super) maximized_wanted: bool,
    /// True between asking for the maximized window and GPUI handing back its handle.
    pub(super) maximized_opening: bool,
    /// True while this session's pane is off screen: its modal windows stay closed, and the state behind them waits for the pane to come back.
    pub(super) pane_hidden: bool,
    pub(crate) main_window: Option<gpui::AnyWindowHandle>,
    /// The native view of `main_window`, which the chat's own child windows attach to and are placed in.
    pub(super) drawn_native_view: Option<*mut std::ffi::c_void>,
    /// The content size of the window that drew the chat last, which an expanded table or picture opens over.
    pub(in crate::app::native_chat) drawn_window_size: gpui::Size<gpui::Pixels>,
    /// Where the composer's model pill was last painted, which Option+P opens the model pop-up against.
    pub(super) model_pill_bounds: std::rc::Rc<std::cell::Cell<gpui::Bounds<gpui::Pixels>>>,
    /// Set while the next menu this view opens belongs to another surface (the terminal's model pill), not to its own pane.
    pub(super) menu_outside_pane: bool,
    /// The next menu opens above its trigger, on this side of it (`MenuSide`, option_menu/window.rs).
    pub(super) menu_side: Option<super::option_menu::MenuSide>,
    /// Where the composer's More actions, Attach and Send buttons were last painted, which their
    /// menus line up with.
    pub(super) composer_button_bounds: super::toolbar::ComposerButtonBounds,
    /// The one-time "two more ways to send" popup over Send is open (send_tip.rs).
    pub(super) send_tip_open: bool,
    /// Send's popup: Send, Queue, Interrupt & Send, Compact & Send (send_popup.rs).
    pub(super) send_popup: super::send_popup::SendPopupState,
    /// The Extensions pill's menu and the last Undo toast raised (chat_extensions.rs).
    pub(super) chat_extensions: super::chat_extensions::ChatExtensionsView,
    /// A model pop-up asked for before this view had its first snapshot: the trigger and its window.
    pub(super) pending_model_menu: Option<(gpui::Bounds<gpui::Pixels>, gpui::AnyWindowHandle)>,
    /// The where pill's branch half was pressed and its list is being read: the list's revision
    /// at the press and the window to open it in (where_pill.rs `open_pending_branch_picker`).
    pub(super) pending_branch_picker: Option<(u64, gpui::AnyWindowHandle)>,
    /// Where the where pill's branch half was last painted, which the branch list opens above.
    pub(super) where_branch_bounds: std::rc::Rc<std::cell::Cell<gpui::Bounds<gpui::Pixels>>>,
    pub(crate) window_subscription: Option<Subscription>,
    /// Redraws the view when an app modal opens or closes over the window (`AppModalOverChat`).
    _app_modal_subscription: Subscription,
    pub(crate) send_hold_task: Option<gpui::Task<()>>,
    pub(crate) send_hold_fired: bool,
    pub(crate) stop_cooldown_task: Option<gpui::Task<()>>,
    /// How far the status line under the composer is scrolled sideways (context_meter.rs).
    pub(super) context_status_scroll: gpui::ScrollHandle,
    pub(crate) composer_measurements: Option<Value>,
    pub(super) composer_held_key: Option<String>,
    /// When the last `Paste` reached a chat field, for the slow clipboard read log (clipboard.rs).
    pub(super) paste_started: Option<web_time::Instant>,
    /// The composer pastes this view has started and the chat host may not have counted yet
    /// (clipboard.rs `PasteTiles`).
    pub(super) paste_tiles: super::clipboard::PasteTiles,
    /// Pictures and files whose upload failed twice, still in the chat box (composer_attach.rs).
    pub(super) failed_uploads: Vec<super::composer_attach::FailedUpload>,
    /// The chat box stand-ins of uploads on their way, `(upload id, stand-in token)`: each lands
    /// in its own stand-in wherever it is by then (composer_attach.rs, gx-chat-core
    /// `composer/upload_tokens.rs`).
    pub(super) uploading_stand_ins: Vec<(u64, u64)>,
    /// The last stand-in token given out in this chat box.
    pub(super) last_upload_token: u64,
    /// Uploads a send took whose stand-in the user had deleted: they land nowhere.
    pub(super) dropped_uploads: Vec<u64>,
    /// The stand-in states the chat box's pills were last drawn with (composer_references.rs).
    pub(super) composer_stand_ins_state: Option<Vec<(u64, super::composer_attach::StandInState)>>,
    /// The last long paste saved as a file, for its toast's Keep inline (long_paste.rs).
    pub(super) long_paste: Option<ghostex_gx_chat_core::composer::long_paste::LongPaste>,
    /// Long pastes whose text looks like a key, by upload id, with their saved path once it is in
    /// the chat box: a Send of them warns as typed keys do (secret_send_warning.rs).
    pub(super) secret_pastes: Vec<(u64, Option<String>)>,
    /// Undo/redo entries for failed-upload tiles dropped with their `x` button (composer_attach.rs).
    pub(super) failed_upload_undo: super::composer_attach::FailedUploadUndo,
    /// A send from the chat box waiting for a paste or drop to land (`composer_attach.rs`): its mode.
    pub(super) held_send: Option<String>,
    /// The timer that looks at a held send again while a clipboard read is pending.
    pub(super) held_send_recheck: Option<gpui::Task<()>>,
    /// Attachment references whose file is on another computer than the session's, copied over
    /// (carry_attachments.rs).
    pub(super) carry: super::carry_attachments::CarryState,
    /// The chat box's height tween and the arrival fade of the controls an expansion brings back.
    pub(super) composer_animation: super::composer_animation::ComposerAnimation,
    /// This frame's computed composer tween, shared between `NativeChatView::render` (which reads
    /// `transcript_inset`) and `ComposerHost::render` (which paints the box) so both halves of a
    /// frame use the exact same timestamp and collapse state.
    pub(super) pending_composer_frame: Option<super::composer_animation::ComposerFrame>,
    /// Whether this session's status line holds its row of space, remembered across view
    /// re-creations so a chat that is going to show one never paints a frame without it.
    pub(super) status_line_reserved: bool,
    pub(crate) bounds: std::rc::Rc<std::cell::Cell<gpui::Bounds<gpui::Pixels>>>,
    /// The transcript rows' text width on the last frame no panel was sliding, and the width they
    /// keep this frame while one slides (`render.rs` `hold_text_width_while_sliding`).
    pub(super) settled_text_width: Option<f32>,
    pub(super) held_text_width: Option<f32>,
    /// The transcript rows' natural text width (`transcript_text_width`) measured by this frame's
    /// render, before the transcript list lays out. A row reads this instead of measuring: a row is
    /// drawn from inside the list's own layout, which holds the list's state, so a row that asks the
    /// list anything panics (`render.rs` `hold_text_width_while_sliding`, GitHub #638/#640/#642).
    pub(super) frame_text_width: f32,
    /// The window's width on this frame, which a Transcript width percentage is taken of
    /// (transcript.rs `transcript_column_cap`).
    pub(super) window_width: f32,
    /// The transcript scrollbar's measured track: from the top of the transcript region to the
    /// bottom of the pane, so the composer's height never shortens it (scrollbar.rs).
    pub(super) scrollbar_track: std::rc::Rc<std::cell::Cell<gpui::Pixels>>,
    /// When the reader last scrolled the transcript, the only thing that shows its scrollbar.
    /// `instant::Instant` because gpui-component's scrollbar takes that type; it is std's on native and a browser clock on wasm32.
    /// Kept in a cell so `list.set_scroll_handler` updates it synchronously for `TranscriptHost`
    /// without notifying `NativeChatView` on every wheel tick.
    pub(super) transcript_scrolled_at: std::rc::Rc<std::cell::Cell<Option<instant::Instant>>>,
    /// Whether the list was following its tail when last asked, so older history is let go once
    /// per return to the newest rows (pagination.rs).
    pub(super) history_release_following: bool,
    /// Whether the transcript list is scrolled to its very top (`render.rs`, `overlap.rs`).
    /// Kept in a cell updated outside render so `GhostexGpuiApp::render` never records a
    /// scroll-offset dependency on `self.list` during GPUI Fast view retention.
    pub(super) transcript_at_top: std::rc::Rc<std::cell::Cell<bool>>,
    /// Whether the last render drew the "Scroll to bottom" pill (scroll_bottom.rs).
    pub(super) scroll_bottom_drawn: std::rc::Rc<std::cell::Cell<bool>>,
    /// The height rows replaced since the list's last layout took out below the reader, which the
    /// list itself does not count until it lays them out (scroll_bottom.rs `SplicedHeight`).
    pub(super) spliced_height: super::scroll_bottom::SplicedHeight,
    pub(super) input_needs_sync: bool,
    pub(super) input_placeholder: String,
    input_undoable: bool,
    pub(super) input_caret: Option<usize>,
    /// The draft's markdown references, and the draft they were parsed from.
    pub(super) composer_references: Vec<super::composer_references::ComposerReference>,
    pub(super) composer_reference_draft: Option<String>,
    /// The chat box's code panels and code colours (`composer_code.rs`).
    pub(super) composer_code: super::composer_code::ComposerCode,
    pub(super) composer_reference_click: u64,
    pub(super) composer_reference_task: Option<gpui::Task<()>>,
    /// A quote pill pressed in the chat box, which a drag moves (quote_pill_drag.rs).
    pub(super) quote_drag: Option<super::quote_pill_drag::QuoteDrag>,
    /// Path of the image pill under the pointer.
    pub(super) composer_image_hover: Option<String>,
    /// Image the caret last sat against, so a caret move repaints the thumbnails only when it matters.
    pub(super) composer_caret_image: Option<String>,
    pub(super) async_answer_input: Option<(String, Entity<TextareaState>)>,
    pub(super) async_answer_subscription: Option<Subscription>,
    pub(super) async_answer_echo: super::async_questions::AsyncAnswerEcho,
    pub(crate) answer_input: Option<(String, Entity<TextareaState>)>,
    pub(super) answer_placeholder: &'static str,
    pub(crate) answer_subscription: Option<Subscription>,
    pub(super) terminal_dialog_input: Option<super::terminal_dialog::TerminalDialogInput>,
    /// The sign-in card's code box (notice.rs `sign_in_code_row`).
    pub(super) sign_in_code: super::notice::SignInCodeBox,
    pub(super) secret_request_inputs: super::secret_request::SecretRequestInputs,
    pub(super) secret_send_warning: super::secret_send_warning::SecretSendWarning,
    pub(super) compact_prompt: super::compact_prompt::CompactPromptGuard,
    pub(super) terminal_dialog_key_focus: gpui::FocusHandle,
    pub(super) terminal_picker_input: Option<super::terminal_picker::TerminalPickerInput>,
    /// The pass-through card's screen region, kept scrolled to its end (terminal_picker.rs).
    pub(super) passthrough_screen_scroll: gpui::ScrollHandle,
    /// The screen text that region last showed; new text scrolls it to its end again.
    pub(super) passthrough_screen_shown: Option<String>,
    pub(crate) note_input: Option<Entity<TextareaState>>,
    pub(crate) note_subscription: Option<Subscription>,
    /// The Boost whose preview shows beside the Boost menu (boosts.rs).
    pub(super) boost_preview: Option<String>,
    /// Where the Boost menu's list is scrolled; its section chips scroll it (boosts.rs).
    pub(super) boost_scroll: gpui::ScrollHandle,
    /// The Boost menu's filter field, made in the menu's own window, and what it holds (boosts.rs).
    pub(super) boost_filter: Option<Entity<InputState>>,
    pub(super) boost_filter_subscription: Option<Subscription>,
    pub(super) boost_filter_window: Option<gpui::WindowId>,
    pub(super) boost_filter_query: String,
    /// Where the strip's Boost pill was painted, which its menu lines up with (boosts.rs).
    pub(super) boost_pill_bounds: std::rc::Rc<std::cell::Cell<gpui::Bounds<gpui::Pixels>>>,
    /// Top edge of any bar or card stacked above the chat box (`composer.rs`), so floating
    /// callouts anchored to the Boost pill sit above the stack and never overlap it.
    pub(super) composer_above_top: std::rc::Rc<std::cell::Cell<Option<gpui::Pixels>>>,
    /// The note and text boxes of the open question forms, by `<form id>:<question>`.
    pub(super) form_inputs: std::collections::HashMap<String, super::question_form::FormInput>,
    /// Open question form currently asking the reader to confirm Skip all (`question_form.rs`).
    pub(super) confirm_skip_all_form: Option<String>,
    /// Transcript search (Cmd+F): the field, and the navigation it last scrolled to.
    pub(super) search_input: Option<Entity<InputState>>,
    pub(super) search_subscription: Option<Subscription>,
    pub(super) search_scrolled_revision: i64,
    /// Files and links: the card's filter field, and the jump it last scrolled to (files_links.rs).
    pub(super) files_links_input: Option<Entity<InputState>>,
    pub(super) files_links_subscription: Option<Subscription>,
    /// The window the filter field was made in: the Files and links menu's own window, which a
    /// reopened menu replaces.
    pub(super) files_links_input_window: Option<gpui::WindowId>,
    /// The Files and links menu is about to open, or its close has been sent to the core and the
    /// document still says open: either way the next render must not open it again.
    pub(super) files_links_menu_pending: bool,
    /// The Resources modal's text boxes, made in the modal's own window (`resource_modal.rs`).
    pub(super) modal_form_inputs:
        std::collections::HashMap<String, super::question_form::FormInput>,
    /// The modal is being drawn, so a form's boxes are looked up in `modal_form_inputs`.
    pub(super) form_in_modal: std::cell::Cell<bool>,
    /// Dictations the core wrote into a form box's draft, by the box (modal's copy or not, and
    /// its key), until that box's next draw shows them (`show_dictated` in dictation.rs).
    pub(super) dictated_boxes:
        std::collections::HashMap<(bool, String), super::dictation::Dictated>,
    /// The modal's window was asked for and not yet open, or the reader closed it and the core has
    /// not yet been told.
    pub(super) resource_modal_pending: bool,
    pub(super) resource_modal_closing: bool,
    /// The modal's form the reader sent (Send or Skip all) and whether its call was seen in
    /// flight: the modal fades out and closes once the send settles OK (`resource_modal.rs`).
    pub(super) resource_modal_sent: Option<(String, bool)>,
    /// The Session details panel: wanted, docked or floating (session_details/).
    pub(crate) session_details: super::session_details::SessionDetailsView,
    /// A coordinator's board: open, docked or floating (coordinator_board.rs).
    pub(crate) board: super::coordinator_board::CoordinatorBoardView,
    pub(super) files_links_closing: bool,
    pub(super) files_links_jump_revision: u64,
    /// History (sent_history.rs): the search field, the window it was made in, the cards' list and
    /// the ids it draws, the jump it last scrolled to, where the pill is, and a menu opening before
    /// the core's list says it is open.
    pub(super) sent_history_input: Option<Entity<InputState>>,
    pub(super) sent_history_subscription: Option<Subscription>,
    pub(super) sent_history_input_window: Option<gpui::WindowId>,
    /// The hint the search field shows (the core's `searchPlaceholder`).
    pub(super) sent_history_hint: String,
    pub(super) sent_history_list: gpui::ListState,
    pub(super) sent_history_ids: Vec<String>,
    pub(super) sent_history_jump_revision: u64,
    pub(super) sent_history_pill_bounds: std::rc::Rc<std::cell::Cell<gpui::Bounds<gpui::Pixels>>>,
    pub(super) sent_history_opening: bool,
    /// The History card whose ⋯ menu is open (sent_history.rs), drawn inside the History menu.
    pub(super) sent_history_card_menu: Option<String>,
    /// The card menu a press outside it just closed, and where: the ⋯ that press lands on does not
    /// open it again on release.
    pub(super) sent_history_card_menu_dismissed: Option<(String, gpui::Point<gpui::Pixels>)>,
    /// The question jump this pane last scrolled to (`None` before its first document), and the
    /// highlight on the question it landed on (open_questions.rs).
    pub(super) open_question_jump_revision: Option<u64>,
    pub(super) question_flash: Option<super::open_questions::QuestionFlash>,
    /// The form question (and answer) the question keys have in focus (question_steps.rs).
    pub(super) question_step: Option<super::question_steps::FormStep>,
    /// The form popup's scroll area, and whether a question key has moved the focus since the
    /// popup last scrolled to it (question_steps.rs `StepScroll`).
    pub(super) modal_form_scroll: gpui::ScrollHandle,
    pub(super) step_scroll_pending: std::rc::Rc<std::cell::Cell<bool>>,
    /// The ? pill's question list: its hover and folded sections (questions_list.rs).
    pub(super) question_list: super::questions_list::QuestionList,
    /// The find the row being drawn gives its text views, set only while a searched row is drawn
    /// (search.rs, `begin_row_find`).
    pub(super) row_find: Option<gpui_component::text::TextFind>,
    /// The same find for the row's one-line labels (tool rows, thinking headlines), which are not
    /// text views (search.rs, `label_highlights`).
    pub(super) row_label_find: Option<super::search::RowLabelFind>,
    /// What the fold state last reported to the core was built from: both sets' revisions, then
    /// `simple` and `work_open` (search.rs, `sync_search_folds`).
    pub(super) search_folds_sent: Option<(u64, u64, bool, bool)>,
    /// Where the transcript's `#123` references link to: the project's GitHub issues URL, or `None`
    /// when its `origin` is not on GitHub (markdown_links.rs).
    pub(super) issue_link_base: Option<gpui::SharedString>,
    /// Markdown with its `#123` links resolved under the base it was resolved with
    /// (rich_markdown.rs, `issue_linked`).
    pub(super) issue_link_memo: std::cell::RefCell<(
        Option<String>,
        std::collections::HashMap<String, gpui::SharedString>,
    )>,
    /// The working card's Links pill, read from the sidebar store's links for this session
    /// (links_pill.rs).
    pub(super) links_pill: Option<ghostex_gx_core::SessionLinksChatPill>,
    /// The Ghostex pages this chat's cards opened that are hidden, read from the app
    /// (minimized_pages.rs).
    pub(super) minimized_pages: Vec<super::minimized_pages::MinimizedPage>,
    /// The page pill the pointer is over, and the page pill whose floating x it is over.
    pub(super) minimized_page_hover: (Option<u64>, Option<u64>),
    /// Open or closed as this pane last asked the shared runtime, held until its snapshot agrees.
    pub(super) search_pending_open: Option<bool>,
    pub(super) search_pending_query: Option<String>,
    /// The chat zoom this view's transcript rows were last measured at (zoom.rs).
    pub(super) drawn_zoom_percent: Option<f32>,
    pub(crate) draft: String,
    /// True once the user changed any setup option (model, effort, worktree, branch, agent,
    /// account, attachments, etc.) on this draft, so leaving it keeps the draft instead of
    /// removing it as untouched.
    pub(crate) draft_setup_changed: bool,
    /// True while the draft's setup bar "Coordinator" toggle is turned on.
    pub(crate) draft_coordinator_mode: bool,
    pub(crate) coordinator_control: Option<Value>,
    /// Destination picked via "No project" or the setup bar's project/computer picker before Send.
    /// `None` means the draft stays in `self.config.machine_id` / `self.config.project_id`.
    pub(crate) pending_draft_target: Option<PendingDraftTarget>,
    /// Previous non-Main-Hub target remembered when toggling "No project" on, so toggling it back
    /// off restores that project instantaneously without leaving this view.
    pub(super) no_project_return: Option<PendingDraftTarget>,
    /// Prewarmed `/api/draftWorktree` answer and choices for `pending_draft_target`.
    pub(super) pending_target_tray: Option<PendingTargetTray>,
    /// Generation counter for background `/api/draftWorktree` prewarm reads so stale replies drop.
    pub(super) pending_target_tray_generation: u64,
    /// True while a Send with a `pending_draft_target` is committing on gxserver.
    pub(crate) pending_target_move_in_flight: bool,
    /// The worktree tray's project search, while it is open.
    pub(super) draft_project_picker: Option<super::draft_project_picker::DraftProjectPicker>,
    pub(super) draft_project_chip_bounds: std::rc::Rc<std::cell::Cell<gpui::Bounds<gpui::Pixels>>>,
    pub(super) draft_machine_chip_bounds: std::rc::Rc<std::cell::Cell<gpui::Bounds<gpui::Pixels>>>,
    /// The new chat bar's where and detail parts, which their menus open from (`worktree_tray.rs`).
    pub(super) worktree_tray_where_bounds: std::rc::Rc<std::cell::Cell<gpui::Bounds<gpui::Pixels>>>,
    pub(super) worktree_tray_detail_bounds:
        std::rc::Rc<std::cell::Cell<gpui::Bounds<gpui::Pixels>>>,
    /// The repos part, in a project that spans several repos.
    pub(super) worktree_tray_repos_bounds: std::rc::Rc<std::cell::Cell<gpui::Bounds<gpui::Pixels>>>,
    pub(crate) draft_revision: u64,
    pub(crate) draft_id: String,
    /// A send left this composer and has not settled; Enter does not wait for it (the core holds
    /// later sends behind it), so only summaries read it.
    pub(crate) pending_send: bool,
    /// A send the chat core has not counted yet (send_watch.rs), and the last watch's number.
    pub(super) send_watch: Option<super::send_watch::SendWatch>,
    pub(super) send_watch_token: u64,
    /// When the last send left the chat box, for the send log's step times (send_watch.rs).
    pub(super) last_send_at: Option<web_time::Instant>,
    /// The message the send gate holds, as it was when the hold began (send_watch.rs).
    pub(super) held_log: Option<super::send_watch::HeldLog>,
    pub(crate) composer_ready: bool,
    pub(crate) expanded: FoldKeys,
    /// Pending page-answers disclosure cards waiting to move onto their settled transcript row.
    pub(super) retired_answer_cards: std::collections::VecDeque<RetiredAnswerCard>,
    /// Newly inserted real rows kept only while pending answer disclosures could still settle onto them.
    pub(super) recent_real_answer_rows: std::collections::VecDeque<String>,
    /// Target `answers-card:<row>:<occ>:<pageId>:<by>` prefixes already claimed by migrated pending cards.
    pub(super) claimed_answer_card_prefixes: HashSet<String>,
    /// Prompt IDs explicitly removed (`removeQueue`) so cancelled pending rows never migrate disclosures.
    pub(super) cancelled_answer_prompt_ids: std::collections::HashSet<String>,
    /// Scroll offsets of the capped boxes inside transcript rows (nested_scroll.rs).
    pub(super) nested_scrolls: super::nested_scroll::NestedScrolls,
    /// The detail of each row drawn open, keyed like the row (row_details.rs).
    pub(super) row_details: Value,
    /// The details this frame's rows asked for, and the set last sent to the host.
    pub(super) detail_demand: std::collections::BTreeMap<String, Value>,
    pub(super) detail_sent: std::collections::BTreeMap<String, Value>,
    /// Which transcript row asked for each detail, and the rows drawn since the last sync (row_details.rs).
    pub(super) detail_rows: std::cell::RefCell<super::row_details::DetailRows>,
    pub(super) detail_sync_scheduled: bool,
    /// Armed Delayed Send / Close After Done labels drawn on the working card, set by the app (session_chat_armed_actions.rs).
    pub(crate) armed_actions: Value,
    pub(crate) collapsed: FoldKeys,
    /// How each fenced block the reader has touched wraps; the rest follow `code_wrap_default`.
    pub(super) code_wrap: Arc<HashMap<String, bool>>,
    /// React's remembered last choice (session-chat-code-wrap.ts (deleted 2026-10-01)): the blocks that
    /// scroll into view after a toggle start the way the reader last asked for.
    pub(super) code_wrap_default: bool,
    /// The long fenced blocks the reader expanded to their full height (keyed like `code_wrap`).
    pub(super) code_expanded: Arc<HashSet<String>>,
    /// The row picked on a usage limit card's pick list, by card key (relayed_approval.rs
    /// `relayed_pick_list`); a card not in it has its first row picked.
    pub(super) relay_picks: HashMap<String, usize>,
    /// Delivery-failure status rows whose Retry button was clicked in this view.
    pub(super) retried_delivery_notices: HashSet<String>,
    /// The composer's dictation session, made the first time the reader presses Dictate.
    pub(crate) dictation: super::dictation::Dictation,
    /// The microphone was pressed and the pointer has not left it since (`hover_dictation`).
    pub(super) dictate_pressed: std::rc::Rc<std::cell::Cell<bool>>,
    pub(crate) list: gpui::ListState,
    /// Set while a transcript field has focus: whether tail following resumes when it leaves (scroll_bottom.rs).
    pub(super) transcript_focus_follow: std::cell::Cell<Option<bool>>,
    /// The agent's reply arriving: its fade and the hold at its top (reply_arrival.rs).
    pub(super) reply_arrival: std::rc::Rc<std::cell::RefCell<super::reply_arrival::ReplyArrival>>,
    /// A one-click answer holding the row the reader clicked still (answer_anchor.rs).
    pub(super) answer_hold: std::rc::Rc<std::cell::RefCell<super::answer_anchor::AnswerHold>>,
    /// Where the focused transcript field was painted, which streaming rows must not move (scroll_bottom.rs).
    pub(super) transcript_focus_field_top: std::rc::Rc<std::cell::Cell<Option<gpui::Pixels>>>,
    /// Last `(top, scroll_y)` when `focused_field_hold_sync` asked `scroll_by` to move, so a clamp
    /// at the top or bottom of the list stops spinning animation frames.
    pub(super) transcript_focus_field_stalled:
        std::rc::Rc<std::cell::Cell<Option<(gpui::Pixels, gpui::Pixels)>>>,
    /// The transcript's own cached view, created on the first draw (transcript_host.rs).
    pub(super) transcript_host: Option<Entity<super::transcript_host::TranscriptHost>>,
    /// The composer's own view, which keystrokes notify instead of the chat (composer_host.rs).
    pub(super) composer_host: Option<Entity<super::composer_host::ComposerHost>>,
    /// The transcript scrollbar's own view so fade/hover frames never notify `NativeChatView`.
    pub(super) scrollbar_host: Entity<super::scrollbar::TranscriptScrollbarHost>,
    /// The floating ↓ jump-down button's own view so toggling it on scroll start never notifies
    /// `NativeChatView` or invalidates `TranscriptHost`.
    pub(super) jump_down_host: Entity<super::scroll_bottom::JumpDownHost>,
    /// The docked Work panel's own view so scrolling it never notifies `NativeChatView`.
    pub(super) board_dock_host: Entity<super::coordinator_board::CoordinatorBoardDockHost>,
    /// The docked Session Details panel's own view so scrolling it never notifies `NativeChatView`.
    pub(super) session_details_dock_host: Entity<super::session_details::SessionDetailsDockHost>,
    /// The loading hold and the fade that ends it (transcript_reveal.rs).
    pub(super) transcript_reveal: super::transcript_reveal::TranscriptReveal,
    /// The composer tween's bottom inset for the row list, computed once per chat render.
    pub(super) transcript_inset: f32,
    /// Latest composer tween inset shared with cached transcript closures (e.g. `composer_band_sync`)
    /// so `TranscriptHost` does not need to re-render during collapse/expand animations.
    pub(super) current_transcript_inset: std::rc::Rc<std::cell::Cell<f32>>,
    /// Painted bounds of the composer overlay band (`ComposerHost`) so pointer/wheel handlers in
    /// the overlaid full-height transcript ignore events over the composer.
    pub(super) composer_outer_bounds: std::rc::Rc<std::cell::Cell<gpui::Bounds<gpui::Pixels>>>,
    /// Expanded outer height of `ComposerHost` (constant across collapse/expand animations), used
    /// together with `composer_collapsed_outer_height` so `TranscriptHost` keeps constant bounds and `pb`.
    pub(super) composer_expanded_outer_height: std::rc::Rc<std::cell::Cell<f32>>,
    /// Collapsed outer height of `ComposerHost`, measured when collapsed at rest so `TranscriptHost`
    /// ends right at the collapsed composer's top edge (zero clip work during steady scroll) and
    /// never jitters `composer_expanded_outer_height` on collapse landing.
    pub(super) composer_collapsed_outer_height: std::rc::Rc<std::cell::Cell<f32>>,
    /// Fallback collapse travel estimate used only before the first collapse height is measured.
    pub(super) composer_overlay_travel: std::rc::Rc<std::cell::Cell<f32>>,
    /// Whether this frame overlays `ComposerHost` on top of a fixed-height `TranscriptHost`.
    pub(super) composer_overlay_active: bool,
    /// The transcript minimap's dashes, hover and measured column (minimap.rs).
    pub(super) minimap: super::minimap::MinimapState,
    /// The subagent viewer's list, kept apart so opening it never disturbs the main transcript's scroll.
    pub(crate) subagent_list: gpui::ListState,
    /// The subagent viewer's own focus, so its Escape works without the composer having been focused first.
    pub(super) subagent_focus: gpui::FocusHandle,
    /// Whether the open viewer has already taken focus, so a redraw does not steal it back every frame.
    pub(super) subagent_focused: bool,
    /// The whole chat view's own focus (`render.rs`), taken by a click on the transcript's empty space.
    pub(super) surface_focus: gpui::FocusHandle,
    pub(crate) pane_focused: bool,
    /// Last `snapshot["announcement"]["seq"]` seen by this view, so each new announcement fires
    /// once and stale announcements from a retained core never re-fire on attach.
    pub(super) last_announced_seq: Option<u64>,
    /// Current screen reader announcement exposed by this view's invisible live region.
    pub(super) active_announcement: Option<super::announcements::ActiveAnnouncement>,
    /// Whether this chat's composer field itself holds the keyboard, which is what the `@`, `$` and
    /// `/` picker window keys off (`suggestions/window.rs`).
    pub(super) composer_focused: bool,
    /// Whether `Textarea::paint` for `self.input` has painted while focused (so its
    /// `PlatformInputHandler` is installed on the window). Cleared on input creation, blur, or
    /// programmatic focus changes until the composer actually paints focused.
    pub(super) composer_painted_focused: std::rc::Rc<std::cell::Cell<bool>>,
    /// Whether the user opened the chat box of a short pane (composer_scroll.rs).
    pub(crate) short_pane_composer_open: bool,
    /// Whether a scroll collapsed the chat box, and the wheel gesture deciding it: the chat
    /// core's rule, run in this view so the box moves with the wheel (composer_scroll.rs).
    pub(super) composer_collapse:
        std::cell::RefCell<ghostex_gx_chat_core::composer::layout::ComposerCollapse>,
    pub(crate) focus_requested: bool,
    pub(crate) subscriptions: Vec<Subscription>,
    /// When this view last rendered; a parked chat keeps applying frames without redrawing the window.
    pub(crate) last_render: Option<web_time::Instant>,
    last_notified: Option<web_time::Instant>,
    notify_scheduled: bool,
    /// A redraw is booked for the API error card's countdown (api_error_card.rs).
    pub(super) api_error_tick: std::cell::Cell<bool>,
    /// A redraw is booked for a running tool call's time so far (tool_card.rs, `live_time`).
    pub(super) tool_clock_tick: std::cell::Cell<bool>,
    /// The transcript starts at the window's top edge under the floating work area header, so its
    /// first row reserves the header's height (`set_under_workarea_header`).
    pub(crate) under_workarea_header: bool,
    /// How far a resize rail's grab strip on the pane's right reaches into it; the pane keeps
    /// that much room so the strip never covers the scrollbar (`set_right_rail_reach`).
    pub(crate) right_rail_reach: f32,
    /// The where pill is on screen in the chat box's strip and shows the project, not cut down to
    /// the computer's icon (`set_where_pill_shows_project`, read by the work area header).
    pub(crate) where_pill_shows_project: bool,
    /// The where pill's details row (or `copyPath`) a click just copied, which says "Copied" for a
    /// moment (where_pill.rs `note_where_copied`).
    pub(super) where_copied: Option<String>,
}

impl EventEmitter<NativeChatEvent> for NativeChatView {}

impl NativeChatView {
    pub(crate) fn new(config: NativeChatConfig, cx: &mut Context<Self>) -> Self {
        super::fonts::register(cx);
        super::keyboard::register(cx);
        let runtime = (!config.session_id.is_empty()).then(|| Self::start_runtime(&config, cx));
        let error = None;
        Self::with_runtime(config, runtime, error, cx)
    }

    pub(super) fn start_runtime(
        config: &NativeChatConfig,
        cx: &mut Context<Self>,
    ) -> ChatRuntimeWorker {
        let (wake, mut wakes) = futures::channel::mpsc::unbounded::<()>();
        let wake_pending = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let wake_pending_send = std::sync::Arc::clone(&wake_pending);
        // A remote chat names its machine's gxserver, which its chat socket connects to; this
        // computer's daemon is the app's to give the chat host (`gx_chat::set_endpoint`).
        let endpoint = config.remote.as_ref().map(|target| {
            json!({"baseUrl": format!("http://127.0.0.1:{}", target.local_port), "authToken": target.token})
        });
        let runtime = ChatRuntimeWorker::start(
            json!({"clientId":config.client_id,"machineId":config.machine_id,"projectId":config.project_id,"sessionId":config.session_id,"initialSnapshot":config.initial_snapshot,"initialPresentation":config.initial_presentation,"endpoint":endpoint}),
            move || {
                if !wake_pending_send.swap(true, std::sync::atomic::Ordering::AcqRel) {
                    let _ = wake.unbounded_send(());
                }
            },
        );
        cx.spawn(async move |this, cx| {
            while wakes.next().await.is_some() {
                wake_pending.store(false, std::sync::atomic::Ordering::Release);
                if this.update(cx, |this, cx| this.pump(cx)).is_err() {
                    break;
                }
            }
        })
        .detach();
        runtime
    }

    fn with_runtime(
        config: NativeChatConfig,
        runtime: Option<ChatRuntimeWorker>,
        error: Option<String>,
        cx: &mut Context<Self>,
    ) -> Self {
        Self::release_chat_images_with_view(cx);
        let list = gpui::ListState::new(0, gpui::ListAlignment::Top, gpui::px(400.0));
        list.set_follow_mode(gpui::FollowMode::Tail);
        let subagent_list = gpui::ListState::new(0, gpui::ListAlignment::Top, gpui::px(400.0));
        subagent_list.set_follow_mode(gpui::FollowMode::Tail);
        let chat = cx.weak_entity();
        // The header's fade is painted by the app, so the app repaints when the list reaches or
        // leaves its top (`transcript_scrolled_to_top`).
        let transcript_at_top = std::rc::Rc::new(std::cell::Cell::new(true));
        let scroll_bottom_drawn = std::rc::Rc::new(std::cell::Cell::new(false));
        let at_top = transcript_at_top.clone();
        let bottom_drawn = scroll_bottom_drawn.clone();
        let was_following = std::rc::Rc::new(std::cell::Cell::new(true));
        let transcript_scrolled_at = std::rc::Rc::new(std::cell::Cell::new(None));
        let scrolled_at = transcript_scrolled_at.clone();
        let scrollbar_host = cx.new({
            let chat = chat.clone();
            move |_| super::scrollbar::TranscriptScrollbarHost::new(chat)
        });
        let jump_down_host = cx.new({
            let chat = chat.clone();
            move |_| super::scroll_bottom::JumpDownHost::new(chat)
        });
        let board_dock_host = cx.new({
            let chat = chat.clone();
            move |_| super::coordinator_board::CoordinatorBoardDockHost::new(chat)
        });
        let session_details_dock_host = cx.new({
            let chat = chat.clone();
            move |_| super::session_details::SessionDetailsDockHost::new(chat)
        });
        let indicator_overlay =
            std::rc::Rc::new(super::indicator_overlay::IndicatorOverlay::default());
        let indicator_overlay_host = cx.new({
            let overlay = indicator_overlay.clone();
            move |_| super::indicator_overlay::IndicatorOverlayHost::new(overlay)
        });
        indicator_overlay.set_host(indicator_overlay_host.downgrade());
        let scrollbar_host_id = scrollbar_host.entity_id();
        list.set_scroll_handler(move |event, _, cx| {
            // `List::scroll` already schedules a redraw on `TranscriptHost` (or advances GPUI
            // Fast's scroll layer directly); recording the timestamp synchronously avoids
            // notifying `NativeChatView` on every wheel tick.
            scrolled_at.set(Some(instant::Instant::now()));
            cx.notify(scrollbar_host_id);
            let following_changed =
                was_following.replace(event.is_following_tail) != event.is_following_tail;
            let near_top = event.visible_range.start <= 12 || at_top.get();
            let near_bottom = event.is_following_tail
                || (!bottom_drawn.get() && !event.is_following_tail)
                || (event.visible_range.end.saturating_add(2) >= event.count && bottom_drawn.get());
            if !following_changed && !near_top && !near_bottom {
                return;
            }
            let chat = chat.clone();
            cx.defer(move |cx| {
                let _ = chat.update(cx, |chat, cx| {
                    if chat.list.is_following_tail() && chat.composer_collapse.borrow().collapsed {
                        chat.expand_composer(false, cx);
                    }
                    chat.load_earlier_if_near_top(cx);
                    chat.sync_scroll_edge_flags(cx);
                });
            });
        });
        let mut initial_option_labels = json!({"showModel": true});
        if let Some(pres) = config.initial_presentation.as_ref() {
            if let Some(agent) = pres
                .get("agent")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
            {
                initial_option_labels["agentIcon"] = json!(agent);
            }
            if let Some(model_label) = pres
                .pointer("/selectedOptions/model/label")
                .or_else(|| pres.pointer("/selectedOptions/model/value"))
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
            {
                initial_option_labels["model"] = json!(model_label);
                initial_option_labels["modelDisplay"] = json!(model_label);
            }
        }
        Self {
            draft_id: format!(
                "{}-{}",
                config.client_id,
                SessionChatPageState::next_identity()
            ),
            status_line_reserved: super::context_meter::remembered_status_line_reservation(
                &config.session_id,
            ),
            config,
            runtime,
            error,
            snapshot: Arc::new(json!({
                "composerPlaceholder": ghostex_gx_chat_core::composer::policy::DESKTOP_COMPOSER_PLACEHOLDER,
                "composerActions": {"summary": true, "note": false, "stash": true, "attach": true, "terminal": true},
                "optionLabels": initial_option_labels
            })),
            staged_launch: None,
            staged_pending_actions: Vec::new(),
            items: Arc::default(),
            subagent_items: Arc::default(),
            input: None,
            input_enter_sends: true,
            input_subscription: None,
            input_observer: None,
            suggestions: Default::default(),
            frosted_overlays: Default::default(),
            composer_bounds: Default::default(),
            composer_drop_hover: false,
            suggestion_selection: None,
            pending_suggestion_pick: false,
            send_after_suggestion_pick: None,
            input_window: None,
            input_focus_listeners: Vec::new(),
            option_menu: None,
            draft_setup_changed: false,
            draft_coordinator_mode: false,
            coordinator_control: None,
            pending_draft_target: None,
            no_project_return: None,
            pending_target_tray: None,
            pending_target_tray_generation: 0,
            pending_target_move_in_flight: false,
            draft_project_picker: None,
            draft_project_chip_bounds: Default::default(),
            draft_machine_chip_bounds: Default::default(),
            worktree_tray_where_bounds: Default::default(),
            worktree_tray_detail_bounds: Default::default(),
            worktree_tray_repos_bounds: Default::default(),
            menu_toggle: Default::default(),
            pill_bounds: Default::default(),
            stat_room: Default::default(),
            title_room: Default::default(),
            working_card: Default::default(),
            row_motion: Default::default(),
            indicator_overlay,
            _indicator_overlay_host: indicator_overlay_host,
            send_tip_ring: Default::default(),
            final_ids: Default::default(),
            work_cards_by_anchor: Default::default(),
            text_view_cache: Default::default(),
            text_style_cache: Default::default(),
            link_presentations_cache: Default::default(),
            transcript_appearance: None,
            sent_rows_listed: 0,
            pills_strip: Default::default(),
            context_editor_window: Default::default(),
            save_markdown_window: Default::default(),
            reply_popover: Default::default(),
            selection_bar: Default::default(),
            rewind_window: Default::default(),
            image_viewer: Default::default(),
            table_preview: Default::default(),
            images: Default::default(),
            mermaid: Default::default(),
            visual: Default::default(),
            in_work_fold: false,
            hide_file_changes: false,
            quiet_steps: false,
            quiet_boxed: false,
            quiet_working: false,
            quiet_turn: None,
            quiet_card_header: false,
            quiet_card_flush: false,
            quiet_flush_row: false,
            quiet_lines_cache: Default::default(),
            hovered_message: None,
            closing_rail: Default::default(),
            message_menu: None,
            table_menu: None,
            hidden_work: None,
            disclosure_motion: Default::default(),
            transcript_focus_follow: Default::default(),
            reply_arrival: Default::default(),
            answer_hold: Default::default(),
            transcript_focus_field_top: Default::default(),
            transcript_focus_field_stalled: Default::default(),
            in_subagent: false,
            in_summary_turn: false,
            maximized_window: None,
            maximized_wanted: false,
            maximized_opening: false,
            pane_hidden: false,
            main_window: None,
            drawn_native_view: None,
            drawn_window_size: gpui::Size::default(),
            model_pill_bounds: Default::default(),
            menu_outside_pane: false,
            menu_side: None,
            composer_button_bounds: Default::default(),
            send_tip_open: false,
            send_popup: Default::default(),
            chat_extensions: Default::default(),
            pending_model_menu: None,
            pending_branch_picker: None,
            where_branch_bounds: Default::default(),
            window_subscription: None,
            _app_modal_subscription: cx
                .observe_global::<super::frosted_overlay_window::AppModalOverChat>(|_, cx| {
                    cx.notify()
                }),
            send_hold_task: None,
            send_hold_fired: false,
            stop_cooldown_task: None,
            composer_measurements: None,
            composer_held_key: None,
            paste_started: None,
            paste_tiles: Default::default(),
            failed_uploads: Vec::new(),
            uploading_stand_ins: Vec::new(),
            last_upload_token: 0,
            dropped_uploads: Vec::new(),
            composer_stand_ins_state: None,
            long_paste: None,
            secret_pastes: Vec::new(),
            failed_upload_undo: Default::default(),
            held_send: None,
            held_send_recheck: None,
            carry: Default::default(),
            composer_animation: Default::default(),
            pending_composer_frame: None,
            context_status_scroll: Default::default(),
            bounds: Default::default(),
            settled_text_width: None,
            held_text_width: None,
            frame_text_width: 0.0,
            window_width: 0.0,
            scrollbar_track: Default::default(),
            transcript_scrolled_at,
            history_release_following: false,
            transcript_at_top,
            scroll_bottom_drawn,
            spliced_height: Default::default(),
            input_needs_sync: false,
            input_placeholder: String::new(),
            input_undoable: false,
            input_caret: None,
            composer_references: Vec::new(),
            composer_reference_draft: None,
            composer_code: Default::default(),
            composer_reference_click: 0,
            composer_reference_task: None,
            quote_drag: None,
            composer_image_hover: None,
            composer_caret_image: None,
            async_answer_input: None,
            async_answer_subscription: None,
            async_answer_echo: Default::default(),
            answer_input: None,
            answer_placeholder: "",
            answer_subscription: None,
            terminal_dialog_input: None,
            sign_in_code: Default::default(),
            secret_request_inputs: Default::default(),
            secret_send_warning: Default::default(),
            compact_prompt: Default::default(),
            terminal_dialog_key_focus: cx.focus_handle(),
            terminal_picker_input: None,
            passthrough_screen_scroll: Default::default(),
            passthrough_screen_shown: None,
            note_input: None,
            note_subscription: None,
            boost_preview: None,
            boost_scroll: gpui::ScrollHandle::new(),
            boost_filter: None,
            boost_filter_subscription: None,
            boost_filter_window: None,
            boost_filter_query: String::new(),
            boost_pill_bounds: Default::default(),
            composer_above_top: Default::default(),
            form_inputs: Default::default(),
            confirm_skip_all_form: None,
            search_input: None,
            search_subscription: None,
            search_scrolled_revision: -1,
            files_links_input: None,
            files_links_subscription: None,
            files_links_input_window: None,
            files_links_menu_pending: false,
            modal_form_inputs: Default::default(),
            form_in_modal: Default::default(),
            dictated_boxes: Default::default(),
            resource_modal_pending: false,
            resource_modal_closing: false,
            resource_modal_sent: None,
            session_details: Default::default(),
            board: Default::default(),
            files_links_closing: false,
            files_links_jump_revision: 0,
            sent_history_input: None,
            sent_history_subscription: None,
            sent_history_input_window: None,
            sent_history_hint: String::new(),
            sent_history_list: super::sent_history::sent_history_list_state(),
            sent_history_ids: Vec::new(),
            sent_history_jump_revision: 0,
            sent_history_pill_bounds: Default::default(),
            sent_history_opening: false,
            sent_history_card_menu: None,
            sent_history_card_menu_dismissed: None,
            open_question_jump_revision: None,
            question_flash: None,
            question_step: None,
            modal_form_scroll: Default::default(),
            step_scroll_pending: Default::default(),
            question_list: Default::default(),
            row_find: None,
            row_label_find: None,
            search_folds_sent: None,
            issue_link_base: None,
            issue_link_memo: Default::default(),
            links_pill: None,
            minimized_pages: Vec::new(),
            minimized_page_hover: (None, None),
            search_pending_open: None,
            search_pending_query: None,
            drawn_zoom_percent: None,
            draft: String::new(),
            draft_revision: 0,
            pending_send: false,
            send_watch: None,
            send_watch_token: 0,
            last_send_at: None,
            held_log: None,
            composer_ready: false,
            expanded: FoldKeys::default(),
            retired_answer_cards: Default::default(),
            recent_real_answer_rows: Default::default(),
            claimed_answer_card_prefixes: Default::default(),
            cancelled_answer_prompt_ids: Default::default(),
            nested_scrolls: Default::default(),
            row_details: Value::Null,
            detail_demand: Default::default(),
            detail_sent: Default::default(),
            detail_rows: Default::default(),
            detail_sync_scheduled: false,
            armed_actions: Value::Array(Vec::new()),
            collapsed: FoldKeys::default(),
            code_wrap: Arc::new(HashMap::new()),
            code_wrap_default: false,
            code_expanded: Arc::new(HashSet::new()),
            relay_picks: HashMap::new(),
            retried_delivery_notices: HashSet::new(),
            dictation: None,
            dictate_pressed: Default::default(),
            list,
            transcript_host: None,
            composer_host: None,
            scrollbar_host,
            jump_down_host,
            board_dock_host,
            session_details_dock_host,
            transcript_reveal: Default::default(),
            transcript_inset: 0.0,
            current_transcript_inset: Default::default(),
            composer_outer_bounds: Default::default(),
            composer_expanded_outer_height: Default::default(),
            composer_collapsed_outer_height: Default::default(),
            composer_overlay_travel: Default::default(),
            composer_overlay_active: false,
            minimap: Default::default(),
            subagent_list,
            subagent_focus: cx.focus_handle(),
            subagent_focused: false,
            surface_focus: cx.focus_handle(),
            pane_focused: false,
            last_announced_seq: None,
            active_announcement: None,
            composer_focused: false,
            composer_painted_focused: Default::default(),
            short_pane_composer_open: false,
            composer_collapse: Default::default(),
            focus_requested: false,
            subscriptions: Vec::new(),
            last_render: None,
            last_notified: None,
            notify_scheduled: false,
            api_error_tick: std::cell::Cell::new(false),
            tool_clock_tick: std::cell::Cell::new(false),
            under_workarea_header: false,
            right_rail_reach: 0.0,
            where_pill_shows_project: false,
            where_copied: None,
        }
    }

    pub(crate) fn composer_painted_focused(&self) -> bool {
        self.composer_painted_focused.get()
    }

    #[cfg_attr(ghostex_web, allow(dead_code))]
    pub(crate) fn composer_focus_handle(&self, cx: &gpui::App) -> Option<gpui::FocusHandle> {
        self.input
            .as_ref()
            .map(|input| input.read(cx).focus_handle(cx))
    }

    /// Marks the chat view and its composer host to render in the current frame (or on the next
    /// frame when called outside render) so a cached view cannot reuse an unfocused paint without
    /// installing `Textarea`'s `PlatformInputHandler`.
    pub(super) fn invalidate_composer_for_focus(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.composer_painted_focused.set(false);
        window.render_view_this_frame(cx.entity_id());
        if let Some(host) = &self.composer_host {
            window.render_view_this_frame(host.entity_id());
        }
        window.refresh();
    }

    /// CDXC:SessionChat 2026-10-22 DECISION: The composer lays out each line whose first strong character is right-to-left (Arabic, Hebrew, Persian…) right-to-left and right-aligned, "like it works in text area in the web", i.e. `dir="auto"` per line; left-to-right lines stay as they are. The chat's other text fields do the same.
    pub(crate) fn ensure_input(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.ensure_input_inner(false, window, cx);
    }

    pub(super) fn ensure_input_in_render(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.ensure_input_inner(true, window, cx);
    }

    fn ensure_input_inner(&mut self, in_render: bool, window: &mut Window, cx: &mut Context<Self>) {
        let enter_sends = super::keyboard::enter_sends();
        let input_created = self.input.is_none();
        if input_created {
            self.composer_painted_focused.set(false);
            let draft = self.draft.clone();
            let input = cx.new(|cx| {
                TextareaState::new(window, cx)
                    .submit_on_enter(enter_sends)
                    .auto_grow(3, 7)
                    .auto_text_direction(true)
                    .default_value(draft)
            });
            self.input = Some(input);
            self.input_enter_sends = enter_sends;
        } else if self.input_enter_sends != enter_sends {
            self.input_enter_sends = enter_sends;
            self.input.as_ref().unwrap().update(cx, |input, cx| {
                input.set_submit_on_enter(enter_sends, cx);
            });
        }
        let placeholder = ghostex_gx_chat_core::composer::policy::desktop_composer_placeholder(
            self.snapshot["composerPlaceholder"]
                .as_str()
                .unwrap_or_default(),
            super::keyboard::tab_queues(),
        );
        if self.input_placeholder != placeholder {
            self.input_placeholder = placeholder.to_owned();
            self.input.as_ref().unwrap().update(cx, |input, cx| {
                input.set_placeholder(self.input_placeholder.clone(), window, cx)
            });
        }
        if self.input_window != Some(window.window_handle().window_id()) {
            self.input_window = Some(window.window_handle().window_id());
            self.watch_window_for_secret_cards(window, cx);
            let input = self.input.as_ref().unwrap().clone();
            self.input_observer = Some(cx.observe_in(&input, window, |this, input, window, cx| {
                // GPUI calls this in the window that last drew the chat, and the chat's own popups
                // (this list, the scroll pill) draw it too; the field's focus is only known in the
                // field's window, so another window keeps the focus the listeners reported.
                if this.input_window != Some(window.window_handle().window_id()) {
                    if this.composer_focused {
                        this.update_suggestion_selection(cx);
                    }
                } else if input.read(cx).focus_handle(cx).is_focused(window) {
                    // A focus edge the listeners below missed is caught up by the field's next change.
                    // The field holding its window's focus while that window is inactive (an app
                    // modal is up) is not a gain: the listeners report it once the window is active.
                    if window.is_window_active() {
                        this.composer_focus_gained(window, cx);
                    }
                    this.update_suggestion_selection(cx);
                } else {
                    this.composer_focus_lost(cx);
                }
                let caret_image = this.composer_caret_image(cx);
                if this.composer_caret_image != caret_image {
                    this.composer_caret_image = caret_image;
                    this.notify_composer(cx);
                }
            }));
            self.input_subscription = Some(cx.subscribe_in(
                &input,
                window,
                |this, input, event: &InputEvent, _, cx| {
                    if let InputEvent::Change = event {
                        let draft = input.read(cx).value().to_string();
                        if draft == this.draft {
                            return;
                        }
                        this.pending_suggestion_pick = false;
                        this.send_after_suggestion_pick = None;
                        let caret =
                            super::byte_offset_to_utf16_clamped(&draft, input.read(cx).cursor());
                        this.expand_composer(true, cx);
                        if this.composer_focused {
                            this.short_pane_composer_open = true;
                        }
                        let before = std::mem::replace(&mut this.draft, draft);
                        this.failed_upload_undo
                            .note_input_change(&before, &this.draft);
                        this.draft_revision += 1;
                        if this.composer_ready {
                            // Combine editDraft + composerSelection into a single worker turn:
                            // InputState emits Change before notify(), so the observe_in
                            // handler right after this sees suggestion_selection already up
                            // to date and skips the duplicate composerSelection message.
                            this.suggestion_selection = Some((this.draft.clone(), caret));
                            this.suggestions.clear_hover();
                            this.persist_draft_with_caret(Some(caret), cx);
                        }
                        cx.emit(NativeChatEvent::DraftState(this.draft.is_empty()));
                        this.notify_composer(cx);
                    }
                },
            ));
            // CDXC:SessionChat 2026-09-27 WHY:
            // The field's own `InputEvent::Focus` and `Blur` come from focus listeners it registers on the window it was created in, and one chat view is drawn in the main window or in the floating sessions panel's window. Focusing the composer in the other window emitted nothing, so the chat never counted its composer as focused and the `$`, `@` and `/` list stayed shut while the keyboard still moved through it. The listeners are therefore bound to the window the chat is drawn in, and a new window starts from its own focus state. GPUI switches a new focus listener on only after a deferred tick, so a chat that creates its field and focuses it in the same frame (Cmd+Shift+O, a new agent) lost the edge about half the time; the field's observer above reconciles the flag with the real focus on every change, so the first `$` typed still opens the list. GPUI also hands its focus listeners an empty focus path while their window is not the key window, so the window losing key status (as it did for a moment each time the list's own window opened) reached the chat as a blur and shut the list it had just opened; a blur while the field still holds its window's focus is not a blur of the composer. And GPUI calls the observer in the window that last read the chat while drawing, which is the list's own window once it is open, so asking that window about the field's focus answered "not focused" and shut the list after one frame (the flicker); the observer only judges focus in the field's own window.
            let focus = input.read(cx).focus_handle(cx);
            self.composer_focused = focus.is_focused(window);
            self.input_focus_listeners = vec![
                cx.on_focus(&focus, window, |this, window, cx| {
                    this.composer_focus_gained(window, cx);
                }),
                cx.on_blur(&focus, window, {
                    let focus = focus.clone();
                    move |this, window, cx| {
                        // GPUI reports its window going inactive as a blur too; the field still
                        // holds the window's focus then (see the CDXC above).
                        if !focus.is_focused(window) {
                            this.composer_focus_lost(cx);
                        }
                    }
                }),
            ];
        }
        if self.input_needs_sync {
            self.input_needs_sync = false;
            let undoable = std::mem::take(&mut self.input_undoable);
            let caret = self
                .input_caret
                .take()
                .map(|utf16| {
                    let mut offset = 0;
                    self.draft
                        .char_indices()
                        .find_map(|(index, ch)| {
                            if offset >= utf16 {
                                return Some(index);
                            }
                            offset += ch.len_utf16();
                            None
                        })
                        .unwrap_or(self.draft.len())
                })
                .unwrap_or(self.draft.len());
            if let Some(input) = &self.input {
                if undoable {
                    let changed = input.read(cx).value().as_str() != self.draft.as_str();
                    input.update(cx, |input, cx| {
                        input.replace_all(self.draft.clone(), window, cx);
                        input.set_selected_range(caret..caret, cx);
                    });
                    if changed {
                        self.failed_upload_undo.note_text_edit(&self.draft);
                    }
                } else {
                    self.failed_upload_undo.clear();
                    input.update(cx, |input, cx| {
                        input.set_value(self.draft.clone(), window, cx);
                        input.set_selected_range(caret..caret, cx);
                    });
                }
            }
        }
        /*
        CDXC:SessionChat 2026-10-01 DECISION:
        User: typing in the chat's search field must never be moved to the chat box when they did not click it. A queued composer focus (a keyboard handoff, a draft the core put back, a send's reset) lands only while no other field of this chat holds the keyboard; the find bar, the note and the answer fields keep it until the user leaves them (Escape, a click, the close button).
        */
        // The chat box counts as chosen over a secret card only while it holds the keyboard: a
        // blur its listeners missed (the keyboard handed to a card in the same frame) still ends it.
        // And while a card is open, a chat box that holds the keyboard without having been clicked
        // into hands it to the card at every draw: GPUI runs the field's own shortcuts (Paste)
        // before the chat's key handler (`secret_card_key`) can send them to the card.
        if self.input_window == Some(window.window_handle().window_id()) {
            let composer_focused = self
                .input
                .as_ref()
                .is_some_and(|input| input.read(cx).focus_handle(cx).is_focused(window));
            if !composer_focused {
                self.secret_request_inputs.composer_chosen = false;
            } else if !self.secret_request_inputs.composer_chosen
                && let Some(secret) = self.open_secret_field()
            {
                secret.update(cx, |secret, cx| secret.focus(window, cx));
            }
        }
        if self.focus_requested {
            self.focus_requested = false;
            if let Some(input) = &self.input {
                let composer = input.read(cx).focus_handle(cx);
                let was_focused = composer.is_focused(window);
                let mut focused_composer = false;
                let mut focused_secret = false;
                // An open secret request card takes a chat box focus the user did not click into
                // the box for (#648, CDXC:Secrets 2026-11-19 in secret_request.rs).
                let chosen = was_focused
                    && (self.secret_request_inputs.composer_chosen || !self.secret_request_open());
                if chosen {
                    composer.focus(window, cx);
                    focused_composer = true;
                } else if was_focused || !self.chat_text_field_focused(window, cx) {
                    match self.open_secret_field() {
                        Some(secret) => {
                            secret.update(cx, |secret, cx| secret.focus(window, cx));
                            focused_secret = true;
                        }
                        None => {
                            composer.focus(window, cx);
                            focused_composer = true;
                        }
                    }
                }
                // NativeChatView is rendered via `.cached(...)`: when focusing outside
                // `NativeChatView::render`, mark the view and composer host to render this frame
                // (never `cx.notify()`, which would reuse the unfocused paint on this frame and
                // schedule a redundant extra frame).
                if focused_composer {
                    if !was_focused || input_created {
                        self.composer_painted_focused.set(false);
                    }
                    if !in_render
                        && (input_created
                            || !was_focused
                            || !self.composer_painted_focused.get()
                            || self.last_render.is_none())
                    {
                        self.invalidate_composer_for_focus(window, cx);
                    }
                } else if focused_secret {
                    self.composer_painted_focused.set(false);
                    if !in_render {
                        window.render_view_this_frame(cx.entity_id());
                        window.refresh();
                    }
                }
            }
        }
    }

    /// Replays keystrokes captured while this chat view was still mounting, in order, once its
    /// composer input exists.
    #[cfg_attr(ghostex_web, allow(dead_code))]
    pub(crate) fn apply_pending_typed_keys(
        &mut self,
        keys: Vec<PendingChatTypedKey>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use gpui::EntityInputHandler as _;

        if keys.is_empty() {
            return;
        }
        let secret_open = self.open_secret_field().is_some();
        if secret_open || self.other_chat_text_field_focused(window, cx) {
            // Typing that never reaches the chat box is the loss #1116 is about, so it is kept
            // without the Diagnostic logs switches (a "warning" level always writes). Counts only.
            crate::support_logs::append(
                crate::support_logs::GpuiSupportLog::SessionChat,
                "sessionChat.pendingTypedKeysDropped",
                serde_json::json!({
                    "level": "warning",
                    "sessionId": self.config.shell_session_id.0,
                    "keyCount": keys.len(),
                    "reason": if secret_open { "secretCardOpen" } else { "otherChatFieldFocused" },
                }),
            );
            return;
        }
        if (self.input.is_none() || self.input_needs_sync) && self.maximized_window.is_none() {
            self.ensure_input(window, cx);
        }
        let Some(input) = self.input.clone() else {
            return;
        };
        self.short_pane_composer_open = true;
        self.expand_composer(true, cx);
        input.update(cx, |input, cx| {
            for key in keys {
                match key {
                    PendingChatTypedKey::Text(text) => {
                        input.replace_text_in_range(None, &text, window, cx);
                    }
                    PendingChatTypedKey::Backspace => {
                        let range = input.selected_range();
                        if range.start == range.end && range.start > 0 {
                            let value = input.value().to_string();
                            let end = range.end.min(value.len());
                            if value.is_char_boundary(end) {
                                let prev = value[..end]
                                    .char_indices()
                                    .next_back()
                                    .map(|(idx, _)| idx)
                                    .unwrap_or(0);
                                let utf16_start = super::byte_offset_to_utf16_clamped(&value, prev);
                                let utf16_end = super::byte_offset_to_utf16_clamped(&value, end);
                                input.replace_text_in_range(
                                    Some(utf16_start..utf16_end),
                                    "",
                                    window,
                                    cx,
                                );
                            }
                        } else if range.start < range.end {
                            input.replace_text_in_range(None, "", window, cx);
                        }
                    }
                }
            }
        });
        let next = input.read(cx).value().to_string();
        if next != self.draft {
            let before = std::mem::replace(&mut self.draft, next);
            self.failed_upload_undo
                .note_input_change(&before, &self.draft);
            self.draft_revision += 1;
            self.persist_draft(cx);
            cx.emit(NativeChatEvent::DraftState(self.draft.is_empty()));
        }
        window.render_view_this_frame(cx.entity_id());
        if let Some(host) = &self.composer_host {
            window.render_view_this_frame(host.entity_id());
        }
        window.refresh();
    }

    /// The composer took the keyboard. A second report of the same focus does nothing.
    fn composer_focus_gained(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.composer_focused {
            return;
        }
        super::focus::reclaim_keyboard_focus(window);
        // While a secret request card is open the chat box keeps only a focus the user clicked
        // into it for; a hotkey, handoff or other move hands it on to the card at the next draw
        // (#648, CDXC:Secrets 2026-11-19 in secret_request.rs).
        if !self.composer_focus_chosen() {
            self.focus_requested = true;
        }
        self.composer_focused = true;
        self.sync_suggestion_window(cx);
        self.expand_composer(true, cx);
        cx.emit(NativeChatEvent::ComposerFocused);
        cx.notify();
    }

    /// The composer lost the keyboard. A second report of the same blur does nothing.
    fn composer_focus_lost(&mut self, cx: &mut Context<Self>) {
        self.composer_painted_focused.set(false);
        if !self.composer_focused {
            return;
        }
        self.composer_focused = false;
        self.composer_focus_released();
        self.short_pane_composer_open = false;
        self.sync_suggestion_window(cx);
        self.save_draft(cx);
        // A short pane's box collapses again once it loses focus (composer_scroll.rs).
        cx.notify();
    }

    /// Whether this chat is still an untouched draft: no text typed, no setup options changed,
    /// nothing sent, queued, or attached.
    pub(crate) fn is_untouched_draft(&self) -> bool {
        !self.draft_setup_changed
            && self.pending_draft_target.is_none()
            && !self.pending_target_move_in_flight
            && self.draft.trim().is_empty()
            && self.items.is_empty()
            && self.sent_rows_listed == 0
            && !self.pending_send
            && self.held_send.is_none()
            && self.failed_uploads.is_empty()
            && self.snapshot["queue"]["prompts"]
                .as_array()
                .is_none_or(Vec::is_empty)
            && self.snapshot["attachments"]
                .as_array()
                .is_none_or(Vec::is_empty)
            && self.snapshot["composer"]["attachments"]
                .as_array()
                .is_none_or(Vec::is_empty)
    }

    /// Rebinds this live `NativeChatView` in place after its draft committed to a pending target
    /// project on Send (Q4849 `"follow"` + Q4850 `"keep-space"`), preserving the 0ms optimistic
    /// user message row, composer focus, and transcript state with zero remount flash.
    pub(crate) fn rebind_moved_session(
        &mut self,
        mut config: NativeChatConfig,
        pending_worktree_action: Option<Value>,
        submission: Option<Value>,
        cx: &mut Context<Self>,
    ) {
        let presentation = config.initial_presentation.get_or_insert_with(|| json!({}));
        for field in ["agent", "sessionAgentId"] {
            if presentation[field].is_null() {
                presentation[field] = self.snapshot[field].clone();
            }
        }
        self.config = config;
        self.pending_draft_target = None;
        self.pending_target_tray = None;
        self.pending_target_tray_generation = self.pending_target_tray_generation.wrapping_add(1);
        self.pending_target_move_in_flight = false;
        self.retarget_send_watch();
        let runtime = Self::start_runtime(&self.config, cx);
        runtime.set_focused(self.pane_focused);
        if let Some(worktree_action) = pending_worktree_action {
            runtime.call("action", vec![worktree_action]);
        }
        if let Some(action) = submission {
            runtime.call("action", vec![action]);
        }
        self.runtime = Some(runtime);
        self.reset_announcements();
        self.search_folds_sent = None;
        cx.notify();
    }

    /// Restores the composer draft cleanly if committing a pending target on Send fails on the
    /// server, leaving the user on their current view with their text and target intact.
    pub(crate) fn restore_failed_pending_send(
        &mut self,
        send_request_id: &str,
        original_draft: &str,
        starting_coordinator: bool,
        cx: &mut Context<Self>,
    ) {
        self.pending_target_move_in_flight = false;
        self.pending_send = false;
        if starting_coordinator {
            self.draft_coordinator_mode = true;
        }
        self.cancel_send_watch(send_request_id);
        if self.draft.is_empty() && !original_draft.is_empty() {
            self.draft = original_draft.to_string();
            self.draft_revision += 1;
            self.input_needs_sync = true;
            self.focus_requested = true;
            cx.emit(NativeChatEvent::DraftState(false));
        }
        cx.notify();
    }

    pub(crate) fn invoke(&mut self, action: Value, cx: &mut Context<Self>) {
        // A pick in the dock ask panel's ⋯ menu closes the panel as it goes (dock_ask_modal.rs).
        let action = self.unwrap_dock_ask_command(action, cx);
        // Picked in an account card's dropdown (notice.rs `notice_action_menu_rows`): the app's own
        // Settings, never the chat core.
        if action.get("type").and_then(Value::as_str) == Some("openAccountsSettings") {
            self.open_accounts_settings(action["reconnectAccountId"].as_str(), cx);
            return;
        }
        // Catch up's ⋯ menu Pop out (inbox_catch_up.rs): the app opens the page, never the core.
        if action.get("type").and_then(Value::as_str) == Some(super::inbox_catch_up::POP_OUT) {
            self.catch_up_pop_out(cx);
            return;
        }
        // The long paste toast's Keep inline (long_paste.rs): the chat box's own text.
        if action.get("type").and_then(Value::as_str) == Some(super::long_paste::KEEP_PASTE_INLINE)
        {
            self.keep_paste_inline(&action, cx);
            return;
        }
        if action
            .get("type")
            .and_then(Value::as_str)
            .is_some_and(action_marks_draft_changed)
        {
            self.draft_setup_changed = true;
        }
        if action.get("type").and_then(Value::as_str) == Some("setDraftWorktree")
            && self.handle_pending_target_tray_action(&action, cx)
        {
            return;
        }
        if action
            .get("type")
            .and_then(Value::as_str)
            .is_some_and(|kind| kind.starts_with("form"))
        {
            self.confirm_skip_all_form = None;
        }
        self.hold_for_answer(&action, cx);
        self.note_resource_modal_send(&action);
        if action.get("type").and_then(Value::as_str) == Some("removeQueue") {
            if let Some(prompt_id) = action.get("promptId").and_then(Value::as_str) {
                if !prompt_id.is_empty() {
                    self.cancelled_answer_prompt_ids
                        .insert(prompt_id.to_string());
                }
            }
        }
        if let Some(runtime) = &self.runtime {
            runtime.call("action", vec![action]);
        } else if let Some(staged) = self.staged_launch.as_mut() {
            let (next_snapshot, host_event) =
                staged.handle_action(action, self.status_line_reserved);
            if let Some(snapshot) = next_snapshot {
                self.snapshot = snapshot;
                cx.notify();
            }
            if let Some(host_event) = host_event {
                cx.emit(NativeChatEvent::Host(host_event));
            }
        }
    }

    pub(crate) fn receive_callback(
        &mut self,
        callback: &str,
        payload: &Value,
        cx: &mut Context<Self>,
    ) {
        if callback == "onSessionChatAttachmentsPicked" {
            let paths = payload["paths"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|path| path.as_str().map(str::to_owned))
                .collect();
            self.attach_to_composer(Vec::new(), paths, cx);
        }
    }

    pub(crate) fn insert_prompt(&mut self, content: &str, cx: &mut Context<Self>) {
        self.replace_draft(content, false, false, cx);
    }

    /// Adds `content` after what is already in the chat box (a review comment pill, an
    /// annotation), so a second one joins the first instead of replacing it. Its pictures
    /// (`[Image #N](path)`, an annotation's screenshots) are numbered on from the draft's own.
    pub(crate) fn append_prompt(&mut self, content: &str, cx: &mut Context<Self>) {
        let content = ghostex_gx_chat_core::composer::references::renumber_image_references(
            &self.draft,
            content,
        );
        let next =
            ghostex_gx_chat_core::composer::review_comments::append_to_draft(&self.draft, &content);
        self.replace_draft(&next, false, false, cx);
    }

    pub(super) fn replace_draft(
        &mut self,
        content: &str,
        history: bool,
        preserve_error: bool,
        cx: &mut Context<Self>,
    ) {
        self.draft = content.to_string();
        self.draft_revision += 1;
        self.input_needs_sync = true;
        self.input_undoable = true;
        self.focus_requested = true;
        if self.composer_ready {
            self.invoke(json!({"type":"editDraft", "text":self.draft, "draftVersion":{"draftId":self.draft_id,"revision":self.draft_revision.max(1)},"history":history,"preserveError":preserve_error}),cx);
        }
        if preserve_error && self.composer_ready {
            self.invoke(json!({"type":"saveDraft","content":self.draft,"draftVersion":{"draftId":self.draft_id,"revision":self.draft_revision},"preserveError":true}),cx);
        } else {
            self.save_draft(cx);
        }
        cx.notify();
    }

    pub(crate) fn persist_draft(&mut self, cx: &mut Context<Self>) {
        self.persist_draft_with_caret(None, cx);
    }

    fn persist_draft_with_caret(&mut self, caret: Option<usize>, cx: &mut Context<Self>) {
        if self.composer_ready {
            let mut action = json!({
                "type": "editDraft",
                "text": self.draft,
                "draftVersion": {
                    "draftId": self.draft_id,
                    "revision": self.draft_revision.max(1)
                }
            });
            if let Some(caret) = caret
                && let Some(obj) = action.as_object_mut()
            {
                obj.insert("caret".into(), json!(caret));
            }
            self.invoke(action, cx);
        }
    }

    pub(crate) fn save_draft(&mut self, cx: &mut Context<Self>) {
        if !self.composer_ready {
            return;
        }
        self.invoke(json!({"type":"saveDraft","content":self.draft,"draftVersion":{"draftId":self.draft_id,"revision":self.draft_revision}}), cx);
    }

    pub(crate) fn host(&self, action: &str, fields: Value, cx: &mut Context<Self>) {
        let mut message = fields.as_object().cloned().unwrap_or_default();
        message.insert("type".into(), "sessionChatHostAction".into());
        message.insert("action".into(), action.into());
        cx.emit(NativeChatEvent::Host(Value::Object(message)));
    }

    /// Apply everything the runtime thread has drained since the last wake, then ask for one
    /// redraw.
    ///
    /// CDXC:SessionChat 2026-11-10 WHY:
    /// Measured on the user's running app: one chat update usually drew the chat twice. Every revision ships the transcript splice and the full snapshot together, and each part of an applied frame asked for its own redraw: the first drew at once and the second, inside the 50ms spacing below, armed a trailing redraw, so ten updates a second were twenty full redraws. The parts of every output drained in one wake now ask once, through the same spacing, so a burst still ends with its last state drawn and a stream draws as often as before.
    pub(crate) fn pump(&mut self, cx: &mut Context<Self>) {
        let Some(runtime) = &self.runtime else {
            return;
        };
        let outputs = runtime.take_outputs();
        // CDXC:SessionChat 2026-11-26 WHY: nothing is drawn between the frames of one batch, so
        // the quiet lines are compared once, the last snapshot against the one drawn before the
        // batch (`remeasure_changed_quiet_rows`), instead of once per frame. Marking rows for
        // remeasure keeps their heights as hints, so the frames after it read the same scroll
        // position either way.
        let drawn = Arc::clone(&self.snapshot);
        let row_details_before = self.row_details.clone();
        let had_items = !self.items.is_empty();
        let mut changed = false;
        let mut saw_drained = false;
        let mut row_details_updated = false;
        for output in outputs {
            match output {
                ChatRuntimeOutput::Drained(output) => {
                    saw_drained = true;
                    let (frame_changed, details_changed) = self.apply_output(output, cx);
                    changed |= frame_changed;
                    row_details_updated |= details_changed;
                }
                ChatRuntimeOutput::Error(error) => {
                    self.error = Some(error);
                    cx.notify();
                }
            }
        }
        if saw_drained {
            // Whatever the batch carried, the host thread is alive (send_watch.rs); check once
            // against the settled items instead of rescanning on every intermediate frame.
            self.note_send_progress();
        }
        if row_details_updated {
            let subagent_open = self.snapshot["subagent"].is_object();
            self.detail_rows.borrow().remeasure_changed_details(
                &row_details_before,
                &self.row_details,
                &self.list,
                &self.subagent_list,
                subagent_open,
            );
        }
        let immediate = (!had_items && !self.items.is_empty())
            || (!Arc::ptr_eq(&drawn, &self.snapshot)
                && (drawn["optionLabels"] != self.snapshot["optionLabels"]
                    || drawn["optionMenu"] != self.snapshot["optionMenu"]
                    || drawn["suggestions"] != self.snapshot["suggestions"]));
        if Arc::ptr_eq(&drawn, &self.snapshot) {
            drop(drawn);
        } else {
            self.remeasure_changed_quiet_rows(&drawn);
            drop_off_main_thread(drawn, cx);
        }
        if changed {
            if immediate {
                self.notify_if_shown_immediate(cx);
            } else {
                self.notify_if_shown(cx);
            }
        }
    }

    fn notify_if_shown_immediate(&mut self, cx: &mut Context<Self>) {
        if self.option_menu.is_none() && (self.pane_hidden || self.last_render.is_none()) {
            return;
        }
        self.last_notified = Some(web_time::Instant::now());
        cx.notify();
    }

    /// CDXC:SessionChat 2026-09-18 WHY:
    /// Retained chat views stay subscribed while parked, and every state frame (several a second across working sessions) notified, which redraws the whole window for a view nobody sees.
    /// The state is applied either way; only a visible view asks for a redraw, and a parked one paints the latest state when it comes back.
    /// CDXC:SessionChat 2026-09-19 WHY:
    /// A streaming agent produced a runtime output several times a frame, and each one redrew the whole window, which re-lays out every visible transcript row; with a few agents streaming that was most of the UI thread.
    /// Redraws from runtime output are coalesced to one per 50ms; the last output in a burst still paints, only never sooner than that.
    /// CDXC:SessionChat 2026-09-24 WHY:
    /// The model pop-up opened from terminal view belongs to a hidden chat view and repaints only by observing it, so an open pop-up counts as shown; otherwise its tab and search changes reached the runtime while the pop-up kept painting the state it opened with. Supersedes the same rule for the retired full-screen picker.
    /// CDXC:SessionChat 2026-09-28 WHY:
    /// Elapsed time since a draw cannot tell whether a pane is hidden: an idle visible chat stopped painting model results after one second until a hover redrew it. Use the pane's existing visibility state. Claude's first-run cards on a new Windows install stayed blank the same way.
    fn notify_if_shown(&mut self, cx: &mut Context<Self>) {
        const NOTIFY_MIN_INTERVAL: Duration = Duration::from_millis(50);
        if self.option_menu.is_none() && (self.pane_hidden || self.last_render.is_none()) {
            return;
        }
        let now = web_time::Instant::now();
        if let Some(at) = self.last_notified
            && now.duration_since(at) < NOTIFY_MIN_INTERVAL
        {
            if !self.notify_scheduled {
                self.notify_scheduled = true;
                let wait = NOTIFY_MIN_INTERVAL - now.duration_since(at);
                cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(wait).await;
                    let _ = this.update(cx, |this, cx| {
                        this.notify_scheduled = false;
                        this.last_notified = Some(web_time::Instant::now());
                        cx.notify();
                    });
                })
                .detach();
            }
            return;
        }
        self.last_notified = Some(now);
        cx.notify();
    }

    /// Applies one drained frame; returns `(changed, row_details_updated)` so `pump` asks for a
    /// redraw and remeasures changed detail rows at most once per batch.
    fn apply_output(&mut self, output: DrainedFrame, cx: &mut Context<Self>) -> (bool, bool) {
        let DrainedFrame {
            envelope: mut output,
            items_splice,
            subagent_splice,
        } = output;
        let mut changed = false;
        let mut row_details_updated = false;
        if let Some(splice) = items_splice {
            // Measured from the layout before these rows (scroll_bottom.rs).
            self.follow_tail_if_near_end();
            let anchor_key = self.transcript_anchor_key();
            // The host ships only the changed window of transcript items (see transcriptItemsSplice in native-host.ts).
            let (start, end, items_len_before, inserted_len, replaced) = {
                let items = Arc::make_mut(&mut self.items);
                let items_len_before = items.len();
                let start = splice.start.min(items_len_before);
                let end = start
                    .saturating_add(splice.delete_count)
                    .min(items_len_before);
                let inserted_len = splice.items.len();
                let replaced: Vec<_> = items.splice(start..end, splice.items).collect();
                (start, end, items_len_before, inserted_len, replaced)
            };
            let full_replace = start == 0 && end >= items_len_before;
            self.migrate_page_answers_disclosures(&replaced, start, inserted_len, full_replace);
            drop_off_main_thread(replaced, cx);
            self.splice_transcript_keyed(start, end, inserted_len, anchor_key);
            changed = true;
        }
        if let Some(markers) = output
            .as_object_mut()
            .and_then(|output| output.remove("minimap"))
        {
            self.minimap.adopt(&markers);
            changed = true;
        }
        if let Some(splice) = subagent_splice {
            self.apply_subagent_splice(splice);
            changed = true;
        }
        if let Some(details) = output
            .as_object_mut()
            .and_then(|output| output.remove("rowDetails"))
        {
            if self.row_details != details {
                self.row_details = details;
                row_details_updated = true;
                changed = true;
            }
        }
        if let Some(mut snapshot) = output
            .as_object_mut()
            .and_then(|output| output.remove("snapshot"))
        {
            self.retain_launch_welcome(&mut snapshot);
            if !self.staged_pending_actions.is_empty() {
                for key in [
                    "optionLabels",
                    "optionMenus",
                    "modelMenu",
                    "modelMenuContext",
                    "newSessionWelcome",
                ] {
                    if !self.snapshot[key].is_null() {
                        snapshot[key] = self.snapshot[key].clone();
                    }
                }
            }
            if let Some(measured) = self
                .composer_measurements
                .as_ref()
                .and_then(|value| serde_json::from_value(value.clone()).ok())
            {
                snapshot["composerOverflow"] =
                    json!(ghostex_gx_chat_core::composer::layout::fit_composer_controls(&measured));
            }
            let selection_only =
                super::suggestions::only_selection_moved(&self.snapshot, &snapshot);
            let ring_moved = ["enabled", "ring"]
                .iter()
                .any(|key| self.snapshot["sessionDetails"][key] != snapshot["sessionDetails"][key]);
            let before = std::mem::replace(&mut self.snapshot, Arc::new(snapshot));
            self.note_held_send(&before);
            self.remeasure_on_look_change(&before);
            // The quiet lines are compared once per batch, in `pump`.
            self.adopt_board_focus(&before, cx);
            self.reconcile_optimistic_toggles(&before);
            self.prune_kept_replies(&before, cx);
            self.sync_dock_ask_modal(cx);
            self.sync_inbox_catch_up(cx);
            self.sync_inbox_undo_toast(&before, cx);
            self.sync_chat_extension_undo_toast(cx);
            self.sync_announcement();
            drop_off_main_thread(before, cx);
            if ring_moved {
                cx.emit(NativeChatEvent::SessionDetailsRing);
            }
            if selection_only {
                self.repaint_suggestions(cx);
            } else {
                if self.snapshot["suggestions"].is_null() {
                    self.suggestions.clear_hover();
                }
                self.adopt_status_line_reservation();
                self.open_pending_model_menu(cx);
                self.open_pending_branch_picker(cx);
                self.sync_context_editor_window(cx);
                self.sync_save_markdown_window(cx);
                self.sync_rewind_window(cx);
                self.sync_suggestion_window(cx);
                self.load_earlier_if_near_top(cx);
                changed = true;
            }
        }
        for request in output["requests"].as_array().into_iter().flatten() {
            match request["kind"].as_str() {
                Some("rpc") => self.rpc(request.clone(), cx),
                Some("broker") => cx.emit(NativeChatEvent::Broker(request.clone())),
                Some("composerClearExpected") => {
                    if request["params"]["text"].as_str() == Some(self.draft.as_str()) { self.replace_draft("",false,false,cx); }
                }
                Some("returnedPrompt") => self.invoke(json!({"type":"applyReturned","text":request["params"]["text"],"current":self.draft}),cx),
                Some("composerInit") => {
                    let live_input = self
                        .input
                        .as_ref()
                        .map(|input| input.read(cx).value().to_string());
                    let local_draft = live_input
                        .as_deref()
                        .filter(|value| !value.is_empty())
                        .map(str::to_owned)
                        .or_else(|| {
                            (self.draft_revision > 0 && !self.draft.is_empty())
                                .then(|| self.draft.clone())
                        });
                    let entry = &request["params"]["entry"];
                    self.config.client_id = request["params"]["clientId"].as_str().unwrap_or_default().to_string();
                    self.draft_id = entry["version"]["draftId"].as_str().unwrap_or_default().to_string();
                    self.draft_revision = entry["version"]["revision"].as_u64().unwrap_or(1);
                    let restored = if entry["parked"] == true || entry["submitted"] == true { String::new() } else { entry["text"].as_str().unwrap_or_default().to_string() };
                    // Text that went in before the chat box was ready (typed keys or a review
                    // comment pill) joins the restored draft the way a later one would.
                    let draft = match &local_draft {
                        Some(local) => ghostex_gx_chat_core::composer::review_comments::append_to_draft(&restored, local),
                        None => restored,
                    };
                    let current_text = live_input.as_deref().unwrap_or(self.draft.as_str());
                    self.input_needs_sync = current_text != draft.as_str();
                    self.draft = draft;
                    self.composer_ready = true;
                    self.composer_measurements = None;
                    if local_draft.is_some() {
                        self.draft_revision += 1;
                        self.persist_draft(cx);
                        self.save_draft(cx);
                    }
                    self.host("composerReady", json!({}), cx);
                    // The stash badge and the session-note dot need their first read (native-composer-chrome.ts).
                    self.invoke(json!({"type":"refreshComposerChrome","sessionId":self.config.session_id}), cx);
                    for action in std::mem::take(&mut self.staged_pending_actions) {
                        self.invoke(action, cx);
                    }
                    cx.emit(NativeChatEvent::DraftState(self.draft.is_empty()));
                    cx.notify();
                }
                Some("draftSubmitted") => {
                    self.pending_send = false;
                    if request["method"] == "handoff" && request["params"]["version"]["draftId"].as_str() == Some(&self.draft_id) && request["params"]["version"]["revision"].as_u64() == Some(self.draft_revision) {
                        self.draft.clear();
                        self.draft_id = request["params"]["nextVersion"]["draftId"].as_str().unwrap_or_default().to_string();
                        self.draft_revision = 1;
                        self.input_needs_sync = true;
                        self.focus_requested = true;
                        cx.emit(NativeChatEvent::DraftState(true));
                    }
                    cx.notify();
                }
                Some("submissionFailed") => {
                    self.pending_send = false;
                    self.invoke(json!({"type":"restoreSubmission","text":request["params"]["text"],"current":self.draft}),cx);
                }
                Some("draftReceived") => {
                    if request["params"]["previous"].as_str() == Some(self.draft.as_str()) {
                        self.draft = request["params"]["content"].as_str().unwrap_or_default().to_owned();
                        self.draft_id = request["params"]["version"]["draftId"].as_str().unwrap_or_default().to_owned();
                        self.draft_revision = request["params"]["version"]["revision"].as_u64().unwrap_or(1);
                        self.input_needs_sync = true;
                        self.focus_requested = true;
                        cx.emit(NativeChatEvent::DraftState(self.draft.is_empty()));
                    }
                    cx.notify();
                }
                Some("attachmentReferences") => {
                    let selection = self.input.as_ref().map(|input|input.read(cx).selected_range()).unwrap_or(self.draft.len()..self.draft.len());
                    let start = super::byte_offset_to_utf16_clamped(&self.draft, selection.start);
                    let end = super::byte_offset_to_utf16_clamped(&self.draft, selection.end);
                    self.invoke(json!({"type":"insertAttachments","paths":request["params"]["paths"],"text":self.draft,"start":start,"end":end}), cx);
                }
                Some("markdownSaved") => {
                    let path = request["params"]["path"].as_str().unwrap_or_default().to_string();
                    crate::app::helpers::gpui_copy_to_clipboard(gpui::ClipboardItem::new_string(path.clone()), cx);
                    if let Some(main) = self.main_window {
                        cx.defer(move |cx| {
                            let _ = main.update(cx, |_, window, cx| {
                                use gpui_component::WindowExt as _;
                                window.push_notification(gpui_component::notification::Notification::success(format!("Saved to Markdown\n{path} was copied to the clipboard.")), cx);
                            });
                        });
                    }
                }
                // The page card's picture (`page_card.rs`), which the view keeps for itself.
                Some("host") if request["method"] == "pageThumbnail" => self.receive_page_thumbnail(&request["params"], cx),
                // A work item Reply that did not go opens again with its words (reply_popover.rs).
                Some("host") if request["method"] == "workReplyFailed" => self.reopen_failed_reply(&request["params"], cx),
                // The offline-computer card's check and Retry name the chat's machine for the app
                // (remote_conn/chat_computers.rs).
                Some("host") if matches!(request["method"].as_str(), Some("checkComputer" | "reconnectComputer")) => {
                    self.host(request["method"].as_str().unwrap_or_default(), json!({"machineId": self.config.machine_id}), cx)
                }
                Some("host") => self.host(request["method"].as_str().unwrap_or_default(), request["params"].clone(), cx),
                Some("chatImage") => self.receive_chat_image(request, cx),
                // The two arms the Rust brain's `Effect::Copy` and `Effect::Toast` ride in. The
                // TypeScript brain the web build still runs pushes neither (a clipboard write only
                // ever reaches the view inside `markdownSaved`).
                Some("copy") => {
                    if let Some(text) = request["params"]["text"].as_str() {
                        crate::app::helpers::gpui_copy_to_clipboard(gpui::ClipboardItem::new_string(text.to_string()), cx);
                    }
                }
                // CDXC:SessionChat 2026-10-17 WHY: The chat's own notices (a Q-tag or Files and links jump that cannot reach its message, a coordinator thread that will not open) went to the window's gpui-component notification layer, which the desktop never shows over its panes, so they vanished. They go out as the raw `{type: "toast"}` app message, which the desktop (`session_chat/host_actions.rs`) and the web build (`chat_host.rs`) both draw in the app's toast window, like dictation's failure toast.
                Some("toast") => {
                    let message = request["params"]["message"].as_str().unwrap_or_default().to_string();
                    if !message.is_empty() {
                        let level = match request["params"]["level"].as_str() {
                            Some(level @ ("error" | "warning" | "success")) => level,
                            _ => "info",
                        };
                        let (title, description) = ghostex_gx_chat_core::session::error_card::toast_title_and_detail(&message);
                        cx.emit(NativeChatEvent::Host(json!({"type": "toast", "level": level, "title": title, "description": description})));
                    }
                }
                Some("dictationInserted") => self.dictation_inserted(&request["params"], cx),
                Some("actionError") => { cx.notify(); }
                Some("composer") => {
                    self.paste_tiles.inserted();
                    let content = request["params"]["content"].as_str().unwrap_or_default();
                    let caret_utf16 = request["params"]["caret"]
                        .as_u64()
                        .map(|caret| caret as usize);
                    self.replace_draft(
                        content,
                        request["method"] == "history",
                        request["params"]["preserveError"] == true,
                        cx,
                    );
                    self.input_caret = caret_utf16;
                    self.suggestion_selection = Some((
                        self.draft.clone(),
                        caret_utf16.unwrap_or_else(|| self.draft.encode_utf16().count()),
                    ));
                    let picked = std::mem::take(&mut self.pending_suggestion_pick);
                    if let Some(mode) = self.send_after_suggestion_pick.take()
                        && picked
                    {
                        let target = self
                            .maximized_window
                            .map(|window| window.into())
                            .or(self.main_window);
                        if let Some(target) = target {
                            let chat = cx.entity();
                            cx.defer(move |cx| {
                                let _ = target.update(cx, |_, window, cx| {
                                    chat.update(cx, |chat, cx| {
                                        if (chat.input.is_none() || chat.input_needs_sync)
                                            && chat.maximized_window.is_none()
                                        {
                                            chat.ensure_input(window, cx);
                                        }
                                        chat.submit(mode, window, cx);
                                    });
                                });
                            });
                        }
                    }
                }
                _ => {}
            }
        }
        if self.pending_suggestion_pick
            && (self.snapshot["suggestions"].is_null()
                || self.snapshot["suggestions"]["rows"]
                    .as_array()
                    .is_some_and(Vec::is_empty))
        {
            self.pending_suggestion_pick = false;
            self.send_after_suggestion_pick = None;
        }
        (changed, row_details_updated)
    }

    fn rpc(&mut self, request: Value, cx: &mut Context<Self>) {
        let config = self.config.clone();
        let Some(method) = request["method"].as_str() else {
            return;
        };
        if method == "readNativeComposer" {
            if let Some(runtime) = &self.runtime {
                runtime.call(
                    "resolve",
                    vec![
                        request["id"].clone(),
                        self.draft.clone().into(),
                        Value::Null,
                    ],
                );
            }
            return;
        }
        let endpoint = format!("/api/{method}");
        // A message held for a computer that is offline lives on THIS computer's gxserver
        // (server/src/connected_computers/held_sends.rs), never on the session's own.
        let held_send = matches!(
            method,
            "holdSessionChatSend" | "listHeldSessionChatSends" | "cancelHeldSessionChatSend"
        );
        let diagnostic_method = method.to_owned();
        let import_attachments = method == "importNativeAttachments";
        let mut params = request["params"].as_object().cloned().unwrap_or_default();
        let diagnostic_session = format!("{}:{}", config.project_id, config.session_id);
        params.insert("projectId".into(), config.project_id.into());
        params.insert("sessionId".into(), config.session_id.into());
        let params = Value::Object(params);
        let id = request["id"].clone();
        // A message's own call to gxserver: when it left after Enter and how long it took go in
        // the send log (send_watch.rs).
        let delivery_call = matches!(method, "sendSessionChatMessage" | "queueSessionChatPrompt")
            .then(|| (self.since_last_send_ms(), web_time::Instant::now()));
        let task = cx.background_executor().spawn(async move {
            if import_attachments {
                return super::attachments::import_paths(&config.remote, &params)
                    .map_err(|message| json!({"message":message,"endpoint":endpoint}));
            }
            // A session on a Cloud Box reaches the box's own gxserver; a send wakes a stopped box
            // first and nothing else does (gx_store/cloud_boxes.rs, Q1013).
            let delivers_message = matches!(
                endpoint.as_str(),
                "/api/sendSessionChatMessage"
                    | "/api/queueSessionChatPrompt"
                    | "/api/sendSessionChatQueuedPrompt"
                    | "/api/answerSessionChatPrompt"
            );
            let remote = if held_send {
                None
            } else {
                match crate::app::gx_store::cloud_box_send_target(
                    &config.machine_id,
                    delivers_message,
                )
                .await
                {
                    Ok(Some(target)) => Some(target),
                    Ok(None) => config.remote,
                    Err(refusal) => {
                        return Err(
                            json!({"code":refusal.code,"message":refusal.message,"endpoint":endpoint}),
                        );
                    }
                }
            };
            super::rpc::request(remote, &endpoint, &params).await
        });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                let (value, error) = match result {
                    Ok(value) => (value, Value::Null),
                    Err(error) => (Value::Null, error),
                };
                // A pasted file's import answered: an answer goes on to the chat box as references
                // (`attachmentReferences`, then the core's `insertAttachments`), a refusal does not.
                if import_attachments {
                    this.paste_tiles.finished(None, error.is_null());
                    cx.notify();
                }
                crate::support_logs::append_for_scenario(
                    crate::support_logs::GpuiSupportLog::SessionChat,
                    "gpui.sessionChat.viewState",
                    "sessionChat.nativeRpcResult",
                    // The session and the refusal's own sentence let a failed send be matched
                    // to its terminal capture in gxserver's session-chat-send-failures.jsonl.
                    json!({
                        "method": diagnostic_method,
                        "requestId": id,
                        "sessionKey": diagnostic_session,
                        "succeeded": error.is_null(),
                        "errorCode": error["code"],
                        "errorMessage": error["message"],
                    }),
                );
                if let Some((after_enter_ms, started)) = delivery_call {
                    this.log_send_call(&diagnostic_method, after_enter_ms, started, &error);
                }
                if let Some(runtime) = &this.runtime {
                    runtime.call("resolve", vec![id, value, error]);
                }
                let _ = cx;
            });
        })
        .detach();
    }

    /// Migrates `answers-card:<id>:<occ>:<pageId>:<by>` disclosure state (`expanded`/`collapsed`)
    /// per card when pending or startup `pageAnswers` rows settle onto real transcript rows
    /// (including merges where multiple pending rows combine into one transcript row), while
    /// ignoring cancelled (`removeQueue`) rows and pre-existing historical rows.
    pub(crate) fn migrate_page_answers_disclosures(
        &mut self,
        replaced: &[TranscriptItem],
        inserted_start: usize,
        inserted_len: usize,
        full_replace: bool,
    ) {
        if full_replace {
            self.recent_real_answer_rows.clear();
            self.claimed_answer_card_prefixes.clear();
        }
        if (replaced.is_empty() && inserted_len == 0)
            || (self.expanded.is_empty()
                && self.collapsed.is_empty()
                && self.retired_answer_cards.is_empty()
                && self.cancelled_answer_prompt_ids.is_empty())
        {
            if self.expanded.is_empty()
                && self.collapsed.is_empty()
                && self.retired_answer_cards.is_empty()
            {
                self.recent_real_answer_rows.clear();
                self.claimed_answer_card_prefixes.clear();
            }
            return;
        }
        let inserted_end = inserted_start
            .saturating_add(inserted_len)
            .min(self.items.len());
        let inserted_cards: Vec<AnswerCardSignature> = self.items[inserted_start..inserted_end]
            .iter()
            .flat_map(item_answer_cards)
            .collect();
        let inserted_ids: HashSet<&str> = inserted_cards
            .iter()
            .map(|card| card.row_id.as_str())
            .collect();

        let mut cancelled_row_ids: HashSet<String> = HashSet::new();
        for (old_id, prompt_id) in replaced.iter().flat_map(item_answer_row_prompts) {
            if !is_pending_page_answers_id(&old_id) || inserted_ids.contains(old_id.as_str()) {
                continue;
            }
            let prefix = format!("answers-card:{old_id}:");
            let cancelled = prompt_id
                .as_deref()
                .is_some_and(|id| self.cancelled_answer_prompt_ids.remove(id));
            if cancelled {
                cancelled_row_ids.insert(old_id);
                self.expanded.retain(|key| !key.starts_with(&prefix));
                self.collapsed.retain(|key| !key.starts_with(&prefix));
            }
        }

        if self.expanded.is_empty()
            && self.collapsed.is_empty()
            && self.retired_answer_cards.is_empty()
        {
            self.recent_real_answer_rows.clear();
            self.claimed_answer_card_prefixes.clear();
            return;
        }

        let replaced_cards: Vec<AnswerCardSignature> =
            replaced.iter().flat_map(item_answer_cards).collect();
        let replaced_real_ids: HashSet<&str> = replaced_cards
            .iter()
            .filter(|card| !is_pending_page_answers_id(&card.row_id))
            .map(|card| card.row_id.as_str())
            .collect();
        for card in &replaced_cards {
            if !is_pending_page_answers_id(&card.row_id)
                || inserted_ids.contains(card.row_id.as_str())
                || cancelled_row_ids.contains(&card.row_id)
            {
                continue;
            }
            let card_prefix = card.disclosure_prefix();
            let expanded_suffixes = drain_card_disclosures(&mut self.expanded, &card_prefix);
            let collapsed_suffixes = drain_card_disclosures(&mut self.collapsed, &card_prefix);
            // Retain even untouched retired pending cards while any pending answer disclosure
            // or retired card is active so merged rows preserve per-occurrence card order.
            self.retired_answer_cards.push_back(RetiredAnswerCard {
                page_id: card.page_id.clone(),
                by: card.by.clone(),
                summary: card.summary.clone(),
                rows: card.rows.clone(),
                expanded_suffixes,
                collapsed_suffixes,
            });
            while self.retired_answer_cards.len() > 16 {
                self.retired_answer_cards.pop_front();
            }
        }

        let has_pending_disclosure = self.has_pending_answer_disclosure();
        if has_pending_disclosure || !self.retired_answer_cards.is_empty() {
            for card in &inserted_cards {
                if !is_pending_page_answers_id(&card.row_id)
                    && !replaced_real_ids.contains(card.row_id.as_str())
                    && !self.recent_real_answer_rows.contains(&card.row_id)
                {
                    self.recent_real_answer_rows.push_back(card.row_id.clone());
                    while self.recent_real_answer_rows.len() > 16 {
                        self.recent_real_answer_rows.pop_front();
                    }
                }
            }
        } else {
            self.recent_real_answer_rows.clear();
            self.claimed_answer_card_prefixes.clear();
        }

        if !self.retired_answer_cards.is_empty() {
            for card in &inserted_cards {
                if !is_pending_page_answers_id(&card.row_id)
                    && !replaced_real_ids.contains(card.row_id.as_str())
                {
                    self.migrate_retired_answer_card(card);
                    if self.retired_answer_cards.is_empty() {
                        break;
                    }
                }
            }
            if !self.retired_answer_cards.is_empty() && !self.recent_real_answer_rows.is_empty() {
                let candidate_ids: HashSet<String> =
                    self.recent_real_answer_rows.iter().cloned().collect();
                let recent_cards: Vec<AnswerCardSignature> = self
                    .items
                    .iter()
                    .rev()
                    .flat_map(item_answer_cards)
                    .filter(|card| {
                        let prefix = card.disclosure_prefix();
                        !is_pending_page_answers_id(&card.row_id)
                            && (!inserted_ids.contains(card.row_id.as_str())
                                || replaced_real_ids.contains(card.row_id.as_str()))
                            && candidate_ids.contains(&card.row_id)
                            && !self.claimed_answer_card_prefixes.contains(&prefix)
                            && !self.has_answer_card_prefix_disclosure(&prefix)
                    })
                    .collect();
                for card in &recent_cards {
                    self.migrate_retired_answer_card(card);
                    if self.retired_answer_cards.is_empty() {
                        break;
                    }
                }
            }
        }
        if !self.has_pending_answer_disclosure() {
            if self
                .retired_answer_cards
                .iter()
                .all(|card| card.expanded_suffixes.is_empty() && card.collapsed_suffixes.is_empty())
            {
                self.retired_answer_cards.clear();
            }
            if self.retired_answer_cards.is_empty() {
                self.recent_real_answer_rows.clear();
                self.claimed_answer_card_prefixes.clear();
            }
        }
    }

    fn migrate_retired_answer_card(&mut self, card: &AnswerCardSignature) {
        let target_prefix = card.disclosure_prefix();
        if self.claimed_answer_card_prefixes.contains(&target_prefix) {
            return;
        }
        let Some(pos) = self.retired_answer_cards.iter().position(|retired| {
            retired.page_id == card.page_id
                && retired.by == card.by
                && retired.summary == card.summary
                && retired.rows == card.rows
        }) else {
            return;
        };
        let Some(retired) = self.retired_answer_cards.remove(pos) else {
            return;
        };
        self.claimed_answer_card_prefixes
            .insert(target_prefix.clone());
        for suffix in retired.expanded_suffixes {
            self.expanded.insert(format!("{target_prefix}{suffix}"));
        }
        for suffix in retired.collapsed_suffixes {
            self.collapsed.insert(format!("{target_prefix}{suffix}"));
        }
    }

    fn has_pending_answer_disclosure(&self) -> bool {
        let matches_pending = |key: &String| {
            key.strip_prefix("answers-card:")
                .and_then(|rest| rest.split(':').next())
                .is_some_and(|first| {
                    matches!(first, "pending" | "startup" | "form" | "launch-pending")
                })
        };
        self.expanded.iter().any(matches_pending) || self.collapsed.iter().any(matches_pending)
    }

    fn has_answer_card_prefix_disclosure(&self, card_prefix: &str) -> bool {
        let sub_prefix = format!("{card_prefix}:");
        self.expanded
            .iter()
            .any(|key| key == card_prefix || key.starts_with(&sub_prefix))
            || self
                .collapsed
                .iter()
                .any(|key| key == card_prefix || key.starts_with(&sub_prefix))
    }
}

#[derive(Clone, Debug)]
pub(super) struct RetiredAnswerCard {
    page_id: String,
    by: String,
    summary: String,
    rows: Value,
    expanded_suffixes: Vec<String>,
    collapsed_suffixes: Vec<String>,
}

#[derive(Clone, Debug)]
struct AnswerCardSignature {
    row_id: String,
    occurrence: usize,
    page_id: String,
    by: String,
    summary: String,
    rows: Value,
}

impl AnswerCardSignature {
    fn disclosure_prefix(&self) -> String {
        format!(
            "answers-card:{}:{}:{}:{}",
            self.row_id, self.occurrence, self.page_id, self.by
        )
    }
}

fn drain_card_disclosures(keys: &mut FoldKeys, card_prefix: &str) -> Vec<String> {
    let sub_prefix = format!("{card_prefix}:");
    let matched: Vec<String> = keys
        .iter()
        .filter(|key| key.as_str() == card_prefix || key.starts_with(&sub_prefix))
        .cloned()
        .collect();
    let mut suffixes = Vec::with_capacity(matched.len());
    for key in matched {
        keys.remove(&key);
        if key.len() >= card_prefix.len() {
            suffixes.push(key[card_prefix.len()..].to_string());
        }
    }
    suffixes
}

fn item_candidate_rows(item: &TranscriptItem) -> Vec<&Value> {
    match item {
        TranscriptItem::Message { message } => vec![message.as_ref()],
        TranscriptItem::Summary { user, .. } => vec![user.as_ref()],
        TranscriptItem::Unknown(row) => vec![row],
        _ => Vec::new(),
    }
}

fn item_answer_row_prompts(item: &TranscriptItem) -> Vec<(String, Option<String>)> {
    item_candidate_rows(item)
        .into_iter()
        .filter(|row| row["role"] == "user" && row["pageAnswers"].is_object())
        .filter_map(|row| {
            let id = row["id"].as_str()?.to_string();
            let prompt_id = row["startupDelivery"]["promptId"]
                .as_str()
                .map(str::to_string)
                .or_else(|| id.strip_prefix("pending:startup:").map(str::to_string));
            Some((id, prompt_id))
        })
        .collect()
}

fn item_answer_cards(item: &TranscriptItem) -> Vec<AnswerCardSignature> {
    item_candidate_rows(item)
        .into_iter()
        .flat_map(page_answers_card_signatures)
        .collect()
}

fn is_pending_page_answers_id(id: &str) -> bool {
    id.starts_with("pending:")
        || id.starts_with("startup:")
        || id.starts_with("form:")
        || id.starts_with("launch-pending:")
}

fn page_answers_card_signatures(row: &Value) -> Vec<AnswerCardSignature> {
    if row["role"] != "user" || !row["pageAnswers"].is_object() {
        return Vec::new();
    }
    let Some(row_id) = row["id"].as_str() else {
        return Vec::new();
    };
    let extra = row["extraPageAnswers"].as_array();
    std::iter::once(&row["pageAnswers"])
        .chain(extra.into_iter().flatten())
        .filter(|card| card.is_object())
        .enumerate()
        .map(|(occurrence, card)| AnswerCardSignature {
            row_id: row_id.to_string(),
            occurrence,
            page_id: card["pageId"].as_str().unwrap_or_default().to_string(),
            by: card["by"].as_str().unwrap_or_default().to_string(),
            summary: card["summary"].as_str().unwrap_or_default().to_string(),
            rows: card["rows"].clone(),
        })
        .collect()
}

/// Frees `value` on a background thread.
///
/// CDXC:SessionChat 2026-11-10 WHY:
/// Measured on the user's running app: nearly all of `apply_output`'s main-thread time was freeing the snapshot each update replaced (a whole chat's state as JSON) and the transcript rows a splice took out. Nothing reads them after the update, so the drop runs off the main thread.
fn drop_off_main_thread<T: Send + 'static>(value: T, cx: &mut Context<NativeChatView>) {
    cx.background_spawn(async move { drop(value) }).detach();
}
