//! Preview fixtures for the Theme, Hotkeys, Open In, Debugging, About, Integrations and OS
//! Integration Settings pages: the settings each state starts from (the matching Storybook
//! stories of packages/core-ui/settings-modal.stories.tsx (deleted 2026-10-01)) and the answers to the messages those
//! pages post (`requestGhostexCliStatus`, `requestOSIntegrationStatus`, the file pickers, ...).
//!
//! States: `about`, `debugging`, `open-in`, `open-in-editor` (Add target open),
//! `os-integration`, `os-integration-status` (a status with handler updates that need
//! attention), `integrations` (permissions off), `integrations-permissions` (SpaceO needs a restart
//! for Accessibility and lacks Screen Recording), `integrations-trycua-missing`,
//! `integrations-update` (a Trycua update available), `integrations-skills` (some skills installed),
//! `integrations-cli-path` (ghostex in ~/.local/bin off PATH, before Repair),
//! `integrations-cli-path-repaired` (the same after Repair added the line to ~/.zshrc),
//! `computer-use` and `computer-use-missing` (Settings > Computer Use, Cua Driver and SpaceO not
//! installed in the second), `browser-use` and `browser-use-missing` (Settings > Browser Use,
//! OpenCode Browse set up or not),
//! `hotkeys-page` (the Hotkeys page), `hotkeys-recording` (a recorder listening),
//! `hotkeys-duplicate` (two actions on one chord), `theme`, `theme-light-scheme`, `theme-more`
//! (every More options open), `theme-custom` (Custom colours in both modes),
//! `theme-custom-picker` (the same, with the dark "+" square's Pick Color dialog open),
//! `theme-glass-picture`, `theme-glass-live`, `theme-glass-live-dark-only`,
//! `theme-glass-live-video`, `theme-glass-opaque` and `theme-glass-blocked`. `theme-presets` opens
//! Themes at its Themes group (the themes row). `theme-colours` opens it at Colours, `theme-at-<section>` at that section
//! (`transparency`, `chatTerminal`).
//! `theme-yours` opens Themes with four saved themes (Your themes) and Your image behind the window
//! (`GHOSTEX_NATIVE_MODAL_DEMO_YOUR_IMAGE=<file>` is the picture), `theme-yours-live` with Live picked
//! in Artwork, `theme-yours-naming` with Save current theme's name field open and
//! `theme-yours-managing` with the first saved theme's ⋯ menu open. `theme-trying` is the same
//! look while trying the built-in Orchid Dusk (the trial bar under the cards), and
//! `theme-trying-yours` while trying Glasshouse night from Your themes.
use serde_json::{Map, Value, json};

/// `GHOSTEX_NATIVE_MODAL_DEMO_STATE`.
fn demo_state() -> String {
    super::super::env("GHOSTEX_NATIVE_MODAL_DEMO_STATE")
}

