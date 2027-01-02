//! Settings > Agents (its CLIs and session resume hooks), Settings > Coordinators, Settings > Autopilot, Settings > Permissions, Settings > Secrets (read only), Settings > Integrations, Settings > Accounts, Settings > Dictation, Settings > Voice Agent and Settings > Extensions with a remote machine
//! picked: their gxserver calls go to that machine's gxserver through its tunnel instead of this
//! computer's.
//!
//! CDXC:RemoteMachines 2026-10-26 WHY:
//! The pages call the same endpoints for every machine (`/api/agentCliMaintenance`, `/api/managedTools`, `/api/machineIntegrations`, the agent hook calls), so a machine runs its own installer code and the desktop composes no commands for it. Only those paths cross, with only the keys each one reads, so a Settings page cannot reach any other remote endpoint; an older gxserver that does not know a path (404) is named as the machine that needs updating instead of failing quietly.
//! SEE-ALSO: server/src/machine_integrations.rs, apps/desktop/src/app/window/settings_modal/tabs/machine_picker.rs.
use std::time::Duration;

use serde_json::{Map, Value};

use crate::app::helpers::board_gxserver::typed_operations::*;
use crate::app::helpers::os_cli::process_and_constants::*;
use crate::app::helpers::project::status_indicator::*;
use crate::app::helpers::remote::ide_open::*;
use crate::app::helpers::remote::tunnel_and_auth::*;
use crate::app::window::settings_modal::model::GxserverRpcReply;
use crate::prelude::*;
use crate::{GhostexGpuiApp, shared_settings};

