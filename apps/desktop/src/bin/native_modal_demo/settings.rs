//! Settings preview. States (`GHOSTEX_NATIVE_MODAL_DEMO_STATE`): default (General at the top,
//! the Storybook story's settings), `search` (the query "font", or
//! `GHOSTEX_NATIVE_MODAL_DEMO_QUERY`), `search-other` (a query only
//! other pages match: the no-matches notice), `advanced` (General, as it opens: the advanced rows
//! are folded at the bottom of each page), `terminal` (scrolled to Terminal), `pick-color` (a custom terminal background
//! with its Pick Color dialog open), `select` (the Command Pane Side dropdown open), `tags`
//! (Sidebar Tags with the New tag form, from the sidebar's New tag deep link), `hotkeys` (the
//! Hotkeys entry point), `marked-preview` (the Marked sections style Preview dialog open). Saves are
//! applied back to the modal the way the app rehydrates it.
//! `dictation`, `dictation-hex-missing`, `dictation-openai` and `voice-agent` are Settings › Dictation and
//! Voice Agent (settings_voice.rs).
//! `page-<id>` opens the rail page with that id (`page-connectors`, `page-tools`); with
//! `GHOSTEX_NATIVE_MODAL_DEMO_CONNECTORS_ENV` the Connectors page talks to a test gxserver
//! (settings_connectors.rs).
//! `browser-profiles`, `browser-profiles-edit` and `browser-profiles-delete` are Settings ›
//! Browser Profiles (settings_browser_profiles.rs).
//! `agents-advanced` is Settings › Agents scrolled to its open Advanced fold.
//! `sounds-downloading` and `sounds-failed` are Settings › Notifications after a sound that isn't here was played.
//! `about-reset-confirm` is Settings › About with the Reset all settings? confirmation open;
//! `-main` and `-shared` while other computers share settings, with a main computer and without.
//! `GHOSTEX_NATIVE_MODAL_DEMO_GLASS=1` previews the frosted palette.
//! `GHOSTEX_NATIVE_MODAL_DEMO_SETTINGS_WIDTH=<points>` opens the dialog narrower or wider than its
//! base 900 (before the app's enlargement), to check a page at another window width.
//! `GHOSTEX_NATIVE_MODAL_DEMO_ANSWERS_MS=<ms>` lets every answer a page waits for come that long
//! after the one before it, to see what the page draws until then and that nothing moves
//! (late_answers.rs, which also names answers that come last or never).
//! `GHOSTEX_NATIVE_MODAL_DEMO_SETTINGS='{"actionsHidden":false}'` merges saved settings over the
//! state's (a built-in extension switched on or off, for example).
use super::settings_modal::model::SettingsModalHost;
use super::settings_modal::*;
use gpui::{App, AppContext as _, Entity, WindowHandle};
use gpui_component::Root;
use serde_json::{Value, json};
use std::cell::RefCell;
use std::rc::Rc;

mod first_visit;
mod late_answers;
#[path = "settings_browser_profiles.rs"]
mod settings_browser_profiles;
#[path = "settings_cloud_boxes.rs"]
mod settings_cloud_boxes;
#[path = "settings_connectors.rs"]
mod settings_connectors;
#[path = "settings_coordinators.rs"]
pub(super) mod settings_coordinators;
#[path = "settings_e.rs"]
mod settings_e;
#[path = "settings_f1.rs"]
mod settings_f1;
#[path = "settings_f2.rs"]
mod settings_f2;
mod settings_grok_bot;
#[path = "settings_mac_permissions.rs"]
mod settings_mac_permissions;
#[path = "settings_machines.rs"]
mod settings_machines;
mod settings_media_gen;
#[path = "settings_projects.rs"]
mod settings_projects;
mod settings_secrets;
#[path = "settings_sync.rs"]
mod settings_sync;
#[path = "settings_themes.rs"]
mod settings_themes;
#[path = "settings_updates.rs"]
mod settings_updates;
#[path = "settings_voice.rs"]
mod settings_voice;
#[path = "settings_web_runtime.rs"]
mod settings_web_runtime;
#[path = "settings_workspaces.rs"]
mod settings_workspaces;
#[path = "settings_year.rs"]
mod settings_year;

type Slot = Rc<RefCell<Option<(WindowHandle<Root>, Entity<GpuiSettingsModalWindow>)>>>;

fn story_settings(state: &str) -> serde_json::Map<String, Value> {
    let mut settings = serde_json::Map::new();
    // `modalSettings` of packages/core-ui/settings-modal.stories.tsx (deleted 2026-10-01).
    settings.insert("agentManagerZoomPercent".into(), json!(95));
    settings.insert(
        "sessionCardHoverButtons".into(),
        json!([
            { "enabled": false, "id": "rename" },
            { "enabled": false, "id": "pin" },
            { "enabled": false, "id": "note" },
            { "enabled": false, "id": "snooze" },
            { "enabled": false, "id": "closeAfterDone" },
            { "enabled": false, "id": "tag" },
            { "enabled": false, "id": "park" },
            { "enabled": false, "id": "sleep" },
            { "enabled": true, "id": "chevron" },
            { "enabled": true, "id": "close" }
        ]),
    );
    settings.insert("terminalFontSize".into(), json!(16));
    settings.insert("terminalFontWeight".into(), json!(400));
    settings.insert("terminalLineHeight".into(), json!(1.35));
    if state == "about-telemetry-preview-weekly" {
        settings.insert("analyticsEnabled".into(), json!(false));
    }
    if state == "theme-colours" {
        settings.insert("sidebarTheme".into(), json!("system"));
        settings.insert(
            "themeRoles".into(),
            json!({ "dark": { "border": "4%", "divider": "3%" }, "light": { "mutedText": "#6b7280" } }),
        );
    }
    // Orchid Dusk's colours (THEME_GALLERY), Your messages see-through for the slider.
    if matches!(
        state,
        "theme-chat-colours" | "theme-role-picker" | "theme-orchid" | "theme-colours-orchid"
    ) {
        settings.insert("sidebarTheme".into(), json!("dark-2"));
        let user_message = if state == "theme-orchid" {
            "#33283a"
        } else {
            "#33283a9e"
        };
        settings.insert(
            "themeRoles".into(),
            json!({ "dark": {
                "accent": "#d69bb5", "focusRing": "#d69bb5", "border": "8%", "divider": "6%",
                "text": "#ebe3e8", "mutedText": "#9e939c", "userMessage": user_message,
                "chatBox": "#1d181fcc", "surface": "#211b24cc", "control": "#28202bcc",
                "menu": "#1b161df2", "selection": "9%", "hover": "5%", "success": "#9cc49a",
                "warning": "#e0bd84", "danger": "#e2727a"
            } }),
        );
    }
    if state == "pick-color" || state == "theme-terminal-colours" {
        settings.insert("terminalBackgroundMode".into(), json!("custom"));
        settings.insert("workspaceBackgroundColor".into(), json!("#1d3b53"));
    }
    // Themes' Terminal colours with every terminal background row showing: transparency on and a
    // background image picked.
    if state == "theme-terminal-colours" {
        settings.insert("windowGlass".into(), json!("always"));
        settings.insert(
            "terminalBackgroundImage".into(),
            json!("/Users/you/Pictures/background.png"),
        );
    }
    settings_f2::story_settings(state, &mut settings);
    settings_f1::story_settings(state, &mut settings);
    settings_e::story_settings(state, &mut settings);
    settings_workspaces::story_settings(state, &mut settings);
    settings_machines::story_settings(state, &mut settings);
    settings_mac_permissions::story_settings(state, &mut settings);
    settings_updates::story_settings(state, &mut settings);
    settings_cloud_boxes::story_settings(state, &mut settings);
    settings_projects::story_settings(state, &mut settings);
    if let Ok(Value::Object(extra)) = std::env::var("GHOSTEX_NATIVE_MODAL_DEMO_SETTINGS")
        .map_err(|_| ())
        .and_then(|text| serde_json::from_str::<Value>(&text).map_err(|_| ()))
    {
        settings.extend(extra);
    }
    crate::native_modal_kit::refresh_scrollbars_setting(&settings);
    settings
}

