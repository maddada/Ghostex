//! Machine picker preview (Settings > Agents and Integrations): three saved machines (Kubuntu VM
//! connected, M5 whose SSH failed, Old box turned off) and a scripted remote gxserver for Kubuntu VM.
//!
//! States: `machines-agents` (Agents, Kubuntu VM picked), `machines-agents-open` (Agents on this
//! computer with the picker open), `machines-integrations` (Integrations, Kubuntu VM picked),
//! `machines-dictation` and `machines-dictation-openai` (Dictation, Kubuntu VM picked, its Hex not running
//! or its engine OpenAI without a key), `machines-dictation-open` (Dictation on this computer with
//! the picker open: only Kubuntu VM is connected, so M5 and Old box are left out),
//! `machines-old` (Agents, Kubuntu VM picked, its gxserver too old for the requests),
//! `machines-windows` and `machines-windows-integrations` (Agents and Integrations, Kubuntu VM
//! picked and answering as Windows: the Developer Mode notice; `GHOSTEX_NATIVE_MODAL_DEMO_SETTINGS=
//! '{"settingsModalNavigation":{"windowsLinkNoticeHiddenMachines":["remote-1"]}}'` shows it hidden).
//! `machines-accounts` (Accounts, Kubuntu VM picked, as a remote session's Reconnect opens it),
//! `machines-accounts-open` (Accounts on this computer, to switch to Kubuntu VM from there) and
//! `machines-accounts-unreachable` (Accounts opened on M5, whose SSH failed: the can't-reach line)
//! answer Accounts from two real test gxservers instead of a script: `/api/agentAccounts` on this
//! computer goes to the one `GHOSTEX_NATIVE_MODAL_DEMO_LOCAL_ENV` names, and Kubuntu VM's to the one
//! `GHOSTEX_NATIVE_MODAL_DEMO_REMOTE_ENV` names (each a `cargo xtask test-server` env.sh), through
//! `ghostex session-chat-rpc agentAccounts`.
//! `machines-computers` (Accounts on this computer, scripted): Kubuntu VM's Work account is
//! signed out and marked Not used, so the page Work's Manage opens offers Sign in there.
//! `machines-computers-many` opens Work with six computers: two signed in, one ending, one signed out
//! and two Not used.
//! `machines-extensions` (Extensions, Kubuntu VM picked) and `machines-extensions-open` (Extensions
//! on this computer with the picker open) send Kubuntu VM's `/api/machineExtensions` to the real test
//! gxserver `GHOSTEX_NATIVE_MODAL_DEMO_REMOTE_ENV` names, with its token file, as the app's tunnel
//! to a connected computer does.
//! `machines-voice-agent` (Voice Agent, Kubuntu VM picked) and `machines-voice-agent-open` (Voice
//! Agent on this computer with the picker open) send Kubuntu VM's `/api/readVoiceAgent`,
//! `/api/setVoiceAgentKey` and `/api/setVoiceAgentSettings` to the real test gxserver
//! `GHOSTEX_NATIVE_MODAL_DEMO_REMOTE_ENV` names.
//! `machines-memory` and `machines-memory-codex` (Agents on this computer, Claude Code's or Codex's
//! row open) and `machines-memory-remote` (Agents, Kubuntu VM picked, Claude Code's row open) send
//! `/api/agentMemory` to the real test gxservers `GHOSTEX_NATIVE_MODAL_DEMO_LOCAL_ENV` and
//! `GHOSTEX_NATIVE_MODAL_DEMO_REMOTE_ENV` name, with their token files.
use serde_json::{Map, Value, json};

pub(super) fn owns(state: &str) -> bool {
    state.starts_with("machines-")
}