/// The keys each remote Settings path may carry, all text but the switches (`fresh`,
/// `includeDesktopControl`, `addParts`, `includeRemovable`).
fn allowed_keys(path: &str) -> Option<&'static [&'static str]> {
    Some(match path {
        "/api/executorSetup" => &["action", "serverId"],
        "/api/agentCliMaintenance" => &["action", "agentId", "operation", "methodId"],
        "/api/managedTools" => &[
            "action",
            "tool",
            "operation",
            "fresh",
            "includeDesktopControl",
            "addParts",
            "includeRemovable",
        ],
        "/api/machineIntegrations" => &["action", "skillName"],
        // Settings › Extensions with a remote machine picked: that computer's own switches (Main
        // Hub, GBots, CLIProxyAPI); its gxserver lets only the owner's apps flip them
        // (server/src/machine_extensions.rs).
        "/api/machineExtensions" => &["action", "id", "on"],
        // Settings › Accounts' Set up a hub with that machine picked (tabs/accounts/hub_setup.rs):
        // that computer sets up or takes over its own CLIProxyAPI hub
        // (server/src/accounts/hub/setup/), which only the owner's apps may ask for.
        "/api/cliproxyHubSetup" => &["action", "label", "listen", "connectHere"],
        // The Memory group in Settings › Agents with that machine picked (tabs/agents/memory.rs):
        // that computer's Claude and Codex memory settings (server/src/agent_memory.rs).
        "/api/agentMemory" => &["action", "agent", "on"],
        // The Session resume hooks card with that machine picked (tabs/agents/remote_hooks.rs).
        "/api/readAgentHookStatus" | "/api/installAgentHooks" | "/api/uninstallAgentHooks" => {
            &["agentIds"]
        }
        // Fetch latest models in a model picker with that machine picked (fields/model_picker.rs):
        // that computer reads the agent's list from its own CLI (server/src/agent_model_catalog.rs).
        "/api/refreshAgentModelLineup" => &["agent"],
        // Settings › Secrets with another computer picked: its 1Password accounts' names and
        // whether each is signed in, never a value (server/src/secret_providers/api.rs). Adding,
        // removing and checking stay on that computer.
        "/api/readSecretProviders" => &[],
        // A Settings model picker opened for another computer: that computer reads its own agent's
        // list again (server/src/agent_model_reads.rs).
        "/api/agentModelPickerOpened" => &["agent", "wait"],
        // Settings › Permissions with another computer picked (server/src/server/machine_settings.rs):
        // a patch of its Permissions keys, which that gxserver checks as every API write.
        "/api/machineSettings" => &["op", "patch"],
        // Settings › Dictation with a remote machine picked: that computer's Dictate engine, old
        // models and clean-up (server/src/voice_agent/speech/http.rs). Keys never cross.
        "/api/readDictateSettings" | "/api/deleteOldSpeechModels" => &[],
        "/api/setDictateSettings" => &["patch"],
        // Settings › Voice Agent or Dictation with a remote machine picked: that computer's voice
        // agent settings, its key (pasted once, sealed there; GitHub #1740) and its memory.
        "/api/readVoiceAgent" | "/api/forgetVoiceAgentMemory" => &[],
        "/api/setVoiceAgentKey" => &["provider", "apiKey", "chatgptSignIn"],
        "/api/setVoiceAgentSettings" => &[
            "selectedProvider",
            "provider",
            "voice",
            "speed",
            "callMode",
            "waitForReply",
            "language",
            "turnWordsLanguage",
            "turnWords",
            "readOut",
        ],
        // Settings › Accounts with a remote machine picked: that computer's saved accounts, their
        // sign-ins and settings (tabs/accounts/client.rs). Of the usage-only sign-ins only
        // Antigravity's crosses ([`crosses_for_antigravity_only`]).
        "/api/agentAccounts" => &[
            "operation",
            "owner",
            "provider",
            "id",
            "accountId",
            "hubId",
            "url",
            "clientKey",
            "managementKey",
            "label",
            "clearManagementKey",
            "localCallback",
            "state",
            "selector",
            "email",
            "jobId",
            "input",
            "choice",
            "firstId",
            "secondId",
            "name",
            "color",
            "indicator",
            "action",
            "shown",
            "enabled",
            "eligible",
            "shareHistory",
            "refresh",
            "cachedOnly",
            "fresh",
            "stopCodex",
            "fromAnotherDevice",
            "codexBrowser",
            "policy",
            "sleepSessions",
            "workspaceId",
            "newWorkspace",
            "keepApart",
            "sleepChats",
            "token",
            "madeOn",
            "boxes",
            "serverId",
            "allowed",
            "now",
        ],
        // The code Google's page shows at the end of Antigravity's sign-in on that computer
        // (tabs/accounts/add_wizard.rs); its gxserver takes it only for the sign-in it is for.
        "/api/agentSignInCode" => &["agentId", "signInId", "code"],
        _ => return None,
    })
}

/// The Accounts operations that cross to a remote machine (tabs/accounts/client.rs).
const REMOTE_ACCOUNT_OPERATIONS: &[&str] = &[
    "list",
    "setupStart",
    "setupStatus",
    "setupInput",
    "setupCancel",
    "setupAcknowledge",
    "update",
    "setEnabled",
    "setTitlebar",
    "register",
    "swapSlots",
    "setWorkspace",
    "setKeepApart",
    "remove",
    "defaults",
    "defaultAccount",
    "helperStatus",
    "helperAction",
    "hubAdd",
    "hubUpdate",
    "hubRemove",
    "hubAccountSidebar",
    "hubOAuthStart",
    "hubOAuthStatus",
    "hubOAuthCallback",
    "hubOAuthCancel",
    "hubAccountRemove",
    "hubAccountSetEnabled",
    "hubAccountResetCooldown",
    "hubSetSessionAffinity",
    // A Claude account's one-year sign-in. Not `longTokenMake` or the wizard's operations: Claude's
    // approval page would open in that computer's browser.
    "longTokens",
    "longTokenPaste",
    "longTokenCancel",
    "longTokenComputer",
    "longTokenNightCover",
    "longTokenEnd",
    // Add account's Antigravity step (tabs/accounts/add_wizard.rs): the Antigravity CLI's own
    // sign-in there, then the read of its usage that saves the account. Not the operations of
    // Switch Google account, which stays on the computer itself.
    "cliLoginStatus",
    "cliLoginStart",
    "cliLoginCancel",
    "usageSignInStart",
    "usageSignInStatus",
    "usageSignInCancel",
    "usageSignInAcknowledge",
];