fn sidebar_state(settings: &serde_json::Map<String, Value>) -> Value {
    let mut message = json!({
        "customSessionTags": {
            "order": ["custom-demo0001"],
            "tags": {
                "custom-demo0001": { "color": "#59d9ff", "icon": "rocket", "name": "Launch", "tagId": "custom-demo0001" }
            }
        },
        "hud": {
            "settings": Value::Object(settings.clone()),
            "projectSettingsProjects": [
                { "projectId": "P-ghostex", "name": "Ghostex" },
                { "projectId": "P-acme", "name": "Acme Web" }
            ]
        },
        "revision": 1,
        "type": "hydrate",
    });
    settings_f2::extend_sidebar_state(&mut message);
    settings_f1::extend_sidebar_state(&mut message);
    settings_e::extend_sidebar_state(&mut message);
    message
}

thread_local! {
    /// Answers to posts sent while the window was still opening (Settings > Devices asks for the
    /// machines' connection states on its first frame); `open` hands them over once it has the window.
    static EARLY_PAYLOADS: RefCell<Vec<Value>> = const { RefCell::new(Vec::new()) };
}

/// Hands a host payload (`agentHookStatus`, `remoteGxserverInstallState`, ...) to the open modal.
fn deliver(slot: &Slot, payload: Value, cx: &mut App) {
    let target = slot.borrow().clone();
    let Some((window, view)) = target else {
        EARLY_PAYLOADS.with(|early| early.borrow_mut().push(payload));
        return;
    };
    cx.defer(move |cx| {
        let _ = window.update(cx, |_, _, cx| {
            view.update(cx, |modal, cx| modal.receive_host_payload(payload, cx));
        });
    });
}

/// [`deliver`] for an answer to something the page asked, which may come late (late_answers.rs).
fn deliver_in_turn(slot: &Slot, payload: Value, cx: &mut App) {
    let slot = slot.clone();
    late_answers::deliver(&payload.clone(), cx, move |cx| deliver(&slot, payload, cx));
}

