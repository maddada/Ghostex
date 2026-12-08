//! Preview host for the native Onboarding, mirroring packages/core-ui/onboarding/onboarding-modal.stories.tsx (deleted 2026-10-01).
//! States (`GHOSTEX_NATIVE_MODAL_DEMO_STATE`), each the story of the same name: `welcome` (default),
//! `welcome-coordinators`, `welcome-mobile`, `agents`, `agents-scanning`, `agents-already-connected`,
//! `agents-none-installed`, `agents-install-available`, `agents-install-partial`,
//! `agents-installing`, `agents-install-failed`, `agents-integration`, `agents-guide`,
//! `agents-antigravity` (Antigravity installed and the default), `agents-default-missing` (the
//! stored default is Codex, which isn't installed; Claude and Cursor are), `agents-signed-out` (the chosen
//! agent is not signed in), `agents-signing-in` (presses Sign in
//! after 1.5s; the browser sign-in finishes 4s later),
//! `permissions`, `permissions-notice` (the Permissions step with the Skip permissions notice open),
//! `workspace`, `workspace-no-browser-skill`, `workspace-agents`, `workspace-docs`,
//! `workspace-code`, `workspace-kanban`, `workspace-automate`, the Workspace panel's Fast Computer &
//! Browser use preview `computer-use` (off), `computer-use-installing`, `computer-use-permissions`,
//! `computer-use-on`, `setup-failed` (a failed setup step's card with Retry and Copy details), `mobile`, `mobile-no-notify-send`, `mobile-after-setup` (both after-setup
//! switches on), `get-started`, `get-started-with-projects`, `get-started-light` (Light with Teal,
//! for the live preview), `get-started-terminal-glass` (Terminal, Indigo, transparency on),
//! `get-started-ascii`, `get-started-dither`, `get-started-light-ascii`, `get-started-light-dither`
//! (Window art picked; the tiles draw the artwork a local Ghostex downloaded),
//! `get-started-mono-tint` (a Picture in Black and white under the Red theme),
//! and the first-run intro video page: `intro-video` (the still with a play button),
//! `intro-video-play` (presses Play after 1s: the real player in the system web view),
//! `intro-video-offline`, `intro-video-no-web-view` (what Linux shows), `intro-video-continue`
//! (presses Continue after 6s).
//! The host simulates the app: detection answers at once (after 1.4s on a rescan), the helper
//! install connects after 0.9s, CLI installs finish a few seconds after they start, Fast Computer &
//! Browser use asks for permission after 1.8s, and closing the flow quits the demo. `GHOSTEX_ONBOARDING_DEMO_SIZE=WxH`
//! opens the window at another size.
use super::onboarding::model::{COLOURFULNESS_LAST_POSITION, colourfulness_points};
use super::onboarding::*;
use gpui::{App, AppContext as _, Entity, WindowHandle};
use gpui_component::Root;
use serde_json::{Value, json};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::time::Duration;

const CATALOG: [(&str, &str, &str); 23] = [
    ("codex", "Codex", "codex"),
    ("claude", "Claude", "claude"),
    ("cursor", "Cursor CLI", "cursor-cli"),
    ("pi", "Pi Agent", "pi"),
    ("opencode", "OpenCode", "opencode"),
    ("copilot", "Copilot", "copilot"),
    ("droid", "Factory Droid", "factory-droid"),
    ("grok", "Grok Build", "grok-build"),
    ("antigravity", "Antigravity", "antigravity-cli"),
    ("amp", "Amp CLI", "amp-cli"),
    ("hermes-agent", "Hermes Agent", "hermes-agent"),
    ("rovodev", "Rovo Dev", "rovo-dev"),
    ("codebuddy", "CodeBuddy", "codebuddy"),
    ("qoder", "Qoder", "qoder"),
    ("kiro", "Kiro CLI", "kiro"),
    ("omp", "OMP", "omp"),
    ("kimi", "Kimi Code", "kimi"),
    ("openclaude", "OpenClaude", "openclaude"),
    ("command-code", "Command Code", "command-code"),
    ("devin", "Devin", "devin"),
    ("mastra", "Mastra Code", "mastra"),
    ("zcode", "ZCode", "zcode"),
    ("empryo", "Empryo", "empryo"),
];

const STORY_OUTPUT: [&str; 5] = [
    "Resolving latest release…",
    "Downloading package (24.1 MB)…",
    "Verifying checksum…",
    "Linking binary into ~/.local/bin",
    "Done. Run the CLI once to sign in.",
];