pub(super) fn story_settings(state: &str, settings: &mut Map<String, Value>) {
    if !owns(state) {
        return;
    }
    if which(state) {
        if !state.ends_with("-one") {
            let name = std::env::var("GHOSTEX_DEMO_OTHER_NAME").unwrap_or("Studio Mac".into());
            settings.insert(
                "remoteMachines".into(),
                json!([
                    { "id": "remote-1", "name": name, "sshHost": "studio", "sshUser": "sam" },
                    { "id": "remote-2", "name": "Office PC", "sshHost": "office", "sshUser": "sam" },
                    { "id": "remote-3", "name": "Home server", "sshHost": "home", "sshUser": "sam" }
                ]),
            );
        }
        return;
    }
    if state == "machines-computers-many" {
        let names = [
            "Old laptop",
            "MacBook",
            "Office tower",
            "Kitchen laptop",
            "Render box",
        ];
        let machines: Vec<Value> = (1..)
            .zip(names)
            .map(|(n, name)| json!({ "id": format!("remote-{n}"), "name": name, "sshHost": format!("host-{n}"), "sshUser": "sam" }))
            .collect();
        settings.insert("remoteMachines".into(), json!(machines));
        return;
    }
    settings.insert(
        "remoteMachines".into(),
        json!([
            { "id": "remote-1", "name": "Kubuntu VM", "sshHost": "100.64.0.12", "sshUser": "madda" },
            { "id": "remote-2", "name": "M5", "sshHost": "100.64.0.10", "sshUser": "madda" },
            { "id": "remote-3", "name": "Old box", "sshHost": "10.0.0.9", "sshUser": "madda", "disabled": true }
        ]),
    );
}

/// `machines-which-<page>` (this computer), with `-there` (Studio Mac picked), `-away` (Office PC
/// picked, which is off), `-open` (the list open) or `-one` (one computer only) after it.
fn which(state: &str) -> bool {
    state.starts_with("machines-which-")
}

pub(super) fn which_open_select(state: &str) -> bool {
    which(state) && state.ends_with("-open")
}

pub(super) fn open_message(state: &str) -> Option<Value> {
    if let Some(rest) = state.strip_prefix("machines-which-") {
        let (page, how) = rest.split_once('-').unwrap_or((rest, ""));
        // The state arrives in lower case; the pages' ids keep their capitals.
        let page = crate::settings_modal::model::SettingsTabId::RAIL_ORDER
            .into_iter()
            .map(|tab| tab.id())
            .find(|id| id.eq_ignore_ascii_case(page))
            .unwrap_or(page);
        let mut open = json!({ "initialTab": page });
        match how {
            "there" => open["initialMachineId"] = json!("remote-1"),
            "away" => open["initialMachineId"] = json!("remote-2"),
            _ => {}
        }
        return Some(open);
    }
    Some(match state {
        "machines-agents" | "machines-old" | "machines-windows" => {
            json!({ "initialTab": "agents", "initialMachineId": "remote-1" })
        }
        "machines-agents-open" => json!({ "initialTab": "agents" }),
        "machines-dictation-open" => json!({ "initialTab": "dictation" }),
        "machines-dictation" | "machines-dictation-openai" => {
            json!({ "initialTab": "dictation", "initialMachineId": "remote-1" })
        }
        "machines-accounts" => json!({ "initialTab": "accounts", "initialMachineId": "remote-1" }),
        "machines-accounts-open" => json!({ "initialTab": "accounts" }),
        "machines-extensions" => {
            json!({ "initialTab": "extensions", "initialMachineId": "remote-1" })
        }
        "machines-extensions-open" => json!({ "initialTab": "extensions" }),
        "machines-voice-agent" => {
            json!({ "initialTab": "voiceAgent", "initialMachineId": "remote-1" })
        }
        "machines-voice-agent-open" => json!({ "initialTab": "voiceAgent" }),
        "machines-memory" | "machines-memory-codex" => json!({ "initialTab": "agents" }),
        "machines-memory-remote" => {
            json!({ "initialTab": "agents", "initialMachineId": "remote-1" })
        }
        "machines-computers" => json!({ "initialTab": "accounts" }),
        "machines-computers-many" => {
            json!({ "initialTab": "accounts", "initialAccountsAccount": "claude-1" })
        }
        "machines-accounts-unreachable" => {
            json!({ "initialTab": "accounts", "initialMachineId": "remote-2" })
        }
        "machines-integrations" | "machines-windows-integrations" => {
            json!({ "initialTab": "integrations", "initialMachineId": "remote-1" })
        }
        _ => return None,
    })
}