/// Settings the page states start from, on top of the story's `modalSettings`.
pub(super) fn story_settings(state: &str, settings: &mut Map<String, Value>) {
    match state {
        "debugging" => {
            settings.insert("debuggingMode".into(), json!(true));
            settings.insert(
                "diagnosticLogging".into(),
                json!({
                    "scenarios": {
                        "gpui.sessionChat.viewState": { "enabled": true },
                        "native.terminal.focus": { "enabled": true }
                    },
                    "version": 1
                }),
            );
        }
        "os-integration" | "os-integration-status" => {
            settings.insert("osIntegrationHidden".into(), json!(false));
        }
        "open-in" | "open-in-editor" => {
            settings.insert(
                "workspaceOpenTargetAvailability".into(),
                json!({
                    "availableTargetIds": ["cursor", "vscode", "zed", "finder"],
                    "checkedAtMs": 1,
                    "resolvedAppNames": {},
                    "resolvedCommands": {}
                }),
            );
            settings.insert("workspaceOpenTargetHiddenIds".into(), json!(["zed"]));
            settings.insert(
                "customWorkspaceOpenTargets".into(),
                json!([{
                    "args": ["--new-window"],
                    "command": "sublime",
                    "id": "custom:sublime-text",
                    "label": "Sublime Text"
                }]),
            );
        }
        "hotkeys-duplicate" => {
            settings.insert(
                "hotkeys".into(),
                json!({ "copyLastChatReply": "cmd+shift+;" }),
            );
        }
        "theme-glass-live" | "theme-glass-live-dark-only" | "theme-glass-live-video" => {
            // `glassLiveSettings` of the story.
            settings.insert(
                "windowGlass".into(),
                json!(if state == "theme-glass-live-dark-only" {
                    "auto"
                } else {
                    "frosted"
                }),
            );
            settings.insert("windowGlassSource".into(), json!("live"));
            settings.insert("windowGlassLiveStyleDark".into(), json!("aurora"));
            settings.insert("windowGlassLiveStyleLight".into(), json!("drift"));
            settings.insert("windowGlassLiveSpeed".into(), json!(1));
            if state == "theme-glass-live-video" {
                settings.insert("windowGlassLiveStyleDark".into(), json!("video"));
                settings.insert(
                    "windowGlassVideoDark".into(),
                    json!("/Users/you/Movies/Rain on glass.mp4"),
                );
            }
        }
        "theme-glass-picture" => {
            settings.insert("windowGlass".into(), json!("frosted"));
            settings.insert("windowGlassSource".into(), json!("customImage"));
            settings.insert(
                "windowGlassImageDark".into(),
                json!("/Users/you/Pictures/night-city.jpg"),
            );
        }
        "theme-glass-opaque" => {
            settings.insert("windowGlass".into(), json!("opaque"));
        }
        "theme-custom" | "theme-custom-picker" => {
            settings.insert("darkThemePreset".into(), json!("custom"));
            settings.insert("lightThemePreset".into(), json!("custom"));
            settings.insert(
                "customSidebarTitlebarBackgroundTintColor".into(),
                json!("#336699"),
            );
            settings.insert("themeSidebarContrast".into(), json!(-8));
            settings.insert("themeWorkAreaContrast".into(), json!(0));
        }
        state if state.starts_with("theme-yours") || state == "theme-submit" => {
            your_themes_settings(state, settings)
        }
        state if state.starts_with("theme-trying") => trying_settings(state, settings),
        "theme-community-applied" => community_theme_settings(settings),
        _ => {}
    }
}

/// `theme-community-applied`: the settings of the community theme in the JSON file
/// `GHOSTEX_NATIVE_MODAL_DEMO_THEME_SETTINGS` names (a catalog entry's `theme.settings`, as
/// gxserver applied it on the test server), so the page wears it.
fn community_theme_settings(settings: &mut Map<String, Value>) {
    // Not `env()`: it lowercases, and a path keeps its case.
    let path = std::env::var("GHOSTEX_NATIVE_MODAL_DEMO_THEME_SETTINGS").unwrap_or_default();
    let Some(theme) = std::fs::read_to_string(path.trim())
        .ok()
        .and_then(|text| serde_json::from_str::<Map<String, Value>>(&text).ok())
    else {
        return;
    };
    let mut roles = Map::new();
    for (key, value) in theme {
        match key.split_once('.') {
            Some((appearance @ ("dark" | "light"), role)) => {
                roles
                    .entry(appearance.to_string())
                    .or_insert_with(|| json!({}))
                    .as_object_mut()
                    .map(|roles| roles.insert(role.to_string(), value));
            }
            _ => {
                settings.insert(key, value);
            }
        }
    }
    settings.insert("themeRoles".into(), Value::Object(roles));
}

