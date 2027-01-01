//! Agents page preview: the Storybook sidebar store's default agent roster
//! (`createDefaultSidebarAgentButtons`), the Settings story's hook status (hooks installed for the
//! first four default agents, missing for the next six, CLI missing for the rest), and a scripted
//! `/api/agentCliMaintenance` shaped like the "Modals/Settings Agent CLIs" story (ZCode not
//! installed, Claude installed through mise, Pi installed without a known method, Grok's update
//! failed).
//!
//! States: `agents` (the Agents story), `agents-hooks` (the `agentHooks` deep link),
//! `agents-expanded` (Codex and Claude open), `agents-more-settings` (Claude open with its More
//! settings fold open), `agents-off` (Codex turned off, its panel open), `agents-clis` (ZCode, Claude, Pi and Grok open),
//! `agents-cli-running` (Qoder installing), `agents-cli-failed` (Grok's failed update),
//! `agents-cli-pacman` (Claude from pacman with "Switch, no more passwords", Codex switched with
//! pacman's copy still installed),
//! `agents-editor-new`, `agents-editor-acp` (an "Any ACP agent" form), `agents-editor-acp-checked` (its
//! Check answered), `agents-editor-edit` (Claude), `agents-skip-confirm`, `agents-loading`
//! (hook status never answers), `agents-empty` (no launchers), `agents-search` ("approval"),
//! `agents-no-match` ("tailscale"), `agents-home` (scrolled to the Home folder card),
//! `agents-home-open` (its folders row opened by a search), `agents-antigravity` (Antigravity open,
//! its command without `--agent`), `agents-antigravity-agent-flag` (the same with `--agent`, so its
//! Command field wears the warning dot) and `agents-antigravity-custom` (a custom agent that works
//! like Antigravity open, its command with `--agent=`), `agents-native` (Grok Build and Antigravity
//! set to Native, Grok's panel open: no hook warning or hook rows) and `agents-terminal` (Grok
//! Build Terminal-based, its panel open: its hook warning and rows). One panel at a time: both open would draw
//! Antigravity's CLI group twice. `agents-list` is a lived-in page: agents that are on and used, two
//! of the user's own, one of them off, a built-in one turned off, the rest under Add an agent; `agents-list-broken` has
//! OpenCode missing and Grok's update failed, `agents-list-claude` opens Claude's page, and
//! `agents-list-find-<words>` searches Settings for the words (`-` for a space). The page reads the page states from `preview_state`.
use crate::settings_modal::catalog::{module, settings_catalog};
use serde_json::{Map, Value, json};
use std::cell::RefCell;

thread_local! {
    static STATE: RefCell<String> = const { RefCell::new(String::new()) };
}

fn state() -> String {
    STATE.with(|state| state.borrow().clone())
}

fn is_agents_state(state: &str) -> bool {
    state == "agents" || state.starts_with("agents-")
}

pub(super) fn story_settings(state: &str, settings: &mut Map<String, Value>) {
    STATE.with(|current| *current.borrow_mut() = state.to_string());
    // The page opens scrolled like the Storybook captures (`scrollTop = 420`).
    match state {
        "agents-native" => {
            settings.insert(
                "agentSessionMode".into(),
                json!({ "grok": "non-cli", "antigravity": "non-cli" }),
            );
        }
        "agents-terminal" => {
            settings.insert(
                "agentSessionMode".into(),
                json!({ "grok": "agent-cli", "antigravity": "agent-cli" }),
            );
        }
        _ if state.starts_with("agents-list") => {
            settings.insert(
                "agentDefaultModels".into(),
                json!({ "claude": "claude-opus-5-6", "reviewer": "claude-sonnet-5-6" }),
            );
            settings.insert(
                "agentDefaultEfforts".into(),
                json!({ "claude": "high", "reviewer": "high" }),
            );
            // Settings was open before, so it knows how many rows the list has.
            let agents = lived_in_agents();
            let rows = (agents.as_array().into_iter().flatten())
                .filter(|agent| agent["enabled"] == true || agent["isDefault"] == false)
                .count();
            settings.insert(
                "settingsModalNavigation".into(),
                json!({
                    "activeTab": "agents",
                    "listRows": { "agents/list": rows },
                    "version": 1,
                }),
            );
        }
        _ => {}
    }
    // GHOSTEX_NATIVE_MODAL_DEMO_AGENTS_SCROLL=<px> opens the native/terminal states scrolled down
    // to Grok's panel.
    if let Some(scroll) = matches!(state, "agents-native" | "agents-terminal")
        .then(|| std::env::var("GHOSTEX_NATIVE_MODAL_DEMO_AGENTS_SCROLL").ok())
        .flatten()
        .and_then(|value| value.parse::<f64>().ok())
    {
        settings.insert(
            "settingsModalNavigation".into(),
            json!({ "activeTab": "agents", "scrollTopByTab": { "agents": scroll }, "version": 1 }),
        );
    }
    if matches!(state, "agents-expanded") {
        settings.insert(
            "settingsModalNavigation".into(),
            json!({ "activeTab": "agents", "scrollTopByTab": { "agents": 420 }, "version": 1 }),
        );
    }
    // The form sits under the agent list: open scrolled down to it (GHOSTEX_NATIVE_MODAL_DEMO_SCROLL
    // moves it when the roster changes length).
    if matches!(
        state,
        "agents-editor-acp"
            | "agents-editor-acp-checked"
            | "agents-acp-works-like"
            | "agents-acp-turned-plain"
    ) {
        let scroll = std::env::var("GHOSTEX_NATIVE_MODAL_DEMO_SCROLL")
            .ok()
            .and_then(|value| value.trim().parse::<f64>().ok())
            .unwrap_or(930.0);
        settings.insert(
            "settingsModalNavigation".into(),
            json!({ "activeTab": "agents", "scrollTopByTab": { "agents": scroll }, "version": 1 }),
        );
    }
}