/// The app's answer to the picker asking for connection states.
pub(super) fn answers(state: &str, message: &Value) -> Vec<Value> {
    let many = state == "machines-computers-many";
    if message.get("type").and_then(Value::as_str) != Some("requestRemoteMachineConnectStates") {
        return Vec::new();
    }
    vec![json!({
        "type": "remoteMachineConnectStates",
        "states": {
            "remote-1": "connected",
            "remote-2": if many { "connected" } else { "sshFailed" },
            "remote-3": "connected",
            "remote-4": "connected",
            "remote-5": "connected",
        },
    })]
}

/// Kubuntu VM's scripted gxserver; the `machines-windows*` states answer as a Windows machine.
pub(super) fn remote_rpc(
    state: &str,
    machine: &str,
    path: &str,
    params: &Value,
) -> Result<Value, String> {
    if state == "machines-computers-many" && path == "/api/agentAccounts" {
        return Ok(super::settings_f1::one_of_many(machine));
    }
    if which(state) && path == "/api/agentAccounts" {
        return Ok(super::settings_f1::studio_accounts());
    }
    if state == "machines-computers" && path == "/api/agentAccounts" {
        return Ok(super::settings_f1::computers_remote_accounts(params));
    }
    if state.starts_with("machines-dictation") {
        let story = if state == "machines-dictation-openai" {
            "dictation-openai"
        } else {
            "dictation-hex-stopped"
        };
        if let Some(result) = super::settings_voice::rpc(story, path, params) {
            return result;
        }
    }
    let answer = linux_rpc(state, path, params)?;
    if !state.starts_with("machines-windows") {
        return Ok(answer);
    }
    serde_json::from_str(
        &answer
            .to_string()
            .replace("\"platform\":\"linux\"", "\"platform\":\"windows\""),
    )
    .map_err(|error| error.to_string())
}