/// `theme-yours*`: a custom teal look with Your image behind the window (or Live), and four saved
/// themes: that look, two art looks with their artwork and one with Live.
fn your_themes_settings(state: &str, settings: &mut Map<String, Value>) {
    let picture = super::super::env("GHOSTEX_NATIVE_MODAL_DEMO_YOUR_IMAGE");
    let picture = if picture.is_empty() {
        "/Users/you/Pictures/coast.jpg".to_string()
    } else {
        picture
    };
    let live = state == "theme-yours-live";
    let mut current = Map::new();
    current.insert("darkThemePreset".into(), json!("custom"));
    current.insert(
        "customSidebarTitlebarBackgroundTintColor".into(),
        json!("#2f5d6b"),
    );
    current.insert("windowGlass".into(), json!("frosted"));
    if live {
        current.insert("windowArt".into(), json!("none"));
        current.insert("windowArtLight".into(), json!("none"));
        current.insert("windowGlassSource".into(), json!("live"));
        current.insert("windowGlassLiveStyleDark".into(), json!("aurora"));
        current.insert("windowGlassLiveStyleLight".into(), json!("drift"));
    } else {
        current.insert("windowArt".into(), json!("yourImage"));
        current.insert("windowArtLight".into(), json!("yourImage"));
    }
    settings.extend(current.clone());
    settings.insert("windowArtImage".into(), json!(picture));
    settings.insert("windowArtImageLight".into(), json!(picture));
    let saved = |tint: &str, art: Value, extra: &[(&str, Value)]| {
        let mut look = Map::new();
        look.insert("darkThemePreset".into(), json!("custom"));
        look.insert(
            "customSidebarTitlebarBackgroundTintColor".into(),
            json!(tint),
        );
        look.insert("windowArt".into(), art.clone());
        look.insert("windowArtLight".into(), art);
        for (key, value) in extra {
            look.insert((*key).into(), value.clone());
        }
        look
    };
    let mut coast = Map::new();
    coast.insert("darkThemePreset".into(), json!("custom"));
    coast.insert(
        "customSidebarTitlebarBackgroundTintColor".into(),
        json!("#2f5d6b"),
    );
    coast.insert("windowArt".into(), json!("yourImage"));
    coast.insert("windowArtLight".into(), json!("yourImage"));
    let themes = [
        ("theme-1", "Coast", coast),
        (
            "theme-2",
            "Glasshouse night",
            saved("#141d18", json!("glasshouse"), &[]),
        ),
        (
            "theme-3",
            "Deep current",
            saved("#111d1f", json!("deep-current"), &[]),
        ),
        (
            "theme-4",
            "Inkstone aurora",
            saved(
                "#46506a",
                json!("none"),
                &[
                    ("windowGlass", json!("frosted")),
                    ("windowGlassSource", json!("live")),
                    ("windowGlassLiveStyleDark", json!("aurora")),
                ],
            ),
        ),
    ];
    settings.insert(
        "savedThemes".into(),
        Value::Array(
            themes
                .into_iter()
                .map(|(id, name, look)| {
                    json!({ "id": id, "name": name, "savedAt": "2026-11-22T10:00:00Z", "settings": look })
                })
                .collect(),
        ),
    );
}

/// `theme-trying*`: Your themes' look kept from before trying, while a built-in theme (Orchid
/// Dusk) or a saved one (Glasshouse night) is on.
fn trying_settings(state: &str, settings: &mut Map<String, Value>) {
    your_themes_settings("theme-yours", settings);
    let kept: Map<String, Value> = settings
        .get("savedThemes")
        .and_then(|themes| themes.get(0))
        .and_then(|coast| coast.get("settings"))
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    let trying: Map<String, Value> = if state == "theme-trying-yours" {
        settings
            .get("savedThemes")
            .and_then(|themes| themes.get(1))
            .and_then(|theme| theme.get("settings"))
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default()
    } else {
        let gallery =
            ghostex_settings_catalog::theme_gallery(ghostex_settings_catalog::Platform::current())
                .to_value();
        let theme = gallery
            .as_array()
            .and_then(|themes| themes.iter().find(|theme| theme["id"] == "orchid-dusk"))
            .cloned()
            .unwrap_or_default();
        let mut changes = theme["changes"].as_object().cloned().unwrap_or_default();
        let background = theme["defaultBackground"].as_str().unwrap_or_default();
        changes.extend(
            theme["backgroundChanges"][background]
                .as_object()
                .cloned()
                .unwrap_or_default(),
        );
        changes
    };
    // Role colours ("dark.accent") go into `themeRoles`, as the theme op saves them.
    let mut roles = Map::new();
    for (key, value) in trying {
        match key.split_once('.') {
            // "default" clears a role, so it is left out.
            Some((_, _)) if value == "default" => {}
            Some((appearance @ ("dark" | "light"), role)) => {
                roles
                    .entry(appearance.to_string())
                    .or_insert_with(|| json!({}))
                    .as_object_mut()
                    .map(|roles| roles.insert(role.to_string(), value));
            }
            _ => {
                settings.insert(key, value);
            }
        }
    }
    if !roles.is_empty() {
        settings.insert("themeRoles".into(), Value::Object(roles));
    }
    settings.insert(
        "themeBeforeTrying".into(),
        json!({ "savedAt": "2026-12-06T09:00:00Z", "settings": kept }),
    );
}

/// Adds the hud fields these pages read to a `sidebarState` hydrate.
pub(super) fn extend_sidebar_state(message: &mut Value) {
    let state = demo_state();
    if !message["hud"].is_object() {
        message["hud"] = json!({});
    }
    if state == "theme-glass-blocked" {
        message["hud"]["windowGlassBlockedBySystem"] = json!(true);
    }
}