fn catalog() -> Vec<CatalogAgent> {
    CATALOG
        .iter()
        .map(|(agent_id, name, icon)| CatalogAgent {
            agent_id: agent_id.to_string(),
            name: name.to_string(),
            icon: icon.to_string(),
        })
        .collect()
}

fn theme_table() -> ThemeTable {
    let fixture: Value =
        serde_json::from_str(include_str!("onboarding_theme.json")).unwrap_or_default();
    let hex = |value: &Value| {
        value
            .as_str()
            .and_then(|text| u32::from_str_radix(text.trim_start_matches('#'), 16).ok())
            .unwrap_or(0)
    };
    let presets = |key: &str| {
        fixture
            .get(key)
            .and_then(Value::as_array)
            .map(|items| {
                items
                    .iter()
                    .map(|item| {
                        let chrome = item
                            .get("chrome")
                            .and_then(Value::as_array)
                            .map(|chrome| chrome.iter().map(hex).collect::<Vec<_>>())
                            .unwrap_or_default();
                        ThemeSwatchPreset {
                            value: item
                                .get("value")
                                .and_then(Value::as_str)
                                .unwrap_or("gray")
                                .to_string(),
                            // The fixture holds the five named points; in-between positions show the nearest.
                            chrome: (0..=COLOURFULNESS_LAST_POSITION)
                                .map(|position| {
                                    chrome.get((position + 4) / 8).copied().unwrap_or(0)
                                })
                                .collect(),
                            accent: item.get("accent").map(hex).unwrap_or(0),
                        }
                    })
                    .collect()
            })
            .unwrap_or_default()
    };
    ThemeTable {
        dark: presets("dark"),
        light: presets("light"),
        colourfulness_patches: fixture
            .get("patches")
            .and_then(Value::as_array)
            .map(|patches| {
                let named: Vec<_> = patches
                    .iter()
                    .filter_map(|patch| patch.as_object().cloned())
                    .collect();
                (0..=COLOURFULNESS_LAST_POSITION)
                    .filter_map(|position| {
                        let mut patch = named.get((position + 4) / 8)?.clone();
                        let points = json!(colourfulness_points(position));
                        patch.insert("themeSidebarContrast".into(), points.clone());
                        patch.insert("themeWorkAreaContrast".into(), points);
                        Some(patch)
                    })
                    .collect()
            })
            .unwrap_or_default(),
    }
}

/// The story's `mockAgents` as the host's `agentHookStatus` payload.
/// Claude Code, Codex and OpenCode are followed without a hook (`notRequired`), as gxserver
/// reports them while Use agent hooks is off; every other agent needs its helper.
fn hook_status(installed: &HashSet<String>, hooks: bool, complete: bool) -> Value {
    let home = std::env::var("HOME").unwrap_or_else(|_| "/Users/you".to_string());
    json!({
        "type": "agentHookStatus",
        "complete": complete,
        "agents": CATALOG.iter().map(|(agent_id, _, _)| {
            let is_installed = installed.contains(*agent_id);
            let hook_free = matches!(*agent_id, "claude" | "codex" | "opencode");
            let status = if !is_installed {
                "cliMissing"
            } else if hook_free {
                "notRequired"
            } else if hooks {
                "installed"
            } else {
                "missing"
            };
            json!({
                "agentId": agent_id,
                "cliInstalled": is_installed,
                "hookInstalled": is_installed && hooks && !hook_free,
                "hookFree": hook_free,
                "status": status,
                "paths": [format!("{home}/.{agent_id}/hooks.json")],
                "detail": if is_installed { format!("/opt/homebrew/bin/{agent_id}") } else { "CLI was not found on PATH.".to_string() },
            })
        }).collect::<Vec<_>>(),
    })
}

fn story_methods(agent_id: &str) -> Vec<Value> {
    match agent_id {
        "claude" => vec![
            json!({ "id": "native", "label": "Official installer", "command": "curl -fsSL https://claude.ai/install.sh | bash" }),
            json!({ "id": "npm", "label": "npm", "command": "npm install -g @anthropic-ai/claude-code@latest" }),
            json!({ "id": "brew", "label": "Homebrew", "command": "brew install --cask claude-code" }),
        ],
        "codex" => vec![
            json!({ "id": "npm", "label": "npm", "command": "npm install -g @openai/codex@latest" }),
            json!({ "id": "brew", "label": "Homebrew", "command": "brew install --cask codex" }),
        ],
        "cursor" => vec![
            json!({ "id": "native", "label": "Official installer", "command": "curl -fsSL https://cursor.com/install | bash" }),
        ],
        _ => vec![
            json!({ "id": "npm", "label": "npm", "command": format!("npm install -g {agent_id}@latest") }),
        ],
    }
}