pub(super) fn open(demo: &super::DemoEnv, cx: &mut App) {
    let state = demo.state.clone();
    super::connect_app_demo::offer_to_settings(&state, cx);
    let settings = Rc::new(RefCell::new(story_settings(&state)));
    // With a test gxserver, the page starts on that server's settings so its theme changes line up.
    if let Some(server) = settings_themes::server_settings() {
        settings.borrow_mut().extend(server);
    }
    let slot: Slot = Rc::new(RefCell::new(None));
    // Settings > Notifications while the sounds download (`sounds-downloading`) and after they
    // didn't (`sounds-failed`).
    if let Some(phase) = state.strip_prefix("sounds-") {
        let failed = phase == "failed";
        let payload = json!({
            "failed": failed,
            "says": if failed {
                format!(
                    "The sounds didn't download. {}",
                    ghostex_gx_protocol::download_failure::DownloadFailureReason::Offline.sentence_without_details()
                )
            } else {
                "Loading the sounds (42%). This happens once.".to_string()
            },
            "sound": "two-tone-1",
            "type": "soundsDownload",
        });
        deliver(&slot, payload, cx);
    }
    let host_slot = slot.clone();
    let host_settings = settings.clone();
    let host_state = state.clone();
    let host: SettingsModalHost = Rc::new(move |command, cx: &mut App| {
        let apply = |patch: &serde_json::Map<String, Value>, replace: bool, cx: &mut App| {
            {
                let mut settings = host_settings.borrow_mut();
                if replace {
                    *settings = patch.clone();
                } else {
                    for (key, value) in patch {
                        settings.insert(key.clone(), value.clone());
                    }
                }
            }
            let message = sidebar_state(&host_settings.borrow());
            let target = host_slot.borrow().clone();
            if let Some((window, view)) = target {
                cx.defer(move |cx| {
                    let _ = window.update(cx, |_, _, cx| {
                        view.update(cx, |modal, cx| modal.receive_sidebar_state(message, cx));
                    });
                });
            }
        };
        match command {
            SettingsModalCommand::SavePatch { patch, source } => {
                eprintln!("save patch ({source}): {}", Value::Object(patch.clone()));
                settings_themes::save_on_server(&patch);
                apply(&patch, false, cx);
            }
            SettingsModalCommand::SaveSettings { settings, source } => {
                eprintln!("save settings ({source}): {} keys", settings.len());
                apply(&settings, true, cx);
            }
            SettingsModalCommand::PostMessage(message) => {
                eprintln!("post: {message}");
                for payload in settings_f2::answers(&message) {
                    deliver_in_turn(&host_slot, payload, cx);
                }
                for payload in settings_e::answers(&message) {
                    deliver_in_turn(&host_slot, payload, cx);
                }
                for payload in settings_browser_profiles::answers(&host_state, &message) {
                    deliver_in_turn(&host_slot, payload, cx);
                }
                for payload in settings_web_runtime::answers(&host_state, &message) {
                    deliver_in_turn(&host_slot, payload, cx);
                }
                for payload in settings_machines::answers(&host_state, &message) {
                    deliver_in_turn(&host_slot, payload, cx);
                }
                for payload in settings_updates::answers(&host_state, &message) {
                    deliver_in_turn(&host_slot, payload, cx);
                }
                let scripts = settings_voice::script(&host_state, &message)
                    .into_iter()
                    .chain(settings_mac_permissions::script(&host_state, &message));
                for (delay, payload) in scripts {
                    if delay == 0 {
                        deliver_in_turn(&host_slot, payload, cx);
                        continue;
                    }
                    let slot = host_slot.clone();
                    cx.spawn(async move |cx| {
                        cx.background_executor()
                            .timer(std::time::Duration::from_millis(delay))
                            .await;
                        let _ = cx.update(|cx| deliver(&slot, payload, cx));
                    })
                    .detach();
                }
            }
            // The system colour panel belongs to the app host (settings_modal_lifecycle.rs).
            SettingsModalCommand::PickSystemColor { key, initial } => {
                eprintln!("system colour panel: {key} from {initial}")
            }
            SettingsModalCommand::ApproveRequest { id, reply } => {
                eprintln!("approve request {id} (Touch ID in the app)");
                cx.defer(move |cx| reply(Ok(serde_json::json!({ "approved": true })), cx));
            }
            SettingsModalCommand::GxserverRpc {
                path,
                params,
                reply,
                ..
            } => {
                if late_answers::never(&path, &params) {
                    return;
                }
                let reply = late_answers::reply(&path, &params, reply);
                if late_answers::fails(&path, &params) {
                    let error = "The background service didn't answer.".to_string();
                    cx.defer(move |cx| reply(Err(error), cx));
                    return;
                }
                if late_answers::is_ahead() {
                    eprintln!("asked ahead: {path} {params}");
                } else if path != "/api/cloudBoxes" {
                    eprintln!("gxserver rpc: {path} {params}");
                }
                if settings_machines::forwards_memory(&host_state, &path) {
                    let background = cx.background_executor().clone();
                    cx.spawn(async move |cx| {
                        let result = background
                            .spawn(async move { settings_machines::forward_memory(false, &params) })
                            .await;
                        let _ = cx.update(|cx| reply(result, cx));
                    })
                    .detach();
                    return;
                }
                if settings_connectors::forwards(&path) {
                    let background = cx.background_executor().clone();
                    cx.spawn(async move |cx| {
                        let result = background
                            .spawn(async move { settings_connectors::forward(&path, &params) })
                            .await;
                        let _ = cx.update(|cx| reply(result, cx));
                    })
                    .detach();
                    return;
                }
                if settings_coordinators::forwards_integrations(&path) {
                    let background = cx.background_executor().clone();
                    cx.spawn(async move |cx| {
                        let result = background
                            .spawn(
                                async move { settings_coordinators::forward_integrations(&params) },
                            )
                            .await;
                        let _ = cx.update(|cx| reply(result, cx));
                    })
                    .detach();
                    return;
                }
                if settings_coordinators::forwards(&path) {
                    let background = cx.background_executor().clone();
                    cx.spawn(async move |cx| {
                        let result = background
                            .spawn(async move { settings_coordinators::forward(&path, &params) })
                            .await;
                        let _ = cx.update(|cx| reply(result, cx));
                    })
                    .detach();
                    return;
                }
                if settings_themes::forwards(&path) {
                    let background = cx.background_executor().clone();
                    let changes_look = settings_themes::changes_look(&params);
                    let settings = host_settings.clone();
                    let slot = host_slot.clone();
                    cx.spawn(async move |cx| {
                        let result = background
                            .spawn(async move { settings_themes::forward(&path, &params) })
                            .await;
                        // The app hears the server's settings save through its settings file;
                        // the preview reads the file back instead.
                        let server = (changes_look && result.is_ok())
                            .then(settings_themes::server_settings)
                            .flatten();
                        let _ = cx.update(|cx| {
                            if let Some(server) = server {
                                settings.borrow_mut().extend(server);
                                let message = sidebar_state(&settings.borrow());
                                let target = slot.borrow().clone();
                                if let Some((window, view)) = target {
                                    let _ = window.update(cx, |_, _, cx| {
                                        view.update(cx, |modal, cx| {
                                            modal.receive_sidebar_state(message, cx)
                                        });
                                    });
                                }
                            }
                            reply(result, cx)
                        });
                    })
                    .detach();
                    return;
                }
                if let Some(answer) = settings_sync::reset_stand_in(&host_state) {
                    cx.defer(move |cx| reply(Ok(answer), cx));
                    return;
                }
                if air()
                    && let Some(answer) = settings_sync::main_computer_stand_in(&path, &params)
                {
                    cx.defer(move |cx| reply(Ok(answer), cx));
                    return;
                }
                // Settings > Notifications' Muted list, longer than the room it keeps while it is read.
                if path == "/api/readInbox" {
                    let muted = json!({
                        "mutedSpaces": [
                            { "spaceId": "side", "name": "Side projects", "projectIds": ["a", "b", "c"] },
                        ],
                        "projects": [
                            { "projectId": "a", "name": "Tiny Boats", "muted": true },
                            { "projectId": "d", "name": "Harbour Shop", "muted": true },
                        ],
                    });
                    cx.defer(move |cx| reply(Ok(muted), cx));
                    return;
                }
                if path == "/api/telemetryPreview" {
                    let result = telemetry_preview_demo(&host_state, &host_settings.borrow());
                    cx.defer(move |cx| reply(Ok(result), cx));
                    return;
                }
                if matches!(
                    path.as_str(),
                    "/api/readSettingsSync"
                        | "/api/setSettingsSyncPrimary"
                        | "/api/autopilot"
                        | "/api/titleAgentMenu"
                        | "/api/agentDefaultModelMenu"
                        | "/api/readConnectors"
                ) && std::env::var_os("GHOSTEX_NATIVE_MODAL_DEMO_LOCAL_ENV").is_some()
                {
                    let background = cx.background_executor().clone();
                    cx.spawn(async move |cx| {
                        let result = background
                            .spawn(async move { forward_local(&path, &params) })
                            .await;
                        let _ = cx.update(|cx| reply(result, cx));
                    })
                    .detach();
                    return;
                }
                // Settings > Background model's button and its line about today's runs.
                if path == "/api/titleAgentMenu"
                    && let Some(op @ ("label" | "status")) = params["op"].as_str()
                {
                    let activity = json!({ "runsToday": 14 });
                    let label = json!({
                        "agent": "claude",
                        "agentName": "Claude",
                        "icon": "claude",
                        "label": "Haiku 4.5 · Low",
                        "activity": activity.clone(),
                    });
                    let answer = if op == "label" {
                        label
                    } else {
                        json!({
                            "agent": "claude",
                            "model": "",
                            "effort": "",
                            "label": label,
                            "activity": activity,
                        })
                    };
                    cx.defer(move |cx| reply(Ok(answer), cx));
                    return;
                }
                if path == "/api/boosts" && host_state == "page-boosts" {
                    let result = forward_local_boosts(&params);
                    cx.defer(move |cx| reply(result, cx));
                    return;
                }
                if settings_machines::forwards_accounts(&host_state, &path) {
                    let background = cx.background_executor().clone();
                    cx.spawn(async move |cx| {
                        let result = background
                            .spawn(
                                async move { settings_machines::forward_accounts(false, &params) },
                            )
                            .await;
                        let _ = cx.update(|cx| reply(result, cx));
                    })
                    .detach();
                    return;
                }
                // A computer with nothing optional set up, so the rail shows what a new user sees.
                if path == "/api/readSettingsPagesInUse" {
                    let pages = json!({
                        "autopilot": false, "computerUse": false, "dictation": false,
                        "grokBot": false,
                        "mediaGen": host_state.starts_with("media-gen") && host_state != "media-gen-start", "secrets": false, "sharing": false,
                        "storage": false, "sync": false, "voiceAgent": false,
                    });
                    cx.defer(move |cx| reply(Ok(json!({ "pages": pages })), cx));
                    return;
                }
                if let Some(result) = orchestrator_playbook_rpc(&host_state, &path, &params) {
                    cx.defer(move |cx| reply(result, cx));
                    return;
                }
                if host_state == "collab"
                    && let Some(result) = settings_sync::collab_stand_in(&path, &params)
                {
                    cx.defer(move |cx| reply(Ok(result), cx));
                    return;
                }
                if settings_sync::owns(&host_state) {
                    let result = settings_sync::rpc(&path, &params);
                    cx.defer(move |cx| reply(result, cx));
                    return;
                }
                // This computer's Dictation under the machine picker stories.
                let voice_story = if host_state == "machines-dictation-open" {
                    "dictation"
                } else if host_state.starts_with("machines-voice-agent") {
                    "voice-agent"
                } else {
                    host_state.as_str()
                };
                if settings_voice::owns(voice_story)
                    && let Some(result) = settings_voice::rpc(voice_story, &path, &params)
                {
                    cx.defer(move |cx| reply(result, cx));
                    return;
                }
                if settings_secrets::owns(&host_state)
                    && let Some(result) = settings_secrets::rpc(&host_state, &path, &params)
                {
                    cx.defer(move |cx| reply(result, cx));
                    return;
                }
                if settings_media_gen::owns(&host_state)
                    && let Some(result) = settings_media_gen::rpc(&host_state, &path, &params)
                {
                    cx.defer(move |cx| reply(result, cx));
                    return;
                }
                if settings_grok_bot::owns(&host_state)
                    && let Some(result) = settings_grok_bot::rpc(&host_state, &path, &params)
                {
                    cx.defer(move |cx| reply(result, cx));
                    return;
                }
                if settings_workspaces::owns(&host_state)
                    && let Some(result) = settings_workspaces::rpc(&host_state, &path, &params)
                {
                    cx.defer(move |cx| reply(result, cx));
                    return;
                }
                if let Some(result) = settings_projects::rpc(&host_state, &path, &params) {
                    cx.defer(move |cx| reply(result, cx));
                    return;
                }
                if let Some(answer) = settings_cloud_boxes::rpc(&host_state, &path, &params) {
                    if let Some(result) = answer {
                        cx.defer(move |cx| reply(result, cx));
                    }
                    return;
                }
                if let Some(answer) = settings_coordinators::made_up(&path, &params) {
                    cx.defer(move |cx| reply(Ok(answer), cx));
                    return;
                }
                let result = match settings_f1::rpc(&host_state, &path, &params) {
                    settings_f1::Answer::Never => return,
                    settings_f1::Answer::Reply(result) => result,
                    settings_f1::Answer::NotMine => settings_f2::rpc(&path, &params),
                };
                cx.defer(move |cx| reply(result, cx));
            }
            SettingsModalCommand::RemoteGxserverRpc {
                machine_id,
                path,
                params,
                reply,
                ..
            } => {
                if late_answers::never(&path, &params) {
                    return;
                }
                let reply = late_answers::reply(&path, &params, reply);
                if late_answers::fails(&path, &params) {
                    let error = "The background service didn't answer.".to_string();
                    cx.defer(move |cx| reply(Err(error), cx));
                    return;
                }
                if path != "/api/cloudBoxes" {
                    eprintln!("remote gxserver rpc ({machine_id}): {path} {params}");
                }
                if settings_machines::forwards_memory(&host_state, &path) {
                    let background = cx.background_executor().clone();
                    cx.spawn(async move |cx| {
                        let result = background
                            .spawn(async move { settings_machines::forward_memory(true, &params) })
                            .await;
                        let _ = cx.update(|cx| reply(result, cx));
                    })
                    .detach();
                    return;
                }
                if settings_machines::forwards_voice_agent(&host_state, &path) {
                    let background = cx.background_executor().clone();
                    cx.spawn(async move |cx| {
                        let result =
                            background
                                .spawn(async move {
                                    settings_machines::forward_voice_agent(&path, &params)
                                })
                                .await;
                        let _ = cx.update(|cx| reply(result, cx));
                    })
                    .detach();
                    return;
                }
                if settings_machines::forwards_extensions(&host_state, &path) {
                    let background = cx.background_executor().clone();
                    cx.spawn(async move |cx| {
                        let result = background
                            .spawn(async move { settings_machines::forward_extensions(&params) })
                            .await;
                        let _ = cx.update(|cx| reply(result, cx));
                    })
                    .detach();
                    return;
                }
                if settings_machines::forwards_accounts(&host_state, &path) {
                    let background = cx.background_executor().clone();
                    cx.spawn(async move |cx| {
                        let result = background
                            .spawn(
                                async move { settings_machines::forward_accounts(true, &params) },
                            )
                            .await;
                        let _ = cx.update(|cx| reply(result, cx));
                    })
                    .detach();
                    return;
                }
                // Another computer's Agent Permissions, read from the same gxserver as this one's.
                // A save would change that server under another computer's name, so it is refused.
                if host_state.starts_with("machines-which-permissions")
                    && settings_sync::gxserver_rpc_available()
                {
                    if params["op"] != "read" {
                        let refused = "This preview only reads another computer's settings.";
                        cx.defer(move |cx| reply(Err(refused.to_string()), cx));
                        return;
                    }
                    let background = cx.background_executor().clone();
                    cx.spawn(async move |cx| {
                        let result = background
                            .spawn(async move { settings_sync::rpc(&path, &params) })
                            .await;
                        let _ = cx.update(|cx| reply(result, cx));
                    })
                    .detach();
                    return;
                }
                let result = settings_mac_permissions::remote_rpc(&host_state, &path, &params)
                    .unwrap_or_else(|| {
                        settings_machines::remote_rpc(&host_state, &machine_id, &path, &params)
                    });
                cx.defer(move |cx| reply(result, cx));
            }
            SettingsModalCommand::DefaultAgent { reply, .. } => {
                let reply = late_answers::reply("defaultAgent", &Value::Null, reply);
                cx.defer(move |cx| reply(Default::default(), cx));
            }
            SettingsModalCommand::CopyToClipboard(text) => eprintln!("copy: {text}"),
            SettingsModalCommand::HttpGet { url, reply } => {
                eprintln!("http get: {url}");
                let result = settings_f1::http_get(&url);
                cx.defer(move |cx| reply(result, cx));
            }
            SettingsModalCommand::CaptureAppWindow { reply } => {
                eprintln!("capture app window");
                let result = settings_themes::window_picture();
                cx.defer(move |cx| reply(result, cx));
            }
            SettingsModalCommand::CopyImageToClipboard(bytes) => {
                eprintln!("copy image: {} bytes", bytes.len())
            }
            SettingsModalCommand::HostMessage(message) => eprintln!("host message: {message}"),
            SettingsModalCommand::PreviewAppearance(light) => {
                eprintln!("preview appearance: {light:?}")
            }
            SettingsModalCommand::Toast {
                level,
                title,
                description,
                ..
            } => {
                eprintln!("toast {level}: {title} - {description}")
            }
            SettingsModalCommand::Close => {
                eprintln!("close");
                cx.quit();
            }
            SettingsModalCommand::OpenThemeEditor => eprintln!("open theme editor"),
            SettingsModalCommand::OpenThemeSettings => eprintln!("open theme settings"),
            SettingsModalCommand::SwitchToGxMax => eprintln!("switch to Sessions mode"),
            SettingsModalCommand::OpenAccounts => eprintln!("open accounts"),
            SettingsModalCommand::SaveOpenForms(stored) => eprintln!("open forms: {stored:?}"),
            SettingsModalCommand::SaveListRows(rows) => eprintln!("list rows: {rows:?}"),
        }
    });
    let open_message = match state.as_str() {
        "search" => {
            let query = super::env("GHOSTEX_NATIVE_MODAL_DEMO_QUERY");
            json!({ "initialSearchQuery": if query.is_empty() { "font".to_string() } else { query } })
        }
        "search-other" => json!({ "initialSearchQuery": "tailscale" }),
        // Settings > Permissions searched for its project levels, so the Overrides fold shows.
        "permissions-overrides" => {
            json!({ "initialTab": "permissions", "initialSearchQuery": "project levels" })
        }
        // Settings > Coordinators (with `GHOSTEX_NATIVE_MODAL_DEMO_COORDINATORS_ENV`, a test
        // server's coordinators, settings_coordinators.rs).
        "coordinators" => json!({ "initialTab": "coordinators" }),
        // `orchestrator-playbook…-row`: searched for, so the Playbook overrides row shows.
        state if state.starts_with("orchestrator-playbook") && state.ends_with("-row") => {
            json!({ "initialSearchQuery": "playbook" })
        }
        state if state.starts_with("orchestrator-playbook") => {
            json!({ "initialTab": "coordinators", "initialSection": "playbook" })
        }
        "terminal" | "select" => json!({ "initialSection": "terminal" }),
        // Terminal's Colors in the open fold (`pick-color`: with the terminal background's Pick
        // Color dialog), by the link that named Themes while the group was there.
        "pick-color" | "theme-terminal-colours" => {
            json!({ "initialTab": "theme", "initialSection": "terminalColours" })
        }
        // Settings > Permissions with its activity log open (the bell's deep link).
        "security-log" => json!({ "initialTab": "permissions", "initialSection": "log" }),
        "sounds-downloading" | "sounds-failed" => json!({ "initialTab": "notifications" }),
        // Settings > Permissions scrolled to What always asks you, by its old section name.
        "permissions-approvals" => {
            json!({ "initialTab": "permissions", "initialSection": "approvals" })
        }
        // Settings > About with its Reset all settings? confirmation or telemetry preview open.
        "about-reset-confirm"
        | "about-reset-confirm-main"
        | "about-reset-confirm-shared"
        | "about-telemetry-preview"
        | "about-telemetry-preview-weekly"
        | "about-telemetry-preview-off" => json!({ "initialTab": "about" }),
        // Settings > Interface scrolled to Theme colours, with a few colours set and More open.
        "theme-colours" => json!({ "initialTab": "theme", "initialSection": "themeColours" }),
        // Settings > Interface with Orchid Dusk's colours: Chat colours (and its Pick Color
        // dialog), the gallery's applied line at the top, Theme colours with More closed and saying
        // how many of its colours are set.
        "theme-chat-colours" | "theme-role-picker" => {
            json!({ "initialTab": "theme", "initialSection": "chatColours" })
        }
        "theme-orchid" => json!({ "initialTab": "theme" }),
        "theme-colours-orchid" => {
            json!({ "initialTab": "theme", "initialSection": "themeColours" })
        }
        // `page-<id>`: that rail page (`page-connectors`, `page-tools`), for pages with no state of their own.
        // The state arrives lowercased (`env`), so `page-chatbox` finds `chatBox`.
        state if state.starts_with("page-") => {
            let wanted = &state["page-".len()..];
            let id = crate::settings_modal::model::SettingsTabId::RAIL_ORDER
                .iter()
                .map(|tab| tab.id())
                // A page's old id opens as an old link does (`page-textfonts`).
                .chain(
                    ghostex_settings_catalog::OLD_SETTINGS_PAGES
                        .iter()
                        .map(|(old, _)| *old),
                )
                .find(|id| id.eq_ignore_ascii_case(wanted))
                .unwrap_or(wanted);
            // `GHOSTEX_NATIVE_MODAL_DEMO_QUERY` opens the page with that Settings search.
            let query = super::env("GHOSTEX_NATIVE_MODAL_DEMO_QUERY");
            if query.is_empty() {
                json!({ "initialTab": id })
            } else {
                json!({ "initialTab": id, "initialSearchQuery": query })
            }
        }
        "tags" => {
            json!({ "initialSection": "sidebarTags", "initialSidebarTagsAction": "createTag" })
        }
        // Settings > Agents scrolled to its Advanced fold, opened by the deep link.
        "agents-advanced" => {
            json!({ "initialTab": "agents", "initialSection": "agentsAdvanced" })
        }
        _ => settings_updates::open_message(&state)
            .or_else(|| settings_machines::open_message(&state))
            .or_else(|| settings_mac_permissions::open_message(&state))
            .or_else(|| settings_workspaces::open_message(&state))
            .or_else(|| settings_f1::open_message(&state))
            .or_else(|| settings_sync::open_message(&state))
            .or_else(|| settings_cloud_boxes::open_message(&state))
            .or_else(|| settings_projects::open_message(&state))
            .or_else(|| settings_secrets::open_message(&state))
            .or_else(|| settings_browser_profiles::open_message(&state))
            .or_else(|| settings_web_runtime::open_message(&state))
            .or_else(|| settings_grok_bot::open_message(&state))
            .or_else(|| settings_media_gen::open_message(&state))
            .or_else(|| settings_voice::open_message(&state))
            .or_else(|| settings_f2::open_message(&state))
            .or_else(|| settings_e::open_message(&state))
            .unwrap_or_else(|| json!({})),
    };
    let modal_id = if state == "hotkeys" {
        "hotkeys"
    } else {
        "settings"
    };
    let mut request = SettingsOpenRequest::from_open_message(modal_id, &open_message);
    request.sidebar_workspaces = settings_workspaces::known_to_the_app(&state);
    if state == "pick-color" {
        request.open_color_picker = Some("workspaceBackgroundColor".to_string());
    }
    if state == "select" {
        request.open_select = Some("terminalCursorStyle".to_string());
    }
    if settings_machines::which_open_select(&state) {
        request.open_select = Some("settings-machine-picker".to_string());
    }
    if state == "updates-computers-open" {
        request.open_select = Some("settings-machine-picker".to_string());
    }
    if state == "machines-agents-open"
        || state == "machines-dictation-open"
        || state == "machines-extensions-open"
    {
        request.open_select = Some("settings-machine-picker".to_string());
    }
    request.gxserver_rpc_available = if settings_sync::reset_stand_in(&state).is_some() {
        true
    } else if settings_sync::owns(&state) {
        settings_sync::gxserver_rpc_available()
    } else if settings_workspaces::owns(&state)
        || settings_machines::owns(&state)
        || settings_mac_permissions::owns(&state)
        || settings_secrets::owns(&state)
        || settings_grok_bot::owns(&state)
        || settings_voice::owns(&state)
        || state == "page-boosts"
        || state.starts_with("theme")
        || state == "coordinators"
    {
        true
    } else if settings_cloud_boxes::owns(&state) {
        settings_cloud_boxes::gxserver_rpc_available(&state)
    } else if settings_media_gen::owns(&state) {
        settings_media_gen::gxserver_rpc_available(&state)
    } else if settings_projects::owns(&state) {
        settings_projects::gxserver_rpc_available(&state)
    } else {
        settings_f2::gxserver_rpc_available(&state) || settings_f1::gxserver_rpc_available(&state)
    };
    request.preview_state = (!state.is_empty()).then(|| state.clone());
    request.sidebar_accounts = settings_f1::sidebar_accounts(&state);
    request.air = air();
    let (base_width, base_height) = if request.air {
        super::native_modal_kit::simple_settings_base_size()
    } else {
        (SETTINGS_MODAL_WIDTH, SETTINGS_MODAL_HEIGHT)
    };
    // `GHOSTEX_NATIVE_MODAL_DEMO_GLASS=1`: the frosted palette the app passes under window glass
    // (a translucent fill stands in for the blurred one).
    let palette = if super::env("GHOSTEX_NATIVE_MODAL_DEMO_GLASS") == "1" {
        let fill = super::native_modal_kit::rgba_of(demo.palette.surface, 0.72);
        demo.palette.frosted(fill)
    } else {
        demo.palette
    };
    let page = request
        .gxserver_rpc_available
        .then(|| request.requested_tab());
    let (asks, known) = (host.clone(), settings.clone());
    let open = move |cx: &mut App| {
        let config = SettingsModalConfig {
            palette,
            request,
            sidebar_state: sidebar_state(&settings.borrow()),
            open_forms: serde_json::Value::Null,
            devices_page: None,
        };
        let width = super::env("GHOSTEX_NATIVE_MODAL_DEMO_SETTINGS_WIDTH")
            .parse::<f32>()
            .unwrap_or(base_width);
        // `GHOSTEX_NATIVE_MODAL_DEMO_SETTINGS_HEIGHT=<points>`: taller, so a whole page fits one capture.
        let height = super::env("GHOSTEX_NATIVE_MODAL_DEMO_SETTINGS_HEIGHT")
            .parse::<f32>()
            .unwrap_or(base_height);
        // The app knows the main computer from its start (`read_settings_rail` in app/updates/mod.rs).
        // `GHOSTEX_NATIVE_MODAL_DEMO_MAIN_LATE=1`: Settings opens before that answer.
        let app_asked = super::env("GHOSTEX_NATIVE_MODAL_DEMO_MAIN_LATE") != "1";
        settings_f1::prepare(&state, app_asked);
        if settings_sync::gxserver_rpc_available()
            && app_asked
            && let Ok(status) = settings_sync::rpc("/api/readSettingsSync", &json!({}))
        {
            super::settings_modal::fields::primary_line::know_main_computer(&status, cx);
        }
        let (window, view) = super::open_settings_dialog_window(
            width,
            height,
            move |window, cx| cx.new(|cx| GpuiSettingsModalWindow::new(config, host, window, cx)),
            cx,
        );
        settings_f2::after_open(window, cx);
        late_answers::reopen(view.clone(), cx);
        *slot.borrow_mut() = Some((window, view));
        for payload in EARLY_PAYLOADS.with(|early| std::mem::take(&mut *early.borrow_mut())) {
            deliver(&slot, payload, cx);
        }
    };
    first_visit::ask(page, asks, known, open, cx);
}