/// The `open` message fields of a page state, when the state is one of these pages'.
pub(super) fn open_message(state: &str) -> Option<Value> {
    // General > Session Cards, where the Issues Workflow switches sit.
    if state == "session-cards" {
        return Some(json!({ "initialTab": "settings", "initialSection": "sessionCards" }));
    }
    let tab = match state {
        "about" => "about",
        "debugging" => "debugging",
        "open-in" | "open-in-editor" => "openTargets",
        "os-integration" | "os-integration-status" => "osIntegration",
        "integrations"
        | "integrations-permissions"
        | "integrations-trycua-missing"
        | "integrations-update"
        | "integrations-skills"
        | "integrations-cli-path"
        | "integrations-cli-path-repaired" => "integrations",
        "computer-use" | "computer-use-missing" => "computerUse",
        "browser-use" | "browser-use-missing" => "browserUse",
        "hotkeys-page" | "hotkeys-recording" | "hotkeys-duplicate" => "hotkeys",
        state if state.starts_with("theme") => "theme",
        _ => return None,
    };
    // `GHOSTEX_NATIVE_MODAL_DEMO_QUERY` filters the page, e.g. "permissions" for the grant rows.
    let query = super::super::env("GHOSTEX_NATIVE_MODAL_DEMO_QUERY");
    if !query.is_empty() {
        return Some(json!({ "initialTab": tab, "initialSearchQuery": query }));
    }
    if state == "theme-colours" {
        return Some(json!({ "initialTab": "theme", "initialSection": "theming" }));
    }
    if let Some(section) = state.strip_prefix("theme-at-") {
        return Some(json!({ "initialTab": "theme", "initialSection": section }));
    }
    if state.starts_with("theme-presets")
        || state.starts_with("theme-yours")
        || state.starts_with("theme-trying")
    {
        return Some(json!({ "initialTab": "theme", "initialSection": "themes" }));
    }
    Some(json!({ "initialTab": tab }))
}

/// The story's `ghostexCliStatus` for the Integrations states.
fn ghostex_cli_status(state: &str) -> Value {
    let permissions_granted = match state {
        "integrations" | "computer-use" => Some(false),
        "integrations-update" | "integrations-skills" => Some(true),
        _ => None,
    };
    let driver_installed = !matches!(
        state,
        "integrations-trycua-missing" | "computer-use-missing"
    );
    // `integrations-permissions`: SpaceO granted Accessibility after it started and still lacks
    // Screen Recording; Fast Computer & Browser Use has both.
    let mixed = state == "integrations-permissions";
    let spaceo_permission = |mixed_state: &str| match permissions_granted {
        _ if mixed => json!(mixed_state),
        Some(true) => json!("granted"),
        Some(false) => json!("notGranted"),
        None => json!("unknown"),
    };
    let cua_permission = if mixed {
        Some(true)
    } else {
        permissions_granted
    };
    let update_available = state == "integrations-update";
    let skills = state == "integrations-skills";
    let mut status = json!({
        "cliSkillInstalled": skills,
        "browserSkillInstalled": false,
        "computerUseSkillInstalled": skills,
        "embeddedBrowserSkillInstalled": false,
        "helpSkillInstalled": skills,
        "cuaAppInstalled": false,
        "cuaDriverAccessibilityPermissionGranted": cua_permission,
        "cuaDriverAccessibilityPermission": cua_permission.map(|granted| if granted { "granted" } else { "notGranted" }),
        "cuaDriverInstallCommand": "/bin/bash -c \"$(curl -fsSL https://cua.ai/driver/install.sh)\"",
        "cuaDriverInstalled": driver_installed,
        "cuaDriverLatestVersion": if update_available { "0.29.1" } else { "0.23.2" },
        "cuaDriverManagedUpdatesSupported": true,
        "cuaDriverScreenRecordingPermissionGranted": cua_permission,
        "cuaDriverScreenRecordingPermission": cua_permission.map(|granted| if granted { "granted" } else { "notGranted" }),
        "cuaDriverUpdateAvailable": update_available,
        "cuaDriverVersion": "0.23.2",
        "spaceoAccessibilityPermission": spaceo_permission("needsRestart"),
        "spaceoDaemonRunning": driver_installed,
        "spaceoInstallCommand": "curl -fsSL https://raw.githubusercontent.com/ParthJadhav/SpaceO/main/install.sh | bash -s -- --no-clients",
        "spaceoInstalled": driver_installed,
        "spaceoLatestVersion": if update_available { "1.0.6" } else { "1.0.5" },
        "spaceoPermissionApp": "spaceo (/Users/you/.local/bin/spaceo)",
        "spaceoScreenRecordingPermission": spaceo_permission("notGranted"),
        "spaceoRestarting": false,
        "spaceoSkillInstalled": skills,
        "spaceoSupported": true,
        "spaceoUpdateAvailable": update_available,
        "spaceoVersion": "1.0.5",
        "detail": "Ghostex CLI is installed automatically with the app.",
        "generateTitleSkillInstalled": false,
        "generatedAt": "2026-05-27T04:17:00.000Z",
        "ghostexPath": "/opt/homebrew/bin/ghostex",
        "gxBlockedByExistingCommand": false,
        "gxUsable": false,
        "installed": true,
        "moveCodexSessionSkillInstalled": false,
        "openCodeBrowseInstalled": state != "browser-use-missing",
        "type": "ghostexCliStatus"
    });
    // The ~/.local/bin-off-PATH row before and after Repair (cli_status.rs `gpui_cli_problem`).
    if state == "integrations-cli-path" {
        status["installed"] = json!(false);
        status["ghostexPath"] = Value::Null;
        status["cliProblem"] = json!(
            "ghostex and gx are in ~/.local/bin, but that folder is not on your PATH, so terminals cannot find them. Press Repair to add this line to ~/.zshrc, or add it yourself, then open a new terminal."
        );
        status["cliFixCommand"] = json!("export PATH=\"$HOME/.local/bin:$PATH\"");
    } else if state == "integrations-cli-path-repaired" {
        status["ghostexPath"] = Value::Null;
        status["detail"] = json!(
            "Ghostex CLI linked. ghostex and gx now launch this GPUI app build where available. Added ~/.local/bin to your PATH in ~/.zshrc (export PATH=\"$HOME/.local/bin:$PATH\"). Open a new terminal to use ghostex and gx."
        );
    }
    status
}

