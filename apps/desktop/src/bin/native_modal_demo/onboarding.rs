//! Preview host for the native Onboarding (the 2026-12-10 reference flow: Welcome, Customize how
//! Ghostex looks, Pick your agents, Setting your agents up, Sign in, Integrations & Permissions,
//! Bring your setup to Ghostex, Ghostex on your phone, You're all set). States
//! (`GHOSTEX_NATIVE_MODAL_DEMO_STATE`): `welcome` (default), `welcome-video` (the video popup,
//! without its web view), `look`, `pick` (Claude Code and Codex installed), `pick-none-installed`, `pick-codex` (only
//! Codex picked while it isn't installed), `pick-several` (Claude Code, Codex, Pi Agent and
//! OpenCode picked), `pick-more` (the More agents list with Claude Code, Pi Agent and OpenCode
//! picked), `pick-more-picked` (back on the four cards with only Pi Agent picked, from More agents;
//! OpenCode and Muse Code are installed, fx has no install method so it stays out of the list),
//! `pick-background-notice` (the macOS first-run line), `setting-up` (Codex picked and Next
//! pressed: its install runs), `setting-up-failed` (the install fails), `setting-up-several`
//! (Claude Code and Codex picked: Claude Code is ready, Codex installs, then the failure offers
//! Skip Codex when `setting-up-failed-several`), `sign-in` (signed out: the login starts on its
//! own), `signed-in`, `integrations` (none granted), `integrations-some` (two of three granted),
//! `permissions-sheet`, `permissions-drag` (Full Disk Access highlighted),
//! `permissions-granted` (Full Disk Access granted), `permissions-notifications` (the
//! pointer at macOS's banner), `permissions-notice` (the Skip permissions question open),
//! `migrate` (Bring your chats: Claude Code, the Claude app and Codex found), `migrate-importing`
//! (the import started), `migrate-none` (nothing found), `phone`, `phone-sheet`,
//! `phone-sheet-android`, `done`, `done-no-project`. The macOS permission card shows on every
//! platform here.
//! The host simulates the app: the agent scan answers at once (after 1.4s on a rescan), the helper
//! connects after 0.9s, an install finishes about 5.5s after it starts, a started sign-in finishes
//! 4s later, and closing the flow quits the demo.
use super::onboarding::*;
use gpui::{App, AppContext as _, Entity, WindowHandle};
use gpui_component::Root;
use serde_json::{Value, json};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::time::Duration;

/// The four agents onboarding offers.
const AGENTS: [&str; 4] = ["claude", "codex", "antigravity", "grok"];

const STORY_OUTPUT: [&str; 5] = [
    "Resolving latest release…",
    "Downloading package (24.1 MB)…",
    "Verifying checksum…",
    "Linking binary into ~/.local/bin",
    "Done.",
];

/// The agent the real scan has no row for (it has no CLI of its own).
const UNSCANNED: [&str; 1] = ["claude-cloud"];

fn hook_status(installed: &HashSet<String>, hooks: bool, complete: bool) -> Value {
    let roster = agent_roster();
    let more = roster
        .iter()
        .filter_map(|agent| agent.get("agentId").and_then(Value::as_str))
        .filter(|agent_id| !AGENTS.contains(agent_id) && !UNSCANNED.contains(agent_id));
    json!({
        "type": "agentHookStatus",
        "complete": complete,
        "agents": AGENTS.iter().copied().chain(more).map(|agent_id| {
            let is_installed = installed.contains(agent_id);
            let hook_free = matches!(agent_id, "claude" | "codex");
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
            })
        }).collect::<Vec<_>>(),
    })
}