fn linux_rpc(state: &str, path: &str, params: &Value) -> Result<Value, String> {
    if state == "machines-old" {
        return Err("Kubuntu VM runs an older Ghostex that can't do this yet. Update Ghostex on Kubuntu VM (Settings > Devices), then try again.".to_string());
    }
    let action = params
        .get("action")
        .and_then(Value::as_str)
        .unwrap_or_default();
    match (path, action) {
        ("/api/agentCliMaintenance", "list") => Ok(json!({ "agents": [
            { "agentId": "codex", "platform": "linux", "executablePath": "/home/madda/.local/share/mise/shims/codex", "version": "0.40.0", "latestVersion": "0.41.0", "updateAvailable": true, "detectedMethodId": "mise", "methods": [{ "id": "mise", "label": "mise", "command": "mise use -g npm:@openai/codex@latest" }] },
            { "agentId": "claude", "platform": "linux", "executablePath": "/home/madda/.local/bin/claude", "version": "2.1.309", "detectedMethodId": "native", "methods": [{ "id": "native", "label": "Official installer", "command": "curl -fsSL https://claude.ai/install.sh | bash" }] },
            { "agentId": "qoder", "platform": "linux", "methods": [{ "id": "npm", "label": "npm", "command": "npm install -g @qoder-ai/qodercli", "prerequisite": "node" }] },
            { "agentId": "opencode", "platform": "linux", "methods": [{ "id": "script", "label": "Official installer", "command": "curl -fsSL https://opencode.ai/install | bash" }] }
        ] })),
        ("/api/agentCliMaintenance", _) => Ok(json!({
            "platform": "linux",
            "executablePath": "/home/madda/.local/share/mise/shims/codex",
            "version": "0.40.0",
            "latestVersion": "0.41.0",
            "updateAvailable": true,
            "detectedMethodId": "mise",
            "methods": [{ "id": "mise", "label": "mise", "command": "mise use -g npm:@openai/codex@latest" }],
        })),
        ("/api/managedTools", _) => Ok(json!({ "tools": [
            { "id": "node", "supported": true, "label": "Node.js and npm", "installed": true, "version": "22.11.0", "managed": true, "actions": ["update", "reinstall", "uninstall"], "updateAvailable": false },
            { "id": "uv", "supported": true, "label": "uv", "installed": false, "actions": ["install"], "installPlan": "Installs uv with its official installer." },
            { "id": "hex", "supported": true, "label": "Hex", "description": "The dictation app Dictate's Hex engine uses.", "installed": false, "actions": ["install"], "installPlan": "Runs Hex's own installer (anoma.ly/hex/install-linux.sh).", "job": { "id": "hex-install", "operation": "install", "status": "failed", "output": "curl: (6) Could not resolve host: anoma.ly", "error": "Hex's installer exited with status 6.", "runInTerminal": "toolInstall:hex" } },
            { "id": "gh", "supported": true, "label": "GitHub CLI", "installed": true, "version": "2.60.0", "managed": true, "actions": ["update", "reinstall", "uninstall"], "updateAvailable": true, "latestVersion": "2.62.0" },
            { "id": "glab", "supported": true, "label": "GitLab CLI", "installed": true, "source": "system", "actions": [], "notAnswering": "`glab --version` didn't answer within 5 seconds, so Ghostex stopped it." },
            { "id": "geminiApi", "supported": true, "label": "Gemini API CLI", "description": "Gemini from the shell for any agent, on your own API key.", "installed": false, "actions": ["install"], "installPlan": "Downloads Gemini API CLI from Google's GitHub releases, checks it against the published checksum and puts it in Ghostex's tools folder.", "configure": { "command": "gemini-api configure", "runInTerminal": "geminiApiConfigure" } },
            { "id": "trycua", "label": "Fast Computer Use", "supported": true, "installed": true, "version": "0.6.2", "source": "system", "actions": ["update", "reinstall", "uninstall"], "updateAvailable": false, "permissionNote": "Installed, but it can't control that Mac yet. Only someone at that Mac can allow Accessibility and Screen Recording: in Ghostex's Settings > System > Permissions there." },
            { "id": "spaceo", "label": "SpaceO", "supported": true, "installed": false, "actions": ["install"], "installPlan": "Runs SpaceO's official installer from GitHub in the background.", "job": { "id": "spaceo-install", "operation": "install", "status": "failed", "output": "curl: (6) Could not resolve host: raw.githubusercontent.com", "error": "The installer exited with status 6.", "runInTerminal": "toolInstall:spaceo" } }
        ] })),
        ("/api/machineIntegrations", _) => Ok(json!({
            "platform": "linux",
            "ghostexCli": { "installed": true, "path": "/home/madda/.local/bin/ghostex" },
            "skills": [
                { "skillName": "ghostex", "installed": true, "unavailableReason": null }
            ],
        })),
        // The Session resume hooks card (tabs/agents/remote_hooks.rs): Claude's hook is missing
        // until Install all, which installs it.
        ("/api/readAgentHookStatus" | "/api/installAgentHooks", _) => {
            let claude = if path == "/api/installAgentHooks" {
                "installed"
            } else {
                "missing"
            };
            let row = |agent: &str, status: &str| json!({ "agentId": agent, "status": status, "hookInstalled": status == "installed" });
            Ok(json!({
                "agents": [
                    row("codex", "installed"),
                    row("claude", claude),
                    row("qoder", "cliMissing"),
                    row("opencode", "cliMissing"),
                ],
                "hookStateDirectory": "/home/madda/.local/state/ghostex/agent-hooks",
                "type": "agentHookStatus",
            }))
        }
        _ => Err(format!(
            "Kubuntu VM's story gxserver has no handler for {path}."
        )),
    }
}

/// Whether `state` answers Accounts from the test gxservers (see the header).
pub(super) fn forwards_extensions(state: &str, path: &str) -> bool {
    state.starts_with("machines-extensions") && path == "/api/machineExtensions"
}

/// Kubuntu VM's `/api/machineExtensions` on the test gxserver `GHOSTEX_NATIVE_MODAL_DEMO_REMOTE_ENV`
/// names, posted with its token file (what the app's tunnel to a connected computer carries).
/// Blocks, so call it off the main thread.
pub(super) fn forward_extensions(params: &Value) -> Result<Value, String> {
    forward_post(
        "GHOSTEX_NATIVE_MODAL_DEMO_REMOTE_ENV",
        "/api/machineExtensions",
        params,
    )
}

/// Whether `state` sends Kubuntu VM's voice agent calls to the test gxserver (see the header).
pub(super) fn forwards_voice_agent(state: &str, path: &str) -> bool {
    state.starts_with("machines-voice-agent")
        && matches!(
            path,
            "/api/readVoiceAgent" | "/api/setVoiceAgentKey" | "/api/setVoiceAgentSettings"
        )
}