/// The operations of [`REMOTE_ACCOUNT_OPERATIONS`] that name their agent and cross only for
/// Antigravity: Grok Build's and Copilot's sign-ins would open that computer's browser, and
/// Cursor's reads its browser profiles.
fn crosses_for_antigravity_only(operation: &str) -> bool {
    operation.starts_with("cliLogin") || operation == "usageSignInStart"
}

/// The Accounts switches that cross as booleans.
const ACCOUNT_SWITCHES: &[&str] = &[
    "shown",
    "enabled",
    "eligible",
    "shareHistory",
    "refresh",
    "cachedOnly",
    "fresh",
    "stopCodex",
    "fromAnotherDevice",
    "codexBrowser",
    "clearManagementKey",
    "localCallback",
    "allowed",
    "boxes",
    "now",
    "keepApart",
    "sleepChats",
];

/// Settings › Coordinators with another computer picked (tabs/coordinators.rs): that computer's
/// coordinator setup (server/src/coordinators/settings.rs) and its Thread models pickers
/// (server/src/server/coordinator_work_menu.rs). `flowPage` stays local: it writes a file there.
fn coordinator_remote_params(path: &str, params: &Map<String, Value>) -> Option<Value> {
    let keys: &[&str] = match path {
        "/api/readCoordinatorSettings" => &[],
        // Copy from <main> (server/src/coordinators/copy_from.rs): the other computer's copyable
        // setup rides in `source`, bounded by the overall size check.
        "/api/copyCoordinatorSettings" => &["op", "source"],
        "/api/setCoordinatorSettings" => &["work", "lowUsage", "otherAgent", "computer"],
        "/api/coordinatorWorkMenu" => &[
            "op",
            "kind",
            "tab",
            "query",
            "legacyOpen",
            "favorites",
            "key",
            "effort",
            "trait",
        ],
        _ => return None,
    };
    let short = |value: &Value| {
        value
            .as_str()
            .is_some_and(|text| text.chars().count() <= 200)
    };
    let small_object = |value: &Value| {
        value.as_object().is_some_and(|object| {
            object.len() <= 8 && object.values().all(|v| short(v) || v.is_boolean())
        })
    };
    let mut shaped = Map::new();
    for (key, value) in params {
        if !keys.contains(&key.as_str()) {
            continue;
        }
        let allowed = match key.as_str() {
            "work" | "computer" | "trait" => small_object(value),
            "source" => value.is_object(),
            "legacyOpen" => value.is_boolean(),
            "tab" => value.is_null() || short(value),
            "favorites" => value
                .as_array()
                .is_some_and(|items| items.len() <= 200 && items.iter().all(short)),
            _ => short(value),
        };
        if !allowed {
            return None;
        }
        shaped.insert(key.clone(), value.clone());
    }
    Some(Value::Object(shaped))
}

/// Settings › Autopilot with another computer picked (tabs/autopilot.rs): that computer's
/// Autopilot (server/src/server/autopilot_http.rs). Only the page's own operations cross; `decide`
/// and the approval card's operations stay on the computer that shows the card.
fn autopilot_remote_params(params: &Map<String, Value>) -> Option<Value> {
    const OPS: &[&str] = &[
        "read",
        "set",
        "setProject",
        "setSession",
        "supervisorMenu",
        "supervisorPick",
    ];
    if !params
        .get("op")
        .and_then(Value::as_str)
        .is_some_and(|op| OPS.contains(&op))
    {
        return None;
    }
    let short = |value: &Value| {
        value
            .as_str()
            .is_some_and(|text| text.chars().count() <= 200)
    };
    let mut shaped = Map::new();
    for (key, value) in params {
        let allowed = match key.as_str() {
            "op" | "projectId" | "sessionId" | "slot" | "query" | "key" | "effort" => short(value),
            "tab" => value.is_null() || short(value),
            "limit" => value.is_number(),
            "on" | "legacyOpen" | "automatic" => value.is_boolean(),
            "patch" | "trait" => value.is_object(),
            "favorites" => value
                .as_array()
                .is_some_and(|items| items.len() <= 200 && items.iter().all(short)),
            _ => continue,
        };
        if !allowed {
            return None;
        }
        shaped.insert(key.clone(), value.clone());
    }
    Some(Value::Object(shaped))
}