/// gxserver's `agentRoster` for a new user: a saved `readSidebarHud { includeAgentRoster }` answer
/// when `GHOSTEX_NATIVE_MODAL_DEMO_ROSTER` names one, otherwise the built-in agents of the
/// Settings catalog without Cursor CLI, which gxserver leaves out (server/src/agents/retired.rs).
fn agent_roster() -> Vec<Value> {
    use crate::settings_modal::catalog::{module, settings_catalog};
    if let Ok(path) = std::env::var("GHOSTEX_NATIVE_MODAL_DEMO_ROSTER")
        && let Ok(text) = std::fs::read_to_string(path)
        && let Ok(answer) = serde_json::from_str::<Value>(&text)
        && let Some(roster) = answer
            .get("result")
            .unwrap_or(&answer)
            .get("agentRoster")
            .and_then(Value::as_array)
    {
        return roster.clone();
    }
    settings_catalog()
        .module_value(module::SIDEBAR_AGENTS, "DEFAULT_SIDEBAR_AGENTS")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|agent| agent.get("agentId").and_then(Value::as_str) != Some("cursor"))
        .map(|agent| {
            let mut entry = agent.clone();
            entry["isDefault"] = json!(true);
            entry["defaultName"] = agent.get("name").cloned().unwrap_or(Value::Null);
            // fx is the agent with no install method today (packages/shared/agent-cli-catalog.json).
            entry["canInstall"] = json!(agent.get("agentId").and_then(Value::as_str) != Some("fx"));
            entry
        })
        .collect()
}

/// Gx Air's ghost without its project's icon, which only the app draws.
fn plain_ghost(face: AirFace, _light: bool, _behind: gpui::Hsla, size: f32) -> gpui::AnyElement {
    use gpui::{IntoElement as _, ParentElement as _, Styled as _, div, px, rgb, svg};
    let layer = |path: String, color: u32| {
        svg()
            .absolute()
            .size(px(size))
            .path(path)
            .text_color(rgb(color))
    };
    div()
        .relative()
        .flex_none()
        .size(px(size))
        .child(layer("gbots/ghost.svg".into(), face.color))
        .child(layer(
            format!("gbots/face-{}.svg", face.expression),
            0x161616,
        ))
        .into_any_element()
}

struct DemoHost {
    window: Option<WindowHandle<Root>>,
    view: Option<Entity<GpuiOnboardingWindow>>,
    settings: serde_json::Map<String, Value>,
    installed: HashSet<String>,
    hooks: bool,
    jobs: HashMap<String, Value>,
    install_fails: bool,
    /// gxserver finds the computer offline: an install fails at once with `offline: true`.
    offline: bool,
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
        "methods": [{ "id": "npm", "label": "npm", "command": format!("npm install -g {agent_id}@latest") }],
    });
    if host.installed.contains(agent_id) {
        state["executablePath"] = json!(format!("/usr/local/bin/{agent_id}"));
    }
    if let Some(job) = host.jobs.get(agent_id) {
        state["job"] = job.clone();
    }
    state
}

/// Starts the simulated install of `agent_id`: a line of output every 1.1s, then done (or a
/// failure after the second line).
fn start_install(host: &Rc<RefCell<DemoHost>>, agent_id: &str, request_id: u64, cx: &mut App) {
    if host.borrow().offline {
        host.borrow_mut().jobs.insert(
            agent_id.to_string(),
            json!({ "id": format!("story-{agent_id}-{request_id}"), "operation": "install", "command": format!("npm install -g {agent_id}@latest"), "status": "failed", "output": "", "offline": true, "error": "Can't download Codex: this computer seems to be offline." }),
        );
        return;
    }
    host.borrow_mut().jobs.insert(
        agent_id.to_string(),
        json!({ "id": format!("story-{agent_id}-{request_id}"), "operation": "install", "command": format!("npm install -g {agent_id}@latest"), "status": "running", "output": "" }),
    );
    for (index, line) in STORY_OUTPUT.iter().enumerate() {
        let host = host.clone();
        let agent_id = agent_id.to_string();
        later(
            cx,
            Duration::from_millis(1100 * (index as u64 + 1)),
            move |_| {
                let mut state = host.borrow_mut();
                let fails = state.install_fails;
                let last = index == STORY_OUTPUT.len() - 1;
                let Some(job) = state.jobs.get_mut(&agent_id) else {
                    return;
                };
                if job.get("status").and_then(Value::as_str) != Some("running") {
                    return;
                }
                if fails && index == 1 {
                    job["output"] = json!("npm error code EACCES\nnpm error syscall mkdir\n");
                    job["status"] = json!("failed");
                    job["error"] =
                        json!("npm could not write to /usr/local/lib/node_modules (EACCES).");
                    job["runInTerminal"] = json!(format!("agentCli:{agent_id}"));
                    return;
                }
                let output = format!(
                    "{}{line}\n",
                    job.get("output")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                );
                job["output"] = json!(output);
                job["status"] = json!(if last { "succeeded" } else { "running" });
                if last {
                    state.installed.insert(agent_id.clone());
                }
            },
        );
    }
}