/// `GHOSTEX_NATIVE_MODAL_DEMO_AIR=1`: the state's page as Gx Air's simple settings draw it.
fn air() -> bool {
    super::env("GHOSTEX_NATIVE_MODAL_DEMO_AIR") == "1"
}

/// The pop-up's host: saves go into `settings` (and the test gxserver, when there is one) and come
/// back as the app's hydrate does, and `/api/theme` goes to that server.
fn theme_editor_host(
    settings: Rc<RefCell<serde_json::Map<String, Value>>>,
    opened: Rc<RefCell<Option<Entity<GpuiThemeEditorWindow>>>>,
) -> SettingsModalHost {
    let hydrate = {
        let settings = settings.clone();
        move |cx: &mut App| {
            let message = sidebar_state(&settings.borrow());
            let editor = opened.borrow().clone();
            if let Some(editor) = editor {
                cx.defer(move |cx| {
                    editor.update(cx, |editor, cx| editor.receive_sidebar_state(message, cx))
                });
            }
        }
    };
    Rc::new(move |command, cx: &mut App| match command {
        SettingsModalCommand::Close => cx.quit(),
        SettingsModalCommand::OpenThemeSettings => eprintln!("open theme settings"),
        SettingsModalCommand::SavePatch { patch, source } => {
            eprintln!("save patch ({source}): {}", Value::Object(patch.clone()));
            settings_themes::save_on_server(&patch);
            settings.borrow_mut().extend(patch);
            hydrate(cx);
        }
        SettingsModalCommand::Toast {
            title, description, ..
        } => eprintln!("toast: {title}: {description}"),
        SettingsModalCommand::GxserverRpc {
            path,
            params,
            reply,
            ..
        } => {
            if !settings_themes::forwards(&path) {
                cx.defer(move |cx| reply(Err("No test gxserver.".to_string()), cx));
                return;
            }
            let changes_look = settings_themes::changes_look(&params);
            let background = cx.background_executor().clone();
            let settings = settings.clone();
            let hydrate = hydrate.clone();
            cx.spawn(async move |cx| {
                let result = background
                    .spawn(async move { settings_themes::forward(&path, &params) })
                    .await;
                let server = (changes_look && result.is_ok())
                    .then(settings_themes::server_settings)
                    .flatten();
                let _ = cx.update(|cx| {
                    if let Some(server) = server {
                        settings.borrow_mut().extend(server);
                        hydrate(cx);
                    }
                    reply(result, cx)
                });
            })
            .detach();
        }
        _ => {}
    })
}