/// The params as they cross to the machine, or `None` when the path or a value is not allowed.
pub(crate) fn settings_remote_params(path: &str, params: &Value) -> Option<Value> {
    if path == "/api/autopilot" {
        let params = params.as_object()?;
        if Value::Object(params.clone()).to_string().len() > GPUI_REMOTE_GXSERVER_PARAMS_MAX_BYTES {
            return None;
        }
        return autopilot_remote_params(params);
    }
    if matches!(
        path,
        "/api/readCoordinatorSettings"
            | "/api/setCoordinatorSettings"
            | "/api/coordinatorWorkMenu"
            | "/api/copyCoordinatorSettings"
    ) {
        let params = params.as_object()?;
        if Value::Object(params.clone()).to_string().len() > GPUI_REMOTE_GXSERVER_PARAMS_MAX_BYTES {
            return None;
        }
        return coordinator_remote_params(path, params);
    }
    let keys = allowed_keys(path)?;
    let params = params.as_object()?;
    if Value::Object(params.clone()).to_string().len() > GPUI_REMOTE_GXSERVER_PARAMS_MAX_BYTES {
        return None;
    }
    if path == "/api/executorSetup" {
        match params.get("action")?.as_str()? {
            "check" if params.len() == 1 => {}
            "install" | "signIn"
                if params.len() == 2 && !params.get("serverId")?.as_str()?.is_empty() => {}
            _ => return None,
        }
    }
    let accounts = path == "/api/agentAccounts";
    let text = |key: &str| params.get(key).and_then(Value::as_str);
    if accounts
        && !text("operation").is_some_and(|operation| {
            REMOTE_ACCOUNT_OPERATIONS.contains(&operation)
                && (!crosses_for_antigravity_only(operation)
                    || text("provider") == Some("antigravity"))
        })
    {
        return None;
    }
    let sign_in_code = path == "/api/agentSignInCode";
    if sign_in_code && text("agentId") != Some("antigravity") {
        return None;
    }
    let mut shaped = Map::new();
    for (key, value) in params {
        // An account that isn't saved yet has no id, and a step without a pasted code no input:
        // their `null` crosses as a key left out.
        let left_out = accounts && value.is_null() && matches!(key.as_str(), "accountId" | "input");
        if left_out || !keys.contains(&key.as_str()) {
            continue;
        }
        let allowed = match value {
            Value::String(text) => {
                let limit = if accounts
                    && matches!(
                        key.as_str(),
                        "input" | "url" | "clientKey" | "managementKey" | "state" | "token"
                    ) {
                    2048
                } else if sign_in_code && key == "code" {
                    // A pasted page address is longer than its code (gxserver bounds the code).
                    2048
                } else if path == "/api/setVoiceAgentKey" && key == "apiKey" {
                    // gxserver's own bound (voice_agent/http.rs); a ChatGPT token is ~1,700.
                    8192
                } else {
                    200
                };
                text.chars().count() <= limit
            }
            Value::Bool(_) => {
                matches!(key.as_str(), "fresh" | "includeDesktopControl")
                    || (matches!(path, "/api/machineExtensions" | "/api/agentMemory")
                        && key == "on")
                    || (path == "/api/cliproxyHubSetup" && key == "connectHere")
                    || (path == "/api/agentModelPickerOpened" && key == "wait")
                    || (accounts && ACCOUNT_SWITCHES.contains(&key.as_str()))
                    || (path == "/api/setVoiceAgentKey" && key == "chatgptSignIn")
                    || (path == "/api/setVoiceAgentSettings" && key == "waitForReply")
            }
            // Dictate's settings patch; gxserver checks every field and the overall size above
            // keeps it bounded.
            // The voice agent's speed.
            Value::Number(_) => path == "/api/setVoiceAgentSettings" && key == "speed",
            Value::Object(_) => {
                (path == "/api/machineSettings" && key == "patch")
                    || (path == "/api/setDictateSettings" && key == "patch")
                    || (path == "/api/setVoiceAgentSettings" && key == "readOut")
                    || (accounts && key == "policy")
            }
            // The hook calls' agent ids, each one a short id.
            Value::Array(items) => {
                (key == "agentIds"
                    && items.len() <= 32
                    && items
                        .iter()
                        .all(|item| item.as_str().is_some_and(|id| id.chars().count() <= 64)))
                    // A language's turn words (gxserver checks 1 to 8, each up to 40 characters).
                    || (path == "/api/setVoiceAgentSettings"
                        && key == "turnWords"
                        && items.len() <= 8
                        && items.iter().all(|item| item.as_str().is_some_and(|word| word.chars().count() <= 40)))
                    // The Codex sessions a sign-in sleeps first: each `{projectId, sessionId}`.
                    || (accounts
                        && key == "sleepSessions"
                        && items.len() <= 64
                        && items.iter().all(|item| {
                            item.as_object().is_some_and(|session| {
                                session.values().all(|value| {
                                    value.as_str().is_some_and(|id| id.chars().count() <= 128)
                                })
                            })
                        }))
            }
            _ => false,
        };
        if !allowed {
            return None;
        }
        shaped.insert(key.clone(), value.clone());
    }
    Some(Value::Object(shaped))
}