pub(super) fn open(demo: &super::DemoEnv, cx: &mut App) {
    let state = demo.state.as_str();
    let mut installed: HashSet<String> = match state {
        "pick-none-installed" => HashSet::new(),
        _ => ["claude", "codex", "opencode", "muse"]
            .iter()
            .map(|id| id.to_string())
            .collect(),
    };
    if matches!(
        state,
        "pick-codex"
            | "setting-up"
            | "setting-up-failed"
            | "setting-up-several"
            | "setting-up-failed-several"
            | "setting-up-offline"
            | "setting-up-later"
            | "setting-up-paused"
    ) {
        installed.remove("codex");
    }
    let mut settings = serde_json::Map::new();
    settings.insert("defaultPromptAgentId".into(), json!("claude"));
    settings.insert("agentSessionMode".into(), json!("chat"));
    settings.insert("analyticsEnabled".into(), json!(true));
    if let Ok(raw) = std::env::var("GHOSTEX_NATIVE_MODAL_DEMO_SETTINGS")
        && let Ok(Value::Object(overrides)) = serde_json::from_str::<Value>(&raw)
    {
        for (key, value) in overrides {
            settings.insert(key, value);
        }
    }
    let host_state = Rc::new(RefCell::new(DemoHost {
        window: None,
        view: None,
        settings: settings.clone(),
        installed,
        hooks: false,
        jobs: HashMap::new(),
        install_fails: matches!(state, "setting-up-failed" | "setting-up-failed-several"),
        offline: matches!(state, "setting-up-offline" | "setting-up-later"),
        signed_in: state != "sign-in",
        signing_in: false,
    }));
    let host_for_commands = host_state.clone();
    let chats_none = state == "migrate-none";
    let host: OnboardingHost = Rc::new(move |command, cx: &mut App| {
        let host = host_for_commands.clone();
        match command {
            OnboardingCommand::UpdateSettings(patch) => {
                eprintln!("updateSettings {}", Value::Object(patch.clone()));
                let snapshot = {
                    let mut state = host.borrow_mut();
                    state.settings.extend(patch);
                    state.settings.clone()
                };
                cx.defer(move |cx| {
                    let settings = OnboardingSettings::from_object(&snapshot);
                    with_view(&host, cx, move |view, cx| {
                        view.receive_settings(settings, cx)
                    });
                });
            }
            OnboardingCommand::RescanAgents => {
                let first = host.borrow().view.is_none();
                let delay = Duration::from_millis(if first { 0 } else { 1400 });
                later(cx, delay, move |cx| {
                    let payload = {
                        let state = host.borrow();
                        hook_status(&state.installed, state.hooks, true)
                    };
                    with_view(&host, cx, move |view, cx| {
                        view.receive_agent_hook_status(payload, cx)
                    });
                });
            }
            OnboardingCommand::ReadAgentRoster => {
                let roster = agent_roster();
                // After the window exists, as the first scan's answer.
                later(cx, Duration::ZERO, move |cx| {
                    with_view(&host, cx, move |view, cx| {
                        view.receive_agent_roster(Some(json!({ "agentRoster": roster })), cx)
                    });
                });
            }
            OnboardingCommand::InstallAgentHooks(agent_ids) => {
                eprintln!("installAgentHooks {agent_ids:?}");
                later(cx, Duration::from_millis(900), move |cx| {
                    let payload = {
                        let mut state = host.borrow_mut();
                        state.hooks = true;
                        let mut payload = hook_status(&state.installed, true, true);
                        if let Some(payload) = payload.as_object_mut() {
                            payload.remove("complete");
                        }
                        payload
                    };
                    with_view(&host, cx, move |view, cx| {
                        view.receive_agent_hook_status(payload, cx)
                    });
                });
            }
            OnboardingCommand::EnableAgents(agent_ids) => eprintln!("enableAgents {agent_ids:?}"),
            OnboardingCommand::OpenExternalUrl(url) => eprintln!("open {url}"),
            OnboardingCommand::OpenShownCommandTerminal(command_id) => {
                eprintln!("openShownCommandTerminal {command_id}")
            }
            OnboardingCommand::Finish(target, after) => {
                eprintln!("finish -> {target:?}, after setup {after:?}");
                cx.quit();
            }
            OnboardingCommand::Leave => {
                eprintln!("leave -> addProject");
                cx.quit();
            }
            // A started sign-in finishes 4s later; a status answers at once.
            OnboardingCommand::MakeFirstProject(project) => eprintln!("makeFirst {project:?}"),
            OnboardingCommand::ConnectComputer => eprintln!("connectComputer"),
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
                        "signInUrl": "https://claude.ai/oauth/authorize?code=true",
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
                later(cx, Duration::from_millis(300), move |cx| {
                    with_view(&host, cx, move |view, cx| {
                        view.receive_agent_sign_in(&agent_id, Some(answer), cx)
                    })
                });
            }
            // A code always finishes the demo's sign-in.
            OnboardingCommand::AgentSignInCode { agent_id, .. } => {
                let answer = {
                    let mut state = host.borrow_mut();
                    state.signing_in = false;
                    state.signed_in = true;
                    json!({ "agentId": agent_id, "signedIn": true, "signingIn": false, "signInFailed": false })
                };
                later(cx, Duration::from_millis(300), move |cx| {
                    with_view(&host, cx, move |view, cx| {
                        view.receive_agent_sign_in_code(&agent_id, Ok(answer), cx)
                    })
                });
            }
            OnboardingCommand::AgentCli {
                request_id,
                agent_id,
                request,
            } => {
                if let AgentCliRequest::Start { .. } = request {
                    start_install(&host, &agent_id, request_id, cx);
                }
                let result = Ok(cli_state(&host.borrow(), &agent_id));
                later(cx, Duration::from_millis(120), move |cx| {
                    with_view(&host, cx, move |view, cx| {
                        view.receive_agent_cli_result(request_id, result, cx)
                    });
                });
            }
            OnboardingCommand::ApplyTheme {
                id,
                background,
                overrides,
            } => {
                eprintln!("applyTheme {id} {background:?} {overrides:?}")
            }
            OnboardingCommand::SetArtwork(changes) => eprintln!("setArtwork {changes:?}"),
            OnboardingCommand::ReadMacPermissions(_) => {}
            OnboardingCommand::GrantMacPermission(permission) => {
                eprintln!("grant {permission:?}");
                later(cx, Duration::from_millis(1500), move |cx| {
                    with_view(&host, cx, move |view, cx| {
                        view.preview_granted(permission, cx);
                        view.notifications_answered(cx);
                    })
                });
            }
            OnboardingCommand::ScanChats(params) => {
                eprintln!("scanImportableChats {params}");
                let none = chats_none;
                later(cx, Duration::from_millis(300), move |cx| {
                    with_view(&host, cx, move |view, cx| {
                        view.receive_chat_scan(Ok(chats_scan(none)), cx)
                    });
                });
            }
            OnboardingCommand::ImportChats(params) => {
                eprintln!("startChatImport {params}");
                later(cx, Duration::from_millis(300), move |cx| {
                    with_view(&host, cx, move |view, cx| {
                        view.receive_chat_import(Ok(json!({ "jobId": 1, "total": 41 })), cx)
                    });
                });
            }
            OnboardingCommand::TelemetryStep(step, screen) => {
                eprintln!("onboardingStep {step} {screen:?}")
            }
        }
    });
    let config = OnboardingConfig {
        resume: None,
        save_progress: None,
        first_run: false,
        has_projects: state != "done-no-project",
        settings: OnboardingSettings::from_object(&settings),
        palette: demo.palette,
        cli_available: true,
        // The app shows it on macOS only; this state draws it anywhere.
        background_notice: state == "pick-background-notice",
        macos_permissions: true,
        video_popup: false,
        // The catalog's default keys, as the app labels them.
        done_keys: DONE_KEY_ACTIONS
            .iter()
            .map(|(action, _)| {
                let defaults = ghostex_settings_catalog::default_hotkeys();
                let (_, key) = defaults.iter().find(|(id, _)| id == action)?;
                let key = ghostex_settings_catalog::platform_hotkey(
                    action,
                    key,
                    ghostex_settings_catalog::Platform::current(),
                );
                Some(crate::hotkey_label::terminal_overlay_hotkey_chord_label(
                    key,
                ))
            })
            .collect(),
        // `GHOSTEX_NATIVE_MODAL_DEMO_AIR=1`: Gx Air's first start (`first`, `pick`, `sign-in`).
        air: (super::env("GHOSTEX_NATIVE_MODAL_DEMO_AIR") == "1").then_some(plain_ghost as _),
    };
    let host_for_window = host_state.clone();
    let (width, height) = match config.air {
        Some(_) => (AIR_START_WIDTH, AIR_START_HEIGHT),
        None => (ONBOARDING_MODAL_WIDTH, ONBOARDING_MODAL_HEIGHT),
    };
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
    // States that start partway through the flow, once the first scan has answered.
    let host = host_for_window;
    let state = state.to_string();
    // Set up agents later, once the offline screen is up.
    if state == "setting-up-later" {
        let host = host.clone();
        later(cx, Duration::from_millis(1500), move |cx| {
            with_view(&host, cx, |view, cx| view.preview_set_up_later(cx));
        });
    }
    later(cx, Duration::from_millis(200), move |cx| {
        with_view(&host, cx, move |view, cx| match state.as_str() {
            "welcome-video" => view.preview_open_video(cx),
            "look" => view.preview_screen(Screen::Look, cx),
            "terminal" => view.preview_screen(Screen::Terminal, cx),
            "pick" | "pick-none-installed" | "pick-background-notice" => {
                view.preview_screen(Screen::Pick, cx)
            }
            "pick-codex" => {
                view.preview_screen(Screen::Pick, cx);
                view.preview_pick(&["codex"], cx)
            }
            "pick-several" => {
                view.preview_screen(Screen::Pick, cx);
                view.preview_pick(&["codex", "claude", "pi", "opencode"], cx)
            }
            "pick-more" => {
                view.preview_screen(Screen::Pick, cx);
                view.preview_pick(&["claude", "pi", "opencode"], cx);
                view.preview_open_more(cx);
            }
            "pick-more-picked" => {
                view.preview_screen(Screen::Pick, cx);
                view.preview_pick(&["pi"], cx)
            }
            "setting-up" | "setting-up-failed" | "setting-up-offline" | "setting-up-later" => {
                view.preview_pick(&["codex"], cx);
                view.preview_next(cx);
            }
            "setting-up-paused" => {
                view.preview_pick(&["codex"], cx);
                view.preview_setup_paused(cx);
            }
            "setting-up-several" | "setting-up-failed-several" => {
                view.preview_pick(&["claude", "codex"], cx);
                view.preview_next(cx);
            }
            "sign-in" | "signed-in" => view.preview_screen(Screen::SignIn, cx),
            "integrations" => {
                view.preview_screen(Screen::Integrations, cx);
                view.preview_permissions(false, &[], None, false, cx);
            }
            "integrations-some" => {
                view.preview_screen(Screen::Integrations, cx);
                view.preview_permissions(
                    false,
                    &[MacPermission::FullDiskAccess, MacPermission::Notifications],
                    None,
                    false,
                    cx,
                );
            }
            "permissions-sheet" => {
                view.preview_screen(Screen::Integrations, cx);
                view.preview_permissions(true, &[], None, false, cx);
            }
            "permissions-drag" => {
                view.preview_screen(Screen::Integrations, cx);
                view.preview_permissions(true, &[], Some(MacPermission::FullDiskAccess), false, cx);
            }
            "permissions-granted" => {
                view.preview_screen(Screen::Integrations, cx);
                view.preview_permissions(
                    true,
                    &[MacPermission::FullDiskAccess],
                    Some(MacPermission::FullDiskAccess),
                    false,
                    cx,
                );
            }
            "permissions-fda-missing" | "permissions-sr-missing" | "permissions-all-granted" => {
                view.preview_screen(Screen::Integrations, cx);
                let granted: &[MacPermission] = match state.as_str() {
                    "permissions-fda-missing" => &[MacPermission::ScreenRecording],
                    "permissions-sr-missing" => &[MacPermission::FullDiskAccess],
                    _ => &[
                        MacPermission::FullDiskAccess,
                        MacPermission::ScreenRecording,
                    ],
                };
                view.preview_permissions(true, granted, None, false, cx);
            }
            "permissions-notifications" => {
                view.preview_screen(Screen::Integrations, cx);
                view.preview_permissions(
                    true,
                    &[
                        MacPermission::FullDiskAccess,
                        MacPermission::ScreenRecording,
                    ],
                    None,
                    true,
                    cx,
                );
            }
            "permissions-notice" => {
                view.preview_screen(Screen::Integrations, cx);
                view.preview_permissions(false, &[], None, false, cx);
                view.preview_open_skip_notice(cx);
            }
            "migrate" => {
                view.preview_pick(&["claude", "codex"], cx);
                view.preview_screen(Screen::Migrate, cx);
            }
            "migrate-importing" => {
                view.preview_screen(Screen::Migrate, cx);
                view.preview_chats(chats_scan(false), Some(41), cx);
            }
            "migrate-none" => {
                view.preview_screen(Screen::Migrate, cx);
                view.preview_chats(chats_scan(true), None, cx);
            }
            "phone" => view.preview_screen(Screen::Phone, cx),
            "phone-sheet" => {
                view.preview_screen(Screen::Phone, cx);
                view.preview_phone_sheet(false, cx);
            }
            "phone-sheet-android" => {
                view.preview_screen(Screen::Phone, cx);
                view.preview_phone_sheet(true, cx);
            }
            "done" | "done-no-project" => view.preview_screen(Screen::Done, cx),
            _ => {}
        })
    });
}

/// A Bring your chats scan: Claude Code, the Claude desktop app and Codex found, T3 Code not
/// (`none`: nothing found anywhere).
fn chats_scan(none: bool) -> Value {
    let source = |id: &str, name: &str, new: u64| json!({ "id": id, "name": name, "detected": new > 0, "new": new });
    let count = |n: u64| if none { 0 } else { n };
    json!({
        "allowed": true,
        "sources": [
            source("claudeCode", "Claude Code", count(23)),
            source("claudeDesktop", "Claude desktop app", count(6)),
            source("t3Code", "T3 Code", 0),
            source("codex", "ChatGPT and Codex", count(12)),
        ],
    })
}