/// Kubuntu VM's voice agent `path` on the test gxserver `GHOSTEX_NATIVE_MODAL_DEMO_REMOTE_ENV`
/// names. Blocks, so call it off the main thread.
pub(super) fn forward_voice_agent(path: &str, params: &Value) -> Result<Value, String> {
    forward_post("GHOSTEX_NATIVE_MODAL_DEMO_REMOTE_ENV", path, params)
}

/// Whether `state` sends `/api/agentMemory` to the test gxservers (see the header).
pub(super) fn forwards_memory(state: &str, path: &str) -> bool {
    state.starts_with("machines-memory") && path == "/api/agentMemory"
}

/// `/api/agentMemory` on this computer's (`remote: false`) or Kubuntu VM's test gxserver.
/// Blocks, so call it off the main thread.
pub(super) fn forward_memory(remote: bool, params: &Value) -> Result<Value, String> {
    let env_var = if remote {
        "GHOSTEX_NATIVE_MODAL_DEMO_REMOTE_ENV"
    } else {
        "GHOSTEX_NATIVE_MODAL_DEMO_LOCAL_ENV"
    };
    forward_post(env_var, "/api/agentMemory", params)
}

/// `path` on the test gxserver whose env.sh `env_var` names, posted with its token file.
fn forward_post(env_var: &str, path: &str, params: &Value) -> Result<Value, String> {
    let env_file =
        std::env::var(env_var).map_err(|_| format!("Set {env_var} to a test server's env.sh."))?;
    let body = json!({ "protocolVersion": 1, "params": params }).to_string();
    let output = std::process::Command::new("/bin/sh")
        .arg("-c")
        .arg(r#". "$1" && exec curl -s -X POST -H "Authorization: Bearer $(cat "$GHOSTEX_GXSERVER_AUTH_TOKEN_FILE")" -H 'content-type: application/json' --data-binary "$2" "$GHOSTEX_GXSERVER_BASE_URL$3""#)
        .arg("sh")
        .arg(&env_file)
        .arg(&body)
        .arg(path)
        .output()
        .map_err(|error| error.to_string())?;
    let answer: Value = serde_json::from_slice(&output.stdout)
        .map_err(|_| String::from_utf8_lossy(&output.stderr).trim().to_string())?;
    if answer["ok"] == true {
        Ok(answer["result"].clone())
    } else {
        Err(answer["message"]
            .as_str()
            .unwrap_or("The test gxserver refused the request.")
            .to_string())
    }
}

pub(super) fn forwards_accounts(state: &str, path: &str) -> bool {
    state.starts_with("machines-accounts") && path == "/api/agentAccounts"
}

/// `/api/agentAccounts` on the test gxserver whose env.sh `env_var` names: this computer's
/// (`remote: false`) or Kubuntu VM's. Runs `ghostex session-chat-rpc` there; blocks, so call it off
/// the main thread.
pub(super) fn forward_accounts(remote: bool, params: &Value) -> Result<Value, String> {
    use base64::Engine as _;
    let env_var = if remote {
        "GHOSTEX_NATIVE_MODAL_DEMO_REMOTE_ENV"
    } else {
        "GHOSTEX_NATIVE_MODAL_DEMO_LOCAL_ENV"
    };
    let env_file =
        std::env::var(env_var).map_err(|_| format!("Set {env_var} to a test server's env.sh."))?;
    let encoded = base64::engine::general_purpose::STANDARD.encode(params.to_string());
    let output = std::process::Command::new("/bin/sh")
        .arg("-c")
        .arg(r#". "$1" && exec ghostex session-chat-rpc agentAccounts --params-base64 "$2" --timeout 120000"#)
        .arg("sh")
        .arg(&env_file)
        .arg(&encoded)
        .output()
        .map_err(|error| error.to_string())?;
    let answer: Value = serde_json::from_slice(&output.stdout)
        .map_err(|_| String::from_utf8_lossy(&output.stderr).trim().to_string())?;
    if answer["ok"] == true {
        Ok(answer["result"].clone())
    } else {
        Err(answer["message"]
            .as_str()
            .unwrap_or("The test gxserver refused the request.")
            .to_string())
    }
}