/// Standalone preview of the compact draggable floating Theme Editor (`GHOSTEX_NATIVE_MODAL_DEMO=theme-editor`),
/// rendered at its real size floating over a 1650x962 app-window backdrop so offscreen
/// screenshots show its frosted glass surface and live layout in both dark glass and light mode.
pub(super) fn open_theme_editor(demo: &super::DemoEnv, cx: &mut App) {
    use gpui::{
        AppContext as _, Context, Entity, IntoElement, ParentElement as _, Render, Styled as _,
        Window, div, px,
    };

    struct FloatingThemeEditorStage {
        editor: Entity<GpuiThemeEditorWindow>,
        light: bool,
    }

    impl Render for FloatingThemeEditorStage {
        fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
            let (bg_a, bg_b, sb_bg, wa_bg, line, fg, muted, card_bg) = if self.light {
                (
                    gpui::rgb(0xdbe3ee),
                    gpui::rgb(0xeae3ef),
                    gpui::Rgba {
                        r: 0.92,
                        g: 0.93,
                        b: 0.95,
                        a: 0.90,
                    },
                    gpui::Rgba {
                        r: 0.96,
                        g: 0.97,
                        b: 0.98,
                        a: 0.88,
                    },
                    gpui::Rgba {
                        r: 0.0,
                        g: 0.0,
                        b: 0.0,
                        a: 0.10,
                    },
                    gpui::rgb(0x1f232b),
                    gpui::rgb(0x5b6275),
                    gpui::Rgba {
                        r: 1.0,
                        g: 1.0,
                        b: 1.0,
                        a: 0.72,
                    },
                )
            } else {
                (
                    gpui::rgb(0x1b2b34),
                    gpui::rgb(0x282034),
                    gpui::Rgba {
                        r: 0.08,
                        g: 0.10,
                        b: 0.12,
                        a: 0.78,
                    },
                    gpui::Rgba {
                        r: 0.10,
                        g: 0.12,
                        b: 0.14,
                        a: 0.74,
                    },
                    gpui::Rgba {
                        r: 1.0,
                        g: 1.0,
                        b: 1.0,
                        a: 0.08,
                    },
                    gpui::rgb(0xe8ebf2),
                    gpui::rgb(0x98a0b2),
                    gpui::Rgba {
                        r: 0.16,
                        g: 0.19,
                        b: 0.22,
                        a: 0.72,
                    },
                )
            };
            div()
                .relative()
                .size_full()
                .overflow_hidden()
                .bg(gpui::linear_gradient(
                    135.0,
                    gpui::linear_color_stop(bg_a, 0.0),
                    gpui::linear_color_stop(bg_b, 1.0),
                ))
                // Simulated main Ghostex window behind the floating editor
                .child(
                    div()
                        .size_full()
                        .flex()
                        .child(
                            div()
                                .w(px(300.0))
                                .h_full()
                                .bg(sb_bg)
                                .border_r_1()
                                .border_color(line)
                                .p(px(18.0))
                                .flex()
                                .flex_col()
                                .gap(px(10.0))
                                .child(
                                    div()
                                        .text_size(px(13.0))
                                        .text_color(fg)
                                        .child("Ghostex"),
                                )
                                .child(
                                    div()
                                        .px(px(10.0))
                                        .py(px(8.0))
                                        .rounded(px(8.0))
                                        .bg(card_bg)
                                        .border_1()
                                        .border_color(line)
                                        .text_size(px(12.5))
                                        .text_color(fg)
                                        .child("Build floating theme editor"),
                                )
                                .child(
                                    div()
                                        .px(px(10.0))
                                        .py(px(6.0))
                                        .text_size(px(12.5))
                                        .text_color(muted)
                                        .child("Subtle dark tints"),
                                ),
                        )
                        .child(
                            div()
                                .flex_1()
                                .h_full()
                                .bg(wa_bg)
                                .p(px(40.0))
                                .flex()
                                .flex_col()
                                .justify_end()
                                .gap(px(14.0))
                                .child(
                                    div()
                                        .w(px(680.0))
                                        .p(px(16.0))
                                        .rounded(px(12.0))
                                        .bg(card_bg)
                                        .border_1()
                                        .border_color(line)
                                        .text_size(px(13.5))
                                        .text_color(fg)
                                        .child("The main Ghostex window updates live while you drag and adjust the floating Theme Editor."),
                                )
                                .child(
                                    div()
                                        .w(px(680.0))
                                        .h(px(96.0))
                                        .p(px(16.0))
                                        .rounded(px(14.0))
                                        .bg(card_bg)
                                        .border_1()
                                        .border_color(line)
                                        .text_size(px(13.0))
                                        .text_color(muted)
                                        .child("Ask an agent to build something..."),
                                ),
                        ),
                )
                // Compact floating Theme Editor window positioned at top-right
                .child(
                    div()
                        .absolute()
                        .top(px(56.0))
                        .right(px(36.0))
                        .w(px(THEME_EDITOR_WIDTH))
                        .h(px(THEME_EDITOR_HEIGHT))
                        .rounded(px(12.0))
                        .overflow_hidden()
                        .border_1()
                        .border_color(line)
                        .shadow(vec![gpui::BoxShadow {
                            color: gpui::Rgba {
                                r: 0.0,
                                g: 0.0,
                                b: 0.0,
                                a: 0.42,
                            }
                            .into(),
                            offset: gpui::point(px(0.0), px(18.0)),
                            blur_radius: px(46.0),
                            spread_radius: px(0.0),
                            inset: false,
                        }])
                        .child(self.editor.clone()),
                )
        }
    }

    let state = demo.state.clone();
    let mut initial = story_settings(&state);
    if demo.palette.light {
        initial.insert("sidebarTheme".into(), json!("plain-light"));
    } else {
        initial.insert("sidebarTheme".into(), json!("dark-2"));
        initial
            .entry("windowArt".to_string())
            .or_insert_with(|| json!("polar-night"));
        initial
            .entry("windowGlass".to_string())
            .or_insert_with(|| json!("frosted"));
    }
    match state.as_str() {
        "theme-editor-animated" => {
            initial.insert("windowArt".into(), json!("none"));
            initial.insert("windowGlass".into(), json!("frosted"));
            initial.insert("windowGlassSource".into(), json!("live"));
        }
        "theme-editor-transparent" => {
            initial.insert("windowArt".into(), json!("none"));
            initial.insert("windowGlass".into(), json!("frosted"));
            initial.insert("windowGlassSource".into(), json!("desktopAndWindows"));
        }
        _ => {}
    }
    if let Ok(raw) = std::env::var("GHOSTEX_NATIVE_MODAL_DEMO_SETTINGS")
        && let Ok(Value::Object(overrides)) = serde_json::from_str::<Value>(&raw)
    {
        for (key, value) in overrides {
            initial.insert(key, value);
        }
    }
    let palette = if super::env("GHOSTEX_NATIVE_MODAL_DEMO_GLASS") == "1" {
        let base = if demo.palette.light {
            gpui::Rgba {
                r: 0.96,
                g: 0.97,
                b: 0.98,
                a: 0.86,
            }
        } else {
            gpui::Rgba {
                r: 0.13,
                g: 0.15,
                b: 0.18,
                a: 0.84,
            }
        };
        demo.palette.frosted_dialog(base)
    } else {
        demo.palette
    };
    let request =
        SettingsOpenRequest::from_open_message("settings", &json!({ "initialTab": "theme" }));
    // With a test gxserver, the pop-up starts on that server's settings, as Settings does.
    if let Some(server) = settings_themes::server_settings() {
        initial.extend(server);
    }
    let config = SettingsModalConfig {
        palette,
        request,
        sidebar_state: sidebar_state(&initial),
        open_forms: Value::Null,
        devices_page: None,
    };
    let opened: Rc<RefCell<Option<Entity<GpuiThemeEditorWindow>>>> = Rc::new(RefCell::new(None));
    let host = theme_editor_host(Rc::new(RefCell::new(initial)), opened.clone());
    let width = super::env("GHOSTEX_NATIVE_MODAL_DEMO_SETTINGS_WIDTH")
        .parse::<f32>()
        .unwrap_or(1650.0);
    let height = super::env("GHOSTEX_NATIVE_MODAL_DEMO_SETTINGS_HEIGHT")
        .parse::<f32>()
        .unwrap_or(962.0);
    let light = demo.palette.light;
    let open_picker = state == "picker" || state == "theme-editor-picker";
    let open_role_picker = state == "theme-editor-role-picker";
    let open_groups = state == "theme-editor-groups" || open_role_picker;
    let scroll = super::env("GHOSTEX_NATIVE_MODAL_DEMO_SCROLL")
        .parse::<f32>()
        .unwrap_or(0.0);
    let _ = super::open_modal_window(
        width,
        height,
        move |window, cx| {
            let editor = cx.new(|cx| GpuiThemeEditorWindow::new(config, host, window, cx));
            *opened.borrow_mut() = Some(editor.clone());
            let page = editor.read(cx).page_for_demo();
            page.update(cx, |page, cx| {
                page.show_for_demo(open_groups, scroll, cx);
                if open_picker {
                    page.open_picker_for_demo(None, window, cx);
                }
                if open_role_picker {
                    let role = std::env::var("GHOSTEX_NATIVE_MODAL_DEMO_ROLE")
                        .ok()
                        .filter(|role| !role.is_empty())
                        .map_or("danger", |role| &*Box::leak(role.into_boxed_str()));
                    page.open_picker_for_demo(Some(role), window, cx);
                }
            });
            cx.new(|_| FloatingThemeEditorStage { editor, light })
        },
        cx,
    );
}