/// `createDefaultSidebarAgentButtons()`.
fn default_agent_buttons() -> Value {
    json!([
        { "agentId": "codex", "command": "codex", "icon": "codex", "isDefault": true, "name": "Codex" },
        { "agentId": "claude", "command": "claude", "icon": "claude", "isDefault": true, "name": "Claude" },
        { "agentId": "cursor", "command": "cursor-agent", "icon": "cursor-cli", "isDefault": true, "name": "Cursor CLI" },
        { "agentId": "pi", "command": "pi", "icon": "pi", "isDefault": true, "name": "Pi Agent" },
        { "agentId": "opencode", "command": "opencode", "icon": "opencode", "isDefault": true, "name": "OpenCode" },
        { "agentId": "copilot", "command": "copilot", "icon": "copilot", "isDefault": true, "name": "Copilot" },
        { "agentId": "droid", "command": "droid", "icon": "factory-droid", "isDefault": true, "name": "Factory Droid" },
        { "agentId": "grok", "command": "grok", "icon": "grok-build", "isDefault": true, "name": "Grok Build" },
        { "agentId": "antigravity", "command": "agy", "icon": "antigravity-cli", "isDefault": true, "name": "Antigravity" },
        { "agentId": "amp", "command": "amp", "icon": "amp-cli", "isDefault": true, "name": "Amp CLI" },
        { "agentId": "hermes-agent", "command": "hermes", "icon": "hermes-agent", "isDefault": true, "name": "Hermes Agent" },
        { "agentId": "mastra", "command": "mastracode", "icon": "mastra", "isDefault": true, "name": "Mastra Code" },
        { "agentId": "zcode", "command": "zcode", "icon": "zcode", "isDefault": true, "name": "ZCode" },
        { "agentId": "neon-hub", "command": "opencode", "icon": "neon", "isDefault": true, "name": "Neon Hub" }
    ])
}

/// The roster of the `agents-list` states: every built-in agent, as gxserver lists them.
fn lived_in_agents() -> Value {
    let used = |days: i64| {
        (chrono::Utc::now() - chrono::Duration::days(days))
            .to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
    };
    let mut agents = default_agent_buttons();
    let mut list: Vec<Value> = agents
        .as_array_mut()
        .map(std::mem::take)
        .unwrap_or_default();
    list.retain(|agent| agent["agentId"] != "cursor");
    let built_in = settings_catalog()
        .module_value(module::SIDEBAR_AGENTS, "DEFAULT_SIDEBAR_AGENTS")
        .and_then(Value::as_array);
    for agent in built_in.into_iter().flatten() {
        if !list
            .iter()
            .any(|known| known["agentId"] == agent["agentId"])
        {
            let mut agent = agent.clone();
            agent["isDefault"] = json!(true);
            list.push(agent);
        }
    }
    let broken = state() == "agents-list-broken";
    for agent in &mut list {
        let id = agent["agentId"].as_str().unwrap_or_default().to_string();
        let on = matches!(id.as_str(), "claude" | "codex" | "pi" | "grok" | "copilot")
            || (broken && id == "opencode");
        agent["enabled"] = json!(on);
        if on {
            agent["lastUsedAt"] = json!(used(1));
        }
        if id == "antigravity" {
            agent["lastUsedAt"] = json!(used(22));
        }
        if !matches!(id.as_str(), "fx" | "claude-cloud")
            && ghostex_settings_catalog::native_agent(&id).is_none()
        {
            agent["terminalOnly"] = json!(true);
        }
        if id == "codex" {
            agent["acceptAllMode"] = json!("disabled");
        }
    }
    list.push(json!({
        "agentId": "reviewer", "command": "claude --add-dir ~/docs", "icon": "claude",
        "isDefault": false, "name": "Reviewer", "enabled": true, "lastUsedAt": used(3),
    }));
    list.push(json!({
        "agentId": "translator", "command": "claude --model haiku", "icon": "claude",
        "isDefault": false, "name": "Translator", "enabled": false, "lastUsedAt": used(40),
    }));
    let order = [
        "claude",
        "codex",
        "pi",
        "grok",
        "copilot",
        "translator",
        "reviewer",
        "antigravity",
    ];
    list.sort_by_key(|agent| {
        let id = agent["agentId"].as_str().unwrap_or_default();
        order
            .iter()
            .position(|known| *known == id)
            .unwrap_or(order.len())
    });
    json!(list)
}