/// The saved name of a machine, for the sentences below.
pub(crate) fn machine_name(machine_id: &str) -> String {
    shared_settings::shared_sidebar_settings_snapshot()
        .object()
        .get("remoteMachines")
        .and_then(Value::as_array)
        .and_then(|machines| {
            machines
                .iter()
                .find(|machine| machine.get("id").and_then(Value::as_str) == Some(machine_id))
        })
        .and_then(|machine| machine.get("name").and_then(Value::as_str))
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| "The remote machine".to_string())
}

/// What the page shows for a machine's answer: its `result`, its own rejection, or why there is none.
pub(crate) fn settings_remote_answer(
    name: &str,
    status_code: u16,
    body: &str,
) -> Result<Value, String> {
    if (200..300).contains(&status_code) {
        return parse_gpui_gxserver_rpc_result(body)
            .map_err(|_| format!("{name} sent an answer this Ghostex cannot read."));
    }
    let said = gpui_gxserver_rejection_message(body);
    // A gxserver from before the endpoint does not know the path, or the accounts operation.
    if status_code == 404 || said.as_deref() == Some("Unknown account operation.") {
        return Err(format!(
            "{name} runs an older Ghostex that can't do this yet. Update Ghostex on {name} (Settings > Devices), then try again."
        ));
    }
    Err(said.unwrap_or_else(|| format!("{name} did not accept the request.")))
}