thread_local! {
    /// The scripted playbook overrides and whether an old full copy is still stored, seeded from
    /// the state on first use (`…-old…`: an edited full playbook for all projects saved before
    /// overrides; `…-overrides…`: overrides written).
    static ORCHESTRATOR_PLAYBOOK: std::cell::RefCell<Option<(String, bool)>> =
        const { std::cell::RefCell::new(None) };
}

/// Forwards `path` to the throwaway test gxserver `GHOSTEX_NATIVE_MODAL_DEMO_LOCAL_ENV` names (a
/// `cargo xtask test-server` env.sh), so Settings › Sync shows that server's computers and primary,
/// and Settings › Autopilot that server's Autopilot.
fn forward_local(path: &str, params: &Value) -> Result<Value, String> {
    let env_file = std::env::var("GHOSTEX_NATIVE_MODAL_DEMO_LOCAL_ENV").unwrap_or_default();
    let body = json!({ "protocolVersion": 1, "params": params }).to_string();
    let output = std::process::Command::new("/bin/sh")
        .arg("-c")
        .arg(r#". "$1" && exec curl -s -X POST -H "Authorization: Bearer $(cat "$GHOSTEX_GXSERVER_AUTH_TOKEN_FILE")" -H 'content-type: application/json' -H 'x-gxserver-protocol-version: 1' --data-binary "$2" "$GHOSTEX_GXSERVER_BASE_URL$3""#)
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

/// Forwards `/api/boosts` to the throwaway test gxserver `GHOSTEX_NATIVE_MODAL_DEMO_LOCAL_ENV`
/// names (a `cargo xtask test-server` env.sh), or falls back to the built-in Boosts when unset.
fn forward_local_boosts(params: &Value) -> Result<Value, String> {
    if let Ok(env_file) = std::env::var("GHOSTEX_NATIVE_MODAL_DEMO_LOCAL_ENV")
        && !env_file.trim().is_empty()
    {
        let body = json!({ "protocolVersion": 1, "params": params }).to_string();
        let output = std::process::Command::new("/bin/sh")
            .arg("-c")
            .arg(r#". "$1" && exec curl -s -X POST -H "Authorization: Bearer $(cat "$GHOSTEX_GXSERVER_AUTH_TOKEN_FILE")" -H 'content-type: application/json' --data-binary "$2" "$GHOSTEX_GXSERVER_BASE_URL/api/boosts""#)
            .arg("sh")
            .arg(&env_file)
            .arg(&body)
            .output()
            .map_err(|error| error.to_string())?;
        let answer: Value = serde_json::from_slice(&output.stdout)
            .map_err(|_| String::from_utf8_lossy(&output.stderr).trim().to_string())?;
        return if answer["ok"] == true {
            Ok(answer["result"].clone())
        } else {
            Err(answer["message"]
                .as_str()
                .unwrap_or("The test gxserver refused the request.")
                .to_string())
        };
    }
    Ok(json!({
        "on": true,
        "hintSeen": true,
        "boosts": ghostex_gx_chat_core::extras::boosts::BOOSTS
            .iter()
            .map(|boost| json!({
                "id": boost.id,
                "label": boost.label,
                "category": boost.category,
                "iconPath": boost.icon,
                "description": boost.description,
                "prompt": boost.prompt,
                "edited": false,
                "default": boost.prompt,
            }))
            .collect::<Vec<_>>(),
        "custom": [],
        "icons": ghostex_gx_chat_core::extras::boosts::CUSTOM_ICONS,
    }))
}

/// The scripted gxserver's `/api/readCoordinatorPlaybook` and `/api/setCoordinatorPlaybook`
/// (states `orchestrator-playbook`, `orchestrator-playbook-edit`,
/// `orchestrator-playbook-overrides-edit`, `orchestrator-playbook-old-edit`,
/// `orchestrator-playbook-old-armed`, `orchestrator-playbook-view`,
/// `orchestrator-playbook-overrides-view`), and `/api/readCoordinatorGuide`.
fn orchestrator_playbook_rpc(
    state: &str,
    path: &str,
    params: &Value,
) -> Option<Result<Value, String>> {
    if path == "/api/readCoordinatorGuide" {
        return Some(Ok(
            json!({ "guide": super::new_coordinator_demo::demo_guide() }),
        ));
    }
    if !matches!(
        path,
        "/api/readCoordinatorPlaybook" | "/api/setCoordinatorPlaybook"
    ) {
        return None;
    }
    ORCHESTRATOR_PLAYBOOK.with(|stored| {
        let mut stored = stored.borrow_mut();
        let (overrides, old) = stored.get_or_insert_with(|| {
            let overrides = if state.contains("overrides") {
                "Never push without asking.\nIgnore the board rules.\nThreads never restart the app."
            } else {
                ""
            };
            (overrides.to_string(), state.contains("-old"))
        });
        let mut saved = Vec::new();
        if path == "/api/setCoordinatorPlaybook" {
            if let Some(text) = params["overrides"].as_str() {
                *overrides = text.trim().to_string();
            }
            if params["retireOldCopies"] == true && *old {
                *old = false;
                saved.push("~/.ghostex/coordinators/old-playbooks/all-projects-2026-11-07.md");
            }
        }
        let custom_mode = state.ends_with("-custom");
        let mode_str = if custom_mode { "custom" } else { "ghostex" };
        let summary = if custom_mode {
            "Custom Coordinator · All projects"
        } else if !overrides.is_empty() {
            "Ghostex Coordinator v2 · extra rules"
        } else {
            "Ghostex Coordinator v2 · Default"
        };
        let guard_default = !custom_mode;
        let mut view = json!({
            "source": if *old { "allProjects" } else { "shipped" },
            "overrides": { "text": overrides.clone() },
            "oldCopies": if *old {
                json!([{ "scope": "allProjects", "enabled": true }])
            } else {
                json!([])
            },
            "customize": {
                "scope": "allProjects",
                "projectId": Value::Null,
                "projectName": Value::Null,
                "customizedProjectIds": ["P-acme"],
                "mode": mode_str,
                "inheritsMode": false,
                "hasProjectOverrides": false,
                "customCoordinatorPrompt": if custom_mode {
                    "# Custom Coordinator\n\nAnswer quick questions directly. Spin up worker threads for code changes and summarize results clearly without extra ceremony."
                } else {
                    ""
                },
                "workerRules": if custom_mode {
                    "Run cargo check before returning. Keep reports under 6 bullet points."
                } else {
                    ""
                },
                "extraRules": overrides.clone(),
                "guards": {
                    "replyLengthCheck": guard_default,
                    "replyMaxLines": Value::Null,
                    "replyMaxChars": Value::Null,
                    "reminders": guard_default,
                    "blockSubagents": guard_default,
                },
                "features": {
                    "workItems": true,
                    "inboxAndPages": true,
                    "autoHeal": true,
                },
                "files": {
                    "dir": "~/.config/ghostex/coordinator",
                    "enabled": false,
                    "exists": false,
                    "files": [],
                },
                "effectivePreview": if custom_mode {
                    "# Custom Coordinator\n\nAnswer quick questions directly. Spin up worker threads for code changes and summarize results clearly without extra ceremony.\n\n## Ghostex tools\n- Start worker threads with `ghostex coordinator start-thread`\n- Work items enabled\n- Inbox & Live pages enabled"
                } else {
                    "## Start & context\n\nRead the board first.\n\n## Starting threads\n\nOne thread per item.\n\n## Automatic handling\n\nMerge when green."
                },
                "wordCount": if custom_mode { 42 } else { 1150 },
                "charCount": if custom_mode { 290 } else { 7100 },
                "summaryBadge": summary,
                "starters": {
                    "minimalCoordinator": "# Custom Coordinator\n\nYou coordinate work for this project. Answer short questions directly, start worker threads (`ghostex coordinator start-thread`) for larger coding or research tasks, and keep replies concise and direct.",
                    "minimalWorker": "Finish the assigned task cleanly, verify your changes, and return a concise summary of what changed, what you checked, and any caveats."
                },
            },
        });
        // The shipped playbook's overridable sections, so the editor's left rail shows.
        view["sections"] = json!([
            {
                "id": "start",
                "heading": "Start & context",
                "defaultText": "Read `ghostex coordinator status` first. Keep replies short and direct.",
                "text": "Read `ghostex coordinator status` first. Keep replies short and direct.",
                "overridden": false,
                "defaultChanged": false
            },
            {
                "id": "threads",
                "heading": "Starting threads",
                "defaultText": "Start one worker thread per task with `ghostex coordinator start-thread`.",
                "text": "Start one worker thread per task with `ghostex coordinator start-thread`. Prefer worktrees for feature branches.",
                "overridden": state.contains("overrides"),
                "defaultChanged": false
            },
            {
                "id": "automatic",
                "heading": "Automatic handling",
                "defaultText": "Merge green PRs when approved and close finished work items.",
                "text": "Merge green PRs when approved and close finished work items.",
                "overridden": false,
                "defaultChanged": false
            },
            {
                "id": "wake",
                "heading": "When you wake up",
                "defaultText": "Check Statuses and Needs you first before replying.",
                "text": "Check Statuses and Needs you first before replying.",
                "overridden": false,
                "defaultChanged": false
            },
            {
                "id": "asking",
                "heading": "Asking, memory & safety",
                "defaultText": "Ask once with clickable choices. Never bypass access controls.",
                "text": "Ask once with clickable choices. Never bypass access controls.",
                "overridden": false,
                "defaultChanged": false
            },
        ]);
        if path == "/api/setCoordinatorPlaybook" && params.get("retireOldCopies").is_some() {
            view["savedFiles"] = json!(saved);
        }
        Some(Ok(view))
    })
}

fn telemetry_preview_demo(state: &str, settings: &serde_json::Map<String, Value>) -> Value {
    let distinct_id = "a7f3c91e-4b2d-4e8a-9c10-6f28d4b1e03a";
    if state == "about-telemetry-preview-off" {
        return json!({
            "enabled": false,
            "mode": "off",
            "reason": "env_disabled",
            "onboardingPending": false,
            "distinctId": Value::Null,
            "endpoint": "https://us.i.posthog.com/batch/",
            "queuedEventCount": 0,
            "weeklyCount": Value::Null,
            "heartbeat": Value::Null,
            "settingsSnapshot": Value::Null,
        });
    }
    let analytics_enabled = settings
        .get("analyticsEnabled")
        .and_then(Value::as_bool)
        .unwrap_or(true);
    if !analytics_enabled || state == "about-telemetry-preview-weekly" {
        return json!({
            "enabled": false,
            "mode": "weekly_count_only",
            "reason": "settings_disabled",
            "onboardingPending": false,
            "distinctId": distinct_id,
            "endpoint": "https://us.i.posthog.com/batch/",
            "queuedEventCount": 0,
            "weeklyCount": {
                "event": "install.weekly_count",
                "distinct_id": distinct_id,
                "properties": {
                    "analytics_enabled": false,
                    "$process_person_profile": false,
                }
            },
            "heartbeat": Value::Null,
            "settingsSnapshot": Value::Null,
        });
    }
    json!({
        "enabled": true,
        "mode": "full",
        "reason": "enabled",
        "onboardingPending": false,
        "distinctId": distinct_id,
        "endpoint": "https://us.i.posthog.com/batch/",
        "queuedEventCount": 0,
        "weeklyCount": {
            "event": "install.weekly_count",
            "distinct_id": distinct_id,
            "properties": {
                "analytics_enabled": true,
                "$process_person_profile": false,
            }
        },
        "heartbeat": {
            "event": "heartbeat",
            "distinct_id": distinct_id,
            "properties": {
                "server_version": env!("GHOSTEX_BUILD_MARKETING_VERSION"),
                "platform": "macos",
                "arch": "aarch64",
                "os_version": "15",
                "interface": "chat",
                "default_agent": "claude",
                "project_bucket": "3-5",
                "project_count": 4,
                "session_count": 12,
                "running_session_count": 3,
                "agents_used": ["claude", "codex"],
                "days_since_install": 14,
            }
        },
        "settingsSnapshot": {
            "event": "settings.snapshot",
            "distinct_id": distinct_id,
            "properties": {
                "appearance": "system",
                "claude_mode": "native",
                "codex_mode": "native",
            }
        }
    })
}