/// gxserver's `readSidebarHud { includeAgentRoster }` in the `agents-list` states: every agent, on
/// and off.
pub(super) fn roster() -> Option<Value> {
    state()
        .starts_with("agents-list")
        .then(|| json!({ "agentRoster": lived_in_agents() }))
}

pub(super) fn extend_sidebar_state(message: &mut Value) {
    message["hud"]["agents"] = if state() == "agents-empty" {
        json!([])
    } else if let Some(roster) = roster() {
        // The app's own list has only the ones that are on.
        let on = roster["agentRoster"].as_array().into_iter().flatten();
        json!(
            on.filter(|agent| agent["enabled"] == true)
                .collect::<Vec<_>>()
        )
    } else {
        default_agent_buttons()
    };
    // Codex turned off after it was used (so it stays in the list), its panel open: only the CLI
    // group and the Agent actions show.
    if state() == "agents-off" {
        message["hud"]["agents"][0]["enabled"] = json!(false);
        message["hud"]["agents"][0]["lastUsedAt"] = json!("2026-11-10T09:00:00Z");
    }
    // Antigravity's own command and a custom agent that works like Antigravity, with and without
    // the `--agent` flag (the warning dot on Command, agents/panel.rs `agent_flag_dot`).
    let flag = matches!(
        state().as_str(),
        "agents-antigravity-agent-flag" | "agents-antigravity-custom"
    );
    if flag || state() == "agents-antigravity" {
        let agents = message["hud"]["agents"]
            .as_array_mut()
            .expect("default roster");
        let (own, custom) = if flag {
            ("agy --agent reviewer", "agy --mode auto --agent=reviewer")
        } else {
            ("agy --mode auto", "agy --model gemini-3-pro")
        };
        agents[8]["command"] = json!(own);
        agents.push(json!({
            "agentId": "agy-reviewer", "command": custom, "icon": "antigravity-cli",
            "isDefault": false, "name": "Antigravity reviewer"
        }));
    }
    extend_acp_agent(message);
}

/// An Any ACP agent saved in Settings, for its "Works like" list (`agents-acp-works-like`), and
/// the same agent turned into a plain command (`agents-acp-turned-plain`).
fn extend_acp_agent(message: &mut Value) {
    let plain = state() == "agents-acp-turned-plain";
    if state() != "agents-acp-works-like" && !plain {
        return;
    }
    if let Some(agents) = message["hud"]["agents"].as_array_mut() {
        let mut agent = json!({
            "agentId": "custom-my-agent", "command": "my-agent acp", "icon": "acp",
            "isDefault": false, "name": "My agent"
        });
        // After Works like > Plain command: the same agent with no type.
        if plain {
            agent.as_object_mut().map(|agent| agent.remove("icon"));
        }
        agents.push(agent);
    }
}

pub(super) fn open_message(state: &str) -> Option<Value> {
    if !is_agents_state(state) {
        return None;
    }
    let mut message = json!({ "initialTab": "agents" });
    match state {
        "agents-hooks" => message["initialAgentsSection"] = json!("agentHooks"),
        "agents-search" => message["initialSearchQuery"] = json!("approval"),
        // The Home folder card, its folders row folded, or opened by a search that finds it.
        "agents-home" => message["initialSection"] = json!("homeFolder"),
        "agents-home-open" => message["initialSearchQuery"] = json!("can't read"),
        "agents-no-match" => message["initialSearchQuery"] = json!("tailscale"),
        _ => {
            if let Some(words) = state.strip_prefix("agents-list-find-") {
                message["initialSearchQuery"] = json!(words.replace('-', " "));
            }
        }
    }
    Some(message)
}