struct DemoHost {
    window: Option<WindowHandle<Root>>,
    view: Option<Entity<GpuiOnboardingWindow>>,
    settings: serde_json::Map<String, Value>,
    installed: HashSet<String>,
    hooks: bool,
    rescan_answers: bool,
    installed_now: HashSet<String>,
    jobs: HashMap<String, Value>,
    cli_status: Value,
    /// The chosen agent's simulated sign-in: signed in, and whether a browser sign-in runs.
    signed_in: bool,
    signing_in: bool,
}

fn with_view(
    host: &Rc<RefCell<DemoHost>>,
    cx: &mut App,
    update: impl FnOnce(&mut GpuiOnboardingWindow, &mut gpui::Context<GpuiOnboardingWindow>) + 'static,
) {
    let (window, view) = {
        let host = host.borrow();
        (host.window, host.view.clone())
    };
    let (Some(window), Some(view)) = (window, view) else {
        return;
    };
    let _ = window.update(cx, |_, _, cx| view.update(cx, |view, cx| update(view, cx)));
}

fn later(cx: &mut App, delay: Duration, run: impl FnOnce(&mut App) + 'static) {
    cx.spawn(async move |cx| {
        cx.background_executor().timer(delay).await;
        cx.update(run);
    })
    .detach();
}

fn cli_state(host: &DemoHost, agent_id: &str) -> Value {
    let mut state = json!({
        "agentId": agent_id,
        "platform": "windows",
        "methods": story_methods(agent_id),
    });
    if host.installed_now.contains(agent_id) {
        state["executablePath"] = json!(format!("/opt/homebrew/bin/{agent_id}"));
    }
    if let Some(job) = host.jobs.get(agent_id) {
        state["job"] = job.clone();
    }
    state
}