impl GhostexGpuiApp {
    pub(crate) fn run_settings_remote_gxserver_rpc(
        &mut self,
        machine_id: String,
        path: String,
        params: Value,
        timeout: Duration,
        reply: GxserverRpcReply,
        cx: &mut gpui::Context<Self>,
    ) {
        let refused = match gpui_normalize_remote_machine_id(&machine_id) {
            None => Err("That machine is not in Settings > Devices.".to_string()),
            Some(machine_id) => {
                let name = machine_name(&machine_id);
                match (
                    settings_remote_params(&path, &params),
                    self.gpui_remote_gxserver_request_target(&machine_id),
                ) {
                    (None, _) => Err(format!("Ghostex can't send that request to {name}.")),
                    (_, None) => Err(format!(
                        "{name} is not connected. Connect to it in Settings > Devices first."
                    )),
                    (Some(params), Some(target)) => Ok((name, params, target)),
                }
            }
        };
        let (name, params, target) = match refused {
            Ok(request) => request,
            Err(message) => {
                cx.defer(move |cx| reply(Err(message), cx));
                return;
            }
        };
        if path == "/api/uninstallAgentHooks" {
            let agent_ids: Option<Vec<String>> = params
                .get("agentIds")
                .and_then(Value::as_array)
                .map(|rows| {
                    rows.iter()
                        .filter_map(Value::as_str)
                        .map(str::to_string)
                        .collect()
                });
            self.gx_store_clear_verified_hook_agents(Some(&machine_id), agent_ids.as_deref());
        }
        cx.spawn(async move |_, cx| {
            // Run OS presence prompts (Touch ID / Windows Hello) on a dedicated short-lived thread
            // and the blocking remote HTTP call on the per-machine-fair remote RPC pool so neither
            // occupies GPUI's background_executor threads.
            let presence = if path == "/api/executorSetup" && params["action"] != "check" {
                let action = if params["action"] == "install" {
                    "Install Executor"
                } else {
                    "Sign in to Executor"
                };
                let server = params["serverId"].as_str().unwrap_or_default();
                let prompt = format!("{action} on {name} ({server})");
                let (tx, rx) = futures::channel::oneshot::channel();
                let spawned = std::thread::Builder::new()
                    .name("ghostex-confirm-presence".into())
                    .spawn(move || {
                        let res = ghostex_owner_keys::confirm_presence(&prompt)
                            .map(|_| ())
                            .map_err(|error| format!("Could not confirm on this device. {error}"));
                        let _ = tx.send(res);
                    });
                match spawned {
                    Ok(_) => rx
                        .await
                        .unwrap_or_else(|_| Err("Could not confirm on this device.".to_string())),
                    Err(error) => Err(format!("Could not confirm on this device. {error}")),
                }
            } else {
                Ok(())
            };
            let result = match presence {
                Err(error) => Err(error),
                Ok(()) => {
                    let machine_id = target.machine_id.clone();
                    crate::app::gx_store::on_remote_pool(machine_id, move || {
                        match gpui_remote_gxserver_post_typed_operation(
                            &target, &path, &params, timeout,
                        ) {
                            Ok((status_code, body)) => {
                                settings_remote_answer(&name, status_code, &body)
                            }
                            Err(_) => Err(format!(
                                "{name} did not answer. Check that it is still connected in Settings > Devices."
                            )),
                        }
                    })
                    .await
                }
            };
            cx.update(|cx| reply(result, cx));
        })
        .detach();
    }