fn os_integration_status(state: &str) -> Value {
    let items = if state == "os-integration-status" {
        json!([
            { "target": "editor", "extension": "ts", "reason": "launchServicesRejected" },
            { "target": "editor", "extension": "md", "reason": "launchServicesRejected" },
            { "target": "scriptRunner", "extension": "sh", "reason": "contentTypeUnavailable" },
            { "target": "ghostexLinks", "scheme": "ghostex", "reason": "launchServicesRejected" },
            { "target": "bundleRegistration", "operation": "registerBundle", "reason": "bundleRegistrationFailed" },
            { "target": "editor", "extension": "rs", "reason": "launchServicesRejected" },
            { "target": "editor", "extension": "py", "reason": "launchServicesRejected" }
        ])
    } else {
        json!([])
    };
    json!({
        "bundleIdentifier": "com.ghostex.app",
        "editorDefaults": { "ts": "com.ghostex.app", "md": "com.microsoft.VSCode", "json": "com.ghostex.app" },
        "registeredEditableFiles": true,
        "registeredGhostexURLScheme": true,
        "registeredScriptRunner": state != "os-integration-status",
        "scriptDefaults": { "sh": "com.apple.Terminal", "command": "com.ghostex.app" },
        "statusItems": items,
        "terminalLinkDefaultBundleId": "com.apple.Terminal",
        "type": "osIntegrationStatus"
    })
}

/// What the app answers to a message these pages post.
pub(super) fn answers(message: &Value) -> Vec<Value> {
    let state = demo_state();
    let state = state.as_str();
    match message.get("type").and_then(Value::as_str) {
        Some("requestOSIntegrationStatus") | Some("setOSIntegrationDefaults") => {
            vec![os_integration_status(state)]
        }
        Some(
            "requestGhostexCliStatus"
            | "installGhostexCli"
            | "checkCuaDriverUpdate"
            | "reinstallCuaDriver"
            | "checkSpaceoUpdate"
            | "reinstallSpaceo"
            | "requestToolPermissionStatus",
        ) => vec![ghostex_cli_status(state)],
        Some("pickWindowGlassImageFile") => vec![json!({
            "appearance": message.get("appearance").cloned().unwrap_or(json!("dark")),
            "path": "/Users/you/Pictures/morning-fields.jpg",
            "type": "windowGlassImageFilePicked"
        })],
        Some("pickWindowArtImageFile") => vec![json!({
            "appearance": message.get("appearance").cloned().unwrap_or(json!("dark")),
            "path": "/Users/you/Pictures/coast.jpg",
            "type": "windowArtImageFilePicked"
        })],
        Some("pickWindowGlassVideoFile") => {
            let light = message.get("appearance").and_then(Value::as_str) == Some("light");
            vec![json!({
                "appearance": if light { "light" } else { "dark" },
                "path": format!("/Users/you/Movies/{}.mp4", if light { "Morning light" } else { "Rain on glass" }),
                "type": "windowGlassVideoFilePicked"
            })]
        }
        _ => Vec::new(),
    }
}