pub(super) fn open(demo: &super::DemoEnv, cx: &mut App) {
    if super::env("GHOSTEX_NATIVE_MODAL_DEMO_HEADLESS") == "1" {
        set_still_frames();
    }
    let state = demo.state.as_str();
    let (
        initial_panel,
        installed,
        hooks,
        cli,
        computer_use,
        browser_skill,
        has_projects,
        loading,
    ): (
        InitialPanel,
        &[&str],
        bool,
        &str,
        &str,
        bool,
        bool,
        bool,
    ) = {
        let three: &[&str] = &["claude", "codex", "opencode", "antigravity"];
        // Antigravity installed and picked as the default (Chief of Staff runs on it).
        let with_antigravity: &[&str] = &["claude", "codex", "antigravity"];
        match state {
            "agents-default-missing" => (
                InitialPanel::Panel(1),
                &["claude", "cursor"],
                false,
                "none",
                "off",
                true,
                false,
                false,
            ),
            "agents-antigravity" => (
                InitialPanel::Panel(1),
                with_antigravity,
                false,
                "none",
                "off",
                true,
                false,
                false,
            ),
            "agents" | "agents-guide" | "agents-integration" | "agents-signed-out"
            | "agents-signing-in" | "agents-background-notice" => (
                InitialPanel::Panel(1),
                three,
                false,
                "none",
                "off",
                true,
                false,
                false,
            ),
            "agents-scanning" => (
                InitialPanel::Panel(1),
                three,
                false,
                "none",
                "off",
                true,
                false,
                true,
            ),
            "agents-already-connected" => (
                InitialPanel::Panel(1),
                three,
                true,
                "none",
                "off",
                true,
                false,
                false,
            ),
            "agents-none-installed" => (
                InitialPanel::Panel(1),
                &[],
                false,
                "none",
                "off",
                true,
                false,
                false,
            ),
            "agents-install-available" => (
                InitialPanel::Panel(1),
                &[],
                false,
                "ready",
                "off",
                true,
                false,
                false,
            ),
            "agents-install-partial" => (
                InitialPanel::Panel(1),
                &["codex"],
                false,
                "ready",
                "off",
                true,
                false,
                false,
            ),
            "agents-installing" => (
                InitialPanel::Panel(1),
                &[],
                false,
                "installing",
                "off",
                true,
                false,
                false,
            ),
            "agents-install-failed" => (
                InitialPanel::Panel(1),
                &[],
                false,
                "failed",
                "off",
                true,
                false,
                false,
            ),
            "permissions" | "permissions-notice" => (
                InitialPanel::Panel(3),
                three,
                false,
                "none",
                "off",
                true,
                false,
                false,
            ),
            "get-started" | "preferences" | "get-started-light" | "get-started-glass"
            | "get-started-ascii" | "get-started-dither" | "get-started-light-ascii"
            | "get-started-light-dither" | "get-started-mono-tint" => (
                InitialPanel::Panel(4),
                three,
                false,
                "none",
                "off",
                true,
                false,
                false,
            ),
            "get-started-with-projects" => (
                InitialPanel::Panel(4),
                three,
                false,
                "none",
                "off",
                true,
                true,
                false,
            ),
            // The Import chats step, with the demo's made-up chats (updates_menu_app.rs `gx_rpc`).
            "import-chats" => (
                InitialPanel::Panel(2),
                three,
                false,
                "none",
                "off",
                true,
                false,
                false,
            ),
            "first-chat" => (
                InitialPanel::Panel(5),
                three,
                false,
                "none",
                "off",
                true,
                false,
                false,
            ),
            "first-chat-with-projects" => (
                InitialPanel::Panel(5),
                three,
                false,
                "none",
                "off",
                true,
                true,
                false,
            ),
            _ => (
                InitialPanel::Panel(1),
                three,
                false,
                "none",
                "off",
                true,
                false,
                false,
            ),
        }
    };
    let mut settings = serde_json::Map::new();
    settings.insert(
        "defaultPromptAgentId".into(),
        json!(if state == "agents-antigravity" {
            "antigravity"
        } else if state == "agents-default-missing" {
            "codex"
        } else {
            "claude"
        }),
    );
    settings.insert("codeViewTabHidden".into(), json!(true));
    settings.insert("kanbanViewTabHidden".into(), json!(true));
    settings.insert("automateViewTabHidden".into(), json!(true));
    if let Some(view) = state
        .strip_prefix("workspace-")
        .filter(|view| *view != "no-browser-skill")
    {
        let key = match view {
            "code" => Some("codeViewTabHidden"),
            "kanban" => Some("kanbanViewTabHidden"),
            "automate" => Some("automateViewTabHidden"),
            _ => None,
        };
        if let Some(key) = key {
            settings.insert(key.into(), json!(false));
        }
    }
    if let Ok(raw) = std::env::var("GHOSTEX_NATIVE_MODAL_DEMO_SETTINGS")
        && let Ok(Value::Object(overrides)) = serde_json::from_str::<Value>(&raw)
    {
        for (key, value) in overrides {
            settings.insert(key, value);
        }
    }
    let mut jobs = HashMap::new();
    if cli == "installing" {
        jobs.insert(
            "claude".to_string(),
            json!({ "id": "story-running", "operation": "install", "command": "curl -fsSL https://claude.ai/install.sh | bash", "status": "running", "output": format!("{}\n{}\n", STORY_OUTPUT[0], STORY_OUTPUT[1]) }),
        );
    }
    if cli == "failed" {
        jobs.insert(
            "claude".to_string(),
            json!({ "id": "story-failed", "operation": "install", "command": "npm install -g @anthropic-ai/claude-code@latest", "status": "failed", "output": "npm ERR! code EACCES\nnpm ERR! syscall mkdir\nnpm ERR! path /usr/local/lib/node_modules/@anthropic-ai\n", "error": "Command exited with exit status: 243.", "runInTerminal": "agentCli:claude" }),
        );
    }
    let cli_status = match computer_use {
        "on" => {
            json!({ "type": "ghostexCliStatus", "browserSkillInstalled": browser_skill, "cuaDriverInstalled": true, "computerUseSkillInstalled": true, "cuaDriverAccessibilityPermissionGranted": true, "cuaDriverScreenRecordingPermissionGranted": true })
        }
        "permissions" => {
            json!({ "type": "ghostexCliStatus", "browserSkillInstalled": browser_skill, "cuaDriverInstalled": true, "computerUseSkillInstalled": true, "cuaDriverAccessibilityPermissionGranted": false, "cuaDriverScreenRecordingPermissionGranted": false })
        }
        _ => {
            json!({ "type": "ghostexCliStatus", "browserSkillInstalled": browser_skill, "cuaDriverInstalled": false, "computerUseSkillInstalled": false })
        }
    };
    let host_state = Rc::new(RefCell::new(DemoHost {
        window: None,
        view: None,
        settings: settings.clone(),
        installed: installed.iter().map(|id| id.to_string()).collect(),
        hooks,
        rescan_answers: !loading,
        installed_now: HashSet::new(),
        jobs,
        cli_status,
        signed_in: !matches!(state, "agents-signed-out" | "agents-signing-in"),
        signing_in: false,
    }));
    let host_for_commands = host_state.clone();
    let host: OnboardingHost = Rc::new(move |command, cx: &mut App| {
        let host = host_for_commands.clone();
        match command {
            OnboardingCommand::UpdateSettings(patch) => {
                let patch_echo = patch.clone();
                let snapshot = {
                    let mut state = host.borrow_mut();
                    for (key, value) in patch {
                        state.settings.insert(key, value);
                    }
                    state.settings.clone()
                };
                eprintln!("updateSettings {}", Value::Object(patch_echo));
                cx.defer(move |cx| {
                    let settings = demo_settings(&snapshot);
                    with_view(&host, cx, move |view, cx| {
                        view.receive_settings(settings, cx)
                    });
                });
            }
            OnboardingCommand::PickWindowArtImage { light } => {
                eprintln!("pickWindowArtImage light={light}");
            }
            OnboardingCommand::RescanAgents => {
                let (answers, first) = {
                    let state = host.borrow();
                    (state.rescan_answers, state.view.is_none())
                };
                let delay = if first {
                    Duration::from_millis(0)
                } else {
                    Duration::from_millis(1400)
                };
                later(cx, delay, move |cx| {
                    // `agents-scanning` keeps the walk open: the result is a partial post.
                    let payload = {
                        let state = host.borrow();
                        let mut installed = state.installed.clone();
                        installed.extend(state.installed_now.iter().cloned());
                        hook_status(&installed, state.hooks, answers)
                    };
                    with_view(&host, cx, move |view, cx| {
                        view.receive_agent_hook_status(payload, cx)
                    });
                });
            }
            OnboardingCommand::RequestCliStatus => {
                later(cx, Duration::from_millis(0), move |cx| {
                    let payload = host.borrow().cli_status.clone();
                    with_view(&host, cx, move |view, cx| {
                        view.receive_cli_status(payload, cx)
                    });
                });
            }
            OnboardingCommand::InstallAgentHooks(agent_ids) => {
                eprintln!("installAgentHooks {agent_ids:?}");
                later(cx, Duration::from_millis(900), move |cx| {
                    let payload = {
                        let mut state = host.borrow_mut();
                        state.hooks = true;
                        let mut installed = state.installed.clone();
                        installed.extend(state.installed_now.iter().cloned());
                        let mut payload = hook_status(&installed, true, true);
                        payload
                            .as_object_mut()
                            .map(|payload| payload.remove("complete"));
                        payload
                    };
                    with_view(&host, cx, move |view, cx| {
                        view.receive_agent_hook_status(payload, cx)
                    });
                });
            }
            OnboardingCommand::InstallComputerUse { install_driver } => {
                eprintln!("installComputerUse driver={install_driver}");
                later(cx, Duration::from_millis(1800), move |cx| {
                    let payload = {
                        let mut state = host.borrow_mut();
                        state.cli_status["cuaDriverInstalled"] = json!(true);
                        state.cli_status["computerUseSkillInstalled"] = json!(true);
                        // The same cua-driver skill is browser use too (2026-11-20).
                        state.cli_status["browserSkillInstalled"] = json!(true);
                        state.cli_status["cuaDriverAccessibilityPermissionGranted"] = json!(false);
                        state.cli_status["cuaDriverScreenRecordingPermissionGranted"] =
                            json!(false);
                        state.cli_status.clone()
                    };
                    with_view(&host, cx, move |view, cx| {
                        view.receive_cli_status(payload, cx)
                    });
                });
            }
            OnboardingCommand::OpenAccessibilityPreferences
            | OnboardingCommand::OpenScreenRecordingPreferences => {
                let payload = {
                    let mut state = host.borrow_mut();
                    state.cli_status["cuaDriverAccessibilityPermissionGranted"] = json!(true);
                    state.cli_status["cuaDriverScreenRecordingPermissionGranted"] = json!(true);
                    state.cli_status.clone()
                };
                cx.defer(move |cx| {
                    with_view(&host, cx, move |view, cx| {
                        view.receive_cli_status(payload, cx)
                    })
                });
            }
            OnboardingCommand::OpenExternalUrl(url) => eprintln!("open {url}"),
            OnboardingCommand::IntroVideoSeen => eprintln!("introVideoSeen"),
            OnboardingCommand::OpenShownCommandTerminal(command_id) => {
                eprintln!("openShownCommandTerminal {command_id}")
            }
            OnboardingCommand::RetrySetupStep(command) => eprintln!("retrySetupStep {command}"),
            OnboardingCommand::Finish(target, after) => {
                eprintln!("finish -> {target:?}, after setup {after:?}");
                cx.quit();
            }
            // Sign-in starts finish 4s later; a status answers at once.
            OnboardingCommand::AgentSignIn {
                agent_id,
                operation,
            } => {
                let answer = {
                    let mut state = host.borrow_mut();
                    match operation {
                        "start" => state.signing_in = true,
                        "cancel" => state.signing_in = false,
                        _ => {}
                    }
                    json!({
                        "agentId": agent_id,
                        "signedIn": state.signed_in,
                        "signingIn": state.signing_in,
                        "signInUrl": if agent_id == "antigravity" {
                            "https://accounts.google.com/o/oauth2/auth?state=demo"
                        } else {
                            "https://claude.ai/oauth/authorize?code=true"
                        },
                        "signInFailed": false,
                        "takesCode": agent_id != "codex",
                        "signInId": state.signing_in.then_some("demo-1"),
                    })
                };
                if operation == "start" {
                    let host = host.clone();
                    later(cx, Duration::from_secs(4), move |_| {
                        let mut state = host.borrow_mut();
                        state.signing_in = false;
                        state.signed_in = true;
                    });
                }
                let id = agent_id.clone();
                later(cx, Duration::from_millis(400), move |cx| {
                    with_view(&host, cx, move |view, cx| {
                        view.receive_agent_sign_in(&id, Some(answer), cx)
                    })
                });
            }
            // A code always finishes the demo's sign-in.
            OnboardingCommand::AgentSignInCode { agent_id, .. } => {
                let answer = {
                    let mut state = host.borrow_mut();
                    state.signing_in = false;
                    state.signed_in = true;
                    json!({
                        "agentId": agent_id,
                        "signedIn": true,
                        "signingIn": false,
                        "signInUrl": null,
                        "signInFailed": false,
                    })
                };
                let id = agent_id.clone();
                later(cx, Duration::from_millis(400), move |cx| {
                    with_view(&host, cx, move |view, cx| {
                        view.receive_agent_sign_in_code(&id, Ok(answer), cx)
                    })
                });
            }
            OnboardingCommand::Leave => {
                eprintln!("leave -> addProject");
                cx.quit();
            }
            OnboardingCommand::AgentCli {
                request_id,
                agent_id,
                request,
            } => {
                let result = {
                    let mut state = host.borrow_mut();
                    match &request {
                        AgentCliRequest::Start { method_id } => {
                            if state.jobs.values().any(|job| {
                                job.get("status").and_then(Value::as_str) == Some("running")
                            }) {
                                Err("Another CLI install or update is still running. Wait for it to finish.".to_string())
                            } else {
                                let command = story_methods(&agent_id)
                                    .into_iter()
                                    .find(|method| {
                                        method.get("id").and_then(Value::as_str)
                                            == Some(method_id.as_str())
                                    })
                                    .and_then(|method| {
                                        method
                                            .get("command")
                                            .and_then(Value::as_str)
                                            .map(str::to_string)
                                    })
                                    .unwrap_or_default();
                                let job_id = format!("story-{agent_id}-{request_id}");
                                state.jobs.insert(
                                    agent_id.clone(),
                                    json!({ "id": job_id, "operation": "install", "command": command, "status": "running", "output": "" }),
                                );
                                for (index, line) in STORY_OUTPUT.iter().enumerate() {
                                    let host = host.clone();
                                    let agent_id = agent_id.clone();
                                    let job_id = job_id.clone();
                                    later(
                                        cx,
                                        Duration::from_millis(1100 * (index as u64 + 1)),
                                        move |_| {
                                            let mut state = host.borrow_mut();
                                            let last = index == STORY_OUTPUT.len() - 1;
                                            // `GHOSTEX_ONBOARDING_DEMO_FAIL_AGENT=<id>`: that agent's install fails, to preview the Install guide's failed row.
                                            let fails =
                                                std::env::var("GHOSTEX_ONBOARDING_DEMO_FAIL_AGENT")
                                                    .ok()
                                                    .as_deref()
                                                    == Some(agent_id.as_str());
                                            if last && fails {
                                                if let Some(job) = state.jobs.get_mut(&agent_id) {
                                                    let output = format!(
                                                        "{}npm error code EACCES\nnpm error syscall mkdir\nnpm error path /usr/local/lib/node_modules\nnpm error The operation was rejected by your operating system.\n",
                                                        job.get("output")
                                                            .and_then(Value::as_str)
                                                            .unwrap_or_default()
                                                    );
                                                    job["output"] = json!(output);
                                                    job["status"] = json!("failed");
                                                    job["error"] = json!(
                                                        "npm could not write to /usr/local/lib/node_modules (EACCES)."
                                                    );
                                                    job["runInTerminal"] =
                                                        json!(format!("agentCli:{agent_id}"));
                                                }
                                                return;
                                            }
                                            if last {
                                                state.installed_now.insert(agent_id.clone());
                                            }
                                            if let Some(job) = state.jobs.get_mut(&agent_id)
                                                && job.get("id").and_then(Value::as_str)
                                                    == Some(job_id.as_str())
                                            {
                                                let output = format!(
                                                    "{}{line}\n",
                                                    job.get("output")
                                                        .and_then(Value::as_str)
                                                        .unwrap_or_default()
                                                );
                                                job["output"] = json!(output);
                                                job["status"] = json!(if last {
                                                    "succeeded"
                                                } else {
                                                    "running"
                                                });
                                            }
                                        },
                                    );
                                }
                                Ok(cli_state(&state, &agent_id))
                            }
                        }
                        _ => Ok(cli_state(&state, &agent_id)),
                    }
                };
                later(cx, Duration::from_millis(120), move |cx| {
                    with_view(&host, cx, move |view, cx| {
                        view.receive_agent_cli_result(request_id, result, cx)
                    });
                });
            }
            OnboardingCommand::TelemetryStep(step) => eprintln!("onboardingStep {step}"),
        }
    });
    let config = OnboardingConfig {
        first_run: false,
        has_projects,
        settings: demo_settings(&settings),
        catalog: catalog(),
        theme: theme_table(),
        system_light: std::env::var("GHOSTEX_NATIVE_MODAL_DEMO_THEME")
            .is_ok_and(|theme| theme.trim() == "light"),
        cli_available: cli != "none",
        initial_panel,
        intro_video: state.starts_with("intro-video"),
        // The app shows it on macOS only; this state draws it anywhere.
        background_notice: state == "agents-background-notice",
        notification_problem: (state == "mobile-no-notify-send").then(|| {
            "This computer can't show alerts yet: install libnotify (the notify-send command)."
                .to_string()
        }),
        art_preview: Rc::new(|object, light, cx| {
            super::window_art_style::art_style_preview(
                object,
                light,
                |id, _light| async move { demo_art_bytes(id) },
                cx,
            )
            .map(|preview| ArtPreview {
                image: preview.image,
                base: preview.base,
                sidebar: preview.sidebar,
                work_area: preview.work_area,
            })
        }),
    };
    let host_for_window = host_state.clone();
    // `GHOSTEX_ONBOARDING_DEMO_SIZE=WxH` opens another window size, to check the stage scaling.
    let (width, height) = std::env::var("GHOSTEX_ONBOARDING_DEMO_SIZE")
        .ok()
        .and_then(|size| {
            let (width, height) = size.split_once('x')?;
            Some((width.trim().parse().ok()?, height.trim().parse().ok()?))
        })
        .unwrap_or((ONBOARDING_MODAL_WIDTH, ONBOARDING_MODAL_HEIGHT));
    let (window, view) = super::open_modal_window(
        width,
        height,
        move |window, cx| cx.new(|cx| GpuiOnboardingWindow::new(config, host, window, cx)),
        cx,
    );
    {
        let mut state = host_for_window.borrow_mut();
        state.window = Some(window);
        state.view = Some(view);
    }
    // States that start partway through an interaction.
    let host = host_for_window;
    match state {
        // A failed setup step's card (CDXC:Onboarding 2026-12-08 in helpers/os_cli/setup_failure.rs).
        "setup-failed" => with_view(&host, cx, |view, cx| {
            view.receive_setup_failure(
                "Cua Driver skill install failed",
                "Couldn't reach the download server. Check your internet connection, then try again.",
                Some(
                    "Step: Cua Driver skill install\nResult: exit code 6\nCommand: cua-driver skills install\n\nOutput:\ncurl: (6) Could not resolve host: github.com"
                        .to_string(),
                ),
                Some("installComputerUseSkill"),
                cx,
            )
        }),
        "agents-guide" => with_view(&host, cx, |view, cx| view.preview_open_install_guide(cx)),
        "permissions-notice" => with_view(&host, cx, |view, cx| view.preview_open_skip_notice(cx)),
        "get-started-light" => with_view(&host, cx, |view, cx| {
            let mut patch = serde_json::Map::new();
            patch.insert("sidebarTheme".into(), json!("plain-light"));
            patch.insert("lightThemePreset".into(), json!("teal"));
            view.preview_settings_patch(patch, cx)
        }),
        "get-started-ascii"
        | "get-started-dither"
        | "get-started-light-ascii"
        | "get-started-light-dither"
        | "get-started-mono-tint" => {
            let state = state.to_string();
            with_view(&host, cx, move |view, cx| {
                let mut patch = serde_json::Map::new();
                if state.starts_with("get-started-light") {
                    patch.insert("sidebarTheme".into(), json!("plain-light"));
                }
                let style = if state.ends_with("ascii") {
                    "ascii"
                } else if state.ends_with("dither") {
                    "dither"
                } else {
                    "picture"
                };
                patch.insert("windowArtStyle".into(), json!(style));
                if state == "get-started-mono-tint" {
                    // Black and white under a coloured theme: the artwork greys, the tint stays red.
                    patch.insert("windowArtMonochrome".into(), json!(true));
                    patch.insert("darkThemePreset".into(), json!("red"));
                }
                view.preview_settings_patch(patch, cx)
            })
        }
        "get-started-glass" => with_view(&host, cx, |view, cx| {
            let mut patch = serde_json::Map::new();
            patch.insert("sidebarTheme".into(), json!("dark-2"));
            patch.insert("darkThemePreset".into(), json!("indigo"));
            patch.insert("windowGlass".into(), json!("frosted"));
            patch.insert("windowGlassSidebarOpacityDark".into(), json!(60));
            patch.insert("windowGlassWorkAreaTintDark".into(), json!(70));
            view.preview_settings_patch(patch, cx)
        }),
        "agents-integration" => with_view(&host, cx, |view, cx| view.preview_right_tab(1, cx)),
        "intro-video-offline" => {
            with_view(&host, cx, |view, cx| view.preview_intro_video_offline(cx))
        }
        "intro-video-no-web-view" => with_view(&host, cx, |view, cx| {
            view.preview_intro_video_no_web_view(cx)
        }),
        "agents-signing-in" => later(cx, Duration::from_millis(1500), move |cx| {
            with_view(&host, cx, |view, cx| view.preview_start_sign_in(cx))
        }),
        "intro-video-play" => later(cx, Duration::from_secs(1), move |cx| {
            let (window, view) = {
                let host = host.borrow();
                (host.window, host.view.clone())
            };
            if let (Some(window), Some(view)) = (window, view) {
                let _ = window.update(cx, |_, window, cx| {
                    view.update(cx, |view, cx| view.preview_intro_video_play(window, cx))
                });
            }
        }),
        "intro-video-continue" => later(cx, Duration::from_secs(6), move |cx| {
            with_view(&host, cx, |view, cx| view.leave_intro_video(cx))
        }),
        _ => {}
    }
}

fn demo_settings(object: &serde_json::Map<String, Value>) -> OnboardingSettings {
    OnboardingSettings::from_object(object)
}

/// The artwork a Ghostex on this computer already downloaded (gxserver keeps it as
/// `<id>-<hash>.webp` in components/theme-art), or the folder `GHOSTEX_NATIVE_MODAL_DEMO_ART_DIR`
/// names, so the Appearance card's Window art tiles show real artwork in the demo.
fn demo_art_bytes(id: &str) -> Option<Vec<u8>> {
    let folder = std::env::var_os("GHOSTEX_NATIVE_MODAL_DEMO_ART_DIR")
        .map(std::path::PathBuf::from)
        .or_else(|| {
            std::env::var_os("HOME").map(|home| {
                std::path::PathBuf::from(home).join(".local/share/ghostex/components/theme-art")
            })
        })?;
    let prefix = format!("{id}-");
    std::fs::read_dir(folder).ok()?.flatten().find_map(|entry| {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        (name.starts_with(&prefix) && name.ends_with(".webp"))
            .then(|| std::fs::read(entry.path()).ok())
            .flatten()
    })
}