    /// Hands an open Settings window every saved machine's connection state, for the machine picker.
    pub(crate) fn handle_request_remote_machine_connect_states(
        &mut self,
        cx: &mut gpui::Context<Self>,
    ) {
        self.publish_remote_machine_connect_states(cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn only_the_settings_paths_and_their_keys_cross() {
        assert_eq!(
            settings_remote_params(
                "/api/agentCliMaintenance",
                &json!({ "action": "start", "agentId": "codex", "operation": "update", "methodId": "npm", "command": "rm -rf /" }),
            ),
            Some(
                json!({ "action": "start", "agentId": "codex", "operation": "update", "methodId": "npm" })
            )
        );
        assert_eq!(
            settings_remote_params(
                "/api/managedTools",
                &json!({ "action": "read", "tool": "node", "fresh": true })
            ),
            Some(json!({ "action": "read", "tool": "node", "fresh": true }))
        );
        assert_eq!(
            settings_remote_params(
                "/api/refreshAgentModelLineup",
                &json!({ "agent": "claude", "path": "/tmp" })
            ),
            Some(json!({ "agent": "claude" }))
        );
        assert_eq!(
            settings_remote_params("/api/killSession", &json!({ "action": "x" })),
            None
        );
        // A value that is not text (or `fresh`) refuses the whole request.
        assert_eq!(
            settings_remote_params("/api/machineIntegrations", &json!({ "action": ["x"] })),
            None
        );
        assert_eq!(
            settings_remote_params("/api/machineIntegrations", &json!("status")),
            None
        );
    }

    #[test]
    fn dictate_settings_cross_with_their_patch_and_model_ids_only() {
        assert_eq!(
            settings_remote_params("/api/readDictateSettings", &json!({})),
            Some(json!({}))
        );
        assert_eq!(
            settings_remote_params(
                "/api/setDictateSettings",
                &json!({ "patch": { "engine": "hex" }, "apiKey": "x" })
            ),
            Some(json!({ "patch": { "engine": "hex" } }))
        );
        assert_eq!(
            settings_remote_params("/api/deleteOldSpeechModels", &json!({ "id": "x" })),
            Some(json!({}))
        );
        assert_eq!(
            settings_remote_params(
                "/api/setVoiceAgentKey",
                &json!({ "provider": "openai", "apiKey": "sk-x", "extra": "y" })
            ),
            Some(json!({ "provider": "openai", "apiKey": "sk-x" }))
        );
        assert_eq!(
            settings_remote_params(
                "/api/setVoiceAgentSettings",
                &json!({ "selectedProvider": "openai", "speed": 1.2, "readOut": { "code": "omit" }, "x": 1 })
            ),
            Some(
                json!({ "selectedProvider": "openai", "speed": 1.2, "readOut": { "code": "omit" } })
            )
        );
    }

    #[test]
    fn only_antigravitys_own_sign_in_crosses_and_never_its_switch() {
        let cross = |params: Value| settings_remote_params("/api/agentAccounts", &params);
        for operation in ["cliLoginStatus", "cliLoginStart", "cliLoginCancel"] {
            let params = json!({ "operation": operation, "provider": "antigravity", "now": true, "fromAnotherDevice": true });
            assert_eq!(cross(params.clone()), Some(params));
            for provider in ["grok", "copilot", "cursor"] {
                assert_eq!(
                    cross(json!({ "operation": operation, "provider": provider })),
                    None
                );
            }
            assert_eq!(cross(json!({ "operation": operation })), None);
        }
        assert_eq!(
            cross(
                json!({ "operation": "usageSignInStart", "owner": "me", "provider": "antigravity", "accountId": null })
            ),
            Some(
                json!({ "operation": "usageSignInStart", "owner": "me", "provider": "antigravity" })
            )
        );
        assert_eq!(
            cross(json!({ "operation": "usageSignInStart", "owner": "me", "provider": "cursor" })),
            None
        );
        assert_eq!(cross(json!({ "operation": "update", "name": null })), None);
        for operation in [
            "switchAntigravityAccount",
            "signInAntigravity",
            "antigravitySignInStatus",
            "cancelAntigravitySignIn",
        ] {
            assert_eq!(
                cross(json!({ "operation": operation, "id": "antigravity-1" })),
                None
            );
        }
        let code = |agent: &str, code: &str| {
            settings_remote_params(
                "/api/agentSignInCode",
                &json!({ "agentId": agent, "signInId": "a1", "code": code }),
            )
        };
        assert!(code("antigravity", &"4".repeat(900)).is_some());
        assert!(code("antigravity", &"4".repeat(2049)).is_none());
        assert!(code("claude", "4/abc").is_none());
    }

    #[test]
    fn an_older_gxserver_names_the_machine_to_update() {
        let error = settings_remote_answer("Kubuntu VM", 404, "").expect_err("404");
        assert!(error.contains("Update Ghostex on Kubuntu VM"));
        let unknown =
            json!({ "ok": false, "error": "badRequest", "message": "Unknown account operation." });
        let error = settings_remote_answer("Kubuntu VM", 400, &unknown.to_string())
            .expect_err("an operation from before Add account's sign-in step");
        assert!(error.contains("Update Ghostex on Kubuntu VM"));
        let error = settings_remote_answer(
            "Kubuntu VM",
            400,
            &json!({ "ok": false, "error": "badRequest", "message": "Unknown Ghostex agent skill." })
                .to_string(),
        )
        .expect_err("rejected");
        assert_eq!(error, "Unknown Ghostex agent skill.");
        let error = settings_remote_answer("Kubuntu VM", 500, "oops").expect_err("500");
        assert_eq!(error, "Kubuntu VM did not accept the request.");
    }
}