/// The Storybook Agents story has no gxserver connection (no CLI actions, "Connect to a computer
/// to manage its agent CLIs."); the CLI states have one.
pub(super) fn gxserver_rpc_available(state: &str) -> bool {
    !matches!(
        state,
        "agents" | "agents-hooks" | "agents-expanded" | "agents-off" | "agents-loading"
    )
}

/// The Settings story's `agentHookStatus`.
fn hook_status(installed_all: bool) -> Value {
    let agents: Vec<Value> = settings_catalog()
        .module_value(module::SIDEBAR_AGENTS, "DEFAULT_SIDEBAR_AGENTS")
        .and_then(Value::as_array)
        .map(|agents| {
            agents
                .iter()
                .enumerate()
                .map(|(index, agent)| {
                    let agent_id = agent["agentId"].as_str().unwrap_or_default();
                    let command = agent["command"].as_str().unwrap_or_default();
                    let cli = command.split(' ').next().unwrap_or(command);
                    let cli_installed = index < 10;
                    let installed = index < 4 || (installed_all && cli_installed);
                    json!({
                        "agentId": agent_id,
                        "cliCommand": cli,
                        "cliInstalled": cli_installed,
                        "detail": if installed { "Hook config is installed." } else { "Hook config is not installed." },
                        "hookInstalled": installed,
                        "paths": [format!("~/.ghostex/mock-hooks/{agent_id}.json")],
                        "status": if installed { "installed" } else if cli_installed { "missing" } else { "cliMissing" },
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    json!({
        "agents": agents,
        "generatedAt": "2026-05-27T04:17:00.000Z",
        "hookStateDirectory": "~/.ghostexterm",
        "notifyHookPath": "~/.ghostexterm/notify-agent-status.js",
        "type": "agentHookStatus",
    })
}

pub(super) fn answers(message: &Value) -> Vec<Value> {
    if state() == "agents-loading" {
        return Vec::new();
    }
    match message.get("type").and_then(Value::as_str) {
        Some("requestAgentHookStatus") | Some("uninstallAgentHooks") => vec![hook_status(false)],
        Some("installAgentHooks") => vec![hook_status(true)],
        _ => Vec::new(),
    }
}

/// One agent's CLI state in the preview.
fn cli_state(agent_id: &str) -> Value {
    // A lived-in page has every program it uses, and nothing failed.
    let list = state().starts_with("agents-list");
    if list
        && matches!(agent_id, "copilot" | "opencode" | "antigravity")
        && !(state() == "agents-list-broken" && agent_id == "opencode")
    {
        return json!({
            "agentId": agent_id, "platform": "linux",
            "executablePath": format!("/home/you/.local/bin/{agent_id}"), "version": "1.4.2",
            "latestVersion": "1.4.2", "updateAvailable": false, "detectedMethodId": "npm",
            "methods": [{ "id": "npm", "label": "npm", "command": format!("npm install -g {agent_id}@latest") }],
        });
    }
    if list && agent_id == "grok" && state() != "agents-list-broken" {
        return json!({
            "agentId": "grok", "platform": "linux",
            "executablePath": "/home/you/.local/bin/grok", "version": "grok 0.2.93",
            "latestVersion": "0.2.93", "updateAvailable": false, "detectedMethodId": "native",
            "methods": [{ "id": "native", "label": "Official installer", "command": "grok update" }],
        });
    }
    let npm = |package: &str| json!({ "id": "npm", "label": "npm", "command": format!("npm install -g {package}@latest") });
    if state() == "agents-cli-pacman" {
        let pacman = |agent: &str, name: &str, package: &str| json!({ "id": "pacman", "label": "pacman", "command": format!("sudo pacman -S {package}"), "unavailableReason": format!("Needs the password on this computer: Run in terminal opens a terminal there that asks for it."), "runInTerminal": format!("agentSystemUpdate:{agent}"), "name": name });
        match agent_id {
            "claude" => {
                return json!({
                    "agentId": "claude", "platform": "linux",
                    "executablePath": "/usr/bin/claude", "version": "2.1.345 (Claude Code)",
                    "latestVersion": "2.1.346", "updateAvailable": true, "detectedMethodId": "pacman",
                    "methods": [pacman("claude", "Claude", "claude-code")],
                    "noPasswordSwitch": { "name": "Claude", "manager": "pacman", "package": "claude-code", "installer": "Official installer", "folder": "~/.local/bin" },
                });
            }
            "codex" => {
                return json!({
                    "agentId": "codex", "platform": "linux",
                    "executablePath": "/home/you/.local/bin/codex", "version": "codex-cli 0.177.3",
                    "latestVersion": "0.177.3", "updateAvailable": false, "detectedMethodId": "native",
                    "methods": [{ "id": "native", "label": "Official installer", "command": "codex update" }],
                    "systemCopyLeft": { "name": "Codex", "manager": "pacman", "package": "openai-codex", "path": "/usr/bin/codex", "ownCopy": "/home/you/.local/bin/codex" },
                });
            }
            _ => {}
        }
    }
    match agent_id {
        "codex" => json!({
            "agentId": "codex", "platform": "windows",
            "executablePath": "C:\\Users\\you\\AppData\\Roaming\\npm\\codex.cmd",
            "version": "codex-cli 0.50.0", "latestVersion": "0.50.0", "updateAvailable": false,
            "detectedMethodId": "npm",
            "methods": [npm("@openai/codex")],
        }),
        "claude" => json!({
            "agentId": "claude", "platform": "macos",
            "executablePath": "/home/you/.local/share/mise/installs/claude/2.1.267/claude",
            "version": "Claude Code 2.1.267", "latestVersion": "2.1.300", "updateAvailable": true,
            "detectedMethodId": "mise",
            "methods": [{ "id": "mise", "label": "mise", "command": "mise upgrade --bump --no-prune --yes 'claude'" }],
        }),
        "pi" => json!({
            "agentId": "pi", "platform": "linux",
            "executablePath": "/home/you/.local/bin/pi", "version": "0.84.1",
            "methods": [
                npm("--ignore-scripts @earendil-works/pi-coding-agent"),
                { "id": "bun", "label": "bun", "command": "bun install -g @earendil-works/pi-coding-agent@latest" }
            ],
        }),
        "grok" => json!({
            "agentId": "grok", "platform": "macos",
            "executablePath": "/Users/you/.local/bin/grok", "version": "grok 0.2.93",
            "detectedMethodId": "native",
            "methods": [{ "id": "native", "label": "Official installer", "command": "grok update" }],
            "job": {
                "id": "failed", "status": "failed", "operation": "update", "command": "grok update",
                "output": "Checking for updates…\nDownload failed: connection timed out.",
                "error": "Command exited with exit status: 1.",
                "runInTerminal": "agentCli:grok",
            },
        }),
        "zcode" => json!({
            "agentId": "zcode", "platform": "macos",
            "methods": [
                { "id": "mise", "label": "mise", "command": "mise use --global --yes 'npm:zcode-app-cli[prerelease=true]@latest'" },
                npm("zcode-app-cli")
            ],
        }),
        "qoder" if state() == "agents-cli-running" => json!({
            "agentId": "qoder", "platform": "windows",
            "methods": [npm("@qoder-ai/qodercli")],
            "job": {
                "id": "qoder-install", "status": "running", "operation": "install",
                "command": "npm install -g @qoder-ai/qodercli@latest",
                "output": "Downloading CLI package…\n\u{1b}[32madded 312 packages\u{1b}[0m in 9s\n",
            },
        }),
        other => json!({
            "agentId": other, "platform": "windows",
            "methods": [npm(other)],
        }),
    }
}

/// A scripted `/api/agentCliMaintenance`.
pub(super) fn rpc(params: &Value) -> Result<Value, String> {
    let agent_id = params
        .get("agentId")
        .and_then(Value::as_str)
        .unwrap_or_default();
    match params.get("action").and_then(Value::as_str) {
        Some("list") => {
            let agents: Vec<Value> = [
                "codex",
                "claude",
                "cursor",
                "pi",
                "opencode",
                "copilot",
                "droid",
                "grok",
                "antigravity",
                "amp",
                "hermes-agent",
                "mastra",
                "zcode",
            ]
            .iter()
            .map(|agent_id| cli_state(agent_id))
            .collect();
            Ok(json!({ "agents": agents }))
        }
        Some("read") | Some("addToPath") => Ok(cli_state(agent_id)),
        Some("start") => {
            let mut state = cli_state(agent_id);
            state["job"] = json!({
                "id": format!("job-{agent_id}"),
                "command": "npm install -g",
                "operation": params.get("operation").cloned().unwrap_or(json!("install")),
                "status": "running",
                "output": "Downloading CLI package…\n",
            });
            Ok(state)
        }
        _ => Err("The CLI request failed.".to_string()),
    }
}
